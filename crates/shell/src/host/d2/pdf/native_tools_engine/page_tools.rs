//! Native selection and option handling for PDF page tools.

use serde_json::{Map, Value, json};
use shell_contract::{IpcValue, runtime::CancelToken};
use shell_ipc_d2::pdf::tools::ToolError;

use super::super::{
    job_source::{ipc_field, ipc_flag, ipc_num, ipc_str},
    page_ops,
};

fn fail(msg: &str) -> ToolError {
    ToolError::Failed(msg.into())
}

fn page_indices(value: &str) -> Result<Vec<f64>, ToolError> {
    value
        .split(',')
        .map(|page| {
            page.trim()
                .parse::<f64>()
                .map(|n| n - 1.0)
                .map_err(|_| fail("invalid page number"))
        })
        .collect()
}

fn apply_pages(options: &IpcValue) -> Result<Value, ToolError> {
    match ipc_str(options, "applyPages") {
        Some(v) if !v.is_empty() => Ok(Value::Array(
            page_indices(v)?.into_iter().map(|n| json!(n)).collect(),
        )),
        _ => Ok(Value::Null),
    }
}

fn page_count(first: &[u8]) -> Result<u64, ToolError> {
    page_ops::call("pdf.pageCount", first, Map::new())
        .map_err(ToolError::Failed)?
        .as_u64()
        .ok_or_else(|| fail("invalid PDF page count"))
}

fn encode_inputs(inputs: &[Vec<u8>]) -> Value {
    Value::Array(inputs.iter().map(|b| page_ops::encode(b)).collect())
}

fn call_bytes(
    op: &str,
    first: &[u8],
    input: Map<String, Value>,
) -> Result<Vec<Vec<u8>>, ToolError> {
    let value = page_ops::call(op, first, input).map_err(ToolError::Failed)?;
    Ok(vec![page_ops::bytes(&value).map_err(ToolError::Failed)?])
}

fn paper(name: &str) -> Option<(f64, f64)> {
    match name {
        "A3" => Some((842.0, 1191.0)),
        "A4" => Some((595.0, 842.0)),
        "A5" => Some((420.0, 595.0)),
        "Letter" => Some((612.0, 792.0)),
        "Legal" => Some((612.0, 1008.0)),
        _ => None,
    }
}

/// Returns None when another tool implementation owns the requested operation.
pub(super) fn run(
    tool: &str,
    inputs: &[Vec<u8>],
    options: &IpcValue,
    cancel: &CancelToken,
) -> Option<Result<Vec<Vec<u8>>, ToolError>> {
    if !matches!(
        tool,
        "merge"
            | "split"
            | "extract"
            | "reverse"
            | "nup"
            | "rotate"
            | "blankPages"
            | "pageSize"
            | "splitPages"
            | "imagesToPdf"
            | "duplex"
            | "overlay"
            | "stripAnnots"
            | "toText"
    ) {
        return None;
    }
    let Some((first, rest)) = inputs.split_first() else {
        return Some(Err(fail("no input")));
    };
    let num = |k, d| ipc_num(options, k).unwrap_or(d);
    let str_opt = |k, d| ipc_str(options, k).unwrap_or(d);
    Some((|| -> Result<Vec<Vec<u8>>, ToolError> {
        let result = match tool {
            "merge" => vec![
                page_ops::merge_pdf(first, rest)
                    .map_err(ToolError::Failed)?
                    .0,
            ],
            "split" => {
                page_ops::split_pdf(first, num("chunkSize", 1.0)).map_err(ToolError::Failed)?
            }
            "extract" => {
                let pages = IpcValue::Array(
                    page_indices(str_opt("pages", ""))?
                        .into_iter()
                        .map(IpcValue::Number)
                        .collect(),
                );
                vec![page_ops::extract_pages(first, &pages).map_err(ToolError::Failed)?]
            }
            "reverse" => {
                let pages = IpcValue::Array(
                    (0..page_count(first)?)
                        .rev()
                        .map(|p| IpcValue::Number(p as f64))
                        .collect(),
                );
                vec![page_ops::extract_pages(first, &pages).map_err(ToolError::Failed)?]
            }
            "rotate" => {
                let delta = num("rotation", 90.0);
                let rotations: Vec<_> =
                    (0..page_count(first)?).map(|p| (p as f64, delta)).collect();
                vec![
                    page_ops::apply_page_edits(first, &rotations, &[], cancel)
                        .map_err(ToolError::Failed)?,
                ]
            }
            "blankPages" => {
                let pages = page_indices(str_opt("removePages", ""))?;
                vec![
                    page_ops::apply_page_edits(first, &[], &pages, cancel)
                        .map_err(ToolError::Failed)?,
                ]
            }
            "nup" => vec![
                page_ops::merge_pages(
                    first,
                    num("perSheet", 2.0),
                    str_opt("direction", "horizontal") == "horizontal",
                    ipc_flag(options, "separator"),
                )
                .map_err(ToolError::Failed)?,
            ],
            "pageSize" => {
                let (w, h) =
                    paper(str_opt("paper", "A4")).ok_or_else(|| fail("invalid paper size"))?;
                vec![page_ops::set_page_size(first, w, h).map_err(ToolError::Failed)?]
            }
            "splitPages" => {
                vec![page_ops::split_pages(first, num("perPage", 2.0)).map_err(ToolError::Failed)?]
            }
            "imagesToPdf" => {
                let name = str_opt("imagePaper", "A4");
                let paper = if name == "image" {
                    Value::Null
                } else {
                    let (w, h) = paper(name).ok_or_else(|| fail("invalid paper size"))?;
                    json!({ "w": w, "h": h })
                };
                let margin = match str_opt("margin", "small") {
                    "none" => 0,
                    "small" => 18,
                    "large" => 36,
                    _ => return Err(fail("invalid margin")),
                };
                let mut input = Map::new();
                input.insert("imagesBase64".into(), encode_inputs(inputs));
                input.insert(
                    "imageOptions".into(),
                    json!({ "paper": paper, "marginPt": margin }),
                );
                call_bytes("pdf.imagesToPdf", first, input)?
            }
            "duplex" => {
                let mut input = Map::new();
                input.insert("imagesBase64".into(), encode_inputs(inputs));
                input.insert("multiple".into(), json!(2.0 * num("sheetPages", 1.0)));
                call_bytes("pdf.duplex", first, input)?
            }
            "overlay" => {
                let background = rest.first().ok_or_else(|| fail("no background"))?;
                let mut input = Map::new();
                input.insert("otherBase64".into(), page_ops::encode(background));
                input.insert(
                    "overlayOptions".into(),
                    json!({
                        "behind": str_opt("layer", "behind") != "front",
                        "backgroundPage": num("backgroundPage", 1.0) - 1.0,
                        "pages": apply_pages(options)?
                    }),
                );
                call_bytes("pdf.overlay", first, input)?
            }
            "stripAnnots" => {
                let kinds = match ipc_field(options, "annotKinds") {
                    Some(IpcValue::Array(kinds)) => kinds
                        .iter()
                        .map(|kind| match kind {
                            IpcValue::String(k) => Ok(Value::String(k.clone())),
                            _ => Err(fail("invalid annotation kind")),
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                    _ => ["comments", "highlights", "drawings", "stamps", "other"]
                        .into_iter()
                        .map(|k| json!(k))
                        .collect(),
                };
                let mut input = Map::new();
                input.insert(
                    "stripOptions".into(),
                    json!({ "kinds": kinds, "pages": apply_pages(options)? }),
                );
                let value =
                    page_ops::call("pdf.stripAnnots", first, input).map_err(ToolError::Failed)?;
                let removed = value
                    .get("removed")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| fail("invalid annotation result"))?;
                if removed == 0 {
                    return Err(ToolError::Refusal("no-annots".into()));
                }
                vec![page_ops::bytes(&value["bytes"]).map_err(ToolError::Failed)?]
            }
            "toText" => {
                let text = page_ops::read_pdf_text(first, None).map_err(ToolError::Failed)?;
                let pages: Vec<&str> = text
                    .pages
                    .iter()
                    .map(|p| p.trim_end_matches(jscompat::is_js_space))
                    .filter(|p| !jscompat::trim(p).is_empty())
                    .collect();
                if pages.is_empty() {
                    return Err(ToolError::Refusal("no-text".into()));
                }
                vec![format!("{}\n", pages.join("\n\n")).into_bytes()]
            }
            _ => return Err(ToolError::Failed(format!("unknown PDF tool: {tool}"))),
        };
        Ok(result)
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_tools_reject_missing_input_without_calling_vendor() {
        assert_eq!(
            run("split", &[], &IpcValue::Null, &CancelToken::default()),
            Some(Err(ToolError::Failed("no input".into())))
        );
    }
}
