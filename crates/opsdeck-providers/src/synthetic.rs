//! Deterministic synthetic providers for demo mode, screenshots and tests.
//!
//! Each collector replays a fixed script, one step per attempt, so the
//! sequence of healthy, degraded, stale, failed and unavailable states is the
//! same on every run. `Step::Hang` never completes and exercises the
//! scheduler's timeout path. Nothing here touches real infrastructure.

use std::time::Duration;

use opsdeck_core::ProviderId;
use opsdeck_core::snapshot::{
    ErrorKind, HostStatus, KubernetesStatus, ProviderError, ProviderKind, VpnState, VpnStatus,
};

use crate::{Collector, Provider, ProviderSpec, RefreshPolicy, Sample};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Kubernetes {
        context: Option<&'static str>,
        namespace: Option<&'static str>,
        production: bool,
    },
    Vpn(VpnState),
    Host {
        cpu: u8,
        memory: u8,
        disk: u8,
    },
    Fail(ErrorKind),
    Hang,
}

pub struct SyntheticCollector {
    script: &'static [Step],
    position: usize,
    uptime: Duration,
    uptime_step: Duration,
}

impl SyntheticCollector {
    /// `uptime_step` is added to the reported host uptime after every
    /// successful host sample.
    pub fn new(script: &'static [Step], uptime: Duration, uptime_step: Duration) -> Self {
        Self {
            script,
            position: 0,
            uptime,
            uptime_step,
        }
    }

    pub async fn collect(&mut self) -> Result<Sample, ProviderError> {
        let Some(step) = self.script.get(self.position).copied() else {
            return Err(ProviderError {
                kind: ErrorKind::Internal,
                message: Some("synthetic script is empty".to_owned()),
            });
        };
        self.position = (self.position + 1) % self.script.len();
        match step {
            Step::Kubernetes {
                context,
                namespace,
                production,
            } => Ok(Sample::Kubernetes(KubernetesStatus {
                context: context.map(str::to_owned),
                namespace: namespace.map(str::to_owned),
                production,
            })),
            Step::Vpn(state) => Ok(Sample::Vpn(VpnStatus { state })),
            Step::Host { cpu, memory, disk } => {
                self.uptime = self.uptime.saturating_add(self.uptime_step);
                Ok(Sample::Host(HostStatus {
                    cpu_percent: Some(cpu),
                    memory_percent: Some(memory),
                    disk_percent: Some(disk),
                    uptime_seconds: Some(self.uptime.as_secs()),
                    temperature_celsius: None,
                }))
            }
            Step::Fail(kind) => Err(ProviderError {
                kind,
                message: Some(failure_message(kind).to_owned()),
            }),
            Step::Hang => std::future::pending().await,
        }
    }
}

fn failure_message(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Timeout => "simulated timeout",
        ErrorKind::Unavailable => "simulated backend is not running",
        ErrorKind::Unreachable => "simulated host is unreachable",
        ErrorKind::AuthFailed => "simulated authentication failure",
        ErrorKind::HostKeyFailed => "simulated host key verification failure",
        ErrorKind::InvalidData => "simulated malformed response",
        ErrorKind::Internal | ErrorKind::Unknown => "simulated failure",
    }
}

pub const DEMO_POLICY: RefreshPolicy = RefreshPolicy {
    interval: Duration::from_secs(3),
    timeout: Duration::from_secs(1),
    stale_after: Duration::from_secs(7),
    max_backoff: Duration::from_secs(6),
};

const fn kubernetes(context: &'static str, namespace: &'static str, production: bool) -> Step {
    Step::Kubernetes {
        context: Some(context),
        namespace: Some(namespace),
        production,
    }
}

const fn host(cpu: u8, memory: u8, disk: u8) -> Step {
    Step::Host { cpu, memory, disk }
}

pub const KUBERNETES_SCRIPT: &[Step] = &[
    kubernetes("staging", "default", false),
    kubernetes("staging", "default", false),
    kubernetes("staging", "default", false),
    kubernetes("staging", "checkout", false),
    kubernetes("production", "payments", true),
    kubernetes("production", "payments", true),
    kubernetes("production", "payments", true),
    kubernetes("production", "payments", true),
    Step::Kubernetes {
        context: None,
        namespace: None,
        production: false,
    },
    Step::Kubernetes {
        context: None,
        namespace: None,
        production: false,
    },
    Step::Hang,
    Step::Hang,
];

pub const VPN_SCRIPT: &[Step] = &[
    Step::Vpn(VpnState::Connected),
    Step::Vpn(VpnState::Connected),
    Step::Vpn(VpnState::Connected),
    Step::Vpn(VpnState::Connected),
    Step::Vpn(VpnState::Connected),
    Step::Vpn(VpnState::Connecting),
    Step::Vpn(VpnState::Disconnected),
    Step::Vpn(VpnState::Disconnected),
    Step::Fail(ErrorKind::Unavailable),
    Step::Fail(ErrorKind::Unavailable),
    Step::Vpn(VpnState::Connecting),
];

pub const BUILD_HOST_SCRIPT: &[Step] = &[
    host(12, 38, 63),
    host(18, 40, 63),
    host(25, 41, 63),
    host(41, 44, 63),
    host(63, 52, 64),
    host(94, 61, 64),
    host(35, 47, 64),
    host(22, 42, 64),
];

pub const NAS_SCRIPT: &[Step] = &[
    host(4, 21, 91),
    host(6, 22, 91),
    host(3, 21, 92),
    host(5, 23, 92),
];

pub const EDGE_SCRIPT: &[Step] = &[
    host(9, 33, 48),
    host(11, 33, 48),
    host(10, 34, 48),
    host(12, 34, 48),
    Step::Hang,
    Step::Hang,
    Step::Hang,
    Step::Hang,
    Step::Fail(ErrorKind::Unreachable),
    Step::Fail(ErrorKind::Unreachable),
    Step::Fail(ErrorKind::AuthFailed),
    Step::Fail(ErrorKind::HostKeyFailed),
    host(15, 35, 48),
    host(10, 33, 48),
];

struct DemoProvider {
    id: &'static str,
    kind: ProviderKind,
    name: Option<&'static str>,
    script: &'static [Step],
    uptime: Duration,
}

const HOUR: Duration = Duration::from_secs(3_600);

const DEMO_PROVIDERS: [DemoProvider; 5] = [
    DemoProvider {
        id: "kubernetes",
        kind: ProviderKind::Kubernetes,
        name: None,
        script: KUBERNETES_SCRIPT,
        uptime: Duration::ZERO,
    },
    DemoProvider {
        id: "vpn",
        kind: ProviderKind::Vpn,
        name: None,
        script: VPN_SCRIPT,
        uptime: Duration::ZERO,
    },
    DemoProvider {
        id: "build-01",
        kind: ProviderKind::Host,
        name: Some("Build server"),
        script: BUILD_HOST_SCRIPT,
        uptime: HOUR.saturating_mul(76),
    },
    DemoProvider {
        id: "nas",
        kind: ProviderKind::Host,
        name: Some("NAS"),
        script: NAS_SCRIPT,
        uptime: HOUR.saturating_mul(41 * 24),
    },
    DemoProvider {
        id: "edge",
        kind: ProviderKind::Host,
        name: Some("Edge gateway"),
        script: EDGE_SCRIPT,
        uptime: HOUR.saturating_mul(9),
    },
];

/// The provider set of demo mode. Built without reading any configuration.
pub fn demo_providers() -> Result<Vec<Provider>, opsdeck_core::ProviderIdError> {
    DEMO_PROVIDERS
        .iter()
        .map(|demo| {
            Ok(Provider {
                spec: ProviderSpec {
                    id: demo.id.parse::<ProviderId>()?,
                    kind: demo.kind,
                    name: demo.name.map(str::to_owned),
                    policy: DEMO_POLICY,
                },
                collector: Collector::Synthetic(SyntheticCollector::new(
                    demo.script,
                    demo.uptime,
                    DEMO_POLICY.interval,
                )),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::*;

    /// Polls a synthetic collection once. Synthetic steps never wait on
    /// anything except `Hang`, which stays pending forever.
    fn poll_once(collector: &mut SyntheticCollector) -> Poll<Result<Sample, ProviderError>> {
        let mut future = pin!(collector.collect());
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn replays_script_deterministically_and_wraps() {
        const SCRIPT: &[Step] = &[
            Step::Vpn(VpnState::Connected),
            Step::Fail(ErrorKind::Unavailable),
        ];
        let mut collector = SyntheticCollector::new(SCRIPT, Duration::ZERO, Duration::ZERO);
        let outcomes: Vec<_> = (0..4).map(|_| poll_once(&mut collector)).collect();
        let connected = Poll::Ready(Ok(Sample::Vpn(VpnStatus {
            state: VpnState::Connected,
        })));
        assert_eq!(outcomes[0], connected);
        assert_eq!(outcomes[2], connected);
        for failed in [&outcomes[1], &outcomes[3]] {
            assert!(matches!(
                failed,
                Poll::Ready(Err(ProviderError {
                    kind: ErrorKind::Unavailable,
                    ..
                }))
            ));
        }
    }

    #[test]
    fn hang_never_completes_and_advances_the_script() {
        const SCRIPT: &[Step] = &[Step::Hang, host(1, 2, 3)];
        let mut collector =
            SyntheticCollector::new(SCRIPT, Duration::from_secs(10), Duration::from_secs(5));
        assert!(poll_once(&mut collector).is_pending());
        let Poll::Ready(Ok(Sample::Host(status))) = poll_once(&mut collector) else {
            panic!("expected a host sample");
        };
        assert_eq!(status.uptime_seconds, Some(15));
        assert_eq!(status.disk_percent, Some(3));
    }

    #[test]
    fn empty_script_reports_internal_error() {
        let mut collector = SyntheticCollector::new(&[], Duration::ZERO, Duration::ZERO);
        assert!(matches!(
            poll_once(&mut collector),
            Poll::Ready(Err(ProviderError {
                kind: ErrorKind::Internal,
                ..
            }))
        ));
    }

    #[test]
    fn demo_set_covers_every_state_class() {
        let providers = demo_providers().expect("demo ids are valid");
        let ids: Vec<&str> = providers
            .iter()
            .map(|provider| provider.spec.id.as_str())
            .collect();
        assert_eq!(ids, ["kubernetes", "vpn", "build-01", "nas", "edge"]);
        let all_steps = [
            KUBERNETES_SCRIPT,
            VPN_SCRIPT,
            BUILD_HOST_SCRIPT,
            NAS_SCRIPT,
            EDGE_SCRIPT,
        ]
        .concat();
        assert!(all_steps.contains(&Step::Hang));
        assert!(all_steps.contains(&Step::Fail(ErrorKind::Unavailable)));
        assert!(all_steps.contains(&Step::Fail(ErrorKind::Unreachable)));
        assert!(all_steps.iter().any(|step| matches!(
            step,
            Step::Kubernetes {
                production: true,
                ..
            }
        )));
        assert!(
            all_steps
                .iter()
                .any(|step| matches!(step, Step::Kubernetes { context: None, .. }))
        );
        assert!(
            all_steps
                .iter()
                .any(|step| matches!(step, Step::Host { disk, .. } if *disk >= 90))
        );
    }
}
