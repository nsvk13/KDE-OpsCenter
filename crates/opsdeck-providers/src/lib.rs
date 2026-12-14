//! Status providers. A provider is a [`ProviderSpec`] describing how it is
//! scheduled and presented, plus a [`Collector`] that produces samples.
//! Collectors know nothing about IPC or scheduling.

pub mod synthetic;

use std::time::Duration;

use opsdeck_core::ProviderId;
use opsdeck_core::snapshot::{
    HostStatus, KubernetesStatus, ProviderError, ProviderKind, VpnStatus,
};

pub struct Provider {
    pub spec: ProviderSpec,
    pub collector: Collector,
}

pub struct ProviderSpec {
    pub id: ProviderId,
    pub kind: ProviderKind,
    /// User-facing name; `None` lets clients use a localized default.
    pub name: Option<String>,
    pub policy: RefreshPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshPolicy {
    pub interval: Duration,
    pub timeout: Duration,
    /// A sample older than this is reported as stale.
    pub stale_after: Duration,
    /// Upper bound of the delay between attempts while failing.
    pub max_backoff: Duration,
}

/// One successful observation, before sanitization by the daemon.
#[derive(Debug, PartialEq, Eq)]
pub enum Sample {
    Kubernetes(KubernetesStatus),
    Vpn(VpnStatus),
    Host(HostStatus),
}

pub enum Collector {
    Synthetic(synthetic::SyntheticCollector),
}

impl Collector {
    /// Collects one sample. Dropping the returned future cancels the attempt.
    pub async fn collect(&mut self) -> Result<Sample, ProviderError> {
        match self {
            Self::Synthetic(collector) => collector.collect().await,
        }
    }
}
