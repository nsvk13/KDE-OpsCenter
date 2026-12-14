//! Aggregated provider state. A single task owns the [`StateStore`], applies
//! refresh outcomes, tracks freshness and publishes the serialized snapshot.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opsdeck_core::ProviderId;
use opsdeck_core::snapshot::{
    Attention, DaemonInfo, ErrorKind, Freshness, HostStatus, ProviderError, ProviderKind,
    ProviderState, ProviderStatus, SCHEMA_VERSION, Snapshot, VpnState, overall_attention,
    sanitize_text,
};
use opsdeck_providers::Sample;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::shutdown::ShutdownSignal;

/// Host usage at or above this percentage raises a warning.
const HOST_USAGE_WARNING_PERCENT: u8 = 90;

pub(crate) struct ProviderEntry {
    pub(crate) id: ProviderId,
    pub(crate) kind: ProviderKind,
    pub(crate) name: Option<String>,
    pub(crate) stale_after: Duration,
}

pub(crate) struct ProviderUpdate {
    pub(crate) index: usize,
    pub(crate) attempted_at: SystemTime,
    pub(crate) outcome: Result<Sample, ProviderError>,
}

/// The serialized snapshot handed to clients.
pub(crate) struct Published {
    pub(crate) generation: u64,
    pub(crate) json: String,
}

struct Timing {
    last_success: Option<Instant>,
    stale_after: Duration,
}

pub(crate) struct StateStore {
    snapshot: Snapshot,
    timings: Vec<Timing>,
    publisher: watch::Sender<Published>,
}

impl StateStore {
    /// Builds the initial snapshot (generation 1, nothing collected yet) and
    /// publishes it before any client can connect.
    pub(crate) fn new(
        daemon: DaemonInfo,
        entries: Vec<ProviderEntry>,
        wall_now: SystemTime,
    ) -> Result<(Self, watch::Receiver<Published>), serde_json::Error> {
        let mut providers = Vec::with_capacity(entries.len());
        let mut timings = Vec::with_capacity(entries.len());
        for entry in entries {
            timings.push(Timing {
                last_success: None,
                stale_after: entry.stale_after,
            });
            providers.push(ProviderStatus {
                id: entry.id,
                kind: entry.kind,
                name: entry.name.map(sanitize_text),
                status: ProviderState::Unknown,
                freshness: Freshness::Missing,
                attention: Attention::Unknown,
                last_attempt: None,
                last_success: None,
                error: None,
                kubernetes: None,
                vpn: None,
                host: None,
            });
        }
        let snapshot = Snapshot {
            schema_version: SCHEMA_VERSION,
            daemon,
            generation: 1,
            generated_at: unix_seconds(wall_now),
            attention: overall_attention(&providers),
            providers,
        };
        let (publisher, receiver) = watch::channel(Published {
            generation: snapshot.generation,
            json: snapshot.to_json()?,
        });
        Ok((
            Self {
                snapshot,
                timings,
                publisher,
            },
            receiver,
        ))
    }

    /// Records one refresh outcome. Returns whether the snapshot changed.
    pub(crate) fn apply(
        &mut self,
        update: ProviderUpdate,
        now: Instant,
        wall_now: SystemTime,
    ) -> bool {
        let (Some(status), Some(timing)) = (
            self.snapshot.providers.get_mut(update.index),
            self.timings.get_mut(update.index),
        ) else {
            tracing::warn!(
                index = update.index,
                "dropping update for an unknown provider slot"
            );
            return false;
        };
        status.last_attempt = Some(unix_seconds(update.attempted_at));
        match update.outcome {
            Ok(sample) if sample_kind(&sample) == status.kind => {
                status.status = ProviderState::Ok;
                status.error = None;
                status.last_success = Some(unix_seconds(wall_now));
                timing.last_success = Some(now);
                store_sample(status, sample);
            }
            Ok(_) => {
                tracing::error!(provider = %status.id, "provider returned a sample of another kind");
                status.status = ProviderState::Failed;
                status.error = Some(ProviderError {
                    kind: ErrorKind::InvalidData,
                    message: None,
                });
            }
            Err(error) => {
                status.status = if error.kind == ErrorKind::Unavailable {
                    ProviderState::Unavailable
                } else {
                    ProviderState::Failed
                };
                status.error = Some(ProviderError {
                    kind: error.kind,
                    message: error.message.map(sanitize_text),
                });
            }
        }
        status.freshness = freshness(timing, now);
        status.attention = provider_attention(status);
        true
    }

    /// Re-evaluates sample age. Returns whether any provider changed.
    pub(crate) fn refresh_freshness(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for (status, timing) in self.snapshot.providers.iter_mut().zip(&self.timings) {
            let freshness = freshness(timing, now);
            if freshness != status.freshness {
                status.freshness = freshness;
                status.attention = provider_attention(status);
                changed = true;
            }
        }
        changed
    }

    /// When the next fresh sample turns stale.
    pub(crate) fn next_stale_deadline(&self) -> Option<Instant> {
        self.snapshot
            .providers
            .iter()
            .zip(&self.timings)
            .filter(|(status, _)| status.freshness == Freshness::Fresh)
            .filter_map(|(_, timing)| timing.last_success.map(|at| at + timing.stale_after))
            .min()
    }

    pub(crate) fn publish(&mut self, wall_now: SystemTime) -> Result<(), serde_json::Error> {
        self.snapshot.generation = self.snapshot.generation.saturating_add(1);
        self.snapshot.generated_at = unix_seconds(wall_now);
        self.snapshot.attention = overall_attention(&self.snapshot.providers);
        let json = self.snapshot.to_json()?;
        self.publisher.send_replace(Published {
            generation: self.snapshot.generation,
            json,
        });
        Ok(())
    }
}

/// Owns the store until shutdown. Runs on without workers so that a daemon
/// with no providers keeps serving its initial snapshot.
pub(crate) async fn run_aggregator(
    mut store: StateStore,
    mut updates: mpsc::Receiver<ProviderUpdate>,
    mut shutdown: ShutdownSignal,
) -> Result<(), serde_json::Error> {
    loop {
        let stale_deadline = store.next_stale_deadline();
        let changed = tokio::select! {
            biased;
            () = shutdown.wait() => return Ok(()),
            update = updates.recv() => {
                let Some(update) = update else {
                    shutdown.wait().await;
                    return Ok(());
                };
                let mut changed = store.apply(update, Instant::now(), SystemTime::now());
                while let Ok(update) = updates.try_recv() {
                    changed |= store.apply(update, Instant::now(), SystemTime::now());
                }
                changed
            }
            () = sleep_until_deadline(stale_deadline) => store.refresh_freshness(Instant::now()),
        };
        if changed {
            store.publish(SystemTime::now())?;
        }
    }
}

async fn sleep_until_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

fn sample_kind(sample: &Sample) -> ProviderKind {
    match sample {
        Sample::Kubernetes(_) => ProviderKind::Kubernetes,
        Sample::Vpn(_) => ProviderKind::Vpn,
        Sample::Host(_) => ProviderKind::Host,
    }
}

fn store_sample(status: &mut ProviderStatus, sample: Sample) {
    match sample {
        Sample::Kubernetes(mut kubernetes) => {
            kubernetes.context = kubernetes.context.map(sanitize_text);
            kubernetes.namespace = kubernetes.namespace.map(sanitize_text);
            status.kubernetes = Some(kubernetes);
        }
        Sample::Vpn(vpn) => status.vpn = Some(vpn),
        Sample::Host(host) => {
            status.host = Some(HostStatus {
                cpu_percent: host.cpu_percent.map(clamp_percent),
                memory_percent: host.memory_percent.map(clamp_percent),
                disk_percent: host.disk_percent.map(clamp_percent),
                ..host
            });
        }
    }
}

fn clamp_percent(percent: u8) -> u8 {
    percent.min(100)
}

fn freshness(timing: &Timing, now: Instant) -> Freshness {
    match timing.last_success {
        None => Freshness::Missing,
        Some(at) if now.saturating_duration_since(at) >= timing.stale_after => Freshness::Stale,
        Some(_) => Freshness::Fresh,
    }
}

fn provider_attention(status: &ProviderStatus) -> Attention {
    let attention = match status.status {
        ProviderState::Disabled => Attention::Ok,
        ProviderState::Unknown | ProviderState::Unavailable => Attention::Unknown,
        ProviderState::Failed => match status.error.as_ref().map(|error| error.kind) {
            Some(ErrorKind::Unreachable | ErrorKind::AuthFailed | ErrorKind::HostKeyFailed) => {
                Attention::Critical
            }
            _ => Attention::Warning,
        },
        ProviderState::Ok => sample_attention(status),
    };
    if status.freshness == Freshness::Stale {
        attention.max(Attention::Warning)
    } else {
        attention
    }
}

fn sample_attention(status: &ProviderStatus) -> Attention {
    if let Some(kubernetes) = &status.kubernetes {
        return if kubernetes.production {
            Attention::Warning
        } else {
            Attention::Ok
        };
    }
    if let Some(vpn) = &status.vpn {
        return match vpn.state {
            VpnState::Connected => Attention::Ok,
            VpnState::Connecting | VpnState::Disconnected => Attention::Warning,
            VpnState::Unknown => Attention::Unknown,
        };
    }
    if let Some(host) = &status.host {
        let busy = [host.cpu_percent, host.memory_percent, host.disk_percent]
            .into_iter()
            .flatten()
            .any(|percent| percent >= HOST_USAGE_WARNING_PERCENT);
        return if busy {
            Attention::Warning
        } else {
            Attention::Ok
        };
    }
    Attention::Unknown
}

fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use opsdeck_core::snapshot::{
        DaemonMode, KubernetesStatus, MAX_DOCUMENT_LEN, MAX_PROVIDERS, MAX_TEXT_LEN, VpnStatus,
    };

    use super::*;

    const STALE_AFTER: Duration = Duration::from_secs(10);

    fn daemon_info() -> DaemonInfo {
        DaemonInfo {
            version: "0.0.0-test".to_owned(),
            mode: DaemonMode::Demo,
            instance_id: "0000000000000001".to_owned(),
            started_at: 1_700_000_000,
        }
    }

    fn entry(id: &str, kind: ProviderKind) -> ProviderEntry {
        ProviderEntry {
            id: id.parse().expect("valid id"),
            kind,
            name: None,
            stale_after: STALE_AFTER,
        }
    }

    fn store(entries: Vec<ProviderEntry>) -> (StateStore, watch::Receiver<Published>) {
        StateStore::new(
            daemon_info(),
            entries,
            UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        )
        .expect("serializable")
    }

    fn update(index: usize, outcome: Result<Sample, ProviderError>) -> ProviderUpdate {
        ProviderUpdate {
            index,
            attempted_at: UNIX_EPOCH + Duration::from_secs(1_700_000_100),
            outcome,
        }
    }

    fn published(receiver: &watch::Receiver<Published>) -> Snapshot {
        Snapshot::from_json(&receiver.borrow().json).expect("published snapshot parses")
    }

    #[test]
    fn initial_snapshot_is_published_and_unknown() {
        let (_store, receiver) = store(vec![entry("vpn", ProviderKind::Vpn)]);
        let snapshot = published(&receiver);
        assert_eq!(snapshot.generation, 1);
        assert_eq!(receiver.borrow().generation, 1);
        assert_eq!(snapshot.attention, Attention::Unknown);
        let vpn = &snapshot.providers[0];
        assert_eq!(
            (vpn.status, vpn.freshness),
            (ProviderState::Unknown, Freshness::Missing)
        );
    }

    #[test]
    fn success_failure_and_staleness_transitions() {
        let (mut store, receiver) = store(vec![entry("edge", ProviderKind::Host)]);
        let start = Instant::now();
        let wall = UNIX_EPOCH + Duration::from_secs(1_700_000_101);
        let healthy = HostStatus {
            cpu_percent: Some(10),
            disk_percent: Some(40),
            ..HostStatus::default()
        };
        assert!(store.apply(update(0, Ok(Sample::Host(healthy))), start, wall));
        store.publish(wall).expect("serializable");
        let edge = &published(&receiver).providers[0];
        assert_eq!(
            (edge.status, edge.freshness, edge.attention),
            (ProviderState::Ok, Freshness::Fresh, Attention::Ok)
        );
        assert_eq!(edge.last_success, Some(1_700_000_101));
        assert_eq!(store.next_stale_deadline(), Some(start + STALE_AFTER));

        let timeout = ProviderError {
            kind: ErrorKind::Timeout,
            message: None,
        };
        assert!(store.apply(
            update(0, Err(timeout)),
            start + Duration::from_secs(3),
            wall
        ));
        store.publish(wall).expect("serializable");
        let edge = &published(&receiver).providers[0];
        assert_eq!(
            (edge.status, edge.freshness, edge.attention),
            (ProviderState::Failed, Freshness::Fresh, Attention::Warning)
        );
        assert_eq!(
            edge.host.as_ref().and_then(|host| host.cpu_percent),
            Some(10),
            "last good sample is kept"
        );

        assert!(!store.refresh_freshness(start + STALE_AFTER - Duration::from_millis(1)));
        assert!(store.refresh_freshness(start + STALE_AFTER));
        assert_eq!(store.next_stale_deadline(), None);

        let unreachable = ProviderError {
            kind: ErrorKind::Unreachable,
            message: Some("no route".to_owned()),
        };
        assert!(store.apply(update(0, Err(unreachable)), start + STALE_AFTER, wall));
        store.publish(wall).expect("serializable");
        let snapshot = published(&receiver);
        let edge = &snapshot.providers[0];
        assert_eq!(
            (edge.status, edge.freshness, edge.attention),
            (ProviderState::Failed, Freshness::Stale, Attention::Critical)
        );
        assert_eq!(snapshot.attention, Attention::Critical);
        assert_eq!(snapshot.generation, 4);
    }

    #[test]
    fn attention_rules_per_kind() {
        let (mut store, receiver) = store(vec![
            entry("kubernetes", ProviderKind::Kubernetes),
            entry("vpn", ProviderKind::Vpn),
            entry("busy", ProviderKind::Host),
        ]);
        let now = Instant::now();
        let wall = UNIX_EPOCH;
        let production = KubernetesStatus {
            context: Some("prod".to_owned()),
            namespace: None,
            production: true,
        };
        store.apply(update(0, Ok(Sample::Kubernetes(production))), now, wall);
        store.apply(
            update(
                1,
                Ok(Sample::Vpn(VpnStatus {
                    state: VpnState::Disconnected,
                })),
            ),
            now,
            wall,
        );
        let busy = HostStatus {
            memory_percent: Some(90),
            ..HostStatus::default()
        };
        store.apply(update(2, Ok(Sample::Host(busy))), now, wall);
        store.publish(wall).expect("serializable");
        let attentions: Vec<_> = published(&receiver)
            .providers
            .iter()
            .map(|provider| provider.attention)
            .collect();
        assert_eq!(
            attentions,
            [Attention::Warning, Attention::Warning, Attention::Warning]
        );

        let no_context = KubernetesStatus {
            context: None,
            namespace: None,
            production: false,
        };
        store.apply(update(0, Ok(Sample::Kubernetes(no_context))), now, wall);
        let unavailable = ProviderError {
            kind: ErrorKind::Unavailable,
            message: None,
        };
        store.apply(update(1, Err(unavailable)), now, wall);
        store.publish(wall).expect("serializable");
        let snapshot = published(&receiver);
        assert_eq!(snapshot.providers[0].attention, Attention::Ok);
        assert_eq!(snapshot.providers[1].status, ProviderState::Unavailable);
        assert_eq!(snapshot.providers[1].attention, Attention::Unknown);
    }

    #[test]
    fn rejects_mismatched_samples_and_unknown_slots() {
        let (mut store, receiver) = store(vec![entry("vpn", ProviderKind::Vpn)]);
        let now = Instant::now();
        assert!(!store.apply(
            update(
                7,
                Ok(Sample::Vpn(VpnStatus {
                    state: VpnState::Connected
                }))
            ),
            now,
            UNIX_EPOCH
        ));
        assert!(store.apply(
            update(0, Ok(Sample::Host(HostStatus::default()))),
            now,
            UNIX_EPOCH
        ));
        store.publish(UNIX_EPOCH).expect("serializable");
        let vpn = &published(&receiver).providers[0];
        assert_eq!(vpn.status, ProviderState::Failed);
        assert_eq!(
            vpn.error.as_ref().map(|error| error.kind),
            Some(ErrorKind::InvalidData)
        );
        assert!(vpn.host.is_none());
    }

    #[test]
    fn sanitizes_text_and_clamps_metrics() {
        let (mut store, receiver) = store(vec![
            entry("kubernetes", ProviderKind::Kubernetes),
            entry("edge", ProviderKind::Host),
        ]);
        let hostile = KubernetesStatus {
            context: Some(format!(
                "prod\u{1b}]8;;https://example.com\u{7}{}",
                "x".repeat(400)
            )),
            namespace: Some("<b>ns</b>".to_owned()),
            production: true,
        };
        store.apply(
            update(0, Ok(Sample::Kubernetes(hostile))),
            Instant::now(),
            UNIX_EPOCH,
        );
        let overflowing = HostStatus {
            cpu_percent: Some(250),
            ..HostStatus::default()
        };
        store.apply(
            update(1, Ok(Sample::Host(overflowing))),
            Instant::now(),
            UNIX_EPOCH,
        );
        store.publish(UNIX_EPOCH).expect("serializable");
        let snapshot = published(&receiver);
        let context = snapshot.providers[0]
            .kubernetes
            .as_ref()
            .and_then(|kubernetes| kubernetes.context.as_deref())
            .expect("context");
        assert!(!context.contains('\u{1b}') && !context.contains('\u{7}'));
        assert!(context.len() <= MAX_TEXT_LEN);
        assert_eq!(
            snapshot.providers[1]
                .host
                .as_ref()
                .and_then(|host| host.cpu_percent),
            Some(100)
        );
    }

    #[test]
    fn worst_case_snapshot_fits_in_64_kib() {
        let entries = (0..MAX_PROVIDERS)
            .map(|index| ProviderEntry {
                id: format!("{index:0>64}").parse().expect("valid id"),
                kind: ProviderKind::Kubernetes,
                name: Some("\"".repeat(MAX_TEXT_LEN * 4)),
                stale_after: STALE_AFTER,
            })
            .collect();
        let (mut store, receiver) = store(entries);
        for index in 0..MAX_PROVIDERS {
            let sample = KubernetesStatus {
                context: Some("\\".repeat(MAX_TEXT_LEN * 4)),
                namespace: Some("\u{7}".repeat(MAX_TEXT_LEN)),
                production: true,
            };
            store.apply(
                update(index, Ok(Sample::Kubernetes(sample))),
                Instant::now(),
                UNIX_EPOCH,
            );
            let failure = ProviderError {
                kind: ErrorKind::Internal,
                message: Some("\"".repeat(MAX_TEXT_LEN * 4)),
            };
            store.apply(update(index, Err(failure)), Instant::now(), UNIX_EPOCH);
        }
        store.publish(UNIX_EPOCH).expect("serializable");
        let size = receiver.borrow().json.len();
        assert!(
            size <= MAX_DOCUMENT_LEN,
            "worst-case snapshot is {size} bytes"
        );
    }
}
