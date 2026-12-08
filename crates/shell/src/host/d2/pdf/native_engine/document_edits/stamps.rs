//! Place rasterized watermark and header/footer stamps over page contents.
use super::session::Session;
use super::{field, ipc_as_rect, number, page_idx};
use serde_json::json;
use shell_contract::IpcValue;

pub(super) fn apply(
    session: &mut Session,
    stamps: &[IpcValue],
    page_count: usize,
) -> Result<(), String> {
    for stamp in stamps {
        let Some(page) = page_idx(field(stamp, "pageIndex"), page_count) else {
            continue;
        };
        let Some(IpcValue::String(image)) = field(stamp, "image") else {
            return Err("invalid stamp image".into());
        };
        let r = ipc_as_rect(field(stamp, "rect")).ok_or("invalid stamp rectangle")?;
        session.cmd(json!({"op":"drawPng","index":page,"image":image,"x":r[0],"y":r[1],"width":r[2]-r[0],"height":r[3]-r[1],"opacity":number(field(stamp,"opacity")).unwrap_or(1.0)}))?;
    }
    Ok(())
}
