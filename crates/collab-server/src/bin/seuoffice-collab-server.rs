//! A co-editing server over a memory store, for development and for the
//! conformance gate that runs the JavaScript client engine against it.
//!
//! It authenticates nobody: the page names its document and user in the
//! query string (`?doc=...&user=...&name=...&edit=1&fileHash=...`), so it
//! starts only with `--dev-query-auth`. A real host embeds the crate and
//! decides the principal with its own `AuthHook`.
//!
//! It prints `listening on <address>` once it accepts connections, and closes
//! every socket on Ctrl-C.

use std::collections::HashMap;
use std::process::ExitCode;
use std::time::Duration;

use axum::extract::Query;
use axum::http::request::Parts;
use collab_server::websocket::{AuthHook, router};
use collab_server::{CollabServer, Limits, MemoryStore, Principal};

struct QueryAuth;

impl AuthHook for QueryAuth {
    async fn authenticate(&self, request: &Parts) -> Option<Principal> {
        let Query(query) = Query::<HashMap<String, String>>::try_from_uri(&request.uri).ok()?;
        let document_id = query.get("doc").filter(|doc| !doc.is_empty())?.clone();
        let user_id = query.get("user").filter(|user| !user.is_empty())?.clone();
        Some(Principal {
            name: query
                .get("name")
                .cloned()
                .unwrap_or_else(|| user_id.clone()),
            can_edit: query.get("edit").is_none_or(|edit| edit != "0"),
            file_hash: query.get("fileHash").cloned(),
            document_id,
            user_id,
        })
    }
}

const USAGE: &str = "usage: seuoffice-collab-server --dev-query-auth [--listen ADDR] [--path PATH]
  [--max-change-bytes N] [--max-base-bytes N] [--catch-up-page N] [--idle-epoch-ms N|never]
  [--seed-timeout-ms N] [--max-queued-frames N] [--max-queued-bytes N]";

struct Args {
    listen: String,
    path: String,
    limits: Limits,
}

fn number<T: std::str::FromStr>(value: Option<String>, flag: &str) -> Result<T, String> {
    value
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| format!("{flag} needs a number"))
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        listen: "127.0.0.1:8787".into(),
        path: "/collab".into(),
        limits: Limits::default(),
    };
    let mut dev = false;
    let mut given = std::env::args().skip(1);
    while let Some(flag) = given.next() {
        let limits = &mut args.limits;
        match flag.as_str() {
            "--dev-query-auth" => dev = true,
            "--listen" => args.listen = given.next().ok_or("--listen needs an address")?,
            "--path" => args.path = given.next().ok_or("--path needs a path")?,
            "--max-change-bytes" => limits.max_change_bytes = number(given.next(), &flag)?,
            "--max-base-bytes" => limits.max_base_bytes = number(given.next(), &flag)?,
            "--catch-up-page" => limits.catch_up_page = number(given.next(), &flag)?,
            "--idle-epoch-ms" => {
                let value = given.next();
                limits.idle_epoch = match value.as_deref() {
                    Some("never") => None,
                    _ => Some(Duration::from_millis(number(value, &flag)?)),
                }
            }
            "--seed-timeout-ms" => {
                limits.seed_timeout = Duration::from_millis(number(given.next(), &flag)?)
            }
            "--max-queued-frames" => limits.max_queued_frames = number(given.next(), &flag)?,
            "--max-queued-bytes" => limits.max_queued_bytes = number(given.next(), &flag)?,
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if !dev {
        return Err(
            "this binary trusts the query string; pass --dev-query-auth to run it \
                    for development, or embed the crate with your own AuthHook"
                .into(),
        );
    }
    if !args.path.starts_with('/') {
        return Err("--path must start with /".into());
    }
    Ok(args)
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let listener = match tokio::net::TcpListener::bind(&args.listen).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("cannot listen on {}: {error}", args.listen);
            return ExitCode::FAILURE;
        }
    };
    let server = CollabServer::new(MemoryStore::new(), args.limits);
    let app = if args.path == "/" {
        router(server.clone(), QueryAuth)
    } else {
        axum::Router::new().nest_service(&args.path, router(server.clone(), QueryAuth))
    };
    match listener.local_addr() {
        Ok(address) => println!("listening on {address}"),
        Err(error) => {
            eprintln!("no local address: {error}");
            return ExitCode::FAILURE;
        }
    }
    let closing = server.clone();
    let served = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            closing.close().await;
        })
        .await;
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("server failed: {error}");
            ExitCode::FAILURE
        }
    }
}
