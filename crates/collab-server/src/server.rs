//! The authority for the order of every edit. Per document it handles one
//! event at a time in a queue, so a decision sees the effects of every earlier
//! frame, close and store call of that document. The decisions themselves are
//! the pure functions in `decide.rs`; this file is the shell around sockets,
//! timers and the store.
//!
//! The JavaScript server runs on one thread: what it does between two awaits
//! happens at once. Here each document's state sits behind one lock, held for
//! exactly those stretches and never across a store call, so a frame handler
//! that runs on the host's socket task sees the same states the JavaScript
//! event handler would.
//!
//! An epoch ends in exactly three ways: it stayed without sockets for
//! `idle_epoch` with every version saved, the host called `reset`, or two
//! fingerprints differed. A socket leaving never ends it by itself, so a
//! client that lost its connection can always resume.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::FutureExt;
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;
use tokio::sync::{Notify, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::decide::{
    HelloContext, HelloDecision, Sender, SubmitDecision, Welcome, decide_hello, decide_submit,
};
use crate::json::{Json, utf16_len};
use crate::model::{Change, Peer};
use crate::store::{AppendResult, CollabStore, EpochHead, NewEpoch, StoreError};
use crate::wire::{
    ClientFrame, ErrorCode, Hello, Incoming, MAX_CHANGE_BYTES, MAX_PRESENCE_BYTES, Outgoing,
    PRESENCE_INTERVAL_MS, Presence, Submit, TextFrame, encode_presence, parse_client_frame,
    parse_client_text, server_frame, within_bytes,
};

/// Who is on the other end of a socket; the host authenticated the upgrade and decides it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub document_id: String,
    pub user_id: String,
    pub name: String,
    pub can_edit: bool,
    /// The sha-256 hex of the file the host holds as current. When given, a
    /// socket may seed a new epoch only from exactly that file; others get
    /// `error forbidden`.
    pub file_hash: Option<String>,
}

/// One accepted WebSocket, adapted by the host from its WebSocket library.
/// Both calls queue work and return at once; neither may call back into the
/// server. A closed socket's host calls [`Connection::on_close`].
pub trait ServerSocket: Send + Sync + 'static {
    fn send(&self, frame: Outgoing);
    fn close(&self, code: u16, reason: &str);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// the largest text frame, which bounds one submit with its ops
    pub max_change_bytes: usize,
    /// the largest base file a seeding socket may send
    pub max_base_bytes: usize,
    /// changes read from the store at a time while a socket catches up
    pub catch_up_page: u64,
    /// how long a document stays without sockets before its saved epoch ends;
    /// `None` keeps it
    pub idle_epoch: Option<Duration>,
    /// how long a socket asked for the base may take to send it before the next editor is asked
    pub seed_timeout: Duration,
    /// frames of one socket waiting to be handled; past it the socket is closed
    pub max_queued_frames: usize,
    /// Size of the frames of one socket waiting to be handled; past it the
    /// socket is closed. The socket's first binary frame (its base upload) is
    /// not counted; `max_base_bytes` bounds it. Keep it at least
    /// `max_change_bytes`, or one large change can never be received.
    pub max_queued_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_change_bytes: MAX_CHANGE_BYTES,
            max_base_bytes: 50 * 1024 * 1024,
            catch_up_page: 200,
            idle_epoch: Some(Duration::from_secs(10 * 60)),
            seed_timeout: Duration::from_secs(30),
            max_queued_frames: 256,
            max_queued_bytes: 32 * 1024 * 1024,
        }
    }
}

/// The longest delay `setTimeout` keeps; Node fires a longer one after 1 ms
const MAX_TIMER: Duration = Duration::from_millis((1 << 31) - 1);
const FINGERPRINTS_KEPT: usize = 64;

/// `setTimeout(run, ms)` as Node schedules it
fn timer_delay(delay: Duration) -> Duration {
    if delay > MAX_TIMER {
        Duration::from_millis(1)
    } else {
        delay
    }
}

type Failure = StoreError;
type Job = Pin<Box<dyn Future<Output = ()> + Send>>;
type Work<'a> = Pin<Box<dyn Future<Output = Result<(), Failure>> + Send + 'a>>;
type Done<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What a socket is doing; a closed socket is gone from its document
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// until its hello
    New,
    Seeding,
    Waiting,
    Live,
}

/// The socket and who it is; outlives the socket's place in its document
struct ConnCore {
    id: u64,
    socket: Arc<dyn ServerSocket>,
    principal: Principal,
}

/// A socket's latest selection, as relayed
struct Relay {
    v: u64,
    cleared: bool,
    frame: TextFrame,
}

struct Conn {
    core: Arc<ConnCore>,
    stage: Stage,
    hello: Option<Hello>,
    client: Option<String>,
    epoch: Option<String>,
    /// the highest version this socket received; a change goes out only as `sent + 1`
    sent: u64,
    presence: Option<Relay>,
    presence_scheduled: bool,
    presence_timer: Option<JoinHandle<()>>,
    next_presence_at: Option<Instant>,
    /// frames received and not yet handled
    inbox: usize,
    /// size of those frames, in UTF-16 code units or bytes
    inbox_bytes: usize,
    /// the socket sent its one binary frame, the base upload
    sent_binary: bool,
    /// the socket is being closed for a frame it should not have sent; its later frames are ignored
    refused: bool,
}

impl Conn {
    fn presence_negotiated(&self) -> bool {
        self.hello.as_ref().is_some_and(|hello| hello.presence)
    }

    fn stop_presence_timer(&mut self) {
        if let Some(timer) = self.presence_timer.take() {
            timer.abort();
        }
    }
}

/// What this process remembers about an epoch beyond what the store holds
struct EpochState {
    id: String,
    saved: u64,
    /// per version, oldest first, the fingerprint each editing client last reported
    fingerprints: Vec<(u64, Vec<(String, String)>)>,
    /// client id to the user it was issued to and the highest connection attempt welcomed
    clients: HashMap<String, (String, u64)>,
}

struct DocState {
    /// by id, which is the order they were accepted in
    conns: BTreeMap<u64, Conn>,
    /// the socket asked for the base; the others wait in `waiting`
    seeder: Option<u64>,
    seed_timer: Option<JoinHandle<()>>,
    waiting: Vec<u64>,
    /// the timer that ends a saved epoch nobody came back to, by generation
    idle: Option<(u64, JoinHandle<()>)>,
    idle_generation: u64,
    epoch: Option<EpochState>,
}

struct Queue {
    jobs: VecDeque<Job>,
    queued: usize,
    running: bool,
}

struct Doc {
    id: String,
    state: Mutex<DocState>,
    queue: Mutex<Queue>,
}

impl Doc {
    fn new(id: &str) -> Doc {
        Doc {
            id: id.to_owned(),
            state: Mutex::new(DocState {
                conns: BTreeMap::new(),
                seeder: None,
                seed_timer: None,
                waiting: Vec::new(),
                idle: None,
                idle_generation: 0,
                epoch: None,
            }),
            queue: Mutex::new(Queue {
                jobs: VecDeque::new(),
                queued: 0,
                running: false,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, DocState> {
        lock(&self.state)
    }
}

impl DocState {
    fn send(&self, id: u64, frame: impl Into<Outgoing>) {
        if let Some(conn) = self.conns.get(&id) {
            conn.core.socket.send(frame.into());
        }
    }

    fn live(&self) -> Vec<u64> {
        self.conns
            .values()
            .filter(|conn| conn.stage == Stage::Live)
            .map(|conn| conn.core.id)
            .collect()
    }

    fn peers(&self) -> Vec<Peer> {
        self.conns
            .values()
            .filter(|conn| conn.stage == Stage::Live)
            .map(|conn| Peer {
                client: conn.client.clone().unwrap_or_default(),
                name: conn.core.principal.name.clone(),
            })
            .collect()
    }

    /// to every live socket but `except`; a selection only where it was negotiated
    fn broadcast(&self, frame: &TextFrame, except: Option<u64>, presence: bool) {
        for conn in self.conns.values() {
            if conn.stage == Stage::Live
                && Some(conn.core.id) != except
                && (!presence || conn.presence_negotiated())
            {
                conn.core.socket.send(Outgoing::Text(frame.clone()));
            }
        }
    }

    fn broadcast_peers(&self, except: Option<u64>) {
        let frame = TextFrame::from(server_frame::peers(&self.peers()));
        self.broadcast(&frame, except, false);
    }

    fn epoch_state(&mut self, epoch: &EpochHead) -> &mut EpochState {
        if self
            .epoch
            .as_ref()
            .is_some_and(|state| state.id != epoch.id)
        {
            self.epoch = None;
        }
        let state = self.epoch.get_or_insert_with(|| EpochState {
            id: epoch.id.clone(),
            saved: 0,
            fingerprints: Vec::new(),
            clients: HashMap::new(),
        });
        state.saved = state.saved.max(epoch.saved);
        state
    }

    fn cancel_idle(&mut self) {
        if let Some((_, timer)) = self.idle.take() {
            timer.abort();
        }
    }

    fn end_seeding(&mut self) {
        if let Some(timer) = self.seed_timer.take() {
            timer.abort();
        }
        self.seeder = None;
    }

    /// close `ids` after one last frame, without the leave bookkeeping of `remove`
    fn evict(&mut self, ids: &[u64], frame: &str, reason: &str) {
        let frame = TextFrame::from(frame.to_owned());
        for id in ids {
            if let Some(mut conn) = self.conns.remove(id) {
                conn.core.socket.send(Outgoing::Text(frame.clone()));
                conn.core.socket.close(4000, reason);
                conn.stop_presence_timer();
            }
        }
    }
}

struct Inner<S> {
    store: S,
    limits: Limits,
    runtime: Handle,
    docs: Mutex<HashMap<String, Arc<Doc>>>,
    closing: AtomicBool,
    next_conn: AtomicU64,
    busy: Mutex<usize>,
    settled: Notify,
}

/// The co-editing server. Cheap to clone; every clone is the same server.
pub struct CollabServer<S: CollabStore> {
    inner: Arc<Inner<S>>,
}

impl<S: CollabStore> Clone for CollabServer<S> {
    fn clone(&self) -> Self {
        CollabServer {
            inner: self.inner.clone(),
        }
    }
}

/// A socket taken by [`CollabServer::accept`]: the host hands it every frame
/// and the close, in the order the socket delivered them.
pub struct Connection<S: CollabStore> {
    inner: Arc<Inner<S>>,
    core: Arc<ConnCore>,
    /// `None` for a socket turned away while the server closes
    doc: Option<Arc<Doc>>,
}

impl<S: CollabStore> CollabServer<S> {
    /// A server over `store`. Call it inside a Tokio runtime; the server runs
    /// its work there.
    pub fn new(store: S, limits: Limits) -> Self {
        CollabServer {
            inner: Arc::new(Inner {
                store,
                limits,
                runtime: Handle::current(),
                docs: Mutex::new(HashMap::new()),
                closing: AtomicBool::new(false),
                next_conn: AtomicU64::new(1),
                busy: Mutex::new(0),
                settled: Notify::new(),
            }),
        }
    }

    pub fn store(&self) -> &S {
        &self.inner.store
    }

    pub fn limits(&self) -> &Limits {
        &self.inner.limits
    }

    /// Take a socket the host authenticated for `principal.document_id`.
    pub fn accept(&self, socket: Arc<dyn ServerSocket>, principal: Principal) -> Connection<S> {
        let inner = &self.inner;
        let core = Arc::new(ConnCore {
            id: inner.next_conn.fetch_add(1, Ordering::Relaxed),
            socket,
            principal,
        });
        if inner.closing.load(Ordering::SeqCst) {
            core.socket.close(1001, "server closing");
            return Connection {
                inner: inner.clone(),
                core,
                doc: None,
            };
        }
        let mut docs = lock(&inner.docs);
        let doc = docs
            .entry(core.principal.document_id.clone())
            .or_insert_with(|| Arc::new(Doc::new(&core.principal.document_id)))
            .clone();
        let mut st = doc.lock();
        st.cancel_idle();
        st.conns.insert(
            core.id,
            Conn {
                core: core.clone(),
                stage: Stage::New,
                hello: None,
                client: None,
                epoch: None,
                sent: 0,
                presence: None,
                presence_scheduled: false,
                presence_timer: None,
                next_presence_at: None,
                inbox: 0,
                inbox_bytes: 0,
                sent_binary: false,
                refused: false,
            },
        );
        drop(st);
        drop(docs);
        Connection {
            inner: inner.clone(),
            core,
            doc: Some(doc),
        }
    }

    /// End the document's epoch now: every socket of it gets `error reset` and
    /// closes. Call it after replacing the stored file outside co-editing; the
    /// next opener starts a new epoch from that file.
    pub async fn reset(&self, document_id: &str) -> Result<(), StoreError> {
        let inner = self.inner.clone();
        let doc = inner.doc_for(document_id);
        doc.lock().cancel_idle();
        let (tell, outcome) = oneshot::channel();
        let job = {
            let inner = inner.clone();
            let doc = doc.clone();
            async move {
                let result = async {
                    {
                        let mut st = doc.lock();
                        let all: Vec<u64> = st.conns.keys().copied().collect();
                        st.evict(&all, &server_frame::error(ErrorCode::Reset, None), "reset");
                        st.end_seeding();
                        st.waiting.clear();
                    }
                    if let Some(epoch) = inner.store.load(&doc.id).await? {
                        inner.drop_epoch(&doc, &epoch.id).await?;
                    }
                    doc.lock().epoch = None;
                    Ok(())
                }
                .await;
                let _ = tell.send(result);
            }
        };
        inner.enqueue(&doc, job);
        outcome.await.unwrap_or(Ok(()))
    }

    /// Close every socket and wait until every document has settled; epochs stay in the store.
    pub async fn close(&self) {
        let inner = self.inner.clone();
        inner.closing.store(true, Ordering::SeqCst);
        let docs: Vec<Arc<Doc>> = lock(&inner.docs).values().cloned().collect();
        let mut settled = Vec::new();
        for doc in docs {
            doc.lock().cancel_idle();
            let (tell, done) = oneshot::channel::<()>();
            let job = {
                let inner = inner.clone();
                let doc = doc.clone();
                async move {
                    let conns: Vec<Arc<ConnCore>> = doc
                        .lock()
                        .conns
                        .values()
                        .map(|conn| conn.core.clone())
                        .collect();
                    for core in conns {
                        core.socket.close(1001, "server closing");
                        inner.remove(&doc, &core).await;
                    }
                    let _ = tell.send(());
                }
            };
            inner.enqueue(&doc, job);
            settled.push(done);
        }
        for done in settled {
            let _ = done.await;
        }
    }

    /// Resolves once no document has queued work. Tests step the server with it.
    pub async fn idle(&self) {
        loop {
            let settled = self.inner.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            if *lock(&self.inner.busy) == 0 {
                return;
            }
            settled.await;
        }
    }
}

impl<S: CollabStore> Connection<S> {
    /// A frame from the socket, in arrival order. Size limits are checked
    /// before the frame is queued, so a socket cannot make the server hold
    /// what it will refuse.
    pub fn on_message(&self, frame: Incoming) {
        let Some(doc) = &self.doc else {
            return;
        };
        let inner = &self.inner;
        let core = &self.core;
        let too_large = match &frame {
            Incoming::Binary(bytes) => bytes.len() > inner.limits.max_base_bytes,
            Incoming::Text(text) => !within_bytes(text, inner.limits.max_change_bytes),
        };
        let mut st = doc.lock();
        let Some(conn) = st.conns.get_mut(&core.id) else {
            return;
        };
        if conn.refused {
            return;
        }
        if too_large {
            conn.refused = true;
            let job = {
                let (inner, doc, core) = (inner.clone(), doc.clone(), core.clone());
                async move {
                    inner
                        .reject(&doc, &core, ErrorCode::TooLarge, None, None)
                        .await;
                    Ok(())
                }
            };
            inner.enqueue_work(doc, Some(core.clone()), job);
            return;
        }
        // Only a bounded selection may bypass the inbox. Queued edits keep their wire form.
        if let Incoming::Text(text) = &frame
            && within_bytes(text, MAX_PRESENCE_BYTES)
            && (text.contains("presence") || text.contains("\\u"))
            && let Ok(ClientFrame::Presence(presence)) = parse_client_text(text)
        {
            inner.receive_presence(doc, &mut st, core, presence);
            return;
        }
        let Some(conn) = st.conns.get_mut(&core.id) else {
            return;
        };
        // A string's length bounds its memory to within a factor of two
        let counted = match &frame {
            Incoming::Text(text) => utf16_len(text),
            Incoming::Binary(bytes) if conn.sent_binary => bytes.len(),
            Incoming::Binary(_) => 0,
        };
        if matches!(frame, Incoming::Binary(_)) {
            conn.sent_binary = true;
        }
        if conn.inbox >= inner.limits.max_queued_frames
            || conn.inbox_bytes + counted > inner.limits.max_queued_bytes
        {
            conn.refused = true;
            core.socket.close(1008, "too many frames");
            let job = {
                let (inner, doc, core) = (inner.clone(), doc.clone(), core.clone());
                async move {
                    inner.remove(&doc, &core).await;
                    Ok(())
                }
            };
            inner.enqueue_work(doc, Some(core.clone()), job);
            return;
        }
        conn.inbox += 1;
        conn.inbox_bytes += counted;
        let job = {
            let (inner, doc, core) = (inner.clone(), doc.clone(), core.clone());
            async move {
                if let Some(conn) = doc.lock().conns.get_mut(&core.id) {
                    conn.inbox -= 1;
                    conn.inbox_bytes -= counted;
                }
                inner.on_frame(&doc, &core, frame).await
            }
        };
        inner.enqueue_work(doc, Some(core.clone()), job);
    }

    /// The socket closed, whoever closed it. Calling it again does nothing more.
    pub fn on_close(&self) {
        let Some(doc) = &self.doc else {
            return;
        };
        let job = {
            let (inner, doc, core) = (self.inner.clone(), doc.clone(), self.core.clone());
            async move {
                inner.remove(&doc, &core).await;
                Ok(())
            }
        };
        self.inner.enqueue_work(doc, Some(self.core.clone()), job);
    }
}

impl<S: CollabStore> Inner<S> {
    fn doc_for(&self, id: &str) -> Arc<Doc> {
        lock(&self.docs)
            .entry(id.to_owned())
            .or_insert_with(|| Arc::new(Doc::new(id)))
            .clone()
    }

    /// Run `job` after everything queued for `doc`.
    fn enqueue(self: &Arc<Self>, doc: &Arc<Doc>, job: impl Future<Output = ()> + Send + 'static) {
        let mut queue = lock(&doc.queue);
        queue.jobs.push_back(Box::pin(job));
        queue.queued += 1;
        *lock(&self.busy) += 1;
        if queue.running {
            return;
        }
        queue.running = true;
        drop(queue);
        self.runtime.spawn(self.clone().drain(doc.clone()));
    }

    /// Run `work`; when it fails or panics, close `conn` so its client reconnects and resumes.
    fn enqueue_work(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        conn: Option<Arc<ConnCore>>,
        work: impl Future<Output = Result<(), Failure>> + Send + 'static,
    ) {
        let job = {
            let (inner, doc, conn) = (self.clone(), doc.clone(), conn.clone());
            async move {
                let outcome = AssertUnwindSafe(work).catch_unwind().await;
                if !matches!(outcome, Ok(Ok(())))
                    && let Some(conn) = conn
                {
                    let _ = AssertUnwindSafe(inner.abort(&doc, &conn))
                        .catch_unwind()
                        .await;
                }
            }
        };
        self.enqueue(doc, job);
    }

    async fn drain(self: Arc<Self>, doc: Arc<Doc>) {
        loop {
            let job = {
                let mut queue = lock(&doc.queue);
                match queue.jobs.pop_front() {
                    Some(job) => job,
                    None => {
                        queue.running = false;
                        return;
                    }
                }
            };
            let _ = AssertUnwindSafe(job).catch_unwind().await;
            self.finished(&doc);
        }
    }

    fn finished(&self, doc: &Arc<Doc>) {
        {
            let mut docs = lock(&self.docs);
            let st = doc.lock();
            let mut queue = lock(&doc.queue);
            queue.queued -= 1;
            // A document whose epoch this process knows stays, so client ids stay bound to users
            let forgettable = st.conns.is_empty() && st.idle.is_none() && st.epoch.is_none();
            if queue.queued == 0
                && forgettable
                && docs
                    .get(&doc.id)
                    .is_some_and(|known| Arc::ptr_eq(known, doc))
            {
                docs.remove(&doc.id);
            }
        }
        let mut busy = lock(&self.busy);
        *busy -= 1;
        if *busy == 0 {
            self.settled.notify_waiters();
        }
    }

    fn receive_presence(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        st: &mut DocState,
        core: &Arc<ConnCore>,
        frame: Presence,
    ) {
        let Some(conn) = st.conns.get_mut(&core.id) else {
            return;
        };
        if conn.stage != Stage::Live || !conn.presence_negotiated() || frame.v != conn.sent {
            return;
        }
        if encode_presence(&frame).is_none() {
            return;
        }
        let client = conn.client.clone().unwrap_or_default();
        conn.presence = Some(Relay {
            v: frame.v,
            cleared: frame.at == Json::Null,
            frame: TextFrame::from(server_frame::presence(frame.v, &frame.at, &client)),
        });
        if conn.presence_scheduled {
            return;
        }
        conn.presence_scheduled = true;
        let now = Instant::now();
        match conn.next_presence_at.filter(|at| *at > now) {
            Some(at) => {
                let (inner, doc, core) = (self.clone(), doc.clone(), core.clone());
                conn.presence_timer = Some(self.runtime.spawn(async move {
                    tokio::time::sleep_until(at).await;
                    inner.flush_presence(&doc, &core);
                }));
            }
            None => self.flush_presence(doc, core),
        }
    }

    fn flush_presence(self: &Arc<Self>, doc: &Arc<Doc>, core: &Arc<ConnCore>) {
        let job = {
            let (doc, core) = (doc.clone(), core.clone());
            async move {
                let mut st = doc.lock();
                let Some(conn) = st.conns.get_mut(&core.id) else {
                    return Ok(());
                };
                conn.presence_scheduled = false;
                if conn.stage != Stage::Live || conn.refused {
                    return Ok(());
                }
                let Some(latest) = &conn.presence else {
                    return Ok(());
                };
                if latest.v != conn.sent {
                    return Ok(());
                }
                let frame = latest.frame.clone();
                conn.next_presence_at =
                    Some(Instant::now() + Duration::from_millis(PRESENCE_INTERVAL_MS));
                st.broadcast(&frame, Some(core.id), true);
                Ok(())
            }
        };
        self.enqueue_work(doc, Some(core.clone()), job);
    }

    async fn drop_epoch(&self, doc: &Doc, epoch_id: &str) -> Result<(), Failure> {
        self.store.drop_epoch(&doc.id, epoch_id).await?;
        let mut st = doc.lock();
        if st.epoch.as_ref().is_some_and(|epoch| epoch.id == epoch_id) {
            st.epoch = None;
        }
        Ok(())
    }

    /// started when the last socket leaves; any accepted socket cancels it
    fn arm_idle(self: &Arc<Self>, doc: &Arc<Doc>, st: &mut DocState) {
        if self.closing.load(Ordering::SeqCst) || st.idle.is_some() {
            return;
        }
        let Some(idle) = self.limits.idle_epoch else {
            return;
        };
        st.idle_generation += 1;
        let generation = st.idle_generation;
        let (inner, timer_doc) = (self.clone(), doc.clone());
        let timer = self.runtime.spawn(async move {
            tokio::time::sleep(idle.min(MAX_TIMER)).await;
            let doc = timer_doc;
            let mut st = doc.lock();
            if !st
                .idle
                .as_ref()
                .is_some_and(|(current, _)| *current == generation)
            {
                return;
            }
            st.idle = None;
            let job = {
                let (inner, doc) = (inner.clone(), doc.clone());
                async move {
                    if !doc.lock().conns.is_empty() {
                        return Ok(());
                    }
                    if let Some(epoch) = inner.store.load(&doc.id).await?
                        && epoch.saved == epoch.head
                    {
                        inner.drop_epoch(&doc, &epoch.id).await?;
                    }
                    Ok(())
                }
            };
            inner.enqueue_work(&doc, None, job);
        });
        st.idle = Some((generation, timer));
    }

    async fn reject(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        code: ErrorCode,
        reason: Option<&str>,
        detail: Option<&str>,
    ) {
        doc.lock().send(core.id, server_frame::error(code, detail));
        core.socket.close(4000, reason.unwrap_or(code.as_str()));
        self.remove(doc, core).await;
    }

    async fn abort(self: &Arc<Self>, doc: &Arc<Doc>, core: &Arc<ConnCore>) {
        if !doc.lock().conns.contains_key(&core.id) {
            return;
        }
        core.socket.close(1011, "internal error");
        self.remove(doc, core).await;
    }

    /// Work for one socket inside a loop over several: when the store fails,
    /// only that socket is closed and the loop goes on with the others.
    async fn for_socket(self: &Arc<Self>, doc: &Arc<Doc>, core: &Arc<ConnCore>, work: Work<'_>) {
        if work.await.is_err() {
            self.abort(doc, core).await;
        }
    }

    fn remove<'a>(self: &'a Arc<Self>, doc: &'a Arc<Doc>, core: &'a Arc<ConnCore>) -> Done<'a> {
        Box::pin(async move {
            let seeder = {
                let mut st = doc.lock();
                let Some(mut conn) = st.conns.remove(&core.id) else {
                    return;
                };
                conn.stop_presence_timer();
                st.waiting.retain(|id| *id != core.id);
                if conn.stage == Stage::Live {
                    if conn.presence_negotiated() {
                        let client = conn.client.clone().unwrap_or_default();
                        let frame =
                            TextFrame::from(server_frame::presence_cleared(&client, conn.sent));
                        st.broadcast(&frame, None, true);
                    }
                    st.broadcast_peers(None);
                }
                let seeder = st.seeder == Some(core.id);
                if seeder {
                    st.end_seeding();
                }
                seeder
            };
            if seeder {
                self.answer_waiting(doc).await;
            }
            let mut st = doc.lock();
            if st.conns.is_empty() {
                self.arm_idle(doc, &mut st);
            }
        })
    }

    /// answer every waiting hello again, in order: the epoch now exists, or the next editor seeds
    async fn answer_waiting(self: &Arc<Self>, doc: &Arc<Doc>) {
        let waiting = std::mem::take(&mut doc.lock().waiting);
        for id in waiting {
            let core = {
                let st = doc.lock();
                match st.conns.get(&id) {
                    Some(conn) if conn.stage == Stage::Waiting => conn.core.clone(),
                    _ => continue,
                }
            };
            self.for_socket(doc, &core, self.answer_hello(doc, &core))
                .await;
        }
    }

    fn answer_hello<'a>(
        self: &'a Arc<Self>,
        doc: &'a Arc<Doc>,
        core: &'a Arc<ConnCore>,
    ) -> Work<'a> {
        Box::pin(async move {
            let Some(hello) = doc
                .lock()
                .conns
                .get(&core.id)
                .and_then(|conn| conn.hello.clone())
            else {
                return Ok(());
            };
            if hello
                .resume
                .as_ref()
                .is_some_and(|resume| resume.client.starts_with("history:"))
            {
                self.reject(doc, core, ErrorCode::Forbidden, None, None)
                    .await;
                return Ok(());
            }
            let epoch = self.store.load(&doc.id).await?;
            let decision = {
                let mut st = doc.lock();
                let seeding = st.seeder.is_some();
                let issued = match &epoch {
                    Some(epoch) => {
                        let known = st.epoch_state(epoch);
                        hello
                            .resume
                            .as_ref()
                            .and_then(|resume| known.clients.get(&resume.client).cloned())
                    }
                    None => None,
                };
                let principal = &core.principal;
                decide_hello(
                    epoch.as_ref(),
                    &hello,
                    &HelloContext {
                        seeding,
                        owner: issued.as_ref().map(|(user, _)| user.as_str()),
                        user: &principal.user_id,
                        can_edit: principal.can_edit,
                        current_hash: principal.file_hash.as_deref(),
                        welcomed: issued.as_ref().map(|(_, attempt)| *attempt),
                    },
                )
            };
            match decision {
                HelloDecision::NeedBase => {
                    let mut st = doc.lock();
                    let Some(conn) = st.conns.get_mut(&core.id) else {
                        return Ok(());
                    };
                    conn.stage = Stage::Seeding;
                    st.seeder = Some(core.id);
                    let (inner, timer_doc, timer_core) = (self.clone(), doc.clone(), core.clone());
                    let delay = timer_delay(self.limits.seed_timeout);
                    st.seed_timer = Some(self.runtime.spawn(async move {
                        tokio::time::sleep(delay).await;
                        let job = {
                            let (inner, doc, core) = (inner.clone(), timer_doc.clone(), timer_core);
                            async move {
                                if doc.lock().seeder != Some(core.id) {
                                    return Ok(());
                                }
                                core.socket.close(4000, "no base");
                                inner.remove(&doc, &core).await;
                                Ok(())
                            }
                        };
                        inner.enqueue_work(&timer_doc, None, job);
                    }));
                    st.send(core.id, server_frame::need_base());
                }
                HelloDecision::Wait => {
                    let mut st = doc.lock();
                    if let Some(conn) = st.conns.get_mut(&core.id) {
                        conn.stage = Stage::Waiting;
                        st.waiting.push(core.id);
                    }
                }
                HelloDecision::Reject(code) => self.reject(doc, core, code, None, None).await,
                HelloDecision::Welcome(welcome) => self.welcome(doc, core, welcome).await?,
            }
            Ok(())
        })
    }

    async fn welcome(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        welcome: Welcome,
    ) -> Result<(), Failure> {
        let Welcome {
            epoch,
            client,
            attempt,
            start,
            send_base,
        } = welcome;
        let client = client.unwrap_or_else(jscompat::random_uuid);
        // The fence in decide_hello let only a newer attempt through, so any other socket of this
        // client belongs to a connection the client gave up
        let superseded: Vec<Arc<ConnCore>> = {
            let mut st = doc.lock();
            st.epoch_state(&epoch);
            st.conns
                .values()
                .filter(|conn| {
                    conn.stage == Stage::Live && conn.client.as_deref() == Some(client.as_str())
                })
                .map(|conn| conn.core.clone())
                .collect()
        };
        for other in superseded {
            self.reject(doc, &other, ErrorCode::Superseded, None, None)
                .await;
        }
        if let Some(state) = doc
            .lock()
            .epoch
            .as_mut()
            .filter(|state| state.id == epoch.id)
        {
            state
                .clients
                .insert(client.clone(), (core.principal.user_id.clone(), attempt));
        }
        if send_base {
            let base = self.store.read_base(&doc.id, &epoch.id).await?;
            let st = doc.lock();
            st.send(core.id, server_frame::base(base.len()));
            st.send(core.id, Outgoing::Binary(base));
        }
        let presence = {
            let mut st = doc.lock();
            let saved = st
                .epoch
                .as_ref()
                .filter(|state| state.id == epoch.id)
                .map_or(epoch.saved, |state| state.saved);
            let Some(conn) = st.conns.get_mut(&core.id) else {
                return Ok(());
            };
            conn.stage = Stage::Live;
            conn.client = Some(client.clone());
            conn.epoch = Some(epoch.id.clone());
            conn.sent = start;
            let presence = conn.presence_negotiated();
            let peers = st.peers();
            st.send(
                core.id,
                server_frame::welcome(&server_frame::Welcome {
                    epoch: &epoch.id,
                    client: &client,
                    name: &core.principal.name,
                    start,
                    head: epoch.head,
                    saved,
                    can_edit: core.principal.can_edit,
                    peers: &peers,
                    presence,
                }),
            );
            presence
        };
        self.catch_up(doc, core, epoch.head).await?;
        let st = doc.lock();
        if presence && let Some(conn) = st.conns.get(&core.id) {
            for other in st.conns.values() {
                if other.stage != Stage::Live || other.core.id == core.id {
                    continue;
                }
                if let Some(latest) = &other.presence
                    && !latest.cleared
                    && latest.v == conn.sent
                {
                    conn.core.socket.send(Outgoing::Text(latest.frame.clone()));
                }
            }
        }
        st.broadcast_peers(Some(core.id));
        Ok(())
    }

    /// send `core` every change after the ones it has, up to `to`, in pages
    async fn catch_up(&self, doc: &Doc, core: &ConnCore, to: u64) -> Result<(), Failure> {
        loop {
            let (epoch, sent) = {
                let st = doc.lock();
                let Some(conn) = st.conns.get(&core.id) else {
                    return Ok(());
                };
                if conn.stage != Stage::Live || conn.sent >= to {
                    return Ok(());
                }
                (conn.epoch.clone().unwrap_or_default(), conn.sent)
            };
            let page = self
                .store
                .read(
                    &doc.id,
                    &epoch,
                    sent,
                    self.limits.catch_up_page.min(to - sent),
                )
                .await?;
            if page.is_empty() {
                return Err("the log is shorter than its head".into());
            }
            let mut st = doc.lock();
            for change in page {
                let Some(conn) = st.conns.get_mut(&core.id) else {
                    return Ok(());
                };
                if change.v != conn.sent + 1 {
                    return Err("the log has a gap".into());
                }
                conn.sent = change.v;
                conn.core.socket.send(server_frame::change(&change).into());
            }
        }
    }

    async fn on_base(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        bytes: Vec<u8>,
    ) -> Result<(), Failure> {
        let hello = {
            let st = doc.lock();
            match st.conns.get(&core.id) {
                Some(conn) if conn.stage == Stage::Seeding => conn.hello.clone(),
                _ => None,
            }
        };
        let Some(hello) = hello else {
            self.reject(doc, core, ErrorCode::BadFrame, None, None)
                .await;
            return Ok(());
        };
        if sha256_hex(&bytes) != hello.file_hash {
            self.reject(doc, core, ErrorCode::BadFrame, None, None)
                .await;
            return Ok(());
        }
        let epoch = NewEpoch {
            id: jscompat::random_uuid(),
            format: hello.format,
            base_hash: hello.file_hash,
            base: bytes::Bytes::from(bytes),
        };
        self.store.create(&doc.id, epoch).await?;
        doc.lock().end_seeding();
        self.for_socket(doc, core, self.answer_hello(doc, core))
            .await;
        self.answer_waiting(doc).await;
        Ok(())
    }

    async fn on_submit(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        submit: Submit,
    ) -> Result<(), Failure> {
        let (seq, base) = (submit.seq, submit.base);
        let (decision, epoch_id) = {
            let st = doc.lock();
            let Some(conn) = st.conns.get(&core.id) else {
                return Ok(());
            };
            let client = if conn.stage == Stage::Live {
                conn.client.as_deref()
            } else {
                None
            };
            let sender = Sender {
                client,
                can_edit: core.principal.can_edit,
                author: &core.principal.user_id,
            };
            (
                decide_submit(&sender, submit),
                conn.epoch.clone().unwrap_or_default(),
            )
        };
        let change = match decision {
            SubmitDecision::Reject(code) => {
                self.reject(doc, core, code, None, None).await;
                return Ok(());
            }
            SubmitDecision::Append(change) => change,
        };
        let Ok(result) = self.store.append(&doc.id, &epoch_id, &change).await else {
            // Appended or not, the client finds out when it resumes: a duplicate submit is acked
            self.abort(doc, core).await;
            return Ok(());
        };
        match result {
            AppendResult::Appended { v } => {
                let change = Change {
                    v,
                    client: change.client,
                    seq: change.seq,
                    author: change.author,
                    ops: change.ops,
                };
                let acked = Box::pin(async {
                    let sent = doc.lock().conns.get(&core.id).map_or(0, |conn| conn.sent);
                    if sent < v - 1 {
                        self.catch_up(doc, core, v - 1).await?;
                    }
                    let mut st = doc.lock();
                    st.send(core.id, server_frame::ack(v, seq));
                    if let Some(conn) = st.conns.get_mut(&core.id) {
                        conn.sent = v;
                    }
                    Ok(())
                });
                self.for_socket(doc, core, acked).await;
                let frame = TextFrame::from(server_frame::change(&change));
                let others: Vec<u64> = doc
                    .lock()
                    .live()
                    .into_iter()
                    .filter(|id| *id != core.id)
                    .collect();
                for id in others {
                    let behind = {
                        let mut st = doc.lock();
                        let Some(other) = st.conns.get_mut(&id) else {
                            continue;
                        };
                        if other.sent == v - 1 {
                            other.core.socket.send(Outgoing::Text(frame.clone()));
                            other.sent = v;
                            None
                        } else {
                            Some(other.core.clone())
                        }
                    };
                    if let Some(other) = behind {
                        let work = Box::pin(self.catch_up(doc, &other, v));
                        self.for_socket(doc, &other, work).await;
                    }
                }
            }
            AppendResult::Duplicate { v } => doc.lock().send(core.id, server_frame::ack(v, seq)),
            AppendResult::Stale { head } => {
                self.catch_up(doc, core, head).await?;
                doc.lock()
                    .send(core.id, server_frame::stale(seq, base, head));
            }
            AppendResult::Gone => self.reject(doc, core, ErrorCode::Reset, None, None).await,
        }
        Ok(())
    }

    async fn on_fingerprint(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        v: u64,
        fp: String,
    ) -> Result<(), Failure> {
        let known = {
            let st = doc.lock();
            match st.conns.get(&core.id) {
                Some(conn) if conn.stage == Stage::Live && v <= conn.sent && st.epoch.is_some() => {
                    conn.client.clone()
                }
                _ => None,
            }
        };
        let Some(client) = known else {
            self.reject(doc, core, ErrorCode::BadFrame, None, None)
                .await;
            return Ok(());
        };
        let diverged = {
            let mut st = doc.lock();
            // A view-only editor cannot be fixed by its user, and must not end everyone's epoch
            if !core.principal.can_edit {
                return Ok(());
            }
            let Some(epoch) = st.epoch.as_mut() else {
                return Ok(());
            };
            let fingerprints = &mut epoch.fingerprints;
            let at = match fingerprints.iter().position(|(version, _)| *version == v) {
                Some(at) => at,
                None => {
                    fingerprints.push((v, Vec::new()));
                    if fingerprints.len() > FINGERPRINTS_KEPT {
                        fingerprints.remove(0);
                    }
                    fingerprints.len() - 1
                }
            };
            let reports = &mut fingerprints[at].1;
            // A client's later report at one version replaces its earlier one
            match reports.iter_mut().find(|(reporter, _)| *reporter == client) {
                Some(report) => report.1 = fp.clone(),
                None => reports.push((client, fp.clone())),
            }
            if reports.iter().all(|(_, other)| *other == fp) {
                return Ok(());
            }
            // No file of this epoch can be trusted any more: its sockets go now, and with the last
            // of them the epoch, saved or not; the next opener starts from the host's stored file
            let live = st.live();
            st.evict(&live, &server_frame::diverged(v), "diverged");
            st.epoch.as_ref().map(|epoch| epoch.id.clone())
        };
        if let Some(epoch_id) = diverged {
            self.drop_epoch(doc, &epoch_id).await?;
        }
        Ok(())
    }

    async fn on_saved(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        v: u64,
    ) -> Result<(), Failure> {
        let known = {
            let st = doc.lock();
            match st.conns.get(&core.id) {
                Some(conn) if conn.stage == Stage::Live && v <= conn.sent => conn.epoch.clone(),
                _ => None,
            }
        };
        let Some(epoch_id) = known else {
            self.reject(doc, core, ErrorCode::BadFrame, None, None)
                .await;
            return Ok(());
        };
        // Only an editor's host may declare the log stored: it lets the epoch end
        if !core.principal.can_edit {
            self.reject(doc, core, ErrorCode::Forbidden, None, None)
                .await;
            return Ok(());
        }
        let saved = self.store.mark_saved(&doc.id, &epoch_id, v).await?;
        let mut st = doc.lock();
        if let Some(epoch) = st.epoch.as_mut()
            && saved > epoch.saved
        {
            epoch.saved = saved;
            st.broadcast(&TextFrame::from(server_frame::saved(saved)), None, false);
        }
        Ok(())
    }

    async fn on_frame(
        self: &Arc<Self>,
        doc: &Arc<Doc>,
        core: &Arc<ConnCore>,
        raw: Incoming,
    ) -> Result<(), Failure> {
        match doc.lock().conns.get(&core.id) {
            Some(conn) if !conn.refused => {}
            _ => return Ok(()),
        }
        let Ok(frame) = parse_client_frame(raw) else {
            self.reject(doc, core, ErrorCode::BadFrame, None, None)
                .await;
            return Ok(());
        };
        match frame {
            // In-budget presence bypasses the inbox, so this frame exceeded its wire limit
            ClientFrame::Presence(_) => {
                self.reject(doc, core, ErrorCode::BadFrame, None, None)
                    .await
            }
            ClientFrame::Hello(hello) => {
                let fresh = {
                    let mut st = doc.lock();
                    match st.conns.get_mut(&core.id) {
                        Some(conn) if conn.stage == Stage::New => {
                            conn.hello = Some(hello);
                            true
                        }
                        _ => false,
                    }
                };
                if fresh {
                    self.answer_hello(doc, core).await?;
                } else {
                    self.reject(doc, core, ErrorCode::BadFrame, None, None)
                        .await;
                }
            }
            ClientFrame::Bytes(bytes) => self.on_base(doc, core, bytes).await?,
            ClientFrame::Submit(submit) => self.on_submit(doc, core, submit).await?,
            ClientFrame::Fingerprint { v, fp } => self.on_fingerprint(doc, core, v, fp).await?,
            ClientFrame::Saved { v } => self.on_saved(doc, core, v).await?,
        }
        Ok(())
    }
}
