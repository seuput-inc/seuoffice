//! The data both sides share. A document has one epoch at a time: a base
//! file plus a gapless log of changes; the state at version V is the base
//! opened, then changes 1..V applied in order. Nothing on the server reads
//! `ops`.

use std::sync::Arc;

use crate::json::Json;

/// The editor format a document is edited in; a client with another format cannot join
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Format {
    pub name: String,
    pub schema: u64,
}

/// Version `v` of an epoch: submit `seq` of `client`, made by the user `author`
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub v: u64,
    pub client: String,
    pub seq: u64,
    pub author: String,
    /// shared, not copied, between the store and every socket it goes to
    pub ops: Arc<[Json]>,
}

/// One connected client, as everyone sees it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub client: String,
    pub name: String,
}
