//! Where epochs live. A durable store is the host's; [`MemoryStore`] keeps the
//! current epoch of each document in this process.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::json::Json;
use crate::model::{Change, Format};

/// What a store call failed with. The server closes only the socket whose
/// work failed; its client reconnects and resumes.
pub type StoreError = Box<dyn std::error::Error + Send + Sync>;

/// What the server needs to know about a document's epoch without reading its base or log
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochHead {
    pub id: String,
    pub format: Format,
    pub base_hash: String,
    pub head: u64,
    pub saved: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEpoch {
    pub id: String,
    pub format: Format,
    pub base_hash: String,
    pub base: bytes::Bytes,
}

/// A submit to append at `base + 1`
#[derive(Debug, Clone, PartialEq)]
pub struct AppendRequest {
    pub base: u64,
    pub client: String,
    pub seq: u64,
    pub author: String,
    pub ops: Arc<[Json]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendResult {
    Appended { v: u64 },
    Duplicate { v: u64 },
    Stale { head: u64 },
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    Created,
    Exists,
}

/// Where epochs live; a durable implementation is the host's. Every method is
/// atomic per document.
///
/// - `append` is the one compare-and-append that keeps the log's invariants:
///   it answers `Duplicate` with the earlier version when the epoch already
///   holds `(client, seq)` (checked before the base), appends only when
///   `base` equals the head, and never reuses a version. `Gone` means the
///   epoch no longer exists.
/// - `read` returns the changes after version `after`, at most `limit` of
///   them, in order.
/// - `mark_saved` keeps the highest version reported and returns it; the
///   server never reports one past the head.
/// - `read_base` and `read` fail for an epoch that is gone.
/// - `create` is first-wins and leaves an existing epoch untouched.
/// - `drop_epoch` removes only the epoch it names; after it, a `create` starts
///   again at version 0 and the dropped epoch's `(client, seq)` pairs are free.
/// - `ops` come back as equal JSON; object key order may change. Strings and
///   numbers must come back unchanged.
///
/// [`crate::store_contract`] checks all of this against an implementation.
pub trait CollabStore: Send + Sync + 'static {
    fn load(
        &self,
        document_id: &str,
    ) -> impl Future<Output = Result<Option<EpochHead>, StoreError>> + Send;
    fn create(
        &self,
        document_id: &str,
        epoch: NewEpoch,
    ) -> impl Future<Output = Result<Created, StoreError>> + Send;
    fn read_base(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> impl Future<Output = Result<bytes::Bytes, StoreError>> + Send;
    fn append(
        &self,
        document_id: &str,
        epoch_id: &str,
        change: &AppendRequest,
    ) -> impl Future<Output = Result<AppendResult, StoreError>> + Send;
    fn read(
        &self,
        document_id: &str,
        epoch_id: &str,
        after: u64,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<Change>, StoreError>> + Send;
    fn mark_saved(
        &self,
        document_id: &str,
        epoch_id: &str,
        v: u64,
    ) -> impl Future<Output = Result<u64, StoreError>> + Send;
    fn drop_epoch(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
}

impl<S: CollabStore> CollabStore for Arc<S> {
    fn load(
        &self,
        document_id: &str,
    ) -> impl Future<Output = Result<Option<EpochHead>, StoreError>> + Send {
        (**self).load(document_id)
    }
    fn create(
        &self,
        document_id: &str,
        epoch: NewEpoch,
    ) -> impl Future<Output = Result<Created, StoreError>> + Send {
        (**self).create(document_id, epoch)
    }
    fn read_base(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> impl Future<Output = Result<bytes::Bytes, StoreError>> + Send {
        (**self).read_base(document_id, epoch_id)
    }
    fn append(
        &self,
        document_id: &str,
        epoch_id: &str,
        change: &AppendRequest,
    ) -> impl Future<Output = Result<AppendResult, StoreError>> + Send {
        (**self).append(document_id, epoch_id, change)
    }
    fn read(
        &self,
        document_id: &str,
        epoch_id: &str,
        after: u64,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<Change>, StoreError>> + Send {
        (**self).read(document_id, epoch_id, after, limit)
    }
    fn mark_saved(
        &self,
        document_id: &str,
        epoch_id: &str,
        v: u64,
    ) -> impl Future<Output = Result<u64, StoreError>> + Send {
        (**self).mark_saved(document_id, epoch_id, v)
    }
    fn drop_epoch(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> impl Future<Output = Result<(), StoreError>> + Send {
        (**self).drop_epoch(document_id, epoch_id)
    }
}

struct StoredEpoch {
    id: String,
    format: Format,
    base_hash: String,
    base: bytes::Bytes,
    log: Vec<Change>,
    saved: u64,
    /// `(client, seq)` to the version it was appended at
    submits: HashMap<(String, u64), u64>,
}

/// Epochs in this process's memory; everything is lost when it exits
#[derive(Default, Clone)]
pub struct MemoryStore {
    epochs: Arc<Mutex<HashMap<String, StoredEpoch>>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, run: impl FnOnce(&mut HashMap<String, StoredEpoch>) -> T) -> T {
        let mut epochs = self
            .epochs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        run(&mut epochs)
    }
}

fn gone(document_id: &str, epoch_id: &str) -> StoreError {
    format!("epoch {epoch_id} of {document_id} is gone").into()
}

fn current<'a>(
    epochs: &'a mut HashMap<String, StoredEpoch>,
    document_id: &str,
    epoch_id: &str,
) -> Option<&'a mut StoredEpoch> {
    epochs
        .get_mut(document_id)
        .filter(|epoch| epoch.id == epoch_id)
}

impl CollabStore for MemoryStore {
    async fn load(&self, document_id: &str) -> Result<Option<EpochHead>, StoreError> {
        Ok(self.with(|epochs| {
            epochs.get(document_id).map(|epoch| EpochHead {
                id: epoch.id.clone(),
                format: epoch.format.clone(),
                base_hash: epoch.base_hash.clone(),
                head: epoch.log.len() as u64,
                saved: epoch.saved,
            })
        }))
    }

    async fn create(&self, document_id: &str, epoch: NewEpoch) -> Result<Created, StoreError> {
        Ok(self.with(|epochs| {
            if epochs.contains_key(document_id) {
                return Created::Exists;
            }
            epochs.insert(
                document_id.to_owned(),
                StoredEpoch {
                    id: epoch.id,
                    format: epoch.format,
                    base_hash: epoch.base_hash,
                    base: epoch.base,
                    log: Vec::new(),
                    saved: 0,
                    submits: HashMap::new(),
                },
            );
            Created::Created
        }))
    }

    async fn read_base(
        &self,
        document_id: &str,
        epoch_id: &str,
    ) -> Result<bytes::Bytes, StoreError> {
        self.with(|epochs| {
            current(epochs, document_id, epoch_id)
                .map(|epoch| epoch.base.clone())
                .ok_or_else(|| gone(document_id, epoch_id))
        })
    }

    async fn append(
        &self,
        document_id: &str,
        epoch_id: &str,
        change: &AppendRequest,
    ) -> Result<AppendResult, StoreError> {
        Ok(self.with(|epochs| {
            let Some(epoch) = current(epochs, document_id, epoch_id) else {
                return AppendResult::Gone;
            };
            let key = (change.client.clone(), change.seq);
            if let Some(&v) = epoch.submits.get(&key) {
                return AppendResult::Duplicate { v };
            }
            let head = epoch.log.len() as u64;
            if change.base != head {
                return AppendResult::Stale { head };
            }
            let v = head + 1;
            epoch.log.push(Change {
                v,
                client: change.client.clone(),
                seq: change.seq,
                author: change.author.clone(),
                ops: change.ops.clone(),
            });
            epoch.submits.insert(key, v);
            AppendResult::Appended { v }
        }))
    }

    async fn read(
        &self,
        document_id: &str,
        epoch_id: &str,
        after: u64,
        limit: u64,
    ) -> Result<Vec<Change>, StoreError> {
        self.with(|epochs| {
            let epoch = current(epochs, document_id, epoch_id)
                .ok_or_else(|| gone(document_id, epoch_id))?;
            let from = usize::try_from(after)
                .unwrap_or(usize::MAX)
                .min(epoch.log.len());
            let to = from
                .saturating_add(usize::try_from(limit).unwrap_or(usize::MAX))
                .min(epoch.log.len());
            Ok(epoch.log[from..to].to_vec())
        })
    }

    async fn mark_saved(
        &self,
        document_id: &str,
        epoch_id: &str,
        v: u64,
    ) -> Result<u64, StoreError> {
        self.with(|epochs| {
            let epoch = current(epochs, document_id, epoch_id)
                .ok_or_else(|| gone(document_id, epoch_id))?;
            epoch.saved = epoch.saved.max(v.min(epoch.log.len() as u64));
            Ok(epoch.saved)
        })
    }

    async fn drop_epoch(&self, document_id: &str, epoch_id: &str) -> Result<(), StoreError> {
        self.with(|epochs| {
            if current(epochs, document_id, epoch_id).is_some() {
                epochs.remove(document_id);
            }
        });
        Ok(())
    }
}
