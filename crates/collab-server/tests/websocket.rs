//! The axum adapter end to end: an authenticated upgrade, the seeding
//! handshake, an edit relayed to a second socket, and the close codes.

use std::time::Duration;

use axum::http::request::Parts;
use collab_server::websocket::{AuthHook, router};
use collab_server::{CollabServer, Limits, MemoryStore, Principal};
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// `Authorization: user <id>`; anything else is refused
struct HeaderAuth;

impl AuthHook for HeaderAuth {
    async fn authenticate(&self, request: &Parts) -> Option<Principal> {
        let user = request
            .headers
            .get("authorization")?
            .to_str()
            .ok()?
            .strip_prefix("user ")?
            .to_owned();
        Some(Principal {
            document_id: "doc".into(),
            name: format!("Name of {user}"),
            can_edit: user != "viewer",
            user_id: user,
            file_hash: None,
        })
    }
}

async fn start(limits: Limits) -> String {
    let server = CollabServer::new(MemoryStore::new(), limits);
    let app = axum::Router::new().nest_service("/collab", router(server, HeaderAuth));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("ws://{address}/collab")
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(url: &str, user: &str) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = url.into_client_request()?;
    request
        .headers_mut()
        .insert("authorization", format!("user {user}").parse().unwrap());
    tokio_tungstenite::connect_async(request)
        .await
        .map(|(socket, _)| socket)
}

async fn next(socket: &mut Socket) -> Message {
    tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("a frame in time")
        .expect("an open socket")
        .expect("a frame")
}

async fn text(socket: &mut Socket) -> String {
    match next(socket).await {
        Message::Text(text) => text.as_str().to_owned(),
        other => panic!("expected text, got {other:?}"),
    }
}

fn hello(base: &[u8]) -> String {
    let hash: String = Sha256::digest(base)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(r#"{{"t":"hello","p":1,"format":{{"name":"toy","schema":1}},"fileHash":"{hash}"}}"#)
}

#[tokio::test]
async fn seeds_edits_and_relays_over_real_sockets() {
    let url = start(Limits::default()).await;
    let base = b"base file".to_vec();

    let mut a = connect(&url, "a").await.unwrap();
    a.send(Message::text(hello(&base))).await.unwrap();
    assert_eq!(text(&mut a).await, r#"{"t":"need_base"}"#);
    a.send(Message::binary(base.clone())).await.unwrap();
    let welcome = text(&mut a).await;
    assert!(
        welcome.starts_with(r#"{"t":"welcome","epoch":""#),
        "{welcome}"
    );
    assert!(welcome.contains(
        r#","name":"Name of a","start":0,"head":0,"saved":0,"canEdit":true,"peers":[{"client":""#
    ));

    // a joiner with another file receives the epoch's base
    let mut b = connect(&url, "viewer").await.unwrap();
    b.send(Message::text(hello(b"other"))).await.unwrap();
    assert_eq!(text(&mut b).await, r#"{"t":"base","bytes":9}"#);
    assert_eq!(next(&mut b).await, Message::binary(base.clone()));
    let joined = text(&mut b).await;
    assert!(joined.contains(r#""canEdit":false"#), "{joined}");
    let peers = text(&mut a).await;
    assert!(
        peers.starts_with(r#"{"t":"peers","peers":[{"client":""#),
        "{peers}"
    );

    a.send(Message::text(
        r#"{"t":"submit","seq":1,"base":0,"ops":[{"b":1.0,"0":"x"}]}"#,
    ))
    .await
    .unwrap();
    assert_eq!(text(&mut a).await, r#"{"t":"ack","v":1,"seq":1}"#);
    let change = text(&mut b).await;
    assert!(
        change.starts_with(r#"{"t":"change","v":1,"client":""#),
        "{change}"
    );
    assert!(
        change.ends_with(r#","seq":1,"author":"a","ops":[{"0":"x","b":1}]}"#),
        "{change}"
    );

    // a viewer's edit is refused with an error frame and close code 4000
    b.send(Message::text(r#"{"t":"submit","seq":1,"base":1,"ops":[]}"#))
        .await
        .unwrap();
    assert_eq!(text(&mut b).await, r#"{"t":"error","code":"forbidden"}"#);
    match next(&mut b).await {
        Message::Close(Some(frame)) => {
            assert_eq!(frame.code, CloseCode::from(4000));
            assert_eq!(frame.reason.as_str(), "forbidden");
        }
        other => panic!("expected a close, got {other:?}"),
    }
}

#[tokio::test]
async fn refuses_an_unauthenticated_upgrade() {
    let url = start(Limits::default()).await;
    let refused = tokio_tungstenite::connect_async(url.as_str()).await;
    match refused {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            assert_eq!(response.status(), 401);
        }
        other => panic!("expected 401, got {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn answers_too_large_rather_than_dropping_a_frame_past_the_limit() {
    let url = start(Limits {
        max_change_bytes: 1000,
        ..Limits::default()
    })
    .await;
    let mut a = connect(&url, "a").await.unwrap();
    a.send(Message::text(format!("{:<2000}", "{}")))
        .await
        .unwrap();
    assert_eq!(text(&mut a).await, r#"{"t":"error","code":"too_large"}"#);
}
