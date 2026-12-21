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

type PendingSender = oneshot::Sender<Result<Value, CdpFailure>>;
type EventListeners = Mutex<Vec<(u64, mpsc::UnboundedSender<Value>)>>;

/// Drops a `Cdp::subscribe` listener when it leaves scope.
pub struct EventSubscription {
    id: u64,
    inner: Arc<Inner>,
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        self.inner
            .listeners
            .lock()
            .expect("the listener list is never poisoned")
            .retain(|(id, _)| *id != self.id);
    }
}

struct Inner {
    next_id: AtomicU64,
    next_listener_id: AtomicU64,
    outbound: Mutex<mpsc::UnboundedSender<String>>,
    pending: Mutex<HashMap<u64, PendingSender>>,
    events: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
    event_sender: Mutex<mpsc::UnboundedSender<Value>>,
    event_queue_enabled: AtomicBool,
    listeners: EventListeners,
    closed: AtomicBool,
    opened: AtomicBool,
    notify: Notify,
    tasks: tokio::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Inner {
    async fn wait_closed(&self) {
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !self.closed.load(Ordering::SeqCst) {
            notified.await;
        }
    }

    fn mark_closed(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        for (_, reply) in self.pending.lock().expect("pending").drain() {
            let _ = reply.send(Err(CdpFailure::Lost));
        }
        if self.event_queue_enabled.load(Ordering::SeqCst) {
            let _ = self
                .event_sender
                .lock()
                .expect("event_sender")
                .send(json!({"closed": true}));
        }
        self.notify.notify_waiters();
    }

    fn on_message(&self, text: &str, events: &mpsc::UnboundedSender<Value>) {
        let Ok(mut message) = serde_json::from_str::<Value>(text) else {
            return;
        };
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            if let Some(reply) = self.pending.lock().expect("pending").remove(&id) {
                let _ = reply.send(Ok(message));
            }
            return;
        }
        if message.get("method").and_then(Value::as_str).is_none() {
            return;
        }
        if !message.get("params").is_some_and(Value::is_object) {
            message["params"] = json!({});
        }
        let snapshot: Vec<_> = self
            .listeners
            .lock()
            .expect("listeners")
            .iter()
            .map(|(_, s)| s.clone())
            .collect();
        for sender in snapshot {
            let _ = sender.send(message.clone());
        }
        if self.event_queue_enabled.load(Ordering::SeqCst) {
            let _ = events.send(message);
        }
    }
}

#[derive(Clone)]
pub struct Cdp(Arc<Inner>);

impl Cdp {
    /// A connection that is not open yet. `open` starts its tasks.
    pub fn new() -> Self {
        let (outbound, _) = mpsc::unbounded_channel();
        let (event_sender, events_receiver) = mpsc::unbounded_channel();
        Self(Arc::new(Inner {
            next_id: AtomicU64::new(1),
            next_listener_id: AtomicU64::new(1),
            outbound: Mutex::new(outbound),
            pending: Mutex::new(HashMap::new()),
            events: tokio::sync::Mutex::new(events_receiver),
            event_sender: Mutex::new(event_sender),
            event_queue_enabled: AtomicBool::new(true),
            listeners: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            opened: AtomicBool::new(false),
            notify: Notify::new(),
            tasks: tokio::sync::Mutex::new(Vec::new()),
        }))
    }

    /// Stops buffering events for `next_event`, for callers that use `subscribe` instead.
    pub fn disable_event_queue(&self) {
        self.0.event_queue_enabled.store(false, Ordering::SeqCst);
    }

    /// Subscribes to CDP events; drop the returned guard to unsubscribe.
    pub fn subscribe(&self) -> (EventSubscription, mpsc::UnboundedReceiver<Value>) {
        let id = self.0.next_listener_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::unbounded_channel();
        self.0
            .listeners
            .lock()
            .expect("listeners")
            .push((id, sender));
        (
            EventSubscription {
                id,
                inner: Arc::clone(&self.0),
            },
            receiver,
        )
    }

    pub fn is_closed(&self) -> bool {
        self.0.closed.load(Ordering::SeqCst)
    }

    /// Resolves when the connection ends, however it ends.
    pub async fn closed(&self) {
        self.0.wait_closed().await;
    }

    /// Opens the WebSocket and starts the reader and writer tasks.
    pub async fn open(&self, url: &str, timeout_ms: u64) -> Result<(), String> {
        let mut tasks = self.0.tasks.lock().await;
        if self.is_closed() {
            return Err("the connection closed".to_owned());
        }
        if self.0.opened.load(Ordering::SeqCst) {
            return Ok(());
        }

        let timer = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(timer);
        let socket = tokio::select! {
            result = tokio_tungstenite::connect_async(url) => result.map_err(|e| format!("the connection failed ({e})"))?,
            () = &mut timer => return Err(format!("no answer in {}", format_seconds(timeout_ms))),
            () = self.closed() => return Err("the connection closed".to_owned()),
        };

        let (mut write, mut read) = socket.0.split();
        let (outbound, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let (events, events_rx) = mpsc::unbounded_channel::<Value>();
        *self.0.outbound.lock().expect("outbound") = outbound;
        *self.0.events.lock().await = events_rx;
        *self.0.event_sender.lock().expect("event_sender") = events.clone();
        self.0.opened.store(true, Ordering::SeqCst);

        let writer = Arc::clone(&self.0);
        tasks.push(tokio::spawn(async move {
            loop {
                let text = tokio::select! {
                    biased;
                    () = writer.wait_closed() => break,
                    text = outbound_rx.recv() => match text { Some(t) => t, None => break },
                };
                let sent = tokio::select! {
                    biased;
                    () = writer.wait_closed() => break,
                    sent = write.send(Message::Text(text.into())) => sent,
                };
                if sent.is_err() {
                    break;
                }
            }
            writer.mark_closed();
            let _ = tokio::time::timeout(Duration::from_millis(250), write.close()).await;
        }));

        let reader = Arc::clone(&self.0);
        tasks.push(tokio::spawn(async move {
            loop {
                let message = tokio::select! {
                    biased;
                    () = reader.wait_closed() => break,
                    msg = read.next() => match msg { Some(m) => m, None => break },
                };
                match message {
                    Ok(Message::Text(text)) => reader.on_message(text.as_str(), &events),
                    Ok(Message::Binary(bytes)) => {
                        if let Ok(text) = std::str::from_utf8(&bytes) {
                            reader.on_message(text, &events);
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }
            reader.mark_closed();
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
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        let mut message = json!({
            "id": id,
            "method": method,
            "params": if params.is_object() { params.clone() } else { json!({}) },
        });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let text = message.to_string();
        crate::guard::check_message(&text).map_err(|e| CdpFailure::Cdp(e.to_string()))?;

        let (reply, answer) = oneshot::channel();
        {
            let mut pending = self.0.pending.lock().expect("pending");
            if self.is_closed() {
                return Err(CdpFailure::Lost);
            }
            pending.insert(id, reply);
        }

        if self
            .0
            .outbound
            .lock()
            .expect("outbound")
            .send(text)
            .is_err()
        {
            self.0.pending.lock().expect("pending").remove(&id);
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
                self.0.pending.lock().expect("pending").remove(&id);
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
            let message = error["message"].as_str().unwrap_or("the command failed");
            return Err(CdpFailure::Cdp(message.to_owned()));
        }
        Ok(reply
            .get("result")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({})))
    }

    /// The next event, as one JSON line for the prelude's event loop.
    pub async fn next_event(&self) -> Value {
        let mut events = self.0.events.lock().await;
        let closed = || json!({"closed": true});
        if self.is_closed() {
            events.try_recv().unwrap_or_else(|_| closed())
        } else {
            events.recv().await.unwrap_or_else(closed)
        }
    }

    pub async fn close(&self) {
        self.0.mark_closed();
        let mut tasks = self.0.tasks.lock().await;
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

impl Default for Cdp {
    fn default() -> Self {
        Self::new()
    }
}

/// `1500` is `1.5s`, `1000` is `1s`, `250` is `0.25s`.
pub fn format_seconds(ms: u64) -> String {
    let text = format!("{:.3}", ms as f64 / 1000.0);
    format!("{}s", text.trim_end_matches('0').trim_end_matches('.'))
}
