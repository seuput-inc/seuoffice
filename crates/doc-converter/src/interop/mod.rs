//! Office conversion entry points shared by the native shell and WASM.
//! Dialogs, settings, source authorization and atomic destination writes belong to the caller.

mod flow;
mod odf;
mod odp;
mod odt;
mod ppt;
mod ppt_writer;
mod styles;
mod xml;

pub const PPT_MAX_BYTES: usize = 256 * 1024 * 1024;
pub const PPT_MAX_STREAM_BYTES: usize = 128 * 1024 * 1024;

/// Conversion metadata matches the original byte codecs. The shell displays
/// legacy PPT warnings, not ODF's diagnostic drop counters as new dialogs.
#[derive(Debug)]
pub struct PresentationConversion {
    pub bytes: Vec<u8>,
    pub slides: usize,
    pub warnings: Vec<String>,
    pub dropped: Vec<(String, usize)>,
}
type Converted = PresentationConversion;

struct Stop<'a>(&'a dyn Fn() -> bool);
impl Stop<'_> {
    fn check(&self) -> Result<(), String> {
        if (self.0)() {
            Err("conversion cancelled".to_owned())
        } else {
            Ok(())
        }
    }
}

/// `.ppt` always has the original text-only disclosure; ODP drop counts are not
/// new warning dialogs. The original ingress displays only legacy PPT warnings.
pub fn convert_presentation(
    bytes: &[u8],
    legacy_ppt: bool,
) -> Result<(Vec<u8>, Vec<String>), String> {
    convert_presentation_cancellable(bytes, legacy_ppt, &|| false)
}

/// Checks cancellation between record, XML, frame, text and image operations.
/// Shared bounded ZIP/CFB validation and PPTX open/save calls are synchronous.
pub fn convert_presentation_cancellable(
    bytes: &[u8],
    legacy_ppt: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let converted = convert_detailed(bytes, legacy_ppt, cancelled)?;
    Ok((converted.bytes, converted.warnings))
}

pub fn convert_detailed(
    bytes: &[u8],
    legacy_ppt: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<PresentationConversion, String> {
    let stop = Stop(cancelled);
    stop.check()?;
    if legacy_ppt {
        ppt::convert(bytes, &stop).map_err(|error| error.to_string())
    } else {
        odp::convert(bytes, &stop)
    }
}

#[cfg(test)]
mod tests;

/// Keep presentation errors structured across the WASM boundary.
pub fn invoke(
    kind: &str,
    now: f64,
    input: &[u8],
    current: Option<&[u8]>,
    blobs: &mut Vec<Vec<u8>>,
) -> serde_json::Value {
    use serde_json::json;
    let stop = Stop(&|| false);
    let error =
        |e: ppt::Error| json!({"error":{"code":e.code,"message":e.detail.unwrap_or_default()}});
    match kind {
        "html" | "docx" | "hwp" => {
            let result = match kind {
                "hwp" => crate::hwp::convert(input, now),
                "html" => crate::html::convert(input),
                _ => crate::docx::convert(input),
            };
            match result {
                Ok(data) => {
                    blobs.push(data);
                    json!({})
                }
                Err(e) => json!({"error":{"code":e,"message":e}}),
            }
        }
        "odt" => match odt::convert(input, now, &stop) {
            Ok(word) => {
                blobs.push(word.bytes);
                json!({"blocks":word.blocks,"dropped":word.dropped})
            }
            Err(e) => json!({"error":{"code":e,"message":e}}),
        },
        "pptParse" => match ppt::parse(input, current, &stop) {
            Ok(deck) => {
                json!({"slides":deck.slides.into_iter().map(|text|json!({"textSequences":text})).collect::<Vec<_>>(),"slideWidth":deck.width,"slideHeight":deck.height,"warnings":deck.warnings})
            }
            Err(e) => error(e),
        },
        "pptChain" => match ppt::persist_chain(input, current, &stop) {
            Ok((directory, id)) => {
                json!({"directory":directory.into_iter().collect::<Vec<_>>(),"docPersistId":id})
            }
            Err(e) => error(e),
        },
        "odfLength" => json!({"length":odf::length(std::str::from_utf8(input).ok())}),
        "ppt" | "odp" => {
            let result = if kind == "ppt" {
                ppt::convert(input, &stop).map_err(error)
            } else {
                odp::convert(input, &stop).map_err(|e| json!({"error":{"code":e,"message":e}}))
            };
            match result {
                Ok(deck) => {
                    blobs.push(deck.bytes);
                    json!({"slides":deck.slides,"warnings":deck.warnings,"dropped":deck.dropped.into_iter().map(|(what,count)|json!({ "what":what,"count":count })).collect::<Vec<_>>()})
                }
                Err(e) => e,
            }
        }
        _ => json!({"error":{"code":"invalid_request","message":"Unknown converter"}}),
    }
}
