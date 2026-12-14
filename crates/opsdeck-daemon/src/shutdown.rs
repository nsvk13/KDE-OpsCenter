use tokio::sync::watch;

/// Requests a daemon-wide shutdown. Dropping it also counts as a request.
pub(crate) struct ShutdownTrigger(watch::Sender<bool>);

/// Observes the shutdown request; cheap to clone for each task.
#[derive(Clone)]
pub(crate) struct ShutdownSignal(watch::Receiver<bool>);

pub(crate) fn channel() -> (ShutdownTrigger, ShutdownSignal) {
    let (sender, receiver) = watch::channel(false);
    (ShutdownTrigger(sender), ShutdownSignal(receiver))
}

impl ShutdownTrigger {
    pub(crate) fn trigger(&self) {
        self.0.send_replace(true);
    }
}

impl ShutdownSignal {
    /// Completes once shutdown has been requested or the trigger is gone.
    pub(crate) async fn wait(&mut self) {
        let _ = self.0.wait_for(|requested| *requested).await;
    }
}
