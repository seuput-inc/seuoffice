//! The co-editing server of `@seuoffice/collab`, in Rust.
//!
//! One server orders every edit of a document; the clients are the
//! JavaScript engine of `@seuoffice/collab/client` and its adapters, unchanged.
//! This crate speaks the same protocol (`p: 1`) byte for byte, makes the same
//! decisions and asks the same of its store, so a host can run it in place of
//! the Node server.
//!
//! - [`CollabServer`]: `accept` a socket the host authenticated for a
//!   [`Principal`], `reset` a document, `close`.
//! - [`CollabStore`]: where epochs live, the host's to implement over its
//!   database; [`MemoryStore`] keeps them in this process, and
//!   [`store_contract`] checks an implementation.
//! - [`ServerSocket`]: the host's socket; with the `websocket` feature,
//!   [`websocket`] adapts axum's WebSocket and an [`websocket::AuthHook`]
//!   decides who each upgrade request is.
//!
//! The history server (`createHistoryServer`: export, restore and selective
//! undo, HWP replay admission) is not part of this crate.

pub mod decide;
pub mod json;
pub mod model;
pub mod server;
pub mod store;
pub mod store_contract;
#[cfg(feature = "websocket")]
pub mod websocket;
pub mod wire;

pub use json::{JsString, Json};
pub use model::{Change, Format, Peer};
pub use server::{CollabServer, Connection, Limits, Principal, ServerSocket};
pub use store::{
    AppendRequest, AppendResult, CollabStore, Created, EpochHead, MemoryStore, NewEpoch, StoreError,
};
pub use wire::{ErrorCode, Incoming, Outgoing, TextFrame};
