//! The fresh drawing builders of generate.ts, called by name. Each takes its
//! options object as `args.opts`. A builder refuses a number with no XML text
//! (`docx_engine::xml_number`); the refusal is the call's error.

use docx_engine::generate::drawing_build::{
    build_anchored_textbox_paragraph_xml, build_line_paragraph_xml, build_shape_paragraph_xml,
    build_textbox_paragraph_xml, build_word_art_paragraph_xml, inline_picture_drawing_xml,
    line_kind,
};
use serde_json::Value;

use super::{Returned, arg, required, value};

pub fn dispatch(function: &str, text: &str, args: &Value) -> Returned {
    wasm_fn! { function;
        "LINE_KINDS" => opt(line_kind(text));
        "buildLineParagraphXml" => val(build_line_paragraph_xml(&required(args, "opts")?)?);
        "inlinePictureDrawingXml" => val(inline_picture_drawing_xml(&required(args, "opts")?)?);
        "buildTextboxParagraphXml" => raw { value(build_textbox_paragraph_xml(arg(args, "opts")?.as_ref())?) };
        "buildAnchoredTextboxParagraphXml" => val(build_anchored_textbox_paragraph_xml( &required(args, "opts")?, )?);
        "buildShapeParagraphXml" => val(build_shape_paragraph_xml(&required(args, "opts")?)?);
        "buildWordArtParagraphXml" => raw { value(build_word_art_paragraph_xml(&required(args, "opts")?)?) };
        _ => Err(format!("unknown function {function}"));
    }
}
