//! One FIFO for secret operations across Live Folders and Plugins.
use futures::{
    StreamExt,
    channel::{
        mpsc::{UnboundedSender, unbounded},
        oneshot,
    },
};
use gpui::App;
type SecretJob = Box<dyn FnOnce() + Send>;

/// Secret-store reads and writes, off the UI thread in strict FIFO order.
#[derive(Clone, Default)]
pub struct SecretQueue(Option<UnboundedSender<SecretJob>>);

impl gpui::Global for SecretQueue {}

impl SecretQueue {
    /// Starts the queue's worker on the app's executor.
    pub fn start(cx: &mut App) -> Self {
        if let Some(queue) = cx.try_global::<Self>() {
            return queue.clone();
        }
        let (tx, mut jobs) = unbounded::<SecretJob>();
        cx.spawn(async move |cx| {
            while let Some(job) = jobs.next().await {
                cx.background_executor().spawn(async move { job() }).await;
            }
        })
        .detach();
        let queue = Self(Some(tx));
        cx.set_global(queue.clone());
        queue
    }

    /// Runs `job` in its turn (at once, off the UI thread, before the queue starts). The answer is cancelled when the
    /// queue has stopped.
    pub fn run<T: Send + 'static>(
        &self,
        executor: &gpui::BackgroundExecutor,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (reply, answer) = oneshot::channel();
        let job: SecretJob = Box::new(move || {
            let _ = reply.send(job());
        });
        match &self.0 {
            Some(tx) => {
                let _ = tx.unbounded_send(job);
            }
            None => executor.spawn(async move { job() }).detach(),
        }
        answer
    }
}
