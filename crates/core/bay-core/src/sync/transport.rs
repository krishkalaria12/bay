//! Sync through Bay's relay: the same files a folder holds, sealed on the device with the chain's keys, kept by the
//! relay under their tags. A port of `packages/sync/src/relay/transport.ts`.

use std::collections::{HashSet, VecDeque};
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use serde::Deserialize;
use zeroize::Zeroizing;

use super::http::{Relay, RelayError};
use bay_sync::SyncKeys;
use bay_sync::from_base64;
use bay_sync_protocol::{self as wire, Health, Ids, ReadAnswer, path};

/// The protocol this code speaks (apps/sync-relay/README.md).
pub const RELAY_PROTOCOL: u32 = wire::VERSION;

/// Names asked for in one read.
const READ_BATCH: usize = 200;

/// Names removed in one request: as many as the relay takes.
const REMOVE_BATCH: usize = wire::MAX_IDS;

/// Max concurrent batch `/read` or `/remove` HTTP requests in flight at once.
const BATCH_CONCURRENCY: usize = 6;

/// Polls `futures` with at most `limit` active concurrently, preserving deterministic input order
/// and aborting remaining work on the first error.
async fn try_join_bounded<F, T, E>(futures: Vec<F>, limit: usize) -> Result<Vec<T>, E>
where
    F: Future<Output = Result<T, E>>,
{
    let total = futures.len();
    if total == 0 {
        return Ok(Vec::new());
    }
    let limit = limit.max(1).min(total);
    if limit == 1 || total == 1 {
        let mut out = Vec::with_capacity(total);
        for fut in futures {
            out.push(fut.await?);
        }
        return Ok(out);
    }

    let mut pending: VecDeque<(usize, Pin<Box<F>>)> = futures
        .into_iter()
        .enumerate()
        .map(|(idx, fut)| (idx, Box::pin(fut)))
        .collect();
    let mut active: Vec<(usize, Pin<Box<F>>)> = Vec::with_capacity(limit);
    let mut results: Vec<Option<T>> = (0..total).map(|_| None).collect();

    poll_fn(|cx| {
        loop {
            while active.len() < limit {
                let Some(next) = pending.pop_front() else {
                    break;
                };
                active.push(next);
            }
            let mut progressed = false;
            let mut i = 0;
            while i < active.len() {
                match active[i].1.as_mut().poll(cx) {
                    Poll::Ready(Ok(value)) => {
                        let (idx, _) = active.swap_remove(i);
                        results[idx] = Some(value);
                        progressed = true;
                    }
                    Poll::Ready(Err(err)) => {
                        active.clear();
                        pending.clear();
                        return Poll::Ready(Err(err));
                    }
                    Poll::Pending => {
                        i += 1;
                    }
                }
            }
            if active.is_empty() && pending.is_empty() {
                return Poll::Ready(Ok(()));
            }
            if !progressed {
                return Poll::Pending;
            }
        }
    })
    .await?;

    Ok(results
        .into_iter()
        .map(|slot| slot.expect("every future completed"))
        .collect())
}

/// What a scope holds: the files this device hasn't read yet, and every name there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub files: Vec<(String, String)>,
    /// Files a folder hasn't finished downloading (always empty on the relay).
    pub pending: Vec<String>,
    /// Files that didn't open, with how long they've been seen that way.
    pub damaged: Vec<(String, i64)>,
    pub present: Vec<String>,
}

/// Why a scope's files couldn't be read or written: the relay's reason, or a folder's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error(transparent)]
    Relay(#[from] RelayError),
    #[error("{0}")]
    Folder(String),
}

/// Completed batches may be merged immediately. Only the final listing can
/// establish absence, pending downloads or permission to prune.
pub type BatchSink<'a> = dyn FnMut(Vec<(String, String)>) -> Result<(), TransportError> + Send + 'a;

/// Where a scope's files live: the relay on the phone, a folder (and the relay too) on a computer.
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    /// Folder-only chains have no size limit.
    fn uses_relay(&self) -> bool {
        false
    }

    /// A snapshot held on just one side of a mirror cannot authorize pruning.
    fn can_verify(&self, _scope: &str, _id: &str) -> bool {
        true
    }

    /// Writes a file under a new name and returns the name.
    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError>;
    /// Snapshots have no journaled file name. A mirror can try the relay first.
    async fn write_snapshot(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        self.write(scope, payload).await
    }
    /// Sample once before a cycle. Failure disables the shortcut, so a relay
    /// without this endpoint still works through the ordinary scope requests.
    async fn chain_state(&self) -> Option<ChainState> {
        None
    }

    async fn read_batches(
        &self,
        scope: &str,
        known: &[String],
        _unchanged: bool,
        _sink: &mut BatchSink<'_>,
    ) -> Result<Listing, TransportError> {
        self.read(scope, known).await
    }

    /// Reads the files not in `known`.
    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError>;
    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError>;
}

/// A chain's version, which changes with every write, and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, uniffi::Record)]
pub struct ChainState {
    pub version: u64,
    pub size: u64,
}

pub struct RelayTransport {
    keys: Arc<SyncKeys>,
    relay: Relay,
    authorization: Zeroizing<String>,
}

impl RelayTransport {
    pub fn new(keys: Arc<SyncKeys>, relay: Relay) -> Self {
        let authorization = Zeroizing::new(["Bearer ", &keys.relay_secret].concat());
        Self {
            keys,
            relay,
            authorization,
        }
    }

    fn chain(&self) -> String {
        path::chain(&self.keys.chain_tag)
    }

    fn scope_path(&self, scope: &str) -> String {
        path::scope(&self.keys.chain_tag, &self.keys.scope_tag(scope))
    }

    /// Whether the relay answers and speaks this code's protocol.
    pub async fn answers(&self) -> bool {
        matches!(self.relay.json::<Health>("GET", path::HEALTH, &[], None).await, Ok(health) if health.ok && health.v == RELAY_PROTOCOL)
    }

    /// Writes a file under a name it already has.
    pub async fn write_as(&self, scope: &str, id: &str, payload: &str) -> Result<(), RelayError> {
        let body = self
            .keys
            .seal(payload.as_bytes(), &self.keys.scope_tag(scope), id);
        let headers = [
            ("authorization", self.authorization.as_str()),
            ("content-type", "application/octet-stream"),
        ];
        self.relay
            .empty(
                "PUT",
                &format!("{}/files/{id}", self.scope_path(scope)),
                &headers,
                Some(body),
            )
            .await
    }

    /// The chain's version and size; none before the chain's first file.
    pub async fn state(&self) -> Result<Option<ChainState>, RelayError> {
        match self
            .relay
            .json(
                "GET",
                &self.chain(),
                &[("authorization", &self.authorization)],
                None,
            )
            .await
        {
            Ok(state) => Ok(Some(state)),
            Err(error) if error.status() == 404 => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Every file of the chain, and its claim.
    pub async fn clear(&self) -> Result<(), RelayError> {
        self.relay
            .empty(
                "DELETE",
                &self.chain(),
                &[("authorization", &self.authorization)],
                None,
            )
            .await
    }
}

#[async_trait::async_trait]
impl Transport for RelayTransport {
    fn uses_relay(&self) -> bool {
        true
    }

    async fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = SyncKeys::new_file_id();
        self.write_as(scope, &id, payload).await?;
        Ok(id)
    }

    async fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut files = Vec::new();
        let mut listing = self
            .read_batches(scope, known, false, &mut |batch| {
                files.extend(batch);
                Ok(())
            })
            .await?;
        listing.files = files;
        Ok(listing)
    }

    async fn chain_state(&self) -> Option<ChainState> {
        self.state().await.ok().flatten()
    }

    async fn read_batches(
        &self,
        scope: &str,
        known: &[String],
        unchanged: bool,
        sink: &mut BatchSink<'_>,
    ) -> Result<Listing, TransportError> {
        if unchanged {
            return Ok(Listing {
                present: known.to_vec(),
                ..Listing::default()
            });
        }
        let auth = [("authorization", self.authorization.as_str())];
        let json = [
            ("authorization", self.authorization.as_str()),
            ("content-type", "application/json"),
        ];
        let scope_path = self.scope_path(scope);
        let Ids { ids } = self.relay.json("GET", &scope_path, &auth, None).await?;
        let skip: HashSet<&str> = known.iter().map(String::as_str).collect();
        let scope_tag = self.keys.scope_tag(scope);
        let mut listing = Listing {
            present: ids.clone(),
            ..Listing::default()
        };
        let read_path = format!("{scope_path}/read");
        let mut wanted: Vec<String> = ids
            .into_iter()
            .filter(|id| !skip.contains(id.as_str()))
            .collect();
        let mut gone: HashSet<String> = HashSet::new();
        while !wanted.is_empty() {
            let mut next_wanted = Vec::new();
            // Bound retained answers as well as in-flight requests. Keep each
            // group in input order and checkpoint it before the next await.
            for group in wanted.chunks(READ_BATCH * BATCH_CONCURRENCY) {
                let futures = group
                    .chunks(READ_BATCH)
                    .map(|ids| {
                        let body =
                            serde_json::to_vec(&Ids { ids: ids.to_vec() }).expect("ids serialize");
                        let path = &read_path;
                        async move {
                            self.relay
                                .json::<ReadAnswer>("POST", path, &json, Some(body))
                                .await
                        }
                    })
                    .collect();
                let answers = try_join_bounded(futures, BATCH_CONCURRENCY).await?;
                for (ids, answer) in group.chunks(READ_BATCH).zip(answers) {
                    // A truncated or looping response cannot authorize a prune
                    // or mark the scope current for the next version check.
                    let mut expected: HashSet<_> = ids.iter().collect();
                    let complete = answer
                        .files
                        .iter()
                        .map(|file| &file.id)
                        .chain(&answer.missing)
                        .chain(&answer.later)
                        .all(|id| expected.remove(id))
                        && expected.is_empty();
                    if !complete || answer.later.len() >= ids.len() {
                        return Err(RelayError::Refused {
                            status: 200,
                            code: "incomplete".into(),
                        }
                        .into());
                    }
                    let mut batch = Vec::with_capacity(answer.files.len());
                    for file in answer.files {
                        let opened = from_base64(&file.data)
                            .and_then(|bytes| self.keys.open(&bytes, &scope_tag, &file.id).ok());
                        match opened {
                            Some(plain) => {
                                let payload = String::from_utf8(plain).unwrap_or_else(|error| {
                                    String::from_utf8_lossy(error.as_bytes()).into_owned()
                                });
                                batch.push((file.id, payload));
                            }
                            None => listing.damaged.push((file.id, 0)),
                        }
                    }
                    if !batch.is_empty() {
                        sink(batch)?;
                    }
                    gone.extend(answer.missing);
                    next_wanted.extend(answer.later);
                }
            }
            wanted = next_wanted;
        }
        if !gone.is_empty() {
            listing.present.retain(|id| !gone.contains(id));
        }
        Ok(listing)
    }

    async fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        if ids.is_empty() {
            return Ok(());
        }
        let json = [
            ("authorization", self.authorization.as_str()),
            ("content-type", "application/json"),
        ];
        let remove_path = format!("{}/remove", self.scope_path(scope));
        let futures: Vec<_> = ids
            .chunks(REMOVE_BATCH)
            .map(|batch| {
                let body = serde_json::to_vec(&Ids {
                    ids: batch.to_vec(),
                })
                .expect("ids serialize");
                let path = &remove_path;
                async move { self.relay.empty("POST", path, &json, Some(body)).await }
            })
            .collect();
        try_join_bounded(futures, BATCH_CONCURRENCY).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::stand_in::StandInRelay;

    fn transport(relay: &Arc<StandInRelay>, key: u8) -> RelayTransport {
        RelayTransport::new(Arc::new(SyncKeys::new([key; 32])), relay.relay())
    }

    #[test]
    fn files_are_sealed_kept_and_read_back() {
        pollster::block_on(async {
            let relay = Arc::new(StandInRelay::default());
            let phone = transport(&relay, 1);
            assert!(phone.answers().await);
            assert_eq!(phone.state().await.unwrap(), None);
            let first = phone.write("p:default", r#"{"v":1}"#).await.unwrap();
            let second = phone.write("p:default", "two").await.unwrap();
            assert_eq!(
                phone.state().await.unwrap().map(|state| state.version),
                Some(2)
            );

            let listing = phone
                .read("p:default", std::slice::from_ref(&first))
                .await
                .unwrap();
            assert_eq!(listing.files, vec![(second.clone(), "two".to_owned())]);
            assert_eq!(listing.present.len(), 2);
            assert!(listing.damaged.is_empty());

            // Another scope is another folder.
            assert!(phone.read("app", &[]).await.unwrap().present.is_empty());

            phone
                .remove("p:default", std::slice::from_ref(&first))
                .await
                .unwrap();
            assert_eq!(
                phone.read("p:default", &[]).await.unwrap().present,
                vec![second]
            );

            phone.clear().await.unwrap();
            assert_eq!(phone.state().await.unwrap(), None);
        });
    }

    #[test]
    fn another_key_is_refused_and_damage_is_reported() {
        pollster::block_on(async {
            let relay = Arc::new(StandInRelay::default());
            let phone = transport(&relay, 1);
            phone.write("app", "mine").await.unwrap();
            // Same chain tag, different secret: a forged secret is refused.
            let keys = Arc::new(SyncKeys::new([1; 32]));
            let forger = RelayTransport {
                authorization: Zeroizing::new("Bearer forged".into()),
                ..RelayTransport::new(keys, relay.relay())
            };
            assert!(matches!(
                forger.read("app", &[]).await.unwrap_err(),
                TransportError::Relay(RelayError::Refused { status: 403, .. })
            ));

            // A file sealed under another scope's tag reads as damaged, not as an error.
            let id = SyncKeys::new_file_id();
            let other = SyncKeys::new([1; 32]);
            let wrong = other.seal(b"moved", &other.scope_tag("elsewhere"), &id);
            let headers = [("authorization", phone.authorization.as_str())];
            relay
                .relay()
                .empty(
                    "PUT",
                    &format!("{}/files/{id}", phone.scope_path("app")),
                    &headers,
                    Some(wrong),
                )
                .await
                .unwrap();
            let listing = phone.read("app", &[]).await.unwrap();
            assert_eq!(listing.files.len(), 1);
            assert_eq!(listing.damaged, vec![(id, 0)]);
        });
    }

    #[test]
    fn no_answer_is_offline() {
        let relay = Arc::new(StandInRelay::default());
        *relay.offline.lock().unwrap() = true;
        let phone = transport(&relay, 1);
        assert_eq!(
            pollster::block_on(phone.read("app", &[])).unwrap_err(),
            RelayError::Offline.into()
        );
        assert!(!pollster::block_on(phone.answers()));
    }

    #[test]
    fn multibatch_read_pipelines_600_files_on_100ms_rtt_in_deterministic_order() {
        use std::cmp::Reverse;
        use std::collections::{BinaryHeap, HashMap};
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
        use std::sync::{Condvar, Mutex, OnceLock};
        use std::task::{Context, Poll, Waker};
        use std::time::{Duration, Instant};

        use crate::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse};

        struct TimerState {
            done: bool,
            waker: Option<Waker>,
        }

        struct Sleep {
            state: Arc<Mutex<TimerState>>,
        }

        impl Future for Sleep {
            type Output = ();
            fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
                let mut g = self.state.lock().unwrap();
                if g.done {
                    Poll::Ready(())
                } else {
                    g.waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }

        struct Entry {
            at: Instant,
            seq: u64,
            state: Arc<Mutex<TimerState>>,
        }
        impl PartialEq for Entry {
            fn eq(&self, o: &Self) -> bool {
                self.at == o.at && self.seq == o.seq
            }
        }
        impl Eq for Entry {}
        impl PartialOrd for Entry {
            fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for Entry {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                self.at.cmp(&o.at).then_with(|| self.seq.cmp(&o.seq))
            }
        }

        struct Wheel {
            q: Mutex<(BinaryHeap<Reverse<Entry>>, u64)>,
            cv: Condvar,
        }

        fn sleep_async(dur: Duration) -> Sleep {
            static WHEEL: OnceLock<Arc<Wheel>> = OnceLock::new();
            let wheel = WHEEL.get_or_init(|| {
                let w = Arc::new(Wheel {
                    q: Mutex::new((BinaryHeap::new(), 0)),
                    cv: Condvar::new(),
                });
                let bg = Arc::clone(&w);
                std::thread::spawn(move || {
                    let mut guard = bg.q.lock().unwrap();
                    loop {
                        while let Some(Reverse(top)) = guard.0.peek() {
                            let now = Instant::now();
                            if top.at <= now {
                                let Reverse(entry) = guard.0.pop().unwrap();
                                let mut st = entry.state.lock().unwrap();
                                st.done = true;
                                if let Some(waker) = st.waker.take() {
                                    drop(st);
                                    waker.wake();
                                }
                            } else {
                                let wait = top.at - now;
                                let (g, _) = bg.cv.wait_timeout(guard, wait).unwrap();
                                guard = g;
                                break;
                            }
                        }
                        if guard.0.is_empty() {
                            guard = bg.cv.wait(guard).unwrap();
                        }
                    }
                });
                w
            });
            let state = Arc::new(Mutex::new(TimerState {
                done: false,
                waker: None,
            }));
            let mut guard = wheel.q.lock().unwrap();
            guard.1 += 1;
            let seq = guard.1;
            guard.0.push(Reverse(Entry {
                at: Instant::now() + dur,
                seq,
                state: Arc::clone(&state),
            }));
            wheel.cv.notify_one();
            Sleep { state }
        }

        struct SlowRelay {
            inner: StandInRelay,
            rtt_ms: AtomicU64,
            read_reqs: AtomicUsize,
            in_flight: AtomicUsize,
            max_in_flight: AtomicUsize,
        }

        #[async_trait::async_trait]
        impl HttpClient for SlowRelay {
            async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
                let is_read = request.method == "POST" && request.url.ends_with("/read");
                if is_read {
                    self.read_reqs.fetch_add(1, Ordering::SeqCst);
                    let cur = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    self.max_in_flight.fetch_max(cur, Ordering::SeqCst);
                }
                let rtt = self.rtt_ms.load(Ordering::SeqCst);
                if rtt > 0 {
                    sleep_async(Duration::from_millis(rtt)).await;
                }
                let res = self.inner.send(request).await;
                if is_read {
                    self.in_flight.fetch_sub(1, Ordering::SeqCst);
                }
                res
            }
        }

        pollster::block_on(async {
            let slow = Arc::new(SlowRelay {
                inner: StandInRelay::default(),
                rtt_ms: AtomicU64::new(0),
                read_reqs: AtomicUsize::new(0),
                in_flight: AtomicUsize::new(0),
                max_in_flight: AtomicUsize::new(0),
            });
            let keys = Arc::new(SyncKeys::new([31; 32]));
            let client = RelayTransport::new(keys, Relay::new("https://relay.test", slow.clone()));
            let mut expected = HashMap::with_capacity(600);
            for i in 0..600 {
                let payload = format!(r#"{{"i":{i}}}"#);
                let id = client.write("app", &payload).await.unwrap();
                expected.insert(id, payload);
            }
            slow.rtt_ms.store(100, Ordering::SeqCst);
            let listing = client.read("app", &[]).await.unwrap();
            assert_eq!(listing.files.len(), 600);
            assert_eq!(listing.present.len(), 600);
            assert_eq!(slow.read_reqs.load(Ordering::SeqCst), 3);
            assert_eq!(slow.max_in_flight.load(Ordering::SeqCst), 3);
            // Output order must match `present` deterministically despite concurrent batch execution.
            let file_ids: Vec<&str> = listing.files.iter().map(|(id, _)| id.as_str()).collect();
            let present_ids: Vec<&str> = listing.present.iter().map(String::as_str).collect();
            assert_eq!(file_ids, present_ids);
            for (id, payload) in &listing.files {
                assert_eq!(expected.get(id), Some(payload));
            }
        });
    }

    #[test]
    fn a_dropped_ninth_wave_resumes_after_restart_without_pruning_or_losing_changes() {
        use crate::sync::hlc::Clock;
        use crate::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
        use crate::sync::scope::{FileKind, FileMeta, ScopeOptions, ScopeState, sync_scope};
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Default)]
        struct Waves {
            inner: StandInRelay,
            calls: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl HttpClient for Waves {
            async fn send(&self, mut request: HttpRequest) -> Result<HttpResponse, HttpError> {
                if !request.url.ends_with("/read") {
                    return self.inner.send(request).await;
                }
                let wave = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
                if wave == 9 {
                    return Err(HttpError::Offline {
                        reason: "dropped".into(),
                    });
                }
                let mut ids: Ids = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
                let later = ids.ids.split_off(1);
                request.body = Some(serde_json::to_vec(&ids).unwrap());
                let response = self.inner.send(request).await?;
                let mut answer: ReadAnswer = serde_json::from_slice(&response.body).unwrap();
                answer.later = later;
                Ok(HttpResponse::new(200, serde_json::to_vec(&answer).unwrap()))
            }
        }
        pollster::block_on(async {
            let waves = Arc::new(Waves::default());
            let client = RelayTransport::new(
                Arc::new(SyncKeys::new([77; 32])),
                Relay::new("https://relay.test", waves.clone()),
            );
            for i in 1..=10 {
                let log = serde_json::json!({"v":1,"kind":"log","device":"peer","seq":i,"at":1,
                    "ops":[{"k":format!("x:{i}"),"h":format!("000000001.{i:04}.peer"),"v":i}]});
                client.write("app", &log.to_string()).await.unwrap();
            }
            let mut state = ScopeState::default();
            state.files.insert(
                "gone".into(),
                FileMeta {
                    d: "old".into(),
                    k: FileKind::Bad,
                    bytes: 0,
                    s: None,
                    vv: None,
                    at: 1,
                },
            );
            state.damaged.insert("old".into(), 1);
            state.pending = 7;
            let mut clock = Clock::new("local", None, Box::new(|| 123));
            let options = ScopeOptions {
                chain_state: client.chain_state().await,
                ..Default::default()
            };
            assert!(
                sync_scope(
                    "app",
                    &mut state,
                    &client,
                    &mut [],
                    &mut clock,
                    "local",
                    &options
                )
                .await
                .is_err()
            );
            assert!(state.files.contains_key("gone"));
            assert!(state.damaged.contains_key("old"));
            assert_eq!(state.pending, 7);
            assert_eq!(state.unapplied.len(), 8);
            let mut resumed: ScopeState =
                serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
            sync_scope(
                "app",
                &mut resumed,
                &client,
                &mut [],
                &mut clock,
                "local",
                &options,
            )
            .await
            .unwrap();
            assert_eq!(waves.calls.load(Ordering::Relaxed), 11);
            assert_eq!(resumed.files.len(), 10);
            assert_eq!(resumed.vv["peer"], 10);
            assert_eq!(resumed.unapplied.len(), 10);
            assert!(!resumed.files.contains_key("gone"));
            assert!(resumed.damaged.is_empty());
            assert_eq!(resumed.pending, 0);
        });
    }

    #[test]
    fn multibatch_read_handles_later_overflow_missing_ids_and_batch_errors() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        use crate::sync::http::{HttpClient, HttpError, HttpRequest, HttpResponse};

        struct SplittingRelay {
            inner: StandInRelay,
            split_first_read: AtomicBool,
            fail_read_at: AtomicUsize,
            read_calls: AtomicUsize,
        }

        #[async_trait::async_trait]
        impl HttpClient for SplittingRelay {
            async fn send(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
                if request.method == "POST" && request.url.ends_with("/read") {
                    let call = self.read_calls.fetch_add(1, Ordering::SeqCst) + 1;
                    let fail_at = self.fail_read_at.load(Ordering::SeqCst);
                    if fail_at > 0 && call == fail_at {
                        return Err(HttpError::Offline {
                            reason: "batch dropped".into(),
                        });
                    }
                    let mut resp = self.inner.send(request).await?;
                    if self.split_first_read.swap(false, Ordering::SeqCst) {
                        let mut answer: ReadAnswer = serde_json::from_slice(&resp.body).unwrap();
                        // Defer the second half of the first batch into `later`, and mark 1 file missing.
                        let half = answer.files.len() / 2;
                        let deferred = answer.files.split_off(half);
                        if let Some((first_deferred, rest)) = deferred.split_first() {
                            answer.missing.push(first_deferred.id.clone());
                            answer.later.extend(rest.iter().map(|f| f.id.clone()));
                        }
                        resp.body = serde_json::to_vec(&answer).unwrap();
                    }
                    return Ok(resp);
                }
                self.inner.send(request).await
            }
        }

        pollster::block_on(async {
            let split = Arc::new(SplittingRelay {
                inner: StandInRelay::default(),
                split_first_read: AtomicBool::new(true),
                fail_read_at: AtomicUsize::new(0),
                read_calls: AtomicUsize::new(0),
            });
            let keys = Arc::new(SyncKeys::new([32; 32]));
            let client = RelayTransport::new(keys, Relay::new("https://relay.test", split.clone()));
            for i in 0..450 {
                client
                    .write("app", &format!(r#"{{"v":{i}}}"#))
                    .await
                    .unwrap();
            }

            let listing = client.read("app", &[]).await.unwrap();
            // 1 file was marked missing -> 449 returned & present, all deferred `later` IDs fetched in wave 2.
            assert_eq!(listing.files.len(), 449);
            assert_eq!(listing.present.len(), 449);
            assert!(split.read_calls.load(Ordering::SeqCst) >= 4);

            // A failure on one concurrent batch propagates cleanly as Offline.
            split.read_calls.store(0, Ordering::SeqCst);
            split.fail_read_at.store(2, Ordering::SeqCst);
            assert_eq!(
                client.read("app", &[]).await.unwrap_err(),
                RelayError::Offline.into()
            );
        });
    }
}
