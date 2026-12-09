//! The server behind axum's WebSocket: the host decides who each upgrade
//! request is with an [`AuthHook`], and [`router`] serves the socket. The page
//! never names the document; the principal does.
//!
//! ```no_run
//! use collab_server::websocket::{AuthHook, router};
//! use collab_server::{CollabServer, Limits, MemoryStore, Principal};
//!
//! struct Sessions;
//!
//! impl AuthHook for Sessions {
//!     async fn authenticate(&self, request: &axum::http::request::Parts) -> Option<Principal> {
//!         // read the host's session cookie or token from `request.headers`
//!         let _ = request;
//!         None
//!     }
//! }
//!
//! # async fn serve() -> std::io::Result<()> {
//! let server = CollabServer::new(MemoryStore::new(), Limits::default());
//! let app = axum::Router::new().nest_service("/collab", router(server, Sessions));
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:8787").await?;
//! axum::serve(listener, app).await
//! # }
//! ```

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Method, StatusCode, Uri, request::Parts};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;

use crate::server::{CollabServer, Principal, ServerSocket};
use crate::store::CollabStore;
use crate::wire::{Incoming, Outgoing};

/// Who an upgrade request is. `None` refuses it with 401 before the upgrade.
/// The host checks its own session here; it must not trust a document id or
/// user the page chose.
pub trait AuthHook: Send + Sync + 'static {
    fn authenticate(&self, request: &Parts) -> impl Future<Output = Option<Principal>> + Send;
}

/// Room above the largest frame the server accepts, so a frame past a limit
/// reaches the server and is answered `too_large` instead of dropping the socket
const FRAME_SLACK: usize = 64 * 1024;

struct Shared<S: CollabStore, A> {
    server: CollabServer<S>,
    auth: A,
}

/// A router that upgrades `GET /` to a co-editing socket. Nest it where the host wants it.
pub fn router<S: CollabStore, A: AuthHook>(server: CollabServer<S>, auth: A) -> Router {
    Router::new()
        .route("/", get(upgrade::<S, A>))
        .with_state(Arc::new(Shared { server, auth }))
}

async fn upgrade<S: CollabStore, A: AuthHook>(
    State(shared): State<Arc<Shared<S, A>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let (mut parts, ()) = axum::http::Request::new(()).into_parts();
    parts.method = method;
    parts.uri = uri;
    parts.headers = headers;
    let Some(principal) = shared.auth.authenticate(&parts).await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let limits = shared.server.limits();
    let largest = limits.max_change_bytes.max(limits.max_base_bytes) + FRAME_SLACK;
    let server = shared.server.clone();
    ws.max_message_size(largest)
        .max_frame_size(largest)
        .on_upgrade(move |socket| serve(server, socket, principal))
}

enum Command {
    Send(Outgoing),
    Close(u16, String),
}

struct Socket(mpsc::UnboundedSender<Command>);

impl ServerSocket for Socket {
    fn send(&self, frame: Outgoing) {
        let _ = self.0.send(Command::Send(frame));
    }

    fn close(&self, code: u16, reason: &str) {
        let _ = self.0.send(Command::Close(code, reason.to_owned()));
    }
}

/// Serve one upgraded socket for `principal` until it closes.
pub async fn serve<S: CollabStore>(
    server: CollabServer<S>,
    socket: WebSocket,
    principal: Principal,
) {
    let (mut sink, mut stream) = socket.split();
    let (commands, mut queued) = mpsc::unbounded_channel();
    let connection = server.accept(Arc::new(Socket(commands)), principal);
    let writer = tokio::spawn(async move {
        while let Some(command) = queued.recv().await {
            let message = match command {
                Command::Send(Outgoing::Text(text)) => match Utf8Bytes::try_from(text.into_bytes())
                {
                    Ok(text) => Message::Text(text),
                    Err(_) => continue,
                },
                Command::Send(Outgoing::Binary(bytes)) => Message::Binary(bytes),
                Command::Close(code, reason) => {
                    let _ = sink
                        .send(Message::Close(Some(CloseFrame {
                            code,
                            reason: Utf8Bytes::from(reason),
                        })))
                        .await;
                    return;
                }
            };
            if sink.send(message).await.is_err() {
                return;
            }
        }
    });
    while let Some(message) = stream.next().await {
        match message {
            Ok(Message::Text(text)) => {
                connection.on_message(Incoming::Text(text.as_str().to_owned()))
            }
            Ok(Message::Binary(bytes)) => connection.on_message(Incoming::Binary(bytes.to_vec())),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(Message::Close(_)) | Err(_) => break,
        }
    }
    connection.on_close();
    writer.abort();
}
