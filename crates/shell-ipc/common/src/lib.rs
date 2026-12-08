//! Shared IPC utilities, declarative macros, staging, slot barriers,
//! attachments, and testkit shared across all `shell-ipc/*` area batches.

pub mod adapters;
pub mod attachments;
pub mod core;
pub mod generated_mailbox;
pub mod prepared_slot;
pub mod route;
pub mod saved_slots;
pub mod staged;
#[cfg(any(test, feature = "test-support"))]
pub mod testkit;
pub mod value;
