use std::time::Duration;

use opsdeck_core::ProviderId;
use opsdeck_core::dbus::{self, ERROR_PREFIX};
use opsdeck_core::snapshot::{Snapshot, SnapshotError, sanitize_str};
use zbus::DBusError as _;
use zbus::fdo::DBusProxy;
use zbus::names::BusName;
use zbus::proxy::CacheProperties;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);

#[zbus::proxy(
    interface = "io.github.opsdeck.OpsDeck1.Status",
    default_path = "/io/github/opsdeck/OpsDeck1"
)]
trait Status {
    fn get_snapshot(&self) -> zbus::Result<String>;

    fn refresh_all(&self) -> zbus::Result<()>;

    fn refresh(&self, id: &str) -> zbus::Result<()>;
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ClientError {
    #[error("cannot connect to the session bus: {0}")]
    NoSessionBus(#[source] zbus::Error),
    #[error(
        "no daemon owns {0} on the session bus; start opsdeck-daemon (or `opsdeck demo` with --demo)"
    )]
    NotRunning(&'static str),
    #[error("the daemon rejected the request: {0}")]
    Rejected(String),
    #[error("the daemon sent an unusable snapshot: {0}")]
    BadSnapshot(#[from] SnapshotError),
    #[error("cannot re-encode the snapshot as JSON: {0}")]
    Reencode(#[source] serde_json::Error),
    #[error("the daemon did not answer within {} seconds", CALL_TIMEOUT.as_secs())]
    Timeout,
    #[error("the session bus did not answer within {} seconds", CALL_TIMEOUT.as_secs())]
    BusTimeout,
    /// An error reply. Only the description is free text from the peer, so
    /// only it is sanitized; error names are restricted by the protocol.
    #[error("D-Bus error {name}: {description}")]
    Remote { name: String, description: String },
    #[error("D-Bus: {0}")]
    Bus(#[source] zbus::Error),
}

pub(crate) struct Client {
    connection: zbus::Connection,
    status: StatusProxy<'static>,
    bus_name: &'static str,
}

/// A raw snapshot document together with its parsed form.
pub(crate) struct Fetched {
    pub(crate) json: String,
    pub(crate) snapshot: Snapshot,
}

impl Fetched {
    /// The published document re-encoded through `serde_json::Value`: unknown
    /// fields are kept, keys come out sorted, a repeated key keeps its last
    /// value, and numbers beyond 64-bit integers or double precision are rounded.
    pub(crate) fn document(&self) -> Result<serde_json::Value, ClientError> {
        serde_json::from_str(&self.json).map_err(ClientError::Reencode)
    }
}

impl Client {
    pub(crate) async fn connect(demo: bool) -> Result<Self, ClientError> {
        let bus_name = dbus::bus_name(demo);
        let connect = async {
            let connection = zbus::Connection::session()
                .await
                .map_err(ClientError::NoSessionBus)?;
            let status = StatusProxy::builder(&connection)
                .destination(bus_name)
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .map_err(ClientError::Bus)?;
            Ok(Self {
                connection,
                status,
                bus_name,
            })
        };
        tokio::time::timeout(CALL_TIMEOUT, connect)
            .await
            .map_err(|_| ClientError::BusTimeout)?
    }

    pub(crate) fn bus_name(&self) -> &'static str {
        self.bus_name
    }

    pub(crate) async fn fetch(&self) -> Result<Fetched, ClientError> {
        let json = self.call(self.status.get_snapshot()).await?;
        let snapshot = Snapshot::from_json(&json)?;
        Ok(Fetched { json, snapshot })
    }

    pub(crate) async fn refresh(&self, provider: Option<&ProviderId>) -> Result<(), ClientError> {
        match provider {
            Some(id) => self.call(self.status.refresh(id.as_str())).await,
            None => self.call(self.status.refresh_all()).await,
        }
    }

    /// The unique connection name owning `name`, if any. Never starts a service.
    pub(crate) async fn owner_of(&self, name: &'static str) -> Result<Option<String>, ClientError> {
        let bus = DBusProxy::new(&self.connection)
            .await
            .map_err(ClientError::Bus)?;
        let bus_name = BusName::try_from(name).map_err(ClientError::Bus)?;
        match tokio::time::timeout(CALL_TIMEOUT, bus.get_name_owner(bus_name)).await {
            Err(_) => Err(ClientError::BusTimeout),
            Ok(Ok(owner)) => Ok(Some(owner.to_string())),
            Ok(Err(zbus::fdo::Error::NameHasNoOwner(_))) => Ok(None),
            Ok(Err(error)) => Err(classify_fdo(error, name)),
        }
    }

    async fn call<T>(&self, call: impl Future<Output = zbus::Result<T>>) -> Result<T, ClientError> {
        match tokio::time::timeout(CALL_TIMEOUT, call).await {
            Err(_) => Err(ClientError::Timeout),
            Ok(result) => result.map_err(|error| classify(error, self.bus_name)),
        }
    }
}

fn classify(error: zbus::Error, bus_name: &'static str) -> ClientError {
    match error {
        zbus::Error::FDO(fdo) => classify_fdo(*fdo, bus_name),
        zbus::Error::MethodError(name, description, _)
            if name.as_str().starts_with(ERROR_PREFIX) =>
        {
            ClientError::Rejected(
                sanitize_str(
                    description
                        .as_deref()
                        .filter(|text| !text.is_empty())
                        .unwrap_or(name.as_str()),
                )
                .into_owned(),
            )
        }
        zbus::Error::MethodError(name, description, _) => {
            remote(name.as_str(), description.as_deref())
        }
        other => ClientError::Bus(other),
    }
}

fn classify_fdo(error: zbus::fdo::Error, bus_name: &'static str) -> ClientError {
    match error {
        zbus::fdo::Error::ZBus(inner) => classify(inner, bus_name),
        zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_) => {
            ClientError::NotRunning(bus_name)
        }
        other => remote(other.name().as_str(), other.description()),
    }
}

fn remote(name: &str, description: Option<&str>) -> ClientError {
    ClientError::Remote {
        name: name.to_owned(),
        description: sanitize_str(
            description
                .filter(|text| !text.is_empty())
                .unwrap_or("no description"),
        )
        .into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "io.example.Daemon";

    #[test]
    fn local_errors_inside_fdo_errors_stay_local() {
        let local = zbus::fdo::Error::ZBus(zbus::Error::Failure("socket gone".to_owned()));
        assert!(matches!(
            classify(zbus::Error::FDO(Box::new(local)), NAME),
            ClientError::Bus(_)
        ));
    }

    #[test]
    fn empty_error_descriptions_get_a_placeholder() {
        let failed = zbus::fdo::Error::Failed(String::new());
        let ClientError::Remote { description, .. } = classify_fdo(failed, NAME) else {
            panic!("expected a remote error");
        };
        assert_eq!(description, "no description");
    }
}
