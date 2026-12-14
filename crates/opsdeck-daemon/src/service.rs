//! The `Status` D-Bus interface and the task that announces snapshot changes.

use std::sync::Arc;
use std::time::Duration;

use opsdeck_core::dbus::{API_REVISION, OBJECT_PATH};
use opsdeck_core::{ProviderId, validate_provider_id};
use tokio::sync::{Notify, watch};
use zbus::object_server::SignalEmitter;

use crate::shutdown::ShutdownSignal;
use crate::state::Published;

/// Lower bound between two change announcements; later changes within the
/// window are folded into the next announcement.
const MIN_ANNOUNCE_INTERVAL: Duration = Duration::from_millis(250);

pub(crate) struct RefreshTarget {
    pub(crate) id: ProviderId,
    pub(crate) requests: Arc<Notify>,
}

pub(crate) struct StatusService {
    published: watch::Receiver<Published>,
    targets: Vec<RefreshTarget>,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.opsdeck.OpsDeck1.Error")]
pub(crate) enum ServiceError {
    /// The argument is not a syntactically valid provider id.
    InvalidProviderId(String),
    /// No configured provider has this id.
    UnknownProvider(String),
}

impl StatusService {
    pub(crate) fn new(published: watch::Receiver<Published>, targets: Vec<RefreshTarget>) -> Self {
        Self { published, targets }
    }
}

#[zbus::interface(name = "io.github.opsdeck.OpsDeck1.Status")]
impl StatusService {
    /// Revision of this API within major version 1.
    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> u32 {
        API_REVISION
    }

    /// The current snapshot document (JSON, schema version 1).
    fn get_snapshot(&self) -> String {
        self.published.borrow().json.clone()
    }

    /// Carries every newly published snapshot document.
    #[zbus(signal)]
    async fn snapshot_changed(emitter: &SignalEmitter<'_>, snapshot: &str) -> zbus::Result<()>;

    /// Requests a refresh of every provider. Returns before the refresh runs.
    fn refresh_all(&self) {
        for target in &self.targets {
            target.requests.notify_one();
        }
    }

    /// Requests a refresh of one provider. Returns before the refresh runs.
    fn refresh(&self, id: &str) -> Result<(), ServiceError> {
        validate_provider_id(id)
            .map_err(|reason| ServiceError::InvalidProviderId(reason.to_string()))?;
        let target = self
            .targets
            .iter()
            .find(|target| target.id.as_str() == id)
            .ok_or_else(|| {
                ServiceError::UnknownProvider(format!("no provider has the id '{id}'"))
            })?;
        target.requests.notify_one();
        Ok(())
    }
}

/// Emits `SnapshotChanged` with each newly published snapshot, at most once
/// per [`MIN_ANNOUNCE_INTERVAL`].
pub(crate) async fn announce_changes(
    connection: zbus::Connection,
    mut published: watch::Receiver<Published>,
    mut shutdown: ShutdownSignal,
) -> Result<(), zbus::Error> {
    let emitter = SignalEmitter::new(&connection, OBJECT_PATH)?;
    loop {
        tokio::select! {
            biased;
            () = shutdown.wait() => return Ok(()),
            changed = published.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
        }
        let (generation, json) = {
            let current = published.borrow_and_update();
            (current.generation, current.json.clone())
        };
        StatusService::snapshot_changed(&emitter, &json).await?;
        tracing::debug!(generation, "announced snapshot");
        tokio::select! {
            biased;
            () = shutdown.wait() => return Ok(()),
            () = tokio::time::sleep(MIN_ANNOUNCE_INTERVAL) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    use futures_util::StreamExt as _;
    use opsdeck_core::dbus::{ERROR_PREFIX, STATUS_INTERFACE};
    use zbus::DBusError as _;
    use zbus::object_server::Interface as _;

    use super::*;

    async fn next_announcement(messages: &mut zbus::MessageStream) -> String {
        tokio::time::timeout(Duration::from_secs(5), announcement(messages))
            .await
            .expect("an announcement within five seconds")
    }

    async fn announcement(messages: &mut zbus::MessageStream) -> String {
        loop {
            let message = messages
                .next()
                .await
                .expect("connection open")
                .expect("valid message");
            let header = message.header();
            if header.message_type() == zbus::message::Type::Signal
                && header
                    .member()
                    .is_some_and(|member| member.as_str() == "SnapshotChanged")
            {
                return message.body().deserialize().expect("string argument");
            }
        }
    }

    #[tokio::test]
    async fn folds_changes_inside_the_announcement_interval() {
        let (daemon_side, client_side) = UnixStream::pair().expect("socket pair");
        let (daemon, client) = tokio::try_join!(
            zbus::connection::Builder::unix_stream(daemon_side)
                .server(zbus::Guid::generate())
                .p2p()
                .build(),
            zbus::connection::Builder::unix_stream(client_side)
                .p2p()
                .build(),
        )
        .expect("peer-to-peer connection");
        let mut messages = zbus::MessageStream::from(&client);
        let publish = |generation: u64| Published {
            generation,
            json: generation.to_string(),
        };
        let (publisher, published) = watch::channel(publish(1));
        let (trigger, shutdown) = crate::shutdown::channel();
        let announcer = tokio::spawn(announce_changes(daemon, published, shutdown));

        publisher.send_replace(publish(2));
        // This runtime is single-threaded: the announcer cannot send anything
        // before this task first yields, so both signals follow this instant.
        let changed_at = Instant::now();
        assert_eq!(next_announcement(&mut messages).await, "2");
        publisher.send_replace(publish(3));
        // Lets the announcer see the folded document before the next one.
        tokio::time::sleep(MIN_ANNOUNCE_INTERVAL / 10).await;
        publisher.send_replace(publish(4));
        assert_eq!(
            next_announcement(&mut messages).await,
            "4",
            "the newest document replaces the folded one"
        );
        let elapsed = changed_at.elapsed();
        assert!(
            elapsed >= MIN_ANNOUNCE_INTERVAL,
            "announced twice within {elapsed:?}"
        );
        let quiet =
            tokio::time::timeout(MIN_ANNOUNCE_INTERVAL * 2, announcement(&mut messages)).await;
        assert!(quiet.is_err(), "nothing else to announce");

        trigger.trigger();
        tokio::time::timeout(Duration::from_secs(5), announcer)
            .await
            .expect("announcer stops in time")
            .expect("announcer joined")
            .expect("announcer stops cleanly");
    }

    #[test]
    fn literals_match_the_shared_contract() {
        assert_eq!(StatusService::name().as_str(), STATUS_INTERFACE);
        let error = ServiceError::UnknownProvider(String::new());
        assert_eq!(
            error.name().as_str(),
            format!("{ERROR_PREFIX}.UnknownProvider")
        );
    }
}
