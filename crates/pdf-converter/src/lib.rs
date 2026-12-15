//! PDF extraction and editable Office reconstruction.
pub mod docx;
pub mod extract;
pub mod ocr;
pub mod pipeline;
pub mod pptx;
pub mod xlsx;

// XML 1.0 permits only tab, LF and CR below U+0020. Rust strings already
// exclude surrogates, but may contain the two reserved BMP code points.
fn escape_xml(text: &str) -> String {
    let mut xml = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\t' | '\n' | '\r' => xml.push(ch),
            '\u{fffe}' | '\u{ffff}' => (),
            c if c >= ' ' => xml.push(c),
            _ => (),
        }
    }
    xml
}
