use super::read;
use crate::invoke::{Args, InvokeEnv};
use pdf_converter::docx;
use serde_json::{Value, json};
pub(super) fn invoke(
    env: &mut InvokeEnv<'_>,
    name: &str,
    args: &Args<'_>,
) -> Result<Option<Value>, String> {
    let measure = |text: &str, family: &str, size: f64, bold: bool, italic: bool| {
        env.callback("measure", &json!([text, family, size, bold, italic]))
            .map(|v| v.as_f64())
    };
    let v = match name {
        "blocks" => {
            let pages = read::<Vec<_>>(args, 0)?;
            let slots = read::<Vec<_>>(args, 1)?;
            docx::blocks(&pages, &slots, &measure)?
        }
        "scanSizes" => json!(
            read::<Vec<_>>(args, 0)?
                .into_iter()
                .map(docx::scan_size)
                .collect::<Vec<_>>()
        ),
        "families" => json!(docx::fonts::substitutions(
            read(args, 0)?,
            |s| env.callback("installed", &json!([s])).map(|v| v == true),
            |s| env.callback("normalize", &json!([s])).and_then(|v| v
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "Invalid font name".to_owned()))
        )?),
        "highlight" => json!(docx::highlight(&read::<String>(args, 0)?)),
        "base64" => {
            let bytes = env.blob(args.get(0).ok_or("missing bytes")?)?;
            if bytes.len() > 64 << 20 {
                return Err("PDF Word image exceeds limit".into());
            }
            json!(jscompat::base64(bytes))
        }
        "fit" => {
            let mut b = read(args, 0)?;
            docx::fit(&mut b, read(args, 1)?, read(args, 2)?, &measure)?;
            json!(
                b.lines
                    .iter()
                    .flat_map(|l| &l.spans)
                    .map(|s| (s.font_size, s.char_spacing_pt))
                    .collect::<Vec<_>>()
            )
        }
        _ => return Err(format!("Unknown PDF Word operation {name}")),
    };
    Ok(Some(v))
}
