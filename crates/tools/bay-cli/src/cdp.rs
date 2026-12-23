//! One Chrome DevTools Protocol connection to Bay's browser process, with flat sessions for its tabs.
//!
//! Mirrors apps/cli/src/cdp.ts. A reader task answers replies and forwards events; the JavaScript side of `bay exec`
//! (prelude.js) speaks to it through `__bayCall("send", …)` and `__bayNextEvent()`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::caller::{CallerPayload, detect_caller};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdpFailure {
    /// The connection ended, however it ended.
    Lost,
    /// The command was refused or the server answered with an error.
    Cdp(String),
}

impl CdpFailure {
    pub fn message(&self) -> String {
        match self {
            Self::Lost => "the connection closed".to_owned(),
            Self::Cdp(message) => message.clone(),
        }
    }
}

struct Pending {
    reply: oneshot::Sender<Result<Value, CdpFailure>>,
}

type EventListeners = Arc<Mutex<Vec<(u64, mpsc::UnboundedSender<Value>)>>>;

/// Drops a `Cdp::subscribe` listener when it leaves scope.
pub struct EventSubscription {
    id: u64,
    listeners: EventListeners,
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        self.listeners
            .lock()
            .expect("the listener list is never poisoned")
            .retain(|(id, _)| *id != self.id);
    }
}

#[derive(Clone)]
pub struct Cdp {
    next_id: Arc<AtomicU64>,
    next_listener_id: Arc<AtomicU64>,
    outbound: Arc<Mutex<mpsc::UnboundedSender<String>>>,
    pending: Arc<Mutex<HashMap<u64, Pending>>>,
    events: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    event_sender: Arc<Mutex<mpsc::UnboundedSender<Value>>>,
    event_queue_enabled: Arc<AtomicBool>,
    listeners: EventListeners,
    closed: Arc<AtomicBool>,
    opened: Arc<AtomicBool>,
    notify: Arc<Notify>,
    tasks: Arc<tokio::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl Cdp {
    /// A connection that is not open yet. `open` starts its tasks.
    pub fn new() -> Self {
        let (outbound, _outbound_receiver) = mpsc::unbounded_channel();
        let (events, events_receiver) = mpsc::unbounded_channel();

        Self {
            next_id: Arc::new(AtomicU64::new(1)),
            next_listener_id: Arc::new(AtomicU64::new(1)),
            outbound: Arc::new(Mutex::new(outbound)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            events: Arc::new(tokio::sync::Mutex::new(events_receiver)),
            event_sender: Arc::new(Mutex::new(events)),
            event_queue_enabled: Arc::new(AtomicBool::new(true)),
            listeners: Arc::new(Mutex::new(Vec::new())),
            closed: Arc::new(AtomicBool::new(false)),
            opened: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            tasks: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        }
    }

    /// Stops buffering events for `next_event`, for callers that use `subscribe` instead.
    pub fn disable_event_queue(&self) {
        self.event_queue_enabled.store(false, Ordering::SeqCst);
    }

    /// Subscribes to CDP events; drop the returned guard to unsubscribe.
    pub fn subscribe(&self) -> (EventSubscription, mpsc::UnboundedReceiver<Value>) {
        let id = self.next_listener_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::unbounded_channel();

        self.listeners
            .lock()
            .expect("the listener list is never poisoned")
            .push((id, sender));

        (
            EventSubscription {
                id,
                listeners: self.listeners.clone(),
            },
            receiver,
        )
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Resolves when the connection ends, however it ends.
    pub async fn closed(&self) {
        wait_closed(&self.closed, &self.notify).await;
    }

    /// Opens the connection and tells Bay which program runs this command.
    pub async fn open(&self, url: &str, timeout_ms: u64) -> Result<(), String> {
        self.open_for(&detect_caller(), url, timeout_ms).await
    }

    /// `open`, for a command that `caller` runs.
    pub async fn open_for(
        &self,
        caller: &CallerPayload,
        url: &str,
        timeout_ms: u64,
    ) -> Result<(), String> {
        self.connect(url, timeout_ms).await?;
        // Only Bay's own server takes a token, and knows the command.
        if url.contains("?token=") {
            self.introduce(caller);
        }
        Ok(())
    }

    /// Names the program Bay shows in its Control Pill. Nothing waits for the answer: a Bay that doesn't know the
    /// command refuses it, and shows "The bay command".
    pub fn introduce(&self, caller: &CallerPayload) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let message = json!({"id": id, "method": "Bay.caller", "params": caller});
        let _ = self
            .outbound
            .lock()
            .expect("the outbound channel is never poisoned")
            .send(message.to_string());
    }

    /// Opens the WebSocket and starts the reader and writer tasks.
    async fn connect(&self, url: &str, timeout_ms: u64) -> Result<(), String> {
        let mut tasks = self.tasks.lock().await;
        if self.is_closed() {
            return Err("the connection closed".to_owned());
        }

        if self.opened.load(Ordering::SeqCst) {
            return Ok(());
        }

        let timer = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(timer);

        let socket = tokio::select! {
            result = tokio_tungstenite::connect_async(url) => result.map_err(|error| format!("the connection failed ({error})"))?,
            () = &mut timer => return Err(format!("no answer in {}", format_seconds(timeout_ms))),
            () = self.closed() => return Err("the connection closed".to_owned()),
        };

        let (mut write, mut read) = socket.0.split();
        let (outbound, mut outbound_receiver) = mpsc::unbounded_channel::<String>();
        let (events, events_receiver) = mpsc::unbounded_channel::<Value>();
        *self
            .outbound
            .lock()
            .expect("the outbound channel is never poisoned") = outbound;
        *self.events.lock().await = events_receiver;
        *self
            .event_sender
            .lock()
            .expect("the event channel is never poisoned") = events.clone();
        self.opened.store(true, Ordering::SeqCst);

        let pending = self.pending.clone();
        let closed = self.closed.clone();
        let notify = self.notify.clone();
        let writer_events = events.clone();
        let event_queue_enabled = self.event_queue_enabled.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                let text = tokio::select! {
                    biased;
                    () = wait_closed(&closed, &notify) => break,
                    text = outbound_receiver.recv() => match text {
                        Some(text) => text,
                        None => break,
                    },
                };
                let sent = tokio::select! {
                    biased;
                    () = wait_closed(&closed, &notify) => break,
                    sent = write.send(Message::Text(text.into())) => sent,
                };
                if sent.is_err() {
                    break;
                }
            }
            mark_closed(
                &closed,
                &pending,
                &notify,
                &writer_events,
                &event_queue_enabled,
            );
            let _ = tokio::time::timeout(Duration::from_millis(250), write.close()).await;
        }));

        let pending = self.pending.clone();
        let closed = self.closed.clone();
        let notify = self.notify.clone();
        let listeners = self.listeners.clone();
        let event_queue_enabled = self.event_queue_enabled.clone();

        tasks.push(tokio::spawn(async move {
            loop {
                let message = tokio::select! {
                    biased;
                    () = wait_closed(&closed, &notify) => break,
                    message = read.next() => match message {
                        Some(message) => message,
                        None => break,
                    },
                };
                match message {
                    Ok(Message::Text(text)) => {
                        on_message(
                            text.as_str(),
                            &pending,
                            &events,
                            &listeners,
                            &event_queue_enabled,
                        );
                    }
                    Ok(Message::Binary(bytes)) => {
                        if let Ok(text) = std::str::from_utf8(&bytes) {
                            on_message(text, &pending, &events, &listeners, &event_queue_enabled);
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }

            mark_closed(&closed, &pending, &notify, &events, &event_queue_enabled);
        }));

        Ok(())
    }

    /// Sends one CDP command and waits for its reply. The reply is the whole message, so the caller can read its
    /// `error` and `result` fields.
    pub async fn send(
        &self,
        method: &str,
        params: &Value,
        session: Option<&str>,
        timeout_ms: u64,
    ) -> Result<Value, CdpFailure> {
        if self.is_closed() {
            return Err(CdpFailure::Lost);
        }

        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({"id": id, "method": method, "params": if params.is_object() { params.clone() } else { json!({}) }});

        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }

        let text = message.to_string();

        crate::guard::check_message(&text).map_err(|error| CdpFailure::Cdp(error.to_string()))?;

        let (reply, answer) = oneshot::channel();

        {
            let mut pending = self
                .pending
                .lock()
                .expect("the pending map is never poisoned");
            if self.is_closed() {
                return Err(CdpFailure::Lost);
            }
            pending.insert(id, Pending { reply });
        }

        if self
            .outbound
            .lock()
            .expect("the outbound channel is never poisoned")
            .send(text)
            .is_err()
        {
            self.pending
                .lock()
                .expect("the pending map is never poisoned")
                .remove(&id);

            return Err(if self.is_closed() {
                CdpFailure::Lost
            } else {
                CdpFailure::Cdp(format!("{method}: the connection failed"))
            });
        }

        if timeout_ms == 0 {
            return answer.await.unwrap_or(Err(CdpFailure::Lost));
        }

        match tokio::time::timeout(Duration::from_millis(timeout_ms), answer).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err(CdpFailure::Lost),
            Err(_) => {
                self.pending
                    .lock()
                    .expect("the pending map is never poisoned")
                    .remove(&id);

                Err(CdpFailure::Cdp(format!(
                    "{method} got no answer in {}",
                    format_seconds(timeout_ms)
                )))
            }
        }
    }

    /// Sends one command and gives back its `result`, with the server's `error` turned into a failure.
    pub async fn call(
        &self,
        method: &str,
        params: &Value,
        session: Option<&str>,
        timeout_ms: u64,
    ) -> Result<Value, CdpFailure> {
        let reply = self.send(method, params, session, timeout_ms).await?;

        if let Some(error) = reply.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("the command failed");

            return Err(CdpFailure::Cdp(message.to_owned()));
        }

        Ok(reply
            .get("result")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({})))
    }

    /// The next event, as one JSON line for the prelude's event loop.
    pub async fn next_event(&self) -> Value {
        let mut events = self.events.lock().await;
        if self.is_closed() {
            return events
                .try_recv()
                .unwrap_or_else(|_| json!({"closed": true}));
        }
        events
            .recv()
            .await
            .unwrap_or_else(|| json!({"closed": true}))
    }

    pub async fn close(&self) {
        mark_closed(
            &self.closed,
            &self.pending,
            &self.notify,
            &self
                .event_sender
                .lock()
                .expect("the event channel is never poisoned"),
            &self.event_queue_enabled,
        );
        let mut tasks = self.tasks.lock().await;
        for mut task in tasks.drain(..) {
            if tokio::time::timeout(Duration::from_millis(500), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
}

async fn wait_closed(closed: &AtomicBool, notify: &Notify) {
    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if !closed.load(Ordering::SeqCst) {
        notified.await;
    }
}

fn mark_closed(
    closed: &AtomicBool,
    pending: &Mutex<HashMap<u64, Pending>>,
    notify: &Notify,
    events: &mpsc::UnboundedSender<Value>,
    event_queue_enabled: &AtomicBool,
) {
    if closed.swap(true, Ordering::SeqCst) {
        return;
    }
    for (_, waiting) in pending
        .lock()
        .expect("the pending map is never poisoned")
        .drain()
    {
        let _ = waiting.reply.send(Err(CdpFailure::Lost));
    }
    if event_queue_enabled.load(Ordering::SeqCst) {
        let _ = events.send(json!({"closed": true}));
    }
    notify.notify_waiters();
}

impl Default for Cdp {
    fn default() -> Self {
        Self::new()
    }
}

fn on_message(
    text: &str,
    pending: &Mutex<HashMap<u64, Pending>>,
    events: &mpsc::UnboundedSender<Value>,
    listeners: &Mutex<Vec<(u64, mpsc::UnboundedSender<Value>)>>,
    event_queue_enabled: &AtomicBool,
) {
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        return;
    };

    if let Some(id) = message.get("id").and_then(Value::as_u64) {
        if let Some(waiting) = pending
            .lock()
            .expect("the pending map is never poisoned")
            .remove(&id)
        {
            let _ = waiting.reply.send(Ok(message));
        }

        return;
    }

    if message.get("method").and_then(Value::as_str).is_none() {
        return;
    }

    let mut event = message;

    if !event.get("params").is_some_and(Value::is_object) {
        event["params"] = json!({});
    }

    let snapshot = listeners
        .lock()
        .expect("the listener list is never poisoned")
        .iter()
        .map(|(_, sender)| sender.clone())
        .collect::<Vec<_>>();

    for sender in snapshot {
        let _ = sender.send(event.clone());
    }

    if event_queue_enabled.load(Ordering::SeqCst) {
        let _ = events.send(event);
    }
}

/// `1500` is `1.5s`, `1000` is `1s`, `250` is `0.25s`.
pub fn format_seconds(ms: u64) -> String {
    let seconds = ms as f64 / 1000.0;
    let text = format!("{seconds:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.').to_owned();

    format!("{text}s")
}
