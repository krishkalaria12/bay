use calloop::{
    EventLoop, PostAction,
    channel::{self, Sender},
    timer::TimeoutAction,
};
use gpui_util::ResultExt;
use parking_lot::Mutex;

use std::{
    mem::MaybeUninit,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use gpui::{
    PlatformDispatcher, Priority, PriorityQueueReceiver, PriorityQueueSender, RunnableVariant,
    profiler,
};

pub(crate) struct TimerAfter {
    pub(crate) deadline: Instant,
    pub(crate) runnable: RunnableVariant,
}

pub(crate) struct LinuxDispatcher {
    main_sender: PriorityQueueCalloopSender<RunnableVariant>,
    timer_sender: Sender<TimerAfter>,
    background_sender: PriorityQueueSender<RunnableVariant>,
    _background_threads: Vec<thread::JoinHandle<()>>,
    main_thread_id: thread::ThreadId,
}

const MIN_THREADS: usize = 2;

impl LinuxDispatcher {
    pub fn new(main_sender: PriorityQueueCalloopSender<RunnableVariant>) -> Self {
        Self::with_timer_sender(main_sender, None)
    }

    /// Attached hosts supply a channel registered on their nonblocking UI driver.
    /// Standalone platforms retain the dedicated timer loop.
    pub(crate) fn with_timer_sender(
        main_sender: PriorityQueueCalloopSender<RunnableVariant>,
        timer_sender: Option<Sender<TimerAfter>>,
    ) -> Self {
        let (background_sender, background_receiver) = PriorityQueueReceiver::new();
        let thread_count =
            std::thread::available_parallelism().map_or(MIN_THREADS, |i| i.get().max(MIN_THREADS));

        let mut background_threads = (0..thread_count)
            .map(|i| {
                let receiver: PriorityQueueReceiver<RunnableVariant> = background_receiver.clone();
                std::thread::Builder::new()
                    .name(format!("Worker-{i}"))
                    .spawn(move || {
                        for runnable in receiver.iter() {
                            let location = runnable.metadata().location;
                            let spawned = runnable.metadata().spawned;
                            profiler::update_running_task(spawned, location);
                            runnable.run();
                            profiler::save_task_timing();
                        }
                    })
                    .unwrap()
            })
            .collect::<Vec<_>>();

        let timer_sender = timer_sender.unwrap_or_else(|| {
            let (timer_sender, timer_channel) = calloop::channel::channel::<TimerAfter>();
            let timer_thread = std::thread::Builder::new()
                .name("Timer".to_owned())
                .spawn(move || {
                    let mut event_loop: EventLoop<()> =
                        EventLoop::try_new().expect("Failed to initialize timer loop!");

                    let handle = event_loop.handle();
                    let timer_handle = event_loop.handle();
                    let signal = event_loop.get_signal();
                    handle
                        .insert_source(timer_channel, move |e, _, _| {
                            // The dispatcher owning the sender is gone; timers already
                            // scheduled would run tasks nothing can observe.
                            if let channel::Event::Closed = e {
                                signal.stop();
                            }
                            if let channel::Event::Msg(timer) = e {
                                let mut runnable = Some(timer.runnable);
                                timer_handle
                                    .insert_source(
                                        calloop::timer::Timer::from_deadline(timer.deadline),
                                        move |_, _, _| {
                                            if let Some(runnable) = runnable.take() {
                                                let location = runnable.metadata().location;
                                                let spawned = runnable.metadata().spawned;
                                                profiler::update_running_task(spawned, location);
                                                runnable.run();
                                                profiler::save_task_timing();
                                            }
                                            TimeoutAction::Drop
                                        },
                                    )
                                    .expect("Failed to start timer");
                            }
                        })
                        .expect("Failed to start timer thread");

                    event_loop.run(None, &mut (), |_| {}).log_err();
                })
                .unwrap();

            background_threads.push(timer_thread);
            timer_sender
        });

        Self {
            main_sender,
            timer_sender,
            background_sender,
            _background_threads: background_threads,
            main_thread_id: thread::current().id(),
        }
    }
}

impl PlatformDispatcher for LinuxDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread_id
    }

    fn dispatch(&self, runnable: RunnableVariant, priority: Priority) {
        self.background_sender
            .send(priority, runnable)
            .unwrap_or_else(|_| panic!("blocking sender returned without value"));
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, priority: Priority) {
        self.main_sender
            .send(priority, runnable)
            .unwrap_or_else(|runnable| {
                // NOTE: Runnable may wrap a Future that is !Send.
                //
                // This is usually safe because we only poll it on the main thread.
                // However if the send fails, we know that:
                // 1. main_receiver has been dropped (which implies the app is shutting down)
                // 2. we are on a background thread.
                // It is not safe to drop something !Send on the wrong thread, and
                // the app will exit soon anyway, so we must forget the runnable.
                std::mem::forget(runnable);
            });
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        // Count queueing time towards the delay, including time before the host dispatches.
        let Some(deadline) = Instant::now().checked_add(duration) else {
            std::mem::forget(runnable);
            return;
        };
        if let Err(err) = self.timer_sender.send(TimerAfter { deadline, runnable }) {
            // The timer thread has shut down. Dropping a scheduled runnable cancels its task
            // and makes the next poll of any awaiter panic. Leaking leaves the task pending,
            // which is acceptable during shutdown.
            std::mem::forget(err);
        }
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        std::thread::spawn(move || {
            // SAFETY: always safe to call
            let thread_id = unsafe { libc::pthread_self() };

            let policy = libc::SCHED_FIFO;
            let sched_priority = 65;

            // SAFETY: all sched_param members are valid when initialized to zero.
            let mut sched_param =
                unsafe { MaybeUninit::<libc::sched_param>::zeroed().assume_init() };
            sched_param.sched_priority = sched_priority;
            // SAFETY: sched_param is a valid initialized structure
            let result = unsafe { libc::pthread_setschedparam(thread_id, policy, &sched_param) };
            if result != 0 {
                log::warn!("failed to set realtime thread priority");
            }

            f();
        });
    }
}

pub struct PriorityQueueCalloopSender<T> {
    sender: PriorityQueueSender<T>,
    ping: calloop::ping::Ping,
    open: Arc<Mutex<bool>>,
}

impl<T> PriorityQueueCalloopSender<T> {
    fn new(tx: PriorityQueueSender<T>, ping: calloop::ping::Ping, open: Arc<Mutex<bool>>) -> Self {
        Self {
            sender: tx,
            ping,
            open,
        }
    }

    fn send(&self, priority: Priority, item: T) -> Result<(), gpui::queue::SendError<T>> {
        // Serialize closing with the enqueue itself. The shared queue's receiver-count
        // check alone permits a producer to enqueue after the last receiver has drained.
        let open = self.open.lock();
        if !*open {
            return Err(gpui::queue::SendError(item));
        }
        let res = self.sender.send(priority, item);
        if res.is_ok() {
            self.ping.ping();
        }
        res
    }
}

impl<T> Drop for PriorityQueueCalloopSender<T> {
    fn drop(&mut self) {
        self.ping.ping();
    }
}

pub struct PriorityQueueCalloopReceiver<T> {
    receiver: PriorityQueueReceiver<T>,
    source: calloop::ping::PingSource,
    ping: calloop::ping::Ping,
    dispatch_limit: usize,
    open: Arc<Mutex<bool>>,
}

impl<T> PriorityQueueCalloopReceiver<T> {
    pub fn new() -> (PriorityQueueCalloopSender<T>, Self) {
        Self::with_dispatch_limit(usize::MAX)
    }

    pub(crate) fn with_dispatch_limit(
        dispatch_limit: usize,
    ) -> (PriorityQueueCalloopSender<T>, Self) {
        let (ping, source) = calloop::ping::make_ping().expect("Failed to create a Ping.");

        let (tx, rx) = PriorityQueueReceiver::new();
        let open = Arc::new(Mutex::new(true));

        (
            PriorityQueueCalloopSender::new(tx, ping.clone(), open.clone()),
            Self {
                receiver: rx,
                source,
                ping,
                dispatch_limit,
                open,
            },
        )
    }
}

impl<T> Drop for PriorityQueueCalloopReceiver<T> {
    fn drop(&mut self) {
        *self.open.lock() = false;
        // Foreground futures may be !Send and can hold the platform alive. Release
        // them on this receiver's UI thread, before a background dispatcher drops.
        while let Ok(Some(item)) = self.receiver.try_pop() {
            drop(item);
        }
    }
}

use calloop::channel::Event;

#[derive(Debug)]
pub struct ChannelError(calloop::ping::PingError);

impl std::fmt::Display for ChannelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for ChannelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

impl<T> calloop::EventSource for PriorityQueueCalloopReceiver<T> {
    type Event = Event<T>;
    type Metadata = ();
    type Ret = ();
    type Error = ChannelError;

    fn process_events<F>(
        &mut self,
        readiness: calloop::Readiness,
        token: calloop::Token,
        mut callback: F,
    ) -> Result<calloop::PostAction, Self::Error>
    where
        F: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        let dispatch_limit = self.dispatch_limit;
        let mut clear_readiness = false;
        let mut disconnected = false;

        let action = self
            .source
            .process_events(readiness, token, |(), &mut ()| {
                let mut is_empty = true;

                let receiver = self.receiver.clone();
                for runnable in receiver.try_iter().take(dispatch_limit) {
                    match runnable {
                        Ok(r) => {
                            callback(Event::Msg(r), &mut ());
                            is_empty = false;
                        }
                        Err(_) => {
                            disconnected = true;
                        }
                    }
                }

                if disconnected {
                    callback(Event::Closed, &mut ());
                }

                if is_empty {
                    clear_readiness = true;
                }
            })
            .map_err(ChannelError)?;

        if disconnected {
            Ok(PostAction::Remove)
        } else if clear_readiness {
            Ok(action)
        } else {
            // Re-notify the ping source so we can try again.
            self.ping.ping();
            Ok(PostAction::Continue)
        }
    }

    fn register(
        &mut self,
        poll: &mut calloop::Poll,
        token_factory: &mut calloop::TokenFactory,
    ) -> calloop::Result<()> {
        self.source.register(poll, token_factory)
    }

    fn reregister(
        &mut self,
        poll: &mut calloop::Poll,
        token_factory: &mut calloop::TokenFactory,
    ) -> calloop::Result<()> {
        self.source.reregister(poll, token_factory)
    }

    fn unregister(&mut self, poll: &mut calloop::Poll) -> calloop::Result<()> {
        self.source.unregister(poll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_receiver_drops_pending_work_and_rejects_late_sends() {
        let (sender, receiver) = PriorityQueueCalloopReceiver::new();
        let payload = Arc::new(());
        sender.send(Priority::Medium, payload.clone()).unwrap();
        drop(receiver);
        assert_eq!(Arc::strong_count(&payload), 1);
        assert!(sender.send(Priority::Medium, payload).is_err());
    }

    #[test]
    fn bounded_foreground_dispatch_preserves_readiness_for_remaining_work() {
        let mut event_loop = calloop::EventLoop::try_new().unwrap();
        let (sender, receiver) = PriorityQueueCalloopReceiver::with_dispatch_limit(2);
        event_loop
            .handle()
            .insert_source(receiver, |event, _, received: &mut Vec<u8>| {
                if let Event::Msg(value) = event {
                    received.push(value);
                }
            })
            .unwrap();
        for value in 0..3 {
            sender.send(Priority::Medium, value).unwrap();
        }
        let mut received = Vec::new();
        event_loop.dispatch(Duration::ZERO, &mut received).unwrap();
        assert_eq!(received.len(), 2);
        // No new send: the receiver must reping itself after its bounded turn.
        event_loop.dispatch(Duration::ZERO, &mut received).unwrap();
        received.sort_unstable();
        assert_eq!(received, vec![0, 1, 2]);
    }

    #[test]
    fn calloop_works() {
        let mut event_loop = calloop::EventLoop::try_new().unwrap();
        let handle = event_loop.handle();

        let (tx, rx) = PriorityQueueCalloopReceiver::new();

        struct Data {
            got_msg: bool,
            got_closed: bool,
        }

        let mut data = Data {
            got_msg: false,
            got_closed: false,
        };

        let _channel_token = handle
            .insert_source(rx, move |evt, &mut (), data: &mut Data| match evt {
                Event::Msg(()) => {
                    data.got_msg = true;
                }

                Event::Closed => {
                    data.got_closed = true;
                }
            })
            .unwrap();

        // nothing is sent, nothing is received
        event_loop
            .dispatch(Some(::std::time::Duration::ZERO), &mut data)
            .unwrap();

        assert!(!data.got_msg);
        assert!(!data.got_closed);
        // a message is send

        tx.send(Priority::Medium, ()).unwrap();
        event_loop
            .dispatch(Some(::std::time::Duration::ZERO), &mut data)
            .unwrap();

        assert!(data.got_msg);
        assert!(!data.got_closed);

        // the sender is dropped
        drop(tx);
        event_loop
            .dispatch(Some(::std::time::Duration::ZERO), &mut data)
            .unwrap();

        assert!(data.got_msg);
        assert!(data.got_closed);
    }
}
