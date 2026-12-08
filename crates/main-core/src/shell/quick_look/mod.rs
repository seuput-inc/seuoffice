//! `apps/shell/src/main/quick-look/extract.ts` and the data shapes of
//! `apps/shell/src/shared/quick-look-api.ts` it fills.
//!
//! What the preview reads a file with is not in this crate: the text of a
//! document comes from `parseFileToText` of `@seuoffice/file-parse` and the
//! thumbnail of a ZIP-based file from JSZip behind the zip-bomb gate of
//! `@seuoffice/docx-engine`. Both are the [`QuickLookEngines`] the caller
//! passes. The thumbnail of an HWP 5 file is read here (the compound-file
//! gate, the container reader and the raw inflater are this crate's).

mod extract;
mod parse;

use serde_json::{Map, Value};

pub use extract::{
    ParsedFile, QuickLookCache, QuickLookEngines, ZipArchive, extract_embedded_thumbnail,
    extract_quick_look,
};
pub use parse::{
    parse_doc_blocks_from_text, parse_mindmap_from_text, parse_sheets_from_text,
    parse_slides_from_text,
};

str_enum!(
/// `QuickLookFamily`
    pub enum Family (as_str) { Docx => "docx", Xlsx => "xlsx", Pptx => "pptx", Pdf => "pdf", Hwp => "hwp", Xmind => "xmind", Md => "md", Html => "html", Image => "image", Text => "text", Unsupported => "unsupported" });

/// `FAMILY_BY_EXT[ext]` of an extension already cleaned
fn family_by_ext(ext: &str) -> Option<Family> {
    Some(match ext {
        "docx" | "doc" | "odt" => Family::Docx,
        "xlsx" | "xlsm" | "xls" | "csv" | "tsv" => Family::Xlsx,
        "pptx" | "ppt" => Family::Pptx,
        "pdf" => Family::Pdf,
        "hwp" | "hwpx" => Family::Hwp,
        "xmind" => Family::Xmind,
        "md" | "markdown" => Family::Md,
        "html" | "htm" => Family::Html,
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Family::Image,
        "txt" | "json" | "xml" | "log" | "py" => Family::Text,
        _ => return None,
    })
}

/// `quickLookFamilyOf(ext)`
pub fn quick_look_family_of(ext: &str) -> Family {
    let trimmed = jscompat::trim(ext);
    let clean = trimmed.strip_prefix('.').unwrap_or(trimmed).to_lowercase();
    family_by_ext(&clean).unwrap_or(Family::Unsupported)
}

/// `isQuickLookSupportedPath(filePath)`
pub fn is_quick_look_supported_path(file_path: &str) -> bool {
    let norm = file_path.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or("");
    // `lastIndexOf('.')` counts UTF-16 units, and only "is it past 0" matters
    let Some(dot) = base.rfind('.') else {
        return false;
    };
    if dot == 0 {
        return false;
    }
    family_by_ext(&base[dot + 1..].to_lowercase()).is_some()
}

str_enum!(
/// `QuickLookErrorCode`
    pub enum ErrorCode (as_str) { Missing => "missing", Encrypted => "encrypted", Unsupported => "unsupported", Unreadable => "unreadable" });

dto! {
    /// `QuickLookSheet`
    #[derive(Debug, Clone, PartialEq)] pub struct Sheet { pub name: String, pub rows: Vec<Vec<String>>, pub truncated_rows: bool, pub truncated_cols: bool }
    /// `QuickLookSlide`
    #[derive(Debug, Clone, PartialEq)] pub struct Slide { pub number: f64, pub title: String, pub bullets: Vec<String>, pub notes: Vec<String> }
}

str_enum!(
/// `QuickLookDocBlock['kind']`
    pub enum BlockKind (as_str) { Heading => "heading", Paragraph => "paragraph", Bullet => "bullet", Table => "table", Code => "code" });

dto! {
    /// `QuickLookDocBlock`
    #[derive(Debug, Clone, PartialEq)] pub struct DocBlock { pub kind: BlockKind, pub level: Option<u32>, pub text: Option<String>, pub rows: Option<Vec<Vec<String>>> }
    /// `QuickLookMindmapNode`
    #[derive(Debug, Clone, PartialEq)] pub struct MindmapNode { pub depth: u32, pub text: String }
    /// `QuickLookMindmapSheet`
    #[derive(Debug, Clone, PartialEq)] pub struct MindmapSheet { pub title: String, pub nodes: Vec<MindmapNode> }
}

/// `QuickLookPayload`; [`QuickLookPayload::to_json`] writes the keys in the
/// order `extractQuickLook`'s spreads leave them
#[derive(Debug, Clone, PartialEq)]
pub struct QuickLookPayload {
    pub ok: bool,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub family: Family,
    pub size_bytes: f64,
    pub mtime_ms: f64,
    pub thumbnail_data_url: Option<String>,
    pub doc_blocks: Option<Vec<DocBlock>>,
    pub sheets: Option<Vec<Sheet>>,
    pub slides: Option<Vec<Slide>>,
    pub mindmap: Option<Vec<MindmapSheet>>,
    pub plain_text: Option<String>,
    pub truncated: Option<bool>,
    pub error: Option<ErrorCode>,
    /// `Some(None)`: the key is there, `undefined`
    pub error_message: Option<Option<String>>,
}

fn rows_json(rows: &[Vec<String>]) -> Value {
    Value::Array(
        rows.iter()
            .map(|row| Value::Array(row.iter().cloned().map(Value::String).collect()))
            .collect(),
    )
}

fn strings_json(items: &[String]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

fn number(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

impl DocBlock {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("kind".into(), self.kind.as_str().into());
        if let Some(level) = self.level {
            o.insert("level".into(), level.into());
        }
        if let Some(text) = &self.text {
            o.insert("text".into(), text.clone().into());
        }
        if let Some(rows) = &self.rows {
            o.insert("rows".into(), rows_json(rows));
        }
        Value::Object(o)
    }
}

impl Sheet {
    pub fn to_json(&self) -> Value {
        sobj! { "name" => &self.name, "rows" => rows_json(&self.rows), "truncatedRows" => self.truncated_rows, "truncatedCols" => self.truncated_cols }
    }
}

impl Slide {
    pub fn to_json(&self) -> Value {
        sobj! { "number" => number(self.number), "title" => &self.title, "bullets" => strings_json(&self.bullets), "notes" => strings_json(&self.notes) }
    }
}

impl MindmapSheet {
    pub fn to_json(&self) -> Value {
        let nodes = self
            .nodes
            .iter()
            .map(|node| {
                sobj! { "depth" => node.depth, "text" => &node.text }
            })
            .collect();
        sobj! { "title" => &self.title, "nodes" => Value::Array(nodes) }
    }
}

impl QuickLookPayload {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        sset!(o, "ok" => self.ok, "path" => &self.path, "name" => &self.name, "ext" => &self.ext, "family" => self.family.as_str(), "sizeBytes" => number(self.size_bytes), "mtimeMs" => number(self.mtime_ms));
        if let Some(url) = &self.thumbnail_data_url {
            o.insert("thumbnailDataUrl".into(), url.clone().into());
        }
        if let Some(blocks) = &self.doc_blocks {
            o.insert(
                "docBlocks".into(),
                Value::Array(blocks.iter().map(DocBlock::to_json).collect()),
            );
        }
        if let Some(sheets) = &self.sheets {
            o.insert(
                "sheets".into(),
                Value::Array(sheets.iter().map(Sheet::to_json).collect()),
            );
        }
        if let Some(slides) = &self.slides {
            o.insert(
                "slides".into(),
                Value::Array(slides.iter().map(Slide::to_json).collect()),
            );
        }
        if let Some(mindmap) = &self.mindmap {
            o.insert(
                "mindmap".into(),
                Value::Array(mindmap.iter().map(MindmapSheet::to_json).collect()),
            );
        }
        if let Some(text) = &self.plain_text {
            o.insert("plainText".into(), text.clone().into());
        }
        if let Some(truncated) = self.truncated {
            o.insert("truncated".into(), truncated.into());
        }
        if let Some(error) = self.error {
            o.insert("error".into(), error.as_str().into());
        }
        // `errorMessage: undefined` keeps its key in a structured clone but not in JSON
        if let Some(Some(message)) = &self.error_message {
            o.insert("errorMessage".into(), message.clone().into());
        }
        Value::Object(o)
    }
}
