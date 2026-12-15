//! PDF conversion host boundary. Models cross as JSON text, images as raw blobs.
mod docx;
mod extract;
mod xlsx;
use crate::invoke::{Args, InvokeEnv, rstr};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub(super) fn read<T: DeserializeOwned>(args: &Args<'_>, index: usize) -> Result<T, String> {
    let s = rstr(*args, index)?;
    if s.len() > 64 << 20 {
        return Err("PDF model exceeds limit".into());
    }
    serde_json::from_str(s).map_err(|e| format!("PDF model {index}: {e}"))
}

pub fn invoke(
    env: &mut InvokeEnv<'_>,
    name: &str,
    args: &Args<'_>,
) -> Result<Option<Value>, String> {
    if let Some(op) = name.strip_prefix("docx.") {
        return docx::invoke(env, op, args);
    }
    if let Some(op) = name.strip_prefix("extract.") {
        return extract::invoke(env, op, args);
    }
    if let Some(op) = name.strip_prefix("xlsx.") {
        return xlsx::invoke(env, op, args);
    }
    let result = match name {
        "ocrChars" => json!(pdf_converter::ocr::glyphs(
            &read::<Vec<_>>(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )?),
        "ocr" => json!(pdf_converter::ocr::recover(
            read(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )?),
        "pptxRuns" => json!(pdf_converter::pptx::runs(
            &read(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )),
        "pptxParagraph" => {
            pdf_converter::pptx::paragraph(&read(args, 0)?, read(args, 1)?, read(args, 2)?)
        }
        "pptxTable" => {
            pdf_converter::pptx::table(&read(args, 0)?, read(args, 1)?, read(args, 2)?, |n| n)?
        }
        "pptx" => {
            let pages = read::<Vec<pdf_analyzer::ir::IrPage>>(args, 0)?;
            let mut size = 0usize;
            let mut media = Vec::new();
            while let Some(v) = args.get(media.len() + 1) {
                let blob = env.blob(v)?;
                size = size.saturating_add(blob.len());
                if size > 128 << 20 {
                    return Err("PDF images exceed limit".into());
                }
                media.push(blob);
            }
            env.put_blob(pdf_converter::pptx::rebuild(&pages, &media, env.now_ms)?)
        }
        _ => return Err(format!("no function pdfConvert.{name}")),
    };
    Ok(Some(result))
}
