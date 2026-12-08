//! `apps/shell/src/main/mcp/tools/formats.ts`: the format capability registry,
//! the MCP layer's single source of truth for which document formats each
//! editor can open, save and export. `editor` mirrors the shell's routing and
//! each editor's Save As dialog; `mcp` is the subset the server exposes today.
//!
//! The TypeScript keys the registry by a string union and looks a family up
//! in a `Map`, throwing `unknown format family` for a string it does not
//! hold. Here a family is an enum whose variants are declared in the order of
//! the table, so [`format_family`] indexes the table and cannot miss: the
//! throw has no input left to fire on. [`EditorFamily`] is the TypeScript's
//! `EditorFamily`, [`SessionFamily`] its `SessionFamily`.

use jscompat::{JsObject, JsonValue, js_regex};

plain_enum! {
    /// `SessionFamily`: the families with a visible editing session today
    #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SessionFamily { Docx, Pptx, Xlsx, }
}

impl SessionFamily {
    /// the TypeScript's string
    pub fn as_str(self) -> &'static str {
        match self {
            SessionFamily::Docx => "docx",
            SessionFamily::Pptx => "pptx",
            SessionFamily::Xlsx => "xlsx",
        }
    }

    /// the family of a string, `None` for anything else
    pub fn parse(text: &str) -> Option<SessionFamily> {
        match text {
            "docx" => Some(SessionFamily::Docx),
            "pptx" => Some(SessionFamily::Pptx),
            "xlsx" => Some(SessionFamily::Xlsx),
            _ => None,
        }
    }

    /// the same family as the registry knows it
    pub fn editor(self) -> EditorFamily {
        match self {
            SessionFamily::Docx => EditorFamily::Docx,
            SessionFamily::Pptx => EditorFamily::Pptx,
            SessionFamily::Xlsx => EditorFamily::Xlsx,
        }
    }
}

str_enum!(
/// `EditorFamily`: every family the app can edit, including ones MCP does not
/// drive yet. The variants run in the order of [`FORMAT_FAMILIES`], which
/// [`format_family`] relies on.
    pub enum EditorFamily (as_str) { Docx => "docx", Xlsx => "xlsx", Pptx => "pptx", Md => "md", Html => "html", Pdf => "pdf", Xmind => "xmind", Hwp => "hwp", Epub => "epub", Drawio => "drawio" });

/// `McpFormats`: what MCP exposes of a family
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpFormats {
    /// format the headless `create_*` tool writes, when exposed
    pub generate: Option<&'static str>,
    /// extensions `save_session` accepts for this family (session families only)
    pub save: Option<&'static [&'static str]>,
    /// format the file reader tool understands, when exposed
    pub read: Option<&'static str>,
}

/// `FormatFamily`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatFamily {
    pub family: EditorFamily,
    /// noun used in tool copy ("a Word document is open")
    pub label: &'static str,
    /// extensions the shell routes into this family's tab when opened
    pub editor_open: &'static [&'static str],
    /// extensions the editor's Save As offers
    pub editor_save: &'static [&'static str],
    /// aside formats the editor can export (not editable in place)
    pub editor_export: &'static [&'static str],
    /// what MCP exposes; `None` while a family is editor-only
    pub mcp: Option<McpFormats>,
}

/// `FORMAT_FAMILIES`: the editor's format matrix. Order is presentation order:
/// the three edit-in-place families first (they have MCP sessions), then the
/// editor-only ones.
pub static FORMAT_FAMILIES: [FormatFamily; 10] = {
    const fn mcp(
        generate: Option<&'static str>,
        save: Option<&'static [&'static str]>,
        read: Option<&'static str>,
    ) -> Option<McpFormats> {
        Some(McpFormats {
            generate,
            save,
            read,
        })
    }
    macro_rules! rows {
        ($($fam:ident, $lbl:literal, [$($o:literal),*], [$($s:literal),*], [$($e:literal),*], $mcp:expr;)*) => {
            [$(FormatFamily { family: EditorFamily::$fam, label: $lbl, editor_open: &[$($o),*], editor_save: &[$($s),*], editor_export: &[$($e),*], mcp: $mcp }),*]
        };
    }
    rows! {
        Docx, "Word document", ["docx", "odt", "doc", "dot"], ["docx", "odt"], ["pdf"], mcp(Some("docx"), Some(&["docx"]), Some("docx"));
        Xlsx, "spreadsheet", ["xlsx", "xlsm", "xls", "csv", "tsv", "ods"], ["xlsx", "xlsm", "csv"], ["pdf"], mcp(Some("xlsx"), Some(&["xlsx"]), None);
        Pptx, "presentation", ["pptx", "odp", "otp", "ppt"], ["pptx"], ["pdf"], mcp(Some("pptx"), Some(&["pptx"]), None);
        Md, "Markdown document", ["md", "markdown"], ["md", "markdown"], ["docx", "odt", "pdf"], None;
        Html, "HTML page", ["html", "htm"], ["html", "htm"], ["docx", "odt", "pdf"], None;
        Pdf, "PDF document", ["pdf"], ["pdf"], ["docx", "xlsx", "pptx"], mcp(None, None, Some("pdf"));
        Xmind, "mind map", ["xmind", "mm"], ["xmind"], ["png", "pdf", "md"], None;
        Hwp, "HWP document", ["hwp", "hwpx"], ["hwp", "hwpx"], [], mcp(None, None, Some("hwp"));
        Epub, "e-book", ["epub"], ["epub"], [], None;
        Drawio, "diagram", ["drawio", "dio", "drawio.svg", "drawio.png", "vsdx"], ["drawio", "dio", "drawio.svg", "drawio.png"], ["png", "svg", "pdf"], None;
    }
};

/// `formatFamily(family)`: the row of the registry. Every variant has its row
/// at its own position, so there is no `unknown format family` to throw.
pub fn format_family(family: EditorFamily) -> &'static FormatFamily {
    &FORMAT_FAMILIES[family as usize]
}

/// `familyLabel(family)`
pub fn family_label(family: EditorFamily) -> &'static str {
    format_family(family).label
}

/// `generateExtension(family)`: the extension a family's headless `create_*`
/// tool writes. Throws where the family has no MCP generation format.
pub fn generate_extension(family: SessionFamily) -> Result<&'static str, String> {
    match format_family(family.editor())
        .mcp
        .and_then(|mcp| mcp.generate)
    {
        Some(ext) => Ok(ext),
        None => Err(format!(
            "family \"{}\" has no MCP generation format",
            family.as_str()
        )),
    }
}

/// `withSaveExtension(family, filePath)`: normalize a `save_session` path to
/// the family's MCP save format.
///
/// A path with no extension gets the family's primary extension appended (the
/// same convenience the headless `create_*` tools and the sheets/slides
/// bridges already offered). A path with a *different* extension is refused
/// rather than silently rewritten: saving a docx session to `.pdf` would
/// produce a corrupt file, so the agent is told what the family can actually
/// save.
pub fn with_save_extension(family: SessionFamily, file_path: &str) -> Result<String, String> {
    let formats: &[&str] = format_family(family.editor())
        .mcp
        .and_then(|mcp| mcp.save)
        .unwrap_or(&[]);
    let lower = file_path.to_lowercase();
    let ext = js_regex!(r"\.([a-z0-9]+)$")
        .exec(&lower)
        .and_then(|found| found.get(1));
    let Some(ext) = ext else {
        let primary = formats.first().copied().unwrap_or(family.as_str());
        return Ok(format!("{file_path}.{primary}"));
    };
    if formats.contains(&ext) {
        return Ok(file_path.to_owned());
    }
    let wanted = formats
        .iter()
        .map(|e| format!(".{e}"))
        .collect::<Vec<_>>()
        .join(" or ");
    // changing the format needs the user to confirm what gets lost, which a
    // dialog-free save cannot ask: point the agent at the CLI conversion instead
    let hint = if family == SessionFamily::Docx && ext == "odt" {
        "; save as .docx, then convert it with `seuoffice convert <file> --to odt`"
    } else {
        ""
    };
    Err(format!(
        "a {} session must be saved as {wanted} (got \".{ext}\"){hint}",
        family_label(family.editor())
    ))
}

fn string_list(items: &[&str]) -> JsonValue {
    JsonValue::Array(
        items
            .iter()
            .map(|item| JsonValue::String((*item).to_owned()))
            .collect(),
    )
}

/// `capabilityReport(options)`: the compact capability report for
/// `get_app_info`, editor truth plus the MCP subset. The static `mcp` block is
/// what this server *can* expose; the runtime options narrow it to what is
/// actually registered right now, so the report never advertises a tool the
/// client cannot call (`generating: false` hides the headless `create_*`
/// tools, which are opt-in). `generating` is `options.generating`: anything
/// but `Some(false)` generates.
///
/// Answers `[{ family, label, editor: { open, save, export }, mcp? }]`; `mcp`
/// holds `generate`, `save` and `read` in that order, those the family has.
pub fn capability_report(generating: Option<bool>) -> JsonValue {
    let generating = generating != Some(false);
    let mut report = Vec::new();
    for f in &FORMAT_FAMILIES {
        let mut mcp = f.mcp;
        if let Some(formats) = mcp.as_mut()
            && !generating
        {
            formats.generate = None;
        }
        let mut editor = JsObject::new();
        jset!(editor, "open" => string_list(f.editor_open), "save" => string_list(f.editor_save), "export" => string_list(f.editor_export));
        let mut entry = JsObject::new();
        jset!(entry, "family" => JsonValue::String(f.family.as_str().to_owned()), "label" => JsonValue::String(f.label.to_owned()), "editor" => JsonValue::Object(editor));
        if let Some(formats) = mcp {
            let mut out = jobj! { #obj ?"generate" => formats.generate };
            if let Some(save) = formats.save {
                out.set("save", string_list(save));
            }
            jset!(out, ?"read" => formats.read);
            if !out.is_empty() {
                entry.set("mcp", JsonValue::Object(out));
            }
        }
        report.push(JsonValue::Object(entry));
    }
    JsonValue::Array(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_family_has_its_row_at_its_own_position() {
        for f in &FORMAT_FAMILIES {
            assert_eq!(format_family(f.family).family, f.family);
        }
    }
}
