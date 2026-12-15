//! Shared office converters. See [interop] for the host protocol.
//!
//! Word 97-2003 import. Character positions count UTF-16 code units.
//! Binary streams and piece tables are validated before formatting and story
//! resolution. The writer reuses the DOCX engine's paragraph and package APIs.

mod annotations;
mod binary;
mod docx;
mod drawings;
mod fields;
mod format;
mod html;
mod hwp;
mod images;
pub mod interop;
mod lists;
mod sections;
mod settings;
mod tables;
mod writer;

use binary::*;
pub use writer::convert;

/// Stable importer error codes are shared by the native and WASM hosts.
pub type Result<T> = std::result::Result<T, &'static str>;

pub struct Converted {
    pub docx: Vec<u8>,
    pub warnings: Vec<String>,
}

// Cap total expanded image data, in addition to the per-metafile limit.
const MEDIA_BUDGET: usize = 128 << 20;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
