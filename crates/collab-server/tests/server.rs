//! The scenarios of `packages/collab/tests/server.test.ts`, against the Rust
//! server. Each test runs on a paused clock: time moves only when a test
//! advances it, as the JavaScript tests fire their virtual clock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use collab_server::store::StoreError;
use collab_server::store_contract::same_json;
use collab_server::{
    AppendRequest, AppendResult, Change, CollabServer, CollabStore, Connection, Created, EpochHead,
    Incoming, Json, Limits, MemoryStore, NewEpoch, Outgoing, Principal, ServerSocket,
};
use sha2::{Digest, Sha256};

const BASE: &[u8] = b"base file";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Default)]
struct FakeSocket {
    sent: Mutex<Vec<Outgoing>>,
    closed: Mutex<Option<(u16, String)>>,
}

impl ServerSocket for FakeSocket {
    fn send(&self, frame: Outgoing) {
        self.sent.lock().unwrap().push(frame);
    }
    fn close(&self, code: u16, reason: &str) {
        self.closed
            .lock()
            .unwrap()
            .get_or_insert((code, reason.to_owned()));
    }
}

struct Client<S: CollabStore> {
    socket: Arc<FakeSocket>,
    conn: Connection<S>,
}

impl<S: CollabStore> Client<S> {
    fn receive(&self, frame: &str) {
        self.conn.on_message(Incoming::Text(frame.to_owned()));
    }
    fn receive_bytes(&self, bytes: &[u8]) {
        self.conn.on_message(Incoming::Binary(bytes.to_vec()));
    }
    fn hang_up(&self) {
        self.conn.on_close();
    }
    fn closed(&self) -> bool {
        self.socket.closed.lock().unwrap().is_some()
    }
    fn texts(&self) -> Vec<String> {
        self.socket
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|frame| match frame {
                Outgoing::Text(text) => Some(text.as_str().to_owned()),
                Outgoing::Binary(_) => None,
            })
            .collect()
    }
    fn frames(&self) -> Vec<Json> {
        self.texts()
            .iter()
            .map(|text| Json::parse(text).unwrap())
            .collect()
    }
    fn of(&self, kind: &str) -> Vec<Json> {
        self.frames()
            .into_iter()
            .filter(|frame| frame.get("t") == Some(&Json::from(kind)))
            .collect()
    }
    fn presences(&self) -> Vec<Json> {
        self.of("presence")
    }
    fn last(&self) -> Json {
        self.frames().pop().unwrap_or(Json::Null)
    }
    /// the client and epoch this socket was welcomed with
    fn welcomed(&self) -> (String, String) {
        let welcome = self.of("welcome").pop().expect("not welcomed");
        let text = |key| match welcome.get(key) {
            Some(Json::String(s)) => s.as_str().unwrap().to_owned(),
            _ => panic!("no {key}"),
        };
        (text("client"), text("epoch"))
    }
}

fn j(text: &str) -> Json {
    Json::parse(text).unwrap()
}

#[track_caller]
fn same(actual: &[Json], expected: &[&str]) {
    let expected: Vec<Json> = expected.iter().map(|text| j(text)).collect();
    assert!(
        actual.len() == expected.len()
            && actual.iter().zip(&expected).all(|(a, b)| same_json(a, b)),
        "expected {:?}\n     got {:?}",
        expected
            .iter()
            .map(Json::to_json_string)
            .collect::<Vec<_>>(),
        actual.iter().map(Json::to_json_string).collect::<Vec<_>>(),
    );
}

#[track_caller]
fn same_one(actual: &Json, expected: &str) {
    same(std::slice::from_ref(actual), &[expected]);
}

fn principal(user: &str, can_edit: bool) -> Principal {
    Principal {
        document_id: "doc".into(),
        user_id: user.into(),
        name: user.into(),
        can_edit,
        file_hash: None,
    }
}

struct Setup<S: CollabStore> {
    server: CollabServer<S>,
    hello: String,
}

fn hello_text(extra: &str) -> String {
    format!(
        r#"{{"t":"hello","p":1,"format":{{"name":"toy","schema":1}},"fileHash":"{}"{extra}}}"#,
        sha256(BASE)
    )
}

impl<S: CollabStore> Setup<S> {
    fn new(limits: Limits, store: S) -> Self {
        Setup {
            server: CollabServer::new(store, limits),
            hello: hello_text(""),
        }
    }

    fn connect(&self, principal: Principal) -> Client<S> {
        let socket = Arc::new(FakeSocket::default());
        let conn = self.server.accept(socket.clone(), principal);
        Client { socket, conn }
    }

    async fn idle(&self) {
        // timers that came due run, then their queued work
        for _ in 0..3 {
            tokio::task::yield_now().await;
            self.server.idle().await;
        }
    }

    async fn open(&self, user: &str, can_edit: bool, document: &str, presence: bool) -> Client<S> {
        let client = self.connect(Principal {
            document_id: document.into(),
            ..principal(user, can_edit)
        });
        client.receive(&hello_text(if presence {
            r#","presence":true"#
        } else {
            ""
        }));
        self.idle().await;
        if client.last().get("t") == Some(&Json::from("need_base")) {
            client.receive_bytes(BASE);
            self.idle().await;
        }
        client
    }

    async fn editor(&self, user: &str) -> Client<S> {
        self.open(user, true, "doc", true).await
    }

    fn resume(&self, client: &str, epoch: &str, v: u64, attempt: u64, presence: bool) -> String {
        hello_text(&format!(
            r#"{},"resume":{{"epoch":"{epoch}","client":"{client}","v":{v},"attempt":{attempt}}}"#,
            if presence { r#","presence":true"# } else { "" }
        ))
    }
}

fn setup() -> Setup<MemoryStore> {
    Setup::new(Limits::default(), MemoryStore::new())
}

fn setup_with(limits: Limits) -> Setup<MemoryStore> {
    Setup::new(limits, MemoryStore::new())
}

async fn advance(ms: u64) {
    tokio::time::advance(Duration::from_millis(ms)).await;
}

fn submit(seq: u64, base: u64, ops: &str) -> String {
    format!(r#"{{"t":"submit","seq":{seq},"base":{base},"ops":{ops}}}"#)
}

#[tokio::test(start_paused = true)]
async fn answers_a_malformed_frame_and_a_frame_before_hello_with_bad_frame_and_closes() {
    let s = setup();
    for frame in ["not json", &submit(1, 0, "[]"), r#"{"t":"hello","p":2}"#] {
        let socket = s.connect(principal("a", true));
        socket.receive(frame);
        s.idle().await;
        same(&socket.frames(), &[r#"{"t":"error","code":"bad_frame"}"#]);
        assert!(socket.closed());
    }
}

#[tokio::test(start_paused = true)]
async fn refuses_a_base_whose_hash_is_not_the_announced_one() {
    let s = setup();
    let socket = s.connect(principal("a", true));
    socket.receive(&s.hello);
    s.idle().await;
    socket.receive_bytes(b"other bytes");
    s.idle().await;
    same(
        &socket.frames(),
        &[
            r#"{"t":"need_base"}"#,
            r#"{"t":"error","code":"bad_frame"}"#,
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn answers_too_large_for_a_base_past_its_limit() {
    let s = setup_with(Limits {
        max_base_bytes: 4,
        ..Limits::default()
    });
    let seeder = s.connect(principal("a", true));
    seeder.receive(&s.hello);
    s.idle().await;
    seeder.receive_bytes(BASE);
    s.idle().await;
    same(
        &seeder.frames(),
        &[
            r#"{"t":"need_base"}"#,
            r#"{"t":"error","code":"too_large"}"#,
        ],
    );
    assert!(seeder.closed());
}

#[tokio::test(start_paused = true)]
async fn answers_too_large_for_a_text_frame_past_its_limit() {
    let s = setup_with(Limits {
        max_change_bytes: 100,
        ..Limits::default()
    });
    let socket = s.editor("a").await;
    socket.receive(&submit(1, 0, &format!("[\"{}\"]", "x".repeat(100))));
    s.idle().await;
    same_one(&socket.last(), r#"{"t":"error","code":"too_large"}"#);
    assert!(socket.closed());
}

#[tokio::test(start_paused = true)]
async fn forbids_a_submit_from_a_principal_that_cannot_edit_and_leaves_the_log_alone() {
    let s = setup();
    let editor = s.editor("editor").await;
    let viewer = s.open("viewer", false, "doc", true).await;
    assert_eq!(
        viewer.of("welcome")[0].get("canEdit"),
        Some(&Json::Bool(false))
    );
    viewer.receive(&submit(1, 0, "[1]"));
    s.idle().await;
    same_one(&viewer.last(), r#"{"t":"error","code":"forbidden"}"#);
    assert!(editor.of("change").is_empty());
}

#[tokio::test(start_paused = true)]
async fn sends_a_joiner_every_change_after_its_start_in_order_across_catch_up_pages() {
    let s = setup_with(Limits {
        catch_up_page: 2,
        ..Limits::default()
    });
    let writer = s.editor("writer").await;
    for seq in 1..=5 {
        writer.receive(&submit(seq, seq - 1, &format!("[{seq}]")));
        s.idle().await;
    }
    let acks: Vec<Json> = writer
        .of("ack")
        .iter()
        .map(|f| f.get("v").unwrap().clone())
        .collect();
    same(&acks, &["1", "2", "3", "4", "5"]);

    let reader = s.editor("reader").await;
    let welcome = &reader.of("welcome")[0];
    assert_eq!(
        (welcome.get("start"), welcome.get("head")),
        (Some(&j("0")), Some(&j("5")))
    );
    let changes = reader.of("change");
    let ops: Vec<Json> = changes
        .iter()
        .map(|f| f.get("ops").unwrap().clone())
        .collect();
    same(&ops, &["[1]", "[2]", "[3]", "[4]", "[5]"]);
}

#[tokio::test(start_paused = true)]
async fn acks_a_submit_already_in_the_log_and_answers_a_stale_base_with_stale() {
    let s = setup();
    let a = s.editor("a").await;
    let b = s.editor("b").await;
    a.receive(&submit(1, 0, r#"["first"]"#));
    s.idle().await;
    a.receive(&submit(1, 0, r#"["first"]"#));
    b.receive(&submit(1, 0, r#"["late"]"#));
    s.idle().await;
    same(
        &a.of("ack"),
        &[
            r#"{"t":"ack","v":1,"seq":1}"#,
            r#"{"t":"ack","v":1,"seq":1}"#,
        ],
    );
    let frames = b.frames();
    let tail = &frames[frames.len() - 2..];
    assert_eq!(tail[0].get("t"), Some(&j(r#""change""#)));
    assert_eq!(tail[0].get("ops"), Some(&j(r#"["first"]"#)));
    same_one(&tail[1], r#"{"t":"stale","seq":1,"base":0,"head":1}"#);
}

#[tokio::test(start_paused = true)]
async fn keeps_the_socket_with_the_highest_connection_attempt_whatever_the_order() {
    let s = setup();
    let first = s.editor("a").await;
    let (client, epoch) = first.welcomed();
    let resume = |attempt| s.resume(&client, &epoch, 0, attempt, false);

    // Accepted before the attempt it lost to, and its hello read after
    let third = s.connect(principal("a", true));
    let second = s.connect(principal("a", true));
    third.receive(&resume(3));
    s.idle().await;
    same_one(&first.last(), r#"{"t":"error","code":"superseded"}"#);
    second.receive(&resume(2));
    s.idle().await;
    same(&second.frames(), &[r#"{"t":"error","code":"superseded"}"#]);
    assert!(!third.closed());

    // A newer attempt takes over from the welcomed one
    let fourth = s.connect(principal("a", true));
    fourth.receive(&resume(4));
    s.idle().await;
    same_one(&third.last(), r#"{"t":"error","code":"superseded"}"#);
    assert_eq!(fourth.welcomed(), (client, epoch));
}

#[tokio::test(start_paused = true)]
async fn keeps_an_epoch_its_last_socket_left_until_it_idled_out_saved() {
    let s = setup();
    let socket = s.editor("a").await;
    let (client, epoch) = socket.welcomed();
    let resume = s.resume(&client, &epoch, 0, 2, false);
    socket.hang_up();
    s.idle().await;

    let back = s.connect(principal("a", true));
    back.receive(&resume);
    s.idle().await;
    assert_eq!(back.welcomed(), (client, epoch));
    back.hang_up();
    s.idle().await;

    advance(10 * 60 * 1000).await;
    s.idle().await;
    assert_eq!(s.server.store().load("doc").await.unwrap(), None);
    let late = s.connect(principal("a", true));
    late.receive(&resume);
    s.idle().await;
    same(&late.frames(), &[r#"{"t":"error","code":"reset"}"#]);
}

#[tokio::test(start_paused = true)]
async fn keeps_an_idle_epoch_with_unsaved_versions_however_long_it_waits() {
    let s = setup_with(Limits {
        idle_epoch: Some(Duration::from_secs(1)),
        ..Limits::default()
    });
    let socket = s.editor("a").await;
    socket.receive(&submit(1, 0, r#"["x"]"#));
    s.idle().await;
    socket.hang_up();
    s.idle().await;
    advance(60 * 60 * 1000).await;
    s.idle().await;
    let head = s.server.store().load("doc").await.unwrap().unwrap();
    assert_eq!((head.head, head.saved), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn ends_a_saved_epoch_after_its_saved_version_reached_the_head() {
    let s = setup_with(Limits {
        idle_epoch: Some(Duration::from_secs(1)),
        ..Limits::default()
    });
    let socket = s.editor("a").await;
    let watcher = s.editor("b").await;
    socket.receive(&submit(1, 0, r#"["x"]"#));
    socket.receive(r#"{"t":"saved","v":1}"#);
    s.idle().await;
    same_one(&watcher.last(), r#"{"t":"saved","v":1}"#);
    // a version past what the socket received is a bad frame
    watcher.receive(r#"{"t":"saved","v":2}"#);
    s.idle().await;
    same_one(&watcher.last(), r#"{"t":"error","code":"bad_frame"}"#);
    socket.hang_up();
    s.idle().await;
    advance(999).await;
    s.idle().await;
    assert!(s.server.store().load("doc").await.unwrap().is_some());
    advance(1).await;
    s.idle().await;
    assert_eq!(s.server.store().load("doc").await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn treats_a_resume_of_another_users_client_id_as_a_fresh_hello() {
    let s = setup();
    let owner = s.editor("owner").await;
    let (client, epoch) = owner.welcomed();
    let other = s.connect(principal("other", true));
    other.receive(&s.resume(&client, &epoch, 0, 2, false));
    s.idle().await;
    assert_ne!(other.welcomed().0, client);
    assert!(!owner.closed());
    assert!(owner.of("error").is_empty());
}

#[tokio::test(start_paused = true)]
async fn ends_a_document_on_reset() {
    let s = setup();
    let a = s.editor("a").await;
    a.receive(&submit(1, 0, r#"["x"]"#));
    s.idle().await;
    s.server.reset("doc").await.unwrap();
    same_one(&a.last(), r#"{"t":"error","code":"reset"}"#);
    assert!(a.closed());
    assert_eq!(s.server.store().load("doc").await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn closes_every_socket_on_close_keeps_the_epochs_and_turns_later_sockets_away() {
    let s = setup();
    let a = s.editor("a").await;
    let b = s.editor("b").await;
    s.server.close().await;
    assert!(a.closed() && b.closed());
    assert!(s.server.store().load("doc").await.unwrap().is_some());
    let late = s.connect(principal("c", true));
    assert!(late.closed());
}

#[tokio::test(start_paused = true)]
async fn relays_a_selection_to_negotiated_sockets_in_its_document_including_late_joiners() {
    let s = setup();
    let editor = s.editor("editor").await;
    let legacy = s.open("old editor", true, "doc", false).await;
    let elsewhere = s.open("elsewhere", true, "another", true).await;
    let viewer = s.open("viewer", false, "doc", true).await;
    let (client, epoch) = viewer.welcomed();
    let before = s.server.store().load("doc").await.unwrap();
    viewer.receive(r#"{"t":"presence","client":"spoof","v":0,"at":{"from":2,"to":4}}"#);
    s.idle().await;
    let mark = format!(r#"{{"t":"presence","client":"{client}","v":0,"at":{{"from":2,"to":4}}}}"#);
    same(&editor.presences(), &[&mark]);
    // the relayed text itself, key for key
    assert_eq!(
        editor
            .texts()
            .iter()
            .rev()
            .find(|t| t.contains("presence"))
            .unwrap(),
        &format!(r#"{{"t":"presence","v":0,"at":{{"from":2,"to":4}},"client":"{client}"}}"#)
    );
    let late = s.open("late", false, "doc", true).await;
    assert_eq!(late.frames()[0].get("presence"), Some(&Json::Bool(true)));
    same(&late.presences(), &[&mark]);
    assert!(
        s.open("late legacy", false, "doc", false)
            .await
            .presences()
            .is_empty()
    );
    assert_eq!(legacy.frames()[0].get("presence"), None);
    legacy.receive(r#"{"t":"presence","v":0,"at":"not negotiated"}"#);
    viewer.receive(r#"{"t":"presence","v":0,"at":null}"#);
    s.idle().await;
    advance(100).await;
    s.idle().await;
    let cleared = format!(r#"{{"t":"presence","client":"{client}","v":0,"at":null}}"#);
    same(&editor.presences(), &[&mark, &cleared]);
    assert!(s.editor("after clear").await.presences().is_empty());
    for socket in [&viewer, &legacy, &elsewhere] {
        assert!(socket.presences().is_empty());
    }
    assert_eq!(s.server.store().load("doc").await.unwrap(), before);
    assert!(
        s.server
            .store()
            .read("doc", &epoch, 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
    legacy.receive(&submit(1, 0, r#"["still editable"]"#));
    s.idle().await;
    same_one(&legacy.last(), r#"{"t":"ack","seq":1,"v":1}"#);
}

#[tokio::test(start_paused = true)]
async fn keeps_the_latest_motion_per_socket_for_each_100_ms_outside_the_edit_inbox() {
    let s = setup_with(Limits {
        max_queued_frames: 2,
        ..Limits::default()
    });
    let a = s.editor("a").await;
    let b = s.open("b", false, "doc", true).await;
    let witness = s.editor("witness").await;
    let (client, _) = a.welcomed();
    let (b_client, _) = b.welcomed();
    a.receive(r#"{"t":"presence","v":0,"at":0}"#);
    s.idle().await;
    for at in 1..=300 {
        a.receive(&format!(r#"{{"t":"presence","v":0,"at":{at}}}"#));
    }
    b.receive(r#"{"t":"presence","v":0,"at":"independent"}"#);
    s.idle().await;
    let first = format!(r#"{{"t":"presence","v":0,"at":0,"client":"{client}"}}"#);
    let from_b = format!(r#"{{"t":"presence","v":0,"at":"independent","client":"{b_client}"}}"#);
    same(&witness.presences(), &[&first, &from_b]);
    let latest = format!(r#"{{"t":"presence","v":0,"at":300,"client":"{client}"}}"#);
    let mid = s.editor("mid-burst").await;
    assert!(mid.presences().iter().any(|p| same_json(p, &j(&latest))));
    advance(100).await;
    s.idle().await;
    same(&witness.presences(), &[&first, &from_b, &latest]);
    assert!(!a.closed());
}

#[tokio::test(start_paused = true)]
async fn drops_deep_future_and_stale_positions_without_disconnecting() {
    let s = setup();
    let a = s.editor("a").await;
    let witness = s.editor("witness").await;
    let room = 4096 - r#"{"t":"presence","v":0,"at":""}"#.len();
    let max = "é".repeat(room / 2) + &"x".repeat(room % 2);
    a.receive(&format!(r#"{{"t":"presence","v":0,"at":"{max}"}}"#));
    s.idle().await;
    a.receive(&format!(
        r#"{{"t":"presence","v":0,"at":{}0{}}}"#,
        "[".repeat(1500),
        "]".repeat(1500)
    ));
    a.receive(r#"{"t":"presence","v":1,"at":"future"}"#);
    a.receive(r#"{"t":"presence","v":0,"at":"queued at zero"}"#);
    a.receive(&submit(1, 0, "[1]"));
    s.idle().await;
    a.receive(r#"{"t":"presence","v":0,"at":"stale"}"#);
    advance(100).await;
    s.idle().await;
    let ats: Vec<Json> = witness
        .presences()
        .iter()
        .map(|f| f.get("at").unwrap().clone())
        .collect();
    same(&ats, &[&format!("\"{max}\"")]);
    assert!(s.editor("late").await.presences().is_empty());
    a.receive(r#"{"t":"presence","v":1,"at":7}"#);
    s.idle().await;
    let (client, _) = a.welcomed();
    same_one(
        witness.presences().last().unwrap(),
        &format!(r#"{{"t":"presence","v":1,"client":"{client}","at":7}}"#),
    );
    assert!(!a.closed());
}

#[tokio::test(start_paused = true)]
async fn refuses_a_wire_position_one_byte_over_the_utf8_limit() {
    let s = setup();
    let editor = s.editor("editor").await;
    let viewer = s.open("viewer", false, "doc", true).await;
    let frame = r#"{"t":"presence","v":0,"at":"é"}"#;
    // padEnd(4096) counts UTF-16 units: the é makes the frame 4097 bytes
    viewer.receive(&format!("{frame:<4096}"));
    s.idle().await;
    same_one(&viewer.last(), r#"{"t":"error","code":"bad_frame"}"#);
    assert!(viewer.closed());
    assert!(
        editor
            .presences()
            .iter()
            .all(|p| p.get("at") == Some(&Json::Null))
    );
}

#[tokio::test(start_paused = true)]
async fn clears_each_departing_socket_once_and_its_late_messages_cannot_erase_its_replacement() {
    let s = setup();
    let old = s.editor("a").await;
    let witness = s.editor("witness").await;
    let (client, epoch) = old.welcomed();
    let frame = |at: &str| format!(r#"{{"t":"presence","v":0,"at":"{at}"}}"#);
    old.receive(&frame("old"));
    s.idle().await;
    old.receive(&frame("queued"));
    let replacement = s.connect(principal("a", true));
    replacement.receive(&s.resume(&client, &epoch, 0, 2, true));
    s.idle().await;
    replacement.receive(&frame("new"));
    old.hang_up();
    old.receive(&frame("lost socket"));
    s.idle().await;
    let ats = |socket: &Client<MemoryStore>| -> Vec<Json> {
        socket
            .presences()
            .iter()
            .map(|f| f.get("at").unwrap().clone())
            .collect()
    };
    same(&ats(&witness), &[r#""old""#, "null", r#""new""#]);
    same(
        &s.editor("late").await.presences(),
        &[&format!(
            r#"{{"t":"presence","v":0,"at":"new","client":"{client}"}}"#
        )],
    );
    replacement.receive(&frame("queued"));
    replacement.hang_up();
    replacement.hang_up();
    s.idle().await;
    advance(100).await;
    s.idle().await;
    same(&ats(&witness), &[r#""old""#, "null", r#""new""#, "null"]);
    assert!(s.editor("after leave").await.presences().is_empty());
}

#[tokio::test(start_paused = true)]
async fn delivers_one_last_clear_to_the_remaining_socket_when_the_server_closes() {
    let s = setup();
    let first = s.editor("a").await;
    let last = s.editor("last").await;
    first.receive(r#"{"t":"presence","v":0,"at":1}"#);
    s.idle().await;
    s.server.close().await;
    first.hang_up();
    s.idle().await;
    let ats: Vec<Json> = last
        .presences()
        .iter()
        .map(|f| f.get("at").unwrap().clone())
        .collect();
    same(&ats, &["1", "null"]);
}

#[tokio::test(start_paused = true)]
async fn fingerprints_come_only_from_editors_and_a_client_is_not_compared_with_itself() {
    let s = setup();
    let editor = s.editor("editor").await;
    let viewer = s.open("viewer", false, "doc", true).await;
    editor.receive(r#"{"t":"fingerprint","v":0,"fp":"first"}"#);
    editor.receive(r#"{"t":"fingerprint","v":0,"fp":"second"}"#);
    viewer.receive(r#"{"t":"fingerprint","v":0,"fp":"viewer"}"#);
    s.idle().await;
    for socket in [&editor, &viewer] {
        assert!(!socket.closed());
        assert!(socket.of("diverged").is_empty());
    }
    assert!(s.server.store().load("doc").await.unwrap().is_some());

    let other = s.editor("other").await;
    other.receive(r#"{"t":"fingerprint","v":0,"fp":"third"}"#);
    s.idle().await;
    same_one(&editor.last(), r#"{"t":"diverged","v":0}"#);
    assert_eq!(s.server.store().load("doc").await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn asks_only_an_editor_for_the_base_and_a_viewer_waits_until_the_epoch_exists() {
    let s = setup();
    let viewer = s.connect(principal("viewer", false));
    viewer.receive(&s.hello);
    s.idle().await;
    assert!(viewer.frames().is_empty());
    let editor = s.editor("editor").await;
    same_one(&editor.frames()[0], r#"{"t":"need_base"}"#);
    assert_eq!(viewer.welcomed().1, editor.welcomed().1);
}

#[tokio::test(start_paused = true)]
async fn refuses_a_seeder_whose_file_is_not_the_one_the_host_names_as_current() {
    let s = setup();
    let stranger = s.connect(Principal {
        file_hash: Some("f".repeat(64)),
        ..principal("a", true)
    });
    stranger.receive(&s.hello);
    s.idle().await;
    same(&stranger.frames(), &[r#"{"t":"error","code":"forbidden"}"#]);

    let current = s.connect(Principal {
        file_hash: Some(sha256(BASE)),
        ..principal("b", true)
    });
    current.receive(&s.hello);
    s.idle().await;
    same(&current.frames(), &[r#"{"t":"need_base"}"#]);
    current.receive_bytes(BASE);
    s.idle().await;

    // Once the epoch exists the hint plays no part
    let joiner = s.connect(Principal {
        file_hash: Some("f".repeat(64)),
        ..principal("c", true)
    });
    joiner.receive(&s.hello);
    s.idle().await;
    assert_eq!(joiner.welcomed().1, current.welcomed().1);
}

#[tokio::test(start_paused = true)]
async fn hands_seeding_to_the_next_waiting_editor_when_the_seeder_sends_no_base_within_30_s() {
    let s = setup();
    let silent = s.connect(principal("a", true));
    silent.receive(&s.hello);
    let next = s.connect(principal("b", true));
    next.receive(&s.hello);
    s.idle().await;
    assert!(next.frames().is_empty());
    advance(29_999).await;
    s.idle().await;
    assert!(!silent.closed());
    advance(1).await;
    s.idle().await;
    assert!(silent.closed());
    same(&next.frames(), &[r#"{"t":"need_base"}"#]);
}

#[tokio::test(start_paused = true)]
async fn sends_the_base_to_a_joiner_whose_file_differs() {
    let s = setup();
    let seeder = s.editor("a").await;
    let other = s.connect(principal("b", true));
    other.receive(&hello_text("").replace(&sha256(BASE), &"0".repeat(64)));
    s.idle().await;
    let sent = other.socket.sent.lock().unwrap().clone();
    assert_eq!(
        sent[0],
        Outgoing::from(r#"{"t":"base","bytes":9}"#.to_owned())
    );
    assert_eq!(sent[1], Outgoing::Binary(bytes::Bytes::from_static(BASE)));
    assert_eq!(other.welcomed().1, seeder.welcomed().1);
}

/// A memory store whose fifth load fails
#[derive(Clone)]
struct Failing {
    inner: MemoryStore,
    loads: Arc<AtomicUsize>,
}

impl CollabStore for Failing {
    async fn load(&self, document_id: &str) -> Result<Option<EpochHead>, StoreError> {
        if self.loads.fetch_add(1, Ordering::SeqCst) + 1 == 5 {
            return Err("store unavailable".into());
        }
        self.inner.load(document_id).await
    }
    async fn create(&self, document_id: &str, epoch: NewEpoch) -> Result<Created, StoreError> {
        self.inner.create(document_id, epoch).await
    }
    async fn read_base(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> Result<bytes::Bytes, StoreError> {
        self.inner.read_base(document_id, epoch_id).await
    }
    async fn append(
        &self,
        document_id: &str,
        epoch_id: &str,
        change: &AppendRequest,
    ) -> Result<AppendResult, StoreError> {
        self.inner.append(document_id, epoch_id, change).await
    }
    async fn read(
        &self,
        document_id: &str,
        epoch_id: &str,
        after: u64,
        limit: u64,
    ) -> Result<Vec<Change>, StoreError> {
        self.inner.read(document_id, epoch_id, after, limit).await
    }
    async fn mark_saved(
        &self,
        document_id: &str,
        epoch_id: &str,
        v: u64,
    ) -> Result<u64, StoreError> {
        self.inner.mark_saved(document_id, epoch_id, v).await
    }
    async fn drop_epoch(&self, document_id: &str, epoch_id: &str) -> Result<(), StoreError> {
        self.inner.drop_epoch(document_id, epoch_id).await
    }
}

#[tokio::test(start_paused = true)]
async fn a_failing_store_costs_only_the_socket_whose_work_failed() {
    let s = Setup::new(
        Limits::default(),
        Failing {
            inner: MemoryStore::new(),
            loads: Arc::new(AtomicUsize::new(0)),
        },
    );
    let greeted = |user: &str| {
        let socket = s.connect(principal(user, true));
        socket.receive(&s.hello);
        socket
    };
    let seeder = greeted("a");
    let unlucky = greeted("b");
    let lucky = greeted("c");
    s.idle().await;
    seeder.receive_bytes(BASE);
    s.idle().await;
    assert!(!seeder.closed());
    assert!(unlucky.closed());
    assert_eq!(lucky.welcomed().1, seeder.welcomed().1);
}

#[tokio::test(start_paused = true)]
async fn closes_a_socket_with_more_than_256_frames_waiting() {
    let s = setup();
    let socket = s.editor("a").await;
    let frame = r#"{"t":"fingerprint","v":0,"fp":"same"}"#;
    for _ in 0..256 {
        socket.receive(frame);
    }
    s.idle().await;
    assert!(!socket.closed());
    for _ in 0..257 {
        socket.receive(frame);
    }
    s.idle().await;
    assert!(socket.closed());
}

#[tokio::test(start_paused = true)]
async fn closes_a_socket_whose_waiting_frames_hold_more_than_max_queued_bytes() {
    let s = setup_with(Limits {
        max_queued_bytes: 1000,
        ..Limits::default()
    });
    let big = |seq: u64| submit(seq, seq - 1, &format!("[\"{}\"]", "x".repeat(250)));
    let socket = s.editor("a").await;
    for seq in 1..=3 {
        socket.receive(&big(seq));
    }
    s.idle().await;
    assert!(!socket.closed());
    assert_eq!(socket.of("ack").len(), 3);
    for seq in 4..=7 {
        socket.receive(&big(seq));
    }
    s.idle().await;
    assert!(socket.closed());
}

#[tokio::test(start_paused = true)]
async fn does_not_count_the_base_upload_which_only_max_base_bytes_bounds() {
    let s = setup_with(Limits {
        max_queued_bytes: 1000,
        ..Limits::default()
    });
    let base = vec![7u8; 4000];
    let hello = hello_text("").replace(&sha256(BASE), &sha256(&base));
    let seeder = s.connect(principal("a", true));
    seeder.receive(&hello);
    seeder.receive_bytes(&base);
    s.idle().await;
    assert!(!seeder.closed());
    same_one(&seeder.frames()[0], r#"{"t":"need_base"}"#);
    seeder.welcomed();

    // A second binary frame is no base upload and counts like any other frame
    let other = s.connect(principal("b", true));
    other.receive(&hello);
    other.receive_bytes(&base);
    other.receive_bytes(&base);
    s.idle().await;
    assert!(other.closed());
    assert!(other.frames().is_empty());
}

#[tokio::test(start_paused = true)]
async fn relays_ops_as_javascript_writes_them() {
    let s = setup();
    let a = s.editor("a").await;
    let b = s.editor("b").await;
    a.receive(&submit(
        1,
        0,
        r#"[{"z":1.50,"2":"A","1":-0,"big":1e21,"lone":"\ud800"}]"#,
    ));
    s.idle().await;
    let (client, _) = a.welcomed();
    assert_eq!(
        b.texts().last().unwrap(),
        &format!(
            r#"{{"t":"change","v":1,"client":"{client}","seq":1,"author":"a","ops":[{{"1":0,"2":"A","z":1.5,"big":1e+21,"lone":"\ud800"}}]}}"#
        )
    );
}

#[tokio::test(start_paused = true)]
async fn ends_the_epoch_when_two_editors_report_different_fingerprints_at_one_version() {
    let s = setup();
    let a = s.editor("a").await;
    let b = s.editor("b").await;
    a.receive(&submit(1, 0, "[1]"));
    s.idle().await;
    a.receive(r#"{"t":"fingerprint","v":1,"fp":"x"}"#);
    b.receive(r#"{"t":"fingerprint","v":1,"fp":"x"}"#);
    s.idle().await;
    assert!(!a.closed() && !b.closed());
    // a version past what the socket received is a bad frame
    b.receive(r#"{"t":"fingerprint","v":2,"fp":"x"}"#);
    s.idle().await;
    same_one(&b.last(), r#"{"t":"error","code":"bad_frame"}"#);
    let c = s.editor("c").await;
    c.receive(r#"{"t":"fingerprint","v":1,"fp":"y"}"#);
    s.idle().await;
    same_one(&a.last(), r#"{"t":"diverged","v":1}"#);
    assert!(a.closed() && c.closed());
    assert_eq!(s.server.store().load("doc").await.unwrap(), None);
}
