//! PDF page analysis shared by the native shell and office-wasm.
pub mod analyze;
#[cfg(not(target_arch = "wasm32"))]
pub mod bitmap;
pub mod chars;
pub mod geometry;
pub mod ir;
mod lines;
mod rtl;
pub mod script;
mod spans;
mod words;
