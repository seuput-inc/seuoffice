//! The Markdown editor's crash recovery is the HTML editor's: both configure
//! `packages/electron-utils/src/recovery-text.ts`, so there is one
//! implementation, [`crate::html::recovery`]. The comparison still runs it
//! once per editor (`markdown/recovery.*`).

pub use crate::html::recovery::*;
