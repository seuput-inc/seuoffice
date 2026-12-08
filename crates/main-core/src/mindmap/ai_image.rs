//! `apps/mindmap/src/main/ai-image.ts`: image search/generation for the mind
//! map's AI panel, reusing shared types and logic from [`crate::hwp::ai_image`].

use std::cell::RefCell;

use jscompat::{JsTypeError, JsonValue};

use crate::packages::ai_search::media_call_abort::MediaCalls;
use crate::packages::ai_search::media_tools::document_media_roots;

pub use crate::hwp::ai_image::{
    GenerateImageOp, GenerateImageRequest, GenerateImageStart, finish_generate_image,
};

/// What the handler reaches outside this module.
pub trait MindmapImageHost {
    fn user_data_dir(&mut self) -> String;
    fn file_path_of(&mut self, web_contents_id: f64) -> Option<String>;
    fn subscription_statuses(&mut self) -> JsonValue;
}

/// The handler of `MINDMAP_CHANNELS.aiGenerateImage` up to the engine call.
pub fn begin_generate_image(
    host: &mut dyn MindmapImageHost,
    calls: &mut MediaCalls,
    pasted_image_dir: &str,
    sender_id: f64,
    sender_destroyed: bool,
    op: Option<&JsonValue>,
) -> Result<GenerateImageStart, JsTypeError> {
    let host_cell = RefCell::new(host);
    crate::hwp::ai_image::begin_generate_image_with(
        || host_cell.borrow_mut().user_data_dir(),
        || {
            let file = host_cell.borrow_mut().file_path_of(sender_id);
            document_media_roots(file.as_deref(), Some(pasted_image_dir))
        },
        || host_cell.borrow_mut().subscription_statuses(),
        calls,
        sender_id,
        sender_destroyed,
        op,
    )
}
