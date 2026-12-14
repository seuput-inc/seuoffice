//! PDF page analysis shared by the native shell and office-wasm.
pub mod analyze;
#[cfg(not(target_arch = "wasm32"))]
pub mod bitmap;
pub mod chars;
pub mod geometry;
pub mod ir;
pub mod lines;
pub mod rtl;
pub mod script;
pub mod spans;
pub mod words;
