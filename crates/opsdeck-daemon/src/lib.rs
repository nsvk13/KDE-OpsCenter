//! The OpsDeck daemon: schedules providers, keeps the sanitized state and
//! serves it on the session bus. [`run`] is shared by the `opsdeck-daemon`
//! binary and `opsdeck demo`.

mod scheduler;
mod service;
mod shutdown;
mod state;

use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt as _;
use opsdeck_core::ProviderIdError;
use opsdeck_core::dbus::{self, OBJECT_PATH};
use opsdeck_core::snapshot::{DaemonInfo, DaemonMode, MAX_PROVIDERS};
use opsdeck_providers::{Provider, synthetic};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::task::{JoinError, JoinSet};
use tracing_subscriber::filter::LevelFilter;
use zbus::fdo::{DBusProxy, RequestNameFlags};

use crate::scheduler::{Jitter, Worker};
use crate::service::{RefreshTarget, StatusService};
use crate::state::{ProviderEntry, StateStore};

const UPDATE_QUEUE_CAPACITY: usize = 64;
const MAX_CONCURRENT_REFRESHES: usize = 4;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Real providers from the user's configuration. Phase 1 has none yet.
    Live,
    /// Synthetic providers under a separate bus name; reads no configuration.
    Demo,
}

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("another daemon already owns {0} on the session bus")]
    AlreadyRunning(&'static str),
    #[error("cannot connect to the session bus: {0}")]
    SessionBus(#[source] zbus::Error),
    #[error("D-Bus: {0}")]
    Bus(#[from] zbus::Error),
    #[error("the session bus connection was closed")]
    BusClosed,
    #[error("lost ownership of {0} on the session bus")]
    NameLost(&'static str),
    #[error("cannot install signal handlers: {0}")]
    Signals(#[source] std::io::Error),
    #[error("cannot serialize the status snapshot: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("invalid built-in provider id: {0}")]
    ProviderId(#[from] ProviderIdError),
    #[error("{count} providers configured; at most {MAX_PROVIDERS} are supported")]
    TooManyProviders { count: usize },
    #[error("internal task '{0}' stopped unexpectedly")]
    TaskStopped(&'static str),
    #[error("internal task failed: {0}")]
    TaskFailed(#[source] JoinError),
}

type TaskExit = (&'static str, Result<(), DaemonError>);

/// Runs the daemon until SIGTERM or SIGINT, the loss of the bus connection or
/// name, or an internal failure. The name is requested without queueing and
/// without allowing replacement, so a second instance fails instead of taking
/// over. A signal during startup ends the daemon before its providers start;
/// calls it already answered and a name the bus already granted end with the
/// connection.
/// Shutdown stops scheduling, waits up to three seconds for every task, aborts
/// the rest, then gives the bus another three seconds to release the name and
/// close the connection.
pub async fn run(mode: Mode) -> Result<(), DaemonError> {
    let mut terminate = signal(SignalKind::terminate()).map_err(DaemonError::Signals)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(DaemonError::Signals)?;

    let started_at = SystemTime::now();
    let providers = match mode {
        Mode::Demo => synthetic::demo_providers()?,
        Mode::Live => Vec::new(),
    };
    if providers.len() > MAX_PROVIDERS {
        return Err(DaemonError::TooManyProviders {
            count: providers.len(),
        });
    }
    let bus_name = dbus::bus_name(mode == Mode::Demo);
    let daemon = DaemonInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        mode: match mode {
            Mode::Live => DaemonMode::Live,
            Mode::Demo => DaemonMode::Demo,
        },
        instance_id: instance_id(started_at),
        started_at: started_at
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
    };

    let mut entries = Vec::with_capacity(providers.len());
    let mut targets = Vec::with_capacity(providers.len());
    let mut workers = Vec::with_capacity(providers.len());
    for (index, Provider { spec, collector }) in providers.into_iter().enumerate() {
        let requests = Arc::new(Notify::new());
        targets.push(RefreshTarget {
            id: spec.id.clone(),
            requests: Arc::clone(&requests),
        });
        workers.push(Worker {
            index,
            collector,
            policy: spec.policy,
            requests,
            jitter: Jitter::random(),
        });
        entries.push(ProviderEntry {
            id: spec.id,
            kind: spec.kind,
            name: spec.name,
            stale_after: spec.policy.stale_after,
        });
    }
    let (store, published) = StateStore::new(daemon, entries, started_at)?;

    let startup = async {
        let connection = zbus::connection::Builder::session()
            .serve_at(OBJECT_PATH, StatusService::new(published.clone(), targets))
            .build()
            .await
            .map_err(DaemonError::SessionBus)?;
        let name_lost = DBusProxy::new(&connection)
            .await?
            .receive_name_lost_with_args(&[(0, bus_name)])
            .await?;
        connection
            .request_name_with_flags(bus_name, RequestNameFlags::DO_NOT_QUEUE)
            .await
            .map_err(|error| match error {
                zbus::Error::NameTaken => DaemonError::AlreadyRunning(bus_name),
                other => DaemonError::Bus(other),
            })?;
        Ok::<_, DaemonError>((connection, name_lost))
    };
    let (connection, mut name_lost) = tokio::select! {
        started = startup => started?,
        _ = terminate.recv() => {
            tracing::info!("received SIGTERM during startup, exiting");
            return Ok(());
        }
        _ = interrupt.recv() => {
            tracing::info!("received SIGINT during startup, exiting");
            return Ok(());
        }
    };
    tracing::info!(bus_name, providers = workers.len(), "daemon started");
    if mode == Mode::Demo {
        tracing::info!("serving synthetic demo data; stop with Ctrl+C or SIGTERM");
    }

    let (trigger, shutdown) = shutdown::channel();
    let (updates, update_receiver) = mpsc::channel(UPDATE_QUEUE_CAPACITY);
    let limiter = Arc::new(Semaphore::new(MAX_CONCURRENT_REFRESHES));
    let mut tasks: JoinSet<TaskExit> = JoinSet::new();
    let aggregator_shutdown = shutdown.clone();
    tasks.spawn(async move {
        let result = state::run_aggregator(store, update_receiver, aggregator_shutdown).await;
        ("aggregator", result.map_err(DaemonError::from))
    });
    for worker in workers {
        let run = worker.run(Arc::clone(&limiter), updates.clone(), shutdown.clone());
        tasks.spawn(async move {
            run.await;
            ("provider worker", Ok(()))
        });
    }
    drop(updates);
    let announcer = service::announce_changes(connection.clone(), published, shutdown);
    tasks.spawn(async move {
        (
            "change announcer",
            announcer.await.map_err(DaemonError::from),
        )
    });

    let outcome = tokio::select! {
        biased;
        _ = terminate.recv() => {
            tracing::info!("received SIGTERM, shutting down");
            Ok(())
        }
        _ = interrupt.recv() => {
            tracing::info!("received SIGINT, shutting down");
            Ok(())
        }
        () = connection.closed() => Err(DaemonError::BusClosed),
        // The stream also ends when the connection closes; that is reported above.
        Some(_) = name_lost.next() => Err(DaemonError::NameLost(bus_name)),
        joined = tasks.join_next() => Err(unexpected_exit(joined)),
    };

    trigger.trigger();
    stop_tasks(&mut tasks).await;
    drop(name_lost);
    let closed = tokio::time::timeout(SHUTDOWN_GRACE, async move {
        if !connection.is_closed()
            && let Err(error) = connection.release_name(bus_name).await
        {
            tracing::warn!(%error, "could not release the bus name");
        }
        connection.graceful_shutdown().await;
    })
    .await;
    if closed.is_err() {
        tracing::warn!("the bus did not release the name and close the connection in time");
    }
    tracing::info!("daemon stopped");
    outcome
}

fn unexpected_exit(joined: Option<Result<TaskExit, JoinError>>) -> DaemonError {
    match joined {
        Some(Ok((task, Ok(())))) => DaemonError::TaskStopped(task),
        Some(Ok((_, Err(error)))) => error,
        Some(Err(error)) => DaemonError::TaskFailed(error),
        None => DaemonError::TaskStopped("all tasks"),
    }
}

async fn stop_tasks(tasks: &mut JoinSet<TaskExit>) {
    let drained = tokio::time::timeout(SHUTDOWN_GRACE, async {
        while let Some(joined) = tasks.join_next().await {
            log_stopped(joined);
        }
    })
    .await;
    if drained.is_err() {
        tracing::warn!(
            remaining = tasks.len(),
            "tasks did not stop in time, aborting them"
        );
        tasks.abort_all();
        while let Some(joined) = tasks.join_next().await {
            log_stopped(joined);
        }
    }
}

fn log_stopped(joined: Result<TaskExit, JoinError>) {
    match joined {
        Ok((_, Ok(()))) => {}
        Ok((task, Err(error))) => tracing::warn!(task, %error, "task failed during shutdown"),
        Err(error) if error.is_cancelled() => {}
        Err(error) => tracing::warn!(%error, "task failed during shutdown"),
    }
}

fn instance_id(started_at: SystemTime) -> String {
    let nanos = started_at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        "{:016x}",
        RandomState::new().hash_one((std::process::id(), nanos))
    )
}

/// Logs to stderr. `OPSDECK_LOG` selects the level (`error`, `warn`, `info`,
/// `debug`, `trace`); the default is `info`.
pub fn init_logging() {
    let level = std::env::var("OPSDECK_LOG")
        .ok()
        .and_then(|value| value.parse::<LevelFilter>().ok())
        .unwrap_or(LevelFilter::INFO);
    let installed = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
    if let Err(error) = installed {
        eprintln!("opsdeck: logging is not available: {error}");
    }
}
