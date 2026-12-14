//! Per-provider refresh workers. Each worker owns its collector, so there is
//! at most one attempt in flight per provider.

use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use opsdeck_core::snapshot::{ErrorKind, ProviderError};
use opsdeck_providers::{Collector, RefreshPolicy, Sample};
use tokio::sync::{Notify, Semaphore, mpsc};
use tokio::time::{Instant, sleep_until, timeout};

use crate::shutdown::ShutdownSignal;
use crate::state::ProviderUpdate;

/// Manual refresh requests for one provider are served at most this often;
/// requests arriving sooner are merged into one attempt at the end of the
/// window.
pub(crate) const MIN_MANUAL_INTERVAL: Duration = Duration::from_secs(2);

const JITTER_RATIO: f64 = 0.1;

pub(crate) struct Worker {
    pub(crate) index: usize,
    pub(crate) collector: Collector,
    pub(crate) policy: RefreshPolicy,
    pub(crate) requests: Arc<Notify>,
    pub(crate) jitter: Jitter,
}

impl Worker {
    pub(crate) async fn run(
        mut self,
        limiter: Arc<Semaphore>,
        updates: mpsc::Sender<ProviderUpdate>,
        mut shutdown: ShutdownSignal,
    ) {
        let mut failures: u32 = 0;
        let mut next_due = Instant::now();
        let mut last_attempt: Option<Instant> = None;
        loop {
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                () = sleep_until(next_due) => {}
                () = self.requests.notified() => {
                    let earliest = last_attempt.map(|at| at + MIN_MANUAL_INTERVAL);
                    if let Some(earliest) = earliest.filter(|earliest| Instant::now() < *earliest) {
                        next_due = next_due.min(earliest);
                        continue;
                    }
                }
            }
            last_attempt = Some(Instant::now());
            let attempted_at = SystemTime::now();
            let outcome = tokio::select! {
                biased;
                () = shutdown.wait() => return,
                outcome = self.attempt(&limiter) => outcome,
            };
            failures = if outcome.is_ok() {
                0
            } else {
                failures.saturating_add(1)
            };
            next_due = Instant::now() + self.jitter.apply(backoff_delay(&self.policy, failures));
            let update = ProviderUpdate {
                index: self.index,
                attempted_at,
                outcome,
            };
            tokio::select! {
                biased;
                () = shutdown.wait() => return,
                sent = updates.send(update) => if sent.is_err() { return },
            }
        }
    }

    async fn attempt(&mut self, limiter: &Semaphore) -> Result<Sample, ProviderError> {
        let Ok(_permit) = limiter.acquire().await else {
            return Err(ProviderError {
                kind: ErrorKind::Internal,
                message: Some("refresh limiter closed".to_owned()),
            });
        };
        timeout(self.policy.timeout, self.collector.collect())
            .await
            .unwrap_or(Err(ProviderError {
                kind: ErrorKind::Timeout,
                message: None,
            }))
    }
}

/// Delay before the next attempt: the regular interval while healthy, doubling
/// with every consecutive failure after the first, capped at `max_backoff`.
pub(crate) fn backoff_delay(policy: &RefreshPolicy, failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    let cap = policy.max_backoff.max(policy.interval);
    policy.interval.saturating_mul(1 << doublings).min(cap)
}

/// Spreads attempts by ±10 % so that providers with equal intervals drift
/// apart instead of refreshing in lockstep.
pub(crate) struct Jitter {
    hasher: Option<RandomState>,
    counter: u64,
}

impl Jitter {
    pub(crate) fn random() -> Self {
        Self {
            hasher: Some(RandomState::new()),
            counter: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn disabled() -> Self {
        Self {
            hasher: None,
            counter: 0,
        }
    }

    fn apply(&mut self, delay: Duration) -> Duration {
        let Some(hasher) = &self.hasher else {
            return delay;
        };
        self.counter = self.counter.wrapping_add(1);
        let unit = (hasher.hash_one(self.counter) % 2_001) as f64 / 1_000.0 - 1.0;
        Duration::try_from_secs_f64(delay.as_secs_f64() * (1.0 + JITTER_RATIO * unit))
            .unwrap_or(delay)
    }
}

#[cfg(test)]
mod tests {
    use opsdeck_core::snapshot::VpnState;
    use opsdeck_providers::synthetic::{Step, SyntheticCollector};

    use super::*;
    use crate::shutdown;

    const POLICY: RefreshPolicy = RefreshPolicy {
        interval: Duration::from_secs(10),
        timeout: Duration::from_secs(2),
        stale_after: Duration::from_secs(30),
        max_backoff: Duration::from_secs(40),
    };

    fn worker(script: &'static [Step]) -> (Worker, Arc<Notify>) {
        let requests = Arc::new(Notify::new());
        let worker = Worker {
            index: 3,
            collector: Collector::Synthetic(SyntheticCollector::new(
                script,
                Duration::ZERO,
                Duration::ZERO,
            )),
            policy: POLICY,
            requests: Arc::clone(&requests),
            jitter: Jitter::disabled(),
        };
        (worker, requests)
    }

    #[test]
    fn backoff_doubles_after_repeated_failures_and_is_capped() {
        let delays: Vec<u64> = (0..6)
            .map(|failures| backoff_delay(&POLICY, failures).as_secs())
            .collect();
        assert_eq!(delays, [10, 10, 20, 40, 40, 40]);
        assert_eq!(backoff_delay(&POLICY, u32::MAX), Duration::from_secs(40));
        let tight = RefreshPolicy {
            max_backoff: Duration::from_secs(1),
            ..POLICY
        };
        assert_eq!(
            backoff_delay(&tight, 5),
            POLICY.interval,
            "cap never undercuts the interval"
        );
    }

    #[test]
    fn jitter_stays_within_ten_percent() {
        let mut jitter = Jitter::random();
        for _ in 0..1_000 {
            let delay = jitter.apply(Duration::from_secs(10)).as_secs_f64();
            assert!((9.0..=11.0).contains(&delay), "{delay}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn refreshes_on_schedule_times_out_and_backs_off() {
        const SCRIPT: &[Step] = &[
            Step::Vpn(VpnState::Connected),
            Step::Hang,
            Step::Hang,
            Step::Vpn(VpnState::Connected),
        ];
        let (worker, _requests) = worker(SCRIPT);
        let (trigger, signal) = shutdown::channel();
        let (sender, mut receiver) = mpsc::channel(8);
        let started = Instant::now();
        let task = tokio::spawn(worker.run(Arc::new(Semaphore::new(1)), sender, signal));

        let mut arrivals = Vec::new();
        for _ in 0..4 {
            let update = receiver.recv().await.expect("worker alive");
            assert_eq!(update.index, 3);
            let outcome = update.outcome.map(|_| ()).map_err(|error| error.kind);
            arrivals.push(((Instant::now() - started).as_secs(), outcome));
        }
        assert_eq!(
            arrivals,
            [
                (0, Ok(())),
                (12, Err(ErrorKind::Timeout)),
                (24, Err(ErrorKind::Timeout)),
                (44, Ok(()))
            ],
            "timeouts after 2 s, then 10 s and 20 s of backoff"
        );

        trigger.trigger();
        task.await.expect("worker exits cleanly");
    }

    #[tokio::test(start_paused = true)]
    async fn manual_requests_are_coalesced_and_rate_limited() {
        const SCRIPT: &[Step] = &[Step::Host {
            cpu: 1,
            memory: 1,
            disk: 1,
        }];
        let (worker, requests) = worker(SCRIPT);
        let (trigger, signal) = shutdown::channel();
        let (sender, mut receiver) = mpsc::channel(8);
        let started = Instant::now();
        let task = tokio::spawn(worker.run(Arc::new(Semaphore::new(1)), sender, signal));
        receiver.recv().await.expect("initial attempt");

        for _ in 0..50 {
            requests.notify_one();
        }
        receiver.recv().await.expect("manual attempt");
        assert_eq!(
            Instant::now() - started,
            MIN_MANUAL_INTERVAL,
            "deferred to the end of the window"
        );

        tokio::time::advance(Duration::from_secs(5)).await;
        requests.notify_one();
        receiver.recv().await.expect("second manual attempt");
        assert_eq!(
            Instant::now() - started,
            MIN_MANUAL_INTERVAL + Duration::from_secs(5)
        );

        let next = receiver.recv().await.expect("scheduled attempt");
        assert!(next.outcome.is_ok());
        assert_eq!(
            Instant::now() - started,
            MIN_MANUAL_INTERVAL + Duration::from_secs(5) + POLICY.interval,
            "no attempts were queued by the burst"
        );

        trigger.trigger();
        task.await.expect("worker exits cleanly");
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_interrupts_a_hanging_attempt() {
        const SCRIPT: &[Step] = &[Step::Hang];
        let slow = RefreshPolicy {
            timeout: Duration::from_secs(3_600),
            ..POLICY
        };
        let (mut worker, _requests) = worker(SCRIPT);
        worker.policy = slow;
        let (trigger, signal) = shutdown::channel();
        let (sender, mut receiver) = mpsc::channel(8);
        let task = tokio::spawn(worker.run(Arc::new(Semaphore::new(1)), sender, signal));
        tokio::time::sleep(Duration::from_secs(1)).await;
        trigger.trigger();
        task.await.expect("worker exits cleanly");
        assert!(
            receiver.recv().await.is_none(),
            "no update after shutdown and the sender is released"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stops_when_the_aggregator_is_gone() {
        const SCRIPT: &[Step] = &[Step::Host {
            cpu: 1,
            memory: 1,
            disk: 1,
        }];
        let (worker, _requests) = worker(SCRIPT);
        let (_trigger, signal) = shutdown::channel();
        let (sender, receiver) = mpsc::channel(8);
        drop(receiver);
        let task = tokio::spawn(worker.run(Arc::new(Semaphore::new(1)), sender, signal));
        task.await.expect("worker exits cleanly");
    }
}
