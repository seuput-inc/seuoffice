//! Reflow exports use image digests and indices into the caller's byte buffers.
//! Neither pixels nor host objects are retained between calls.
mod epub;
mod inline;
mod language;
mod manifest;
mod markdown;

use jscompat::{is_js_space as space, trim};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

const MAX_CELLS: usize = 1_000_000;
const MAX_OUTPUT: usize = 32 << 20;
const TOO_LARGE: &str = "PDF export exceeds size limit";

fn items(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn s<'a>(v: &'a V, k: &str) -> &'a str {
    v.get(k).and_then(V::as_str).unwrap_or_default()
}
fn number(v: &V, k: &str) -> usize {
    v.get(k)
        .and_then(V::as_u64)
        .and_then(|x| x.try_into().ok())
        .unwrap_or_default()
}
fn grid(table: &V) -> Result<(usize, usize), String> {
    let rows = number(table, "rowCount");
    let cols = number(table, "colCount");
    if rows.max(1).saturating_mul(cols.max(1)) > MAX_CELLS {
        return Err(TOO_LARGE.into());
    }
    Ok((rows, cols))
}
fn cell_pos(c: &V, rows: usize, cols: usize) -> Option<(usize, usize)> {
    let r = usize::try_from(c.get("row")?.as_u64()?).ok()?;
    let col = usize::try_from(c.get("col")?.as_u64()?).ok()?;
    (r < rows && col < cols).then_some((r, col))
}
fn runs_text(runs: &[V]) -> String {
    runs.iter()
        .map(|r| match s(r, "kind") {
            "lineBreak" => "\n",
            "text" => s(r, "text"),
            "math" => s(r, "latex"),
            _ => "",
        })
        .collect()
}
fn extension(b: &V) -> &'static str {
    if s(b, "mime") == "image/jpeg" {
        "jpg"
    } else {
        "png"
    }
}
fn hash(b: &V) -> Result<&str, String> {
    let h = s(b, "sha256");
    if h.len() == 64
        && h.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        Ok(h)
    } else {
        Err("invalid image digest".into())
    }
}
pub fn dispatch(op: &str, args: &V) -> Result<V, String> {
    match op {
        "guess" => Ok(json!(language::guess(s(args, "text")))),
        "sample" => Ok(json!(language::sample(args, false))),
        "languages" => Ok(json!(language::languages(args))),
        "epub" => epub::write(args),
        "markdown" => markdown::write(args),
        "match" => Ok(inline::match_math(s(args, "text"))),
        "contains" => Ok(json!(inline::contains_math(s(args, "text")))),
        "manifest" => manifest::process(args),
        _ => Err("unknown PDF export operation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_limits_precede_allocation() {
        let tree = json!({"blocks":[{"kind":"table","table":{"rowCount":999999999,"colCount":999999999}}]});
        assert_eq!(dispatch("markdown", &tree), Err(TOO_LARGE.into()));
        assert_eq!(
            dispatch("epub", &json!({"tree":tree})),
            Err(TOO_LARGE.into())
        );
    }

    #[test]
    fn markdown_notes_drain_nested_references_in_order() -> Result<(), String> {
        let t = json!({
            "blocks":[{"kind":"paragraph","runs":[{"kind":"text","bold":true,"text":"Note:"},{"kind":"text","text":"text"},{"kind":"footnoteRef","id":"b"}]}],
            "footnotes":[
                {"id":"a","blocks":[{"runs":[{"kind":"math","latex":"x"},{"kind":"text","text":"2"}]}]},
                {"id":"b","blocks":[{"runs":[{"kind":"footnoteRef","id":"a"}]}]}
            ]
        });
        let r = dispatch("markdown", &t)?;
        assert_eq!(
            r["markdown"],
            "**Note**:text[^1]\n\n[^1]: [^2]\n\n[^2]: $x$&#50;\n"
        );
        assert_eq!(r["warnings"], json!([]));
        Ok(())
    }

    #[test]
    fn page_image_alt_is_a_single_escaped_attribute() -> Result<(), String> {
        let image = |page: V| json!({"kind":"pageImage","page":page,"sha256":"a".repeat(64),"mime":"image/png","data":0});
        let mut explicit = image(json!(1));
        explicit["alt"] = json!(r#"a"<>&"#);
        let blocks = [image(json!(7)), image(json!(r#"x" title="<>&"#)), explicit];
        let entries = dispatch("epub", &json!({"tree":{"blocks":blocks},"language":"en"}))?;
        let chapter = items(&entries)
            .iter()
            .find(|e| e["path"] == "OEBPS/chapter-001.xhtml")
            .ok_or("missing chapter")?;
        let body = s(chapter, "data");
        assert!(body.contains(r#"alt="Page 7"/>"#));
        assert!(body.contains(r#"alt="Page 0"/>"#));
        assert!(!body.contains("title="));
        assert!(body.contains(r#"alt="a&quot;&lt;&gt;&amp;"/>"#));
        Ok(())
    }

    #[test]
    fn epub_page_markers_follow_heading_and_links_resolve_across_chapters() -> Result<(), String> {
        let t = json!({
            "blocks":[
                {"kind":"paragraph","runs":[{"kind":"text","href":"#page=3","text":"go"}]},
                {"kind":"pageBreak","page":3},
                {"kind":"heading","id":"h","level":2,"runs":[{"kind":"text","text":"A & B"}]},
                {"kind":"heading","translationOf":"h","level":2,"runs":[{"kind":"text","text":"C"}]},
                {"kind":"pageBreak","page":3}
            ]
        });
        let r = dispatch("epub", &json!({"tree":t,"language":"en"}))?;
        let data = |name: &str| {
            items(&r)
                .iter()
                .find(|v| v["path"] == name)
                .map(|v| s(v, "data"))
                .unwrap_or_default()
        };
        assert!(data("OEBPS/chapter-001.xhtml").contains("href=\"chapter-002.xhtml#page-3\""));
        let body = data("OEBPS/chapter-002.xhtml");
        assert!(body.contains("id=\"page-3-2\""));
        assert!(body.contains("class=\"translation\">C</h2>"));
        let nav = data("OEBPS/nav.xhtml");
        assert!(nav.contains(">A &amp; B</a>"));
        assert!(!nav.contains(">C</a>"));
        assert_eq!(data("OEBPS/chapter-003.xhtml"), "");
        Ok(())
    }

    #[test]
    fn manifest_rejects_traversal_and_disk_conflicts() {
        let digest = "a".repeat(64);
        let raw = json!({"version":1,"files":[{"name":"a.png","sha256":digest}]}).to_string();
        for name in ["a.png", "../a.png", "..\\a.png", "reserved"] {
            let args = json!({"text":raw,"reserved":["reserved"],"documentName":"a.md","records":[{"name":name,"sha256":"b".repeat(64)}]});
            assert!(dispatch("manifest", &args).is_err())
        }
    }

    #[test]
    fn blank_headings_do_not_override_the_document_title() -> Result<(), String> {
        let t = json!({"tree":{"blocks":[{"kind":"heading","level":1,"runs":[]},{"kind":"heading","level":2,"runs":[{"kind":"text","text":"Subtitle"}]}]},"title":"Book","language":"en"});
        let files = dispatch("epub", &t)?;
        let chapter = items(&files)
            .iter()
            .find(|i| i["path"] == "OEBPS/chapter-001.xhtml")
            .ok_or("chapter")?;
        assert!(s(chapter, "data").contains("<title>Book</title>"));
        Ok(())
    }
    #[test]
    fn preserve_heading_marker_spacing_without_solid_text() -> Result<(), String> {
        let t = json!({"blocks":[{"kind":"heading","level":1,"runs":[{"kind":"footnoteRef","id":"x","marker":"-"},{"kind":"text","text":"\u{a0}"},{"kind":"text","text":" ","bold":true}]}]});
        assert_eq!(dispatch("markdown", &t)?["markdown"], "# -&nbsp;\n");
        Ok(())
    }
}
