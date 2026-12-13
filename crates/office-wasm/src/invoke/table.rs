//! Dispatch table for `@seuoffice/docx-engine` exports (`Command::Invoke`).
//!
//! Each row reads positional JSON arguments by Rust parameter types, calls
//! the `docx_engine` port, and answers by its return type. `None` is JSON
//! `null`; the binding turns it into `undefined` where TypeScript expects it.
#![allow(dead_code, unused_variables, unused_mut, clippy::all)]

use docx_engine as de;
use serde_json::{Value, json};

use super::{
    Args, InvokeEnv, Out, at, field, num, nums, onum, onums, opt, ostr, put, req, routes, rstr,
    to_json,
};

/// A spin count as the TypeScript receives it: any value, `unknown`.
fn spin_count(raw: Option<&Value>) -> de::protection::SpinCount {
    use de::protection::SpinCount;
    match raw {
        None | Some(Value::Null) => SpinCount::Missing,
        Some(Value::Number(number)) => SpinCount::Number(number.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(text)) => SpinCount::Text(text.clone()),
        Some(other) => SpinCount::Other(other.to_string()),
    }
}

/// `maxNestedTags` of xml-utils.ts's parser.
const MAX_NESTED_TAGS: usize = 100;

/// An XNode argument: the XML of the element, parsed.
fn xnode(args: Args<'_>, index: usize) -> Result<ooxml_xml::XNode, String> {
    oxnode(args, index)?.ok_or_else(|| format!("TypeError: argument {index} is missing"))
}

/// An XNode as the TypeScript holds it: `{ name: [children], ':@': { attr: value } }`, a text node as `{ '#text': text }`.
fn node_value(node: &ooxml_xml::XNode) -> Value {
    let mut object = serde_json::Map::new();
    match node {
        ooxml_xml::XNode::Text(text) => {
            object.insert("#text".to_owned(), Value::String(text.clone()));
        }
        ooxml_xml::XNode::Element(element) => {
            object.insert(
                element.name.clone(),
                Value::Array(element.children.iter().map(node_value).collect()),
            );
            if !element.attrs.is_empty() {
                let attrs = element
                    .attrs
                    .iter()
                    .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                    .collect();
                object.insert(":@".to_owned(), Value::Object(attrs));
            }
        }
    }
    Value::Object(object)
}

fn oxnode(args: Args<'_>, index: usize) -> Result<Option<ooxml_xml::XNode>, String> {
    let Some(xml) = opt::<String>(args, index)? else {
        return Ok(None);
    };
    let nodes =
        ooxml_xml::parse_ordered(&xml, MAX_NESTED_TAGS).map_err(|error| error.to_string())?;
    Ok(nodes.into_iter().next())
}

/// The parts of a package before a function that writes into it ran.
fn snapshot(package: &ooxml_pkg::Package) -> std::collections::HashMap<String, Vec<u8>> {
    package
        .parts()
        .iter()
        .filter(|part| !part.is_dir)
        .filter_map(|part| {
            part.bytes()
                .ok()
                .map(|b| (part.name.to_string(), b.to_vec()))
        })
        .collect()
}

/// What a function changed in its package: `[name, text | blob | null]` per part written or removed.
fn changes(
    env: &mut InvokeEnv<'_>,
    mut before: std::collections::HashMap<String, Vec<u8>>,
    package: &ooxml_pkg::Package,
) -> Value {
    let mut out = Vec::new();
    for part in package.parts().iter().filter(|part| !part.is_dir) {
        let Ok(bytes) = part.bytes() else { continue };
        if before.remove(part.name.as_str()).as_deref() == Some(bytes) {
            continue;
        }
        let content = match std::str::from_utf8(bytes) {
            Ok(text) => Value::String(text.to_owned()),
            Err(_) => env.put_blob(bytes.to_vec()),
        };
        out.push(json!([part.name.as_str(), content]));
    }
    for name in before.into_keys() {
        out.push(json!([name, Value::Null]));
    }
    Value::Array(out)
}

pub fn invoke(env: &mut InvokeEnv<'_>, name: &str, args: Args<'_>) -> Out {
    docx_invoke! { env, name, args;
        "altChunkKind" => val(de::alt_chunk::alt_chunk_kind(rstr(args, 0)?, ostr(args, 1)?, env.blob(at(args, 2))?));
        "altChunkPartPath" => val(de::alt_chunk::alt_chunk_part_path(&req::<jscompat::JsMap<de::package::RelInfo>>(args, 0)?, rstr(args, 1)?, ostr(args, 2)?));
        "altChunkToDocx" => raw { let p0 = routes::package_of(env, at(args, 0))?; let p1: jscompat::JsMap<de::package::RelInfo> = req(args, 1)?; let p2 = rstr(args, 2)?; let p3 = rstr(args, 3)?; let r = de::parse::alt_chunk_to_docx(&p0, &p1, p2, p3, &env.media) .map_err(|error| error.to_string())?; Ok(Some(match r { Some(bytes) => env.put_blob(bytes), None => Value::Null, })) };
        "anchoredInkRunXml" => raw { let p0: de::model::NewInkImage = req(args, 0)?; let p1 = rstr(args, 1)?; let p2: jscompat::JsNum = req(args, 2)?; let r = de::ink::anchored_ink_run_xml(&p0, p1, p2).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "anchorRelH" => val(de::vml::anchor_rel_h(ostr(args, 0)?));
        "anchorRelV" => val(de::vml::anchor_rel_v(ostr(args, 0)?));
        "applyImageWrap" => val(de::generate::drawing_patch::apply_image_wrap( rstr(args, 0)?, opt::<de::model::ImageWrap>(args, 1)?, opt::<de::generate::drawing_patch::PosOffset>(args, 2)?.as_ref(), opt::<de::generate::drawing_patch::MarginAlign>(args, 3)?.as_ref(), onum(args, 4)?, ));
        "applyImageZOrder" => val(de::generate::drawing_patch::apply_image_z_order(rstr(args, 0)?, onum(args, 1)?));
        "applyPageNumType" => err(de::save::save::section_write::apply_page_num_type(rstr(args, 0)?, ostr(args, 1)?, onum(args, 2)?));
        "applyPropertyChanges" => raw { let mut p0 = routes::package_of(env, at(args, 0))?; let before = snapshot(&p0); let p1: de::save::features::doc_properties_write::PropertyChanges = req(args, 1)?; let r = de::save::features::doc_properties_write::apply_property_changes(&mut p0, &p1) .map_err(|error| error.to_string())?; let parts = changes(env, before, &p0); Ok(Some(json!({ "$result": Value::Null, "$parts": parts }))) };
        "applyProtectedLeadingBreaks" => raw { let mut blocks: Vec<de::model::Block> = req(args, 0)?; de::block_passes::apply_protected_leading_breaks(&mut blocks) .map_err(|error| error.to_string())?; put(blocks) };
        "applyRemoveParts" => raw { let mut p0 = routes::package_of(env, at(args, 0))?; let before = snapshot(&p0); let p1: de::save::parts::remove_parts::RemovePartsOptions = req(args, 1)?; let r = de::save::parts::remove_parts::apply_remove_parts(&mut p0, &p1) .map_err(|error| error.to_string())?; let parts = changes(env, before, &p0); Ok(Some(json!({ "$result": to_json(&r)?, "$parts": parts }))) };
        "applyRevisionResolutions" => err(de::revision_xml::apply_revision_resolutions(rstr(args, 0)?, opt::<serde_json::Value>(args, 1)?.as_ref()));
        "applySectionSettings" => err(de::save::save::section_write::apply_section_settings(rstr(args, 0)?, &req::<de::model::SectionSettings>(args, 1)?));
        "applySectionStartType" => err(de::save::save::section_write::apply_section_start_type(rstr(args, 0)?, rstr(args, 1)?));
        "applyShapeWrapAt" => val(de::generate::drawing_patch::apply_shape_wrap_at(rstr(args, 0)?, &req::<de::generate::drawing_patch::ShapeDrawingLocation>(args, 1)?, opt::<de::model::ImageWrap>(args, 2)?, onum(args, 3)?));
        "applyShapeZOrderAt" => val(de::generate::drawing_patch::apply_shape_z_order_at(rstr(args, 0)?, &req::<de::generate::drawing_patch::ShapeDrawingLocation>(args, 1)?, num(args, 2)?));
        "applyTitlePg" => err(de::save::save::section_write::apply_title_pg(rstr(args, 0)?, req::<bool>(args, 1)?));
        "applyTrackedChangesXml" => err(de::revision_xml::apply_tracked_changes_xml(rstr(args, 0)?, rstr(args, 1)?, opt::<serde_json::Value>(args, 2)?.as_ref()));
        "balanceFieldChars" => val(de::field_balance::balance_field_chars(rstr(args, 0)?));
        "bibliographyLine" => val(de::sources::bibliography_line(&req::<de::sources::SourceInfo>(args, 0)?));
        "buildAnchoredTextboxParagraphXml" => err(de::generate::drawing_build::build_anchored_textbox_paragraph_xml(&req::<de::generate::drawing_build::AnchoredTextboxOptions>(args, 0)?));
        "buildBlankDocx" => raw { let p0: de::blank::BlankDocxOptions = req(args, 0)?; let p1 = num(args, 1)?; let r = de::blank::build_blank_docx(&p0, p1).map_err(|error| error.to_string())?; Ok(Some(env.put_blob(r))) };
        "buildChartPartXml" => err(de::save::features::chart_write::build_chart_part_xml(&req::<de::model::NewChart>(args, 0)?, rstr(args, 1)?));
        "buildChartWorkbookXlsxBase64" => raw { let p0: Vec<String> = req(args, 0)?; let p1: Vec<de::model::NewChartSeriesItem> = req(args, 1)?; let p2 = num(args, 2)?; let r = de::save::features::chart_write::build_chart_workbook_xlsx_base64(&p0, &p1, p2) .map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "buildContentControlXml" => err(de::save::features::content_control::build_content_control_xml(&req::<de::save::features::content_control::ContentControlSpec>(args, 0)?));
        "buildLineParagraphXml" => err(de::generate::drawing_build::build_line_paragraph_xml(&req::<de::generate::drawing_build::LineOptions>(args, 0)?));
        "buildNotesXml" => err(de::save::save::notes_write::build_notes_xml(req::<de::notes::NoteKind>(args, 0)?, &req::<Vec<de::model::NoteInfo>>(args, 1)?, ostr(args, 2)?));
        "buildShapeParagraphXml" => err(de::generate::drawing_build::build_shape_paragraph_xml(&req::<de::generate::drawing_build::ShapeOptions>(args, 0)?));
        "buildTextboxParagraphXml" => err(de::generate::drawing_build::build_textbox_paragraph_xml(opt::<de::generate::drawing_build::TextboxOptions>(args, 0)?.as_ref()));
        "buildWordArtParagraphXml" => err(de::generate::drawing_build::build_word_art_paragraph_xml(&req::<de::generate::drawing_build::WordArtOptions>(args, 0)?));
        "builtInHeadingStyleUpsert" => val(de::save::parts::style_upsert::built_in_heading_style_upsert(num(args, 0)?, ostr(args, 1)?));
        "canonicalXmlSyntax" => val(ooxml_pkg::canonical_xml_syntax(rstr(args, 0)?));
        "citationText" => val(de::sources::citation_text(&req::<de::sources::SourceInfo>(args, 0)?));
        "cleanMoveRangeMarkers" => val(de::revision_xml::clean_move_range_markers(rstr(args, 0)?));
        "clearHiddenMarks" => raw { let p0 = env.blob(at(args, 0))?; let p1 = num(args, 1)?; let r = de::hidden_content::clear_hidden_marks(p0, p1) .map_err(|error| error.to_string())?; Ok(Some(env.put_blob(r))) };
        "colorNodeHex" => val(de::drawing_geometry::fill::color_node_hex(oxnode(args, 0)?.as_ref(), opt::<de::theme::ThemeColors>(args, 1)?.as_ref()));
        "compareBlocks" => raw { let original: Vec<de::model::Block> = req(args, 0)?; let revised: Vec<de::model::Block> = req(args, 1)?; let xml: String = req(args, 2)?; let options = de::save::features::compare::CompareOptions::from_json(args.get(3)); let now: String = req(args, 4)?; put(de::save::features::compare::compare_block_lists( &original, &revised, &xml, &options, &now, )) };
        "compareOperands" => err(de::save::features::mail_merge::compare_operands(rstr(args, 0)?, rstr(args, 1)?, rstr(args, 2)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 3)?));
        "computeListMarkerInfos" => val(de::list_markers::compute_list_marker_infos(&req::<Vec<de::list_markers::ListItemRef>>(args, 0)?, &req::<jscompat::JsMap<de::numbering::NumberingDef>>(args, 1)?));
        "computeListMarkers" => route(routes::compute_list_markers);
        "computeListValues" => val(de::list_markers::compute_list_values(&req::<Vec<de::list_markers::ListItemRef>>(args, 0)?, &req::<jscompat::JsMap<de::numbering::NumberingDef>>(args, 1)?));
        "conditionHolds" => err(de::save::features::mail_merge::condition_holds(rstr(args, 0)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 1)?));
        "controlEffect" => err(de::save::features::mail_merge::control_effect(rstr(args, 0)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 1)?));
        "countTrackedChangesXml" => val(de::revision_xml::count_tracked_changes_xml(rstr(args, 0)?));
        "customEnumItems" => val(de::list_markers::custom_enum_items(rstr(args, 0)?));
        "customLevelFromNumberingLevel" => val(de::blank::custom_level_from_numbering_level(&req::<de::numbering::NumberingLevel>(args, 0)?));
        "customLevelXml" => val(de::blank::custom_level_xml(&req::<de::blank::CustomNumberingLevel>(args, 0)?, num(args, 1)?));
        "decodeEntities" => val(de::xml_text::decode_entities(rstr(args, 0)?));
        "decodeHtmlBytes" => val(de::alt_chunk::decode_html_bytes(env.blob(at(args, 0))?));
        "decodeMhtToHtml" => err(de::alt_chunk::decode_mht_to_html(env.blob(at(args, 0))?));
        "decodeQuotedPrintable" => raw { let p0 = rstr(args, 0)?; let r = de::alt_chunk::decode_quoted_printable(p0); Ok(Some(env.put_blob(r))) };
        "decodeSymbolChar" => val(de::symbol_fonts::decode_symbol_char(rstr(args, 0)?, num(args, 1)?));
        "decodeSymbolText" => val(de::symbol_fonts::decode_symbol_text(rstr(args, 0)?, rstr(args, 1)?, req::<bool>(args, 2)?));
        "dedupeStyleRefs" => err(ooxml_pkg::dedupe_style_refs(rstr(args, 0)?));
        "deobfuscateOdttf" => route(routes::deobfuscate_odttf);
        "docxHoldsHiddenContent" => err(de::hidden_content::docx_holds_hidden_content(env.blob(at(args, 0))?));
        "editedCommentModelText" => err(de::settings::edited_comment_model_text(rstr(args, 0)?, rstr(args, 1)?));
        "elementInner" => val(de::xml_tag::element_inner(rstr(args, 0)?));
        "eqFieldToOmml" => val(de::eq_field::eq_field_to_omml(rstr(args, 0)?));
        "fieldDisplayOf" => err(de::fields::display::field_display_of(rstr(args, 0)?, opt::<jscompat::JsMap<de::styles::StyleInfo>>(args, 1)?.as_ref(), opt::<de::resolve::ResolveCtx>(args, 2)?.as_ref()));
        "findChartWorkbookPath" => route(routes::find_chart_workbook_path);
        "findInkRuns" => val(de::ink::find_ink_runs(rstr(args, 0)?));
        "formatNumber" => val(de::list_markers::format_number(num(args, 0)?, rstr(args, 1)?, ostr(args, 2)?));
        "generateCaptionXml" => val(de::generate::fields::generate_caption_xml(rstr(args, 0)?, req::<jscompat::JsNum>(args, 1)?, rstr(args, 2)?));
        "generateIndexFieldXml" => err(de::generate::fields::generate_index_field_xml(&req::<Vec<String>>(args, 0)?, rstr(args, 1)?));
        "generateParagraphXml" => raw { let block: de::model::GeneratedBlock = req(args, 0)?; let ctx = args.get(1).ok_or("TypeError: ctx is missing")?; let heading: de::model::MapEntries<jscompat::JsNum, String> = field(ctx, "headingStyleIds")?.ok_or("TypeError: ctx.headingStyleIds is missing")?; let list_style: Option<String> = field(ctx, "listParagraphStyleId")?; let has = |key: &str| ctx.get(key).is_some_and(|value| !value.is_null()); let host = &*env; let failed: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None); let ask = |name: &str, arguments: Value| -> Value { host.callback(name, &arguments).unwrap_or_else(|error| { failed.borrow_mut().get_or_insert(error); Value::Null }) }; let mut hyperlink = |href: &str| -> String { match ask("allocateHyperlinkRel", json!([href])) { Value::String(rel) => rel, other => other.to_string(), } }; let mut bookmark = |name: &str| -> f64 { ask("allocateBookmarkId", json!([name])) .as_f64() .unwrap_or(f64::NAN) }; let mut revision = || -> String { match ask("allocateRevisionId", json!([])) { Value::String(id) => id, other => other.to_string(), } }; let xml = { let mut context = de::generate::paragraph::GenerateContext { heading_style_ids: &heading, list_paragraph_style_id: list_style.as_deref(), allocate_hyperlink_rel: &mut hyperlink, allocate_bookmark_id: if has("allocateBookmarkId") { Some(&mut bookmark) } else { None }, allocate_revision_id: if has("allocateRevisionId") { Some(&mut revision) } else { None }, part: None, }; de::generate::paragraph::generate_paragraph_xml(&block, &mut context)? }; if let Some(error) = failed.into_inner() { return Err(error); } put(xml) };
        "generateTableModelXml" => raw { let model: de::model::TableModel = req(args, 0)?; let original: Option<String> = opt(args, 1)?; put( de::generate::table::generate_table_model_xml(&model, original.as_deref(), None) .map_err(|error| error.to_string())?, ) };
        "generateTableXml" => val(de::generate::table::generate_table_xml(num(args, 0)?, num(args, 1)?, req::<de::generate::table::TableGenOptions>(args, 2)?));
        "generateTocFieldXml" => val(de::generate::fields::generate_toc_field_xml(&req::<Vec<de::generate::fields::TocEntry>>(args, 0)?));
        "hasDuplicateStyleRefs" => err(ooxml_pkg::has_duplicate_style_refs(rstr(args, 0)?));
        "hashProtectionPassword" => raw { let password: String = req(args, 0)?; let spin = spin_count(args.get(1)); let salt = env.blob(at(args, 2))?; put( de::protection::hash_protection_password(&password, &spin, salt) .map_err(|error| error.to_string())?, ) };
        "hasUniversalMeasures" => val(ooxml_pkg::has_universal_measures(rstr(args, 0)?));
        "hasWithheldTrace" => val(de::withheld::has_withheld_trace(rstr(args, 0)?));
        "hfMovablePictureFrag" => val(de::parse::tables::hf::hf_movable_picture_frag(rstr(args, 0)?));
        "hfReferenceRId" => val(de::section::read::hf_reference_r_id(rstr(args, 0)?));
        "hfReferenceTags" => val(de::section::read::hf_reference_tags(rstr(args, 0)?, req::<de::section::read::HfKind>(args, 1)?));
        "hfReferenceType" => val(de::section::read::hf_reference_type(rstr(args, 0)?));
        "hiddenRunProperties" => val(de::withheld::hidden_run_properties(rstr(args, 0)?));
        "ifBranch" => err(de::save::features::mail_merge::if_branch(rstr(args, 0)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 1)?));
        "injectInkRunsIntoParagraph" => val(de::ink::inject_ink_runs_into_paragraph(rstr(args, 0)?, rstr(args, 1)?));
        "injectIntoSectPr" => val(de::save::save::section_write::inject_into_sect_pr(rstr(args, 0)?, rstr(args, 1)?));
        "inlineEqFieldResults" => val(de::eq_field::inline_eq_field_results(rstr(args, 0)?));
        "inlinePictureDrawingXml" => err(de::generate::drawing_build::inline_picture_drawing_xml(&req::<de::generate::drawing_build::InlinePictureXmlOptions>(args, 0)?));
        "inlineRunsXml" => raw { let runs: Vec<de::model::Run> = req(args, 0)?; let written: Vec<String> = opt(args, 1)?.unwrap_or_default(); let fragments: Vec<(usize, String)> = opt(args, 2)?.unwrap_or_default(); let mut options = de::generate::runs::RunsXmlOptions { written: written.into_iter().collect(), fragments: fragments.into_iter().collect(), part: None, }; let xml = de::generate::runs::inline_runs_xml_with(&runs, &mut options) .map_err(|error| error.to_string())?; let mut written: Vec<String> = options.written.into_iter().collect(); written.sort(); Ok(Some(json!({ "xml": xml, "written": written }))) };
        "inlineWrapContentLocked" => val(de::inline_opaque::inline_wrap_content_locked(&req::<de::model::InlineWrap>(args, 0)?));
        "isContentControlLock" => val(de::save::features::content_control::is_content_control_lock(rstr(args, 0)?));
        "isLazyMediaPart" => route(routes::is_lazy_media_part);
        "isPictureWatermark" => val(de::watermark::is_picture_watermark(&req::<de::watermark::Watermark>(args, 0)?));
        "isSfnt" => route(routes::is_sfnt);
        "isSymbolFont" => val(de::symbol_fonts::is_symbol_font(ostr(args, 0)?));
        "keepsHangulKanaSingle" => route(routes::keeps_hangul_kana_single);
        "latexToOmml" => err(omml::latex_to_omml(rstr(args, 0)?));
        "lazyMediaHashOf" => val(de::lazy_media::lazy_media_hash_of(env.blob(at(args, 0))?));
        "lazyMediaPlaceholder" => raw { let p0 = rstr(args, 0)?; let r = de::lazy_media::lazy_media_placeholder(p0).map_err(|error| error.to_string())?; Ok(Some(env.put_blob(r))) };
        "lazyMediaUrl" => route(routes::lazy_media_url);
        "lineNumberingOf" => val(de::section::read::line_numbering_of(rstr(args, 0)?));
        "lumHex" => val(de::chart::lum_hex(rstr(args, 0)?, num(args, 1)?, num(args, 2)?));
        "markerFallbackFace" => val(de::list_markers::marker_fallback_face(rstr(args, 0)?, rstr(args, 1)?));
        "markerTabAdvance" => val(de::list_markers::marker_tab_advance(num(args, 0)?, num(args, 1)?, num(args, 2)?, num(args, 3)?, &nums(args, 4)?));
        "mathParagraphXml" => val(omml::math_paragraph_xml(rstr(args, 0)?, ostr(args, 1)?));
        "mathTokensOf" => val(omml::math_tokens_of(rstr(args, 0)?));
        "mergeBlockTree" => err(de::save::features::mail_merge::merge_block_tree(&req::<Vec<de::model::Block>>(args, 0)?, &req::<de::save::features::mail_merge::MergeData>(args, 1)?));
        "mergeCellParaFormat" => err(de::generate::props::merge_cell_para_format(rstr(args, 0)?, &req::<de::model::ParaFormat>(args, 1)?, opt::<de::model::ParaFormat>(args, 2)?.as_ref()));
        "mergeDataFromRows" => val(de::save::features::mail_merge::merge_data_from_rows(&req::<Vec<Vec<String>>>(args, 0)?));
        "mergeDefaultFontsXml" => err(de::save::parts::style_upsert::merge_default_fonts_xml(rstr(args, 0)?, &req::<de::save::parts::style_upsert::DefaultFonts>(args, 1)?));
        "mergeFieldInstruction" => val(de::save::features::mail_merge::merge_field_instruction(rstr(args, 0)?));
        "mergeFieldName" => val(de::save::features::mail_merge::merge_field_name(rstr(args, 0)?));
        "mergeFieldSwitches" => val(de::save::features::mail_merge::merge_field_switches(rstr(args, 0)?));
        "mergeFieldText" => val(de::save::features::mail_merge::merge_field_text(rstr(args, 0)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 1)?));
        "mergeLevelXml" => val(de::blank::merge_level_xml(rstr(args, 0)?, &req::<de::blank::CustomNumberingLevel>(args, 1)?, num(args, 2)?));
        "mergeOutputFileName" => val(de::save::features::mail_merge::merge_output_file_name(rstr(args, 0)?, &req::<de::save::features::mail_merge::MergeRecord>(args, 1)?, &req::<Vec<String>>(args, 2)?));
        "mergePPrFormat" => err(de::generate::props::merge_p_pr_format( rstr(args, 0)?, opt::<de::model::ParaFormat>(args, 1)?.as_ref(), opt::<de::model::ParaFormat>(args, 2)?.as_ref(), opt::<Vec<String>>(args, 3)?.as_deref(), ));
        "mergeRecords" => err(de::save::features::mail_merge::merge_records(&req::<Vec<de::model::Block>>(args, 0)?, &req::<de::save::features::mail_merge::MergeData>(args, 1)?, req::<usize>(args, 2)?));
        "mergeRPrModel" => err(de::generate::rpr::merge_r_pr_model(rstr(args, 0)?, &req::<de::model::Run>(args, 1)?, req::<bool>(args, 2)?));
        "mergeRuns" => val(de::props::merge_runs(&req::<Vec<de::props::Run>>(args, 0)?));
        "mergeStyleBorders" => val(de::props::borders::merge_style_borders(&req::<de::props::borders::ParaBorderSides>(args, 0)?, opt::<de::props::borders::ParaBorderModel>(args, 1)?.as_ref()));
        "mergeStyleXml" => err(de::save::parts::style_upsert::merge_style_xml(ostr(args, 0)?, &req::<de::save::parts::style_upsert::StyleUpsert>(args, 1)?));
        "missingHeadingLevels" => val(de::save::save::helpers::missing_heading_levels(&req::<Vec<de::save::save::types::SaveBlock>>(args, 0)?, &req::<de::model::MapEntries<jscompat::JsNum, String>>(args, 1)?));
        "needsOoxmlNormalization" => val(ooxml_pkg::needs_ooxml_normalization(rstr(args, 0)?));
        "newDocumentAppPropertiesXml" => route(routes::new_document_app_properties_xml);
        "newDocumentCorePropertiesXml" => route(routes::new_document_core_properties_xml);
        "nextContentControlId" => err(de::save::features::content_control::next_content_control_id(rstr(args, 0)?));
        "nextNoteId" => val(de::notes::next_note_id(&req::<Vec<de::notes::NoteInfo>>(args, 0)?));
        "normalizeOoxmlXml" => val(ooxml_pkg::normalize_ooxml_xml(rstr(args, 0)?));
        "noteModelText" => val(de::notes::note_model_text(&req::<Vec<Vec<de::model::NoteRun>>>(args, 0)?));
        "notePropsFromXml" => val(de::section::read::note_props_from_xml(rstr(args, 0)?, req::<de::section::read::NotePrTag>(args, 1)?));
        "numberingLevelFromCustom" => val(de::blank::numbering_level_from_custom(&req::<de::blank::CustomNumberingLevel>(args, 0)?, ostr(args, 1)?));
        "ommlEndsWithBreak" => val(omml::omml_ends_with_break(rstr(args, 0)?));
        "ommlFragmentsOf" => val(omml::omml_fragments_of(rstr(args, 0)?));
        "ommlToLatex" => val(omml::omml_to_latex(rstr(args, 0)?));
        "ommlToMathML" => val(omml::omml_to_mathml(rstr(args, 0)?));
        "onOffTagIn" => err(de::xml_text::on_off_tag_in(rstr(args, 0)?, rstr(args, 1)?));
        "pageBordersXml" => val(de::save::save::section_write::page_borders_xml(opt::<de::model::SectionSettingsPageBorderProps>(args, 0)?.as_ref()));
        "paperSizeForLocale" => val(de::blank::paper_size_for_locale(ostr(args, 0)?));
        "paperSizeForRegion" => val(de::blank::paper_size_for_region(ostr(args, 0)?));
        "paraCsFormat" => route(routes::para_cs_format);
        "paraMarkColor" => val(de::generate::props::para_mark_color(rstr(args, 0)?));
        "paraMarkRevisionXml" => raw { let kind: String = req(args, 0)?; let record: Option<String> = opt(args, 1)?; let host = &*env; let failed: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None); let ask = |name: &str, arguments: Value| -> Value { host.callback(name, &arguments).unwrap_or_else(|error| { failed.borrow_mut().get_or_insert(error); Value::Null }) }; let mut mint = || -> String { match ask("mintId", json!([])) { Value::String(id) => id, other => other.to_string(), } }; let xml = de::generate::props::para_mark_revision_xml(&kind, record.as_deref(), &mut mint); if let Some(error) = failed.into_inner() { return Err(error); } put(xml) };
        "paragraphDiff" => val(de::paragraph_diff::paragraph_diff(&req::<Vec<u32>>(args, 0)?, &req::<Vec<u32>>(args, 1)?));
        "parseAppPropertiesXml" => err(de::doc_properties::parse_app_properties_xml(rstr(args, 0)?));
        "parseChartPartXml" => err(de::chart::parse_chart_part_xml(rstr(args, 0)?, rstr(args, 1)?, opt::<de::theme::ThemeColors>(args, 2)?.as_ref()));
        "parseCorePropertiesXml" => err(de::doc_properties::parse_core_properties_xml(rstr(args, 0)?));
        "parseCustomPropertiesXml" => val(de::doc_properties::parse_custom_properties_xml(rstr(args, 0)?));
        "parseCustomPropertyTypesXml" => val(de::doc_properties::parse_custom_property_types_xml(rstr(args, 0)?));
        "parseEntry" => raw { let xml = rstr(args, 0)?; Ok(de::withheld::parse_entry(xml) .as_ref() .map(node_value)) };
        "parseFontTable" => route(routes::parse_font_table);
        "parseLazyMediaUrl" => err(de::lazy_media::parse_lazy_media_url(rstr(args, 0)?));
        "parseNotesXml" => raw { let xml: String = req(args, 0)?; let kind: de::notes::NoteKind = req(args, 1)?; match args.get(2) { None | Some(Value::Null) => put(de::notes::parse_notes_xml(&xml, kind)), Some(Value::String(standalone)) if standalone == "standalone" => put( de::parse::text::notes_part::parse_notes_standalone(&xml, kind) .map_err(|error| error.to_string())?, ), Some(_) => { let host = &*env; let mut read = |p_xml: &str| -> Result<de::notes::NoteParagraph, String> { let answer = host.callback("read", &json!([p_xml]))?; serde_json::from_value(answer).map_err(|error| format!("TypeError: read: {error}")) }; put(de::notes::parse_notes_xml_with( &xml, kind, &mut read, )?) } } };
        "parsePropertyChanges" => raw { let input: Value = req(args, 0)?; put( de::save::features::doc_properties_write::parse_property_changes(&input)? .to_json(), ) };
        "parseProtection" => err(de::settings::parse_protection(&routes::package_of(env, at(args, 0))?));
        "parseSourcesXml" => val(de::sources::parse_sources_xml(rstr(args, 0)?));
        "parseWriteProtection" => raw { let p0 = routes::package_of(env, at(args, 0))?; let r = de::settings::parse_write_protection(&p0).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "parseZoteroDocumentDataXml" => val(de::doc_properties::zotero::parse_zotero_document_data_xml(rstr(args, 0)?));
        "partXmlSpacePreserve" => raw { let p0 = rstr(args, 0)?; let p1 = rstr(args, 1)?; let r = de::props::part_xml_space_preserve(p0, p1).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "patchAppPropertiesXml" => err(de::save::features::doc_properties_write::patch_app_properties_xml(rstr(args, 0)?, &req::<jscompat::JsObject<Option<String>>>(args, 1)?));
        "patchChartPartXml" => err(de::save::features::chart_write::patch_chart_part_xml(rstr(args, 0)?, &req::<de::save::features::chart_write::ChartPatch>(args, 1)?));
        "patchChartWorkbookXlsxBase64" => val(de::save::features::chart_write::patch_chart_workbook_xlsx_base64( rstr(args, 0)?, &req::<Vec<String>>(args, 1)?, &req::<Vec<de::model::NewChartSeriesItem>>(args, 2)?, num(args, 3)?, ));
        "patchCorePropertiesXml" => err(de::save::features::doc_properties_write::patch_core_properties_xml(rstr(args, 0)?, &req::<jscompat::JsObject<Option<String>>>(args, 1)?));
        "patchCustomPropertiesXml" => err(de::save::features::doc_properties_write::patch_custom_properties_xml(rstr(args, 0)?, &req::<jscompat::JsObject<
        Option<de::save::features::doc_properties_write::PropertyValue>,
    >>(args, 1)?));
        "patchDrawingExtent" => val(de::generate::drawing_patch::patch_drawing_extent(rstr(args, 0)?, num(args, 1)?, num(args, 2)?));
        "patchFieldParagraphXml" => val(de::generate::text_patch::patch_field_paragraph_xml(rstr(args, 0)?, &req::<de::generate::text_patch::FieldTextPatch>(args, 1)?));
        "patchHfPicturesXml" => err(de::save::save::run_picture::patch_hf_pictures_xml(rstr(args, 0)?, &req::<de::model::NumberRecord<de::model::HfPictureEdit>>(args, 1)?));
        "patchImageParagraphXml" => val(de::generate::drawing_patch::patch_image_paragraph_xml(rstr(args, 0)?, &req::<de::generate::drawing_patch::ImagePatch>(args, 1)?));
        "patchMathTokens" => val(de::generate::text_patch::patch_math_tokens(rstr(args, 0)?, &req::<Vec<String>>(args, 1)?));
        "patchParagraphTexts" => err(de::save::parts::text_patch::patch_paragraph_texts(rstr(args, 0)?, rstr(args, 1)?, req::<bool>(args, 2)?));
        "patchRunPictureXml" => err(de::save::save::run_picture::patch_run_picture_xml(rstr(args, 0)?, &req::<de::save::save::run_picture::RunPictureGeometry>(args, 1)?));
        "patchShapeStyles" => val(de::generate::drawing_patch::patch_shape_styles(rstr(args, 0)?, &req::<Vec<Option<de::generate::drawing_patch::ShapeStylePatch>>>(args, 1)?));
        "patchTableCellTexts" => err(de::generate::text_patch::patch_table_cell_texts(rstr(args, 0)?, &req::<Vec<Option<Vec<Option<de::generate::text_patch::CellTextsPatch>>>>>(args, 1)?));
        "patchTextboxHeights" => val(de::generate::drawing_patch::patch_textbox_heights(rstr(args, 0)?, &onums(args, 1)?));
        "patchTextboxParas" => err(de::generate::text_patch::patch_textbox_paras(rstr(args, 0)?, &req::<de::generate::text_patch::TextboxParasPatchSet>(args, 1)?));
        "patchTextboxSizes" => val(de::generate::drawing_patch::patch_textbox_sizes(rstr(args, 0)?, &req::<Vec<Option<de::generate::drawing_patch::TextboxSizePatch>>>(args, 1)?));
        "patchZoteroDocumentDataXml" => err(de::save::features::zotero_doc_props::patch_zotero_document_data_xml(ostr(args, 0)?, rstr(args, 1)?));
        "pendingHeadingLevel" => raw { let id: String = req(args, 0)?; let seen_in: Vec<String> = opt(args, 3)?.unwrap_or_default(); let mut seen: std::collections::HashSet<String> = seen_in.into_iter().collect(); let host = &*env; let failed: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None); let ask = |name: &str, arguments: Value| -> Value { host.callback(name, &arguments).unwrap_or_else(|error| { failed.borrow_mut().get_or_insert(error); Value::Null }) }; let pending = |style: &str| -> Option<de::save::parts::style_upsert::StyleUpsert> { serde_json::from_value(ask("pending", json!([style]))).unwrap_or(None) }; let existing = |style: &str| -> Option<de::save::parts::style_upsert::StyleHeadingInfo> { serde_json::from_value(ask("existing", json!([style]))).unwrap_or(None) }; let level = de::save::parts::style_upsert::pending_heading_level( &id, &pending, &existing, &mut seen, ); if let Some(error) = failed.into_inner() { return Err(error); } put(level) };
        "pictureWatermarkPreviewImage" => val(de::watermark::picture_watermark_preview_image(&req::<de::watermark::PictureWatermarkSpec>(args, 0)?, opt::<de::watermark::BoxPt>(args, 1)?.as_ref()));
        "placeholderText" => val(de::save::features::mail_merge::placeholder_text(rstr(args, 0)?));
        "planRemoveParts" => err(de::save::parts::remove_parts::plan_remove_parts(env.blob(at(args, 0))?, &req::<de::save::parts::remove_parts::RemovePartsOptions>(args, 1)?));
        "previewFontSettings" => route(routes::preview_font_settings);
        "readDocumentProperties" => err(de::doc_properties::read_document_properties(&routes::package_of(env, at(args, 0))?));
        "readDocxPartBase64" => route(routes::read_docx_part_base64);
        "readEmbeddedFonts" => route(routes::read_embedded_fonts);
        "readPageColor" => val(de::section::read::read_page_color(rstr(args, 0)?));
        "readPictureWatermark" => val(de::watermark::read_picture_watermark(rstr(args, 0)?));
        "readPropChangeXml" => val(de::revision_xml::read_prop_change_xml(rstr(args, 0)?, rstr(args, 1)?));
        "readSections" => val(de::section::read::read_sections(&req::<Vec<de::section::read::SectionBlock>>(args, 0)?, opt::<bool>(args, 1)?));
        "readSectionSettings" => val(de::section::read::read_section_settings(&req::<Vec<de::section::read::SectionBlock>>(args, 0)?, opt::<bool>(args, 1)?));
        "readThemeColors" => route(routes::read_theme_colors);
        "readThemeFonts" => route(routes::read_theme_fonts);
        "readWatermarkShape" => val(de::watermark::read_watermark_shape(rstr(args, 0)?));
        "readWatermarkText" => val(de::watermark::read_watermark_text(rstr(args, 0)?));
        "reconcileGridColumns" => raw { let spans: Vec<Vec<Option<jscompat::JsNum>>> = req(args, 0)?; let row_tcws: Vec<Vec<Option<jscompat::JsNum>>> = req(args, 1)?; let grid_cols: Option<Vec<jscompat::JsNum>> = opt(args, 2)?; match de::parse::tables::reconcile_grid_spans(&spans, &row_tcws, grid_cols.as_deref())? { None => Ok(None), Some((spans, widths)) => Ok(Some(json!({ "widths": to_json(&widths)?, "spans": spans }))), } };
        "removeElements" => val(de::xml_tag::remove_elements(rstr(args, 0)?, rstr(args, 1)?, opt::<usize>(args, 2)?));
        "removePartsRefusalMessage" => val(de::save::parts::remove_parts::remove_parts_refusal_message(&req::<Vec<de::save::parts::remove_parts::RemovedPartBinding>>(args, 0)?));
        "removePartsRefusalMessageFor" => val(de::save::parts::remove_parts::remove_parts_refusal_message_for(&req::<Vec<String>>(args, 0)?));
        "removeSegments" => val(de::xml_tag::remove_segments(rstr(args, 0)?, rstr(args, 1)?));
        "resizeAnchoredPictureXml" => val(de::generate::drawing_patch::resize_anchored_picture_xml(rstr(args, 0)?, num(args, 1)?, num(args, 2)?));
        "resizeInlinePictureXml" => val(de::generate::drawing_patch::resize_inline_picture_xml(rstr(args, 0)?, num(args, 1)?, num(args, 2)?));
        "resolveCtxOf" => val(de::resolve::resolve_ctx_of(req::<de::resolve::ResolveDoc>(args, 0)?));
        "resolveMainDocumentPath" => raw { let p0 = routes::package_of(env, at(args, 0))?; let r = de::package::resolve_main_document_path(&p0).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "resolveParagraphProps" => err(de::resolve::resolve_paragraph_props(oxnode(args, 0)?.as_ref(), &req::<de::resolve::ResolveCtx>(args, 1)?, req::<de::resolve::ResolveParaOptions>(args, 2)?));
        "resolveParagraphPropsXml" => err(de::resolve::resolve_paragraph_props_xml(rstr(args, 0)?, &req::<de::resolve::ResolveCtx>(args, 1)?, req::<de::resolve::ResolveParaOptions>(args, 2)?));
        "resolveParaMarkRPrChange" => val(de::generate::props::resolve_para_mark_r_pr_change(rstr(args, 0)?, rstr(args, 1)?));
        "resolvePropChangeXml" => val(de::revision_xml::resolve_prop_change_xml(rstr(args, 0)?, rstr(args, 1)?, rstr(args, 2)?));
        "resolveRelationshipTargetPath" => val(de::package::resolve_relationship_target_path(rstr(args, 0)?, rstr(args, 1)?));
        "resolveRunProps" => val(de::resolve::resolve_run_props(oxnode(args, 0)?.as_ref(), ostr(args, 1)?, req::<bool>(args, 2)?, &req::<de::resolve::ResolveCtx>(args, 3)?, req::<bool>(args, 4)?));
        "resolveSpinCount" => raw { put(jscompat::JsNum( de::protection::resolve_spin_count(&spin_count(args.first())) .map_err(|error| error.to_string())?, )) };
        "revisionDateBefore" => val(de::save::features::index_exports::revision_date_before(ostr(args, 0)?, num(args, 1)?));
        "revisionDateMs" => route(routes::revision_date_ms);
        "rootAttributes" => raw { let p0 = ostr(args, 0)?; let p1 = rstr(args, 1)?; let p2 = rstr(args, 2)?; let p3: Vec<(String, String)> = req(args, 3)?; let r = de::notes::root_attributes(p0, p1, p2, &p3).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "runCopiedElsewhere" => val(de::inline_opaque::run_copied_elsewhere(&req::<de::model::Run>(args, 0)?));
        "runPictureAnchorOf" => err(de::parse::drawings::image::run_picture_anchor_of(rstr(args, 0)?));
        "runsText" => val(de::withheld::runs_text(&xnode(args, 0)?));
        "sameInlineWrap" => val(de::inline_opaque::same_inline_wrap(opt::<de::model::InlineWrap>(args, 0)?.as_ref(), opt::<de::model::InlineWrap>(args, 1)?.as_ref()));
        "sameInlineWrapChain" => val(de::inline_opaque::same_inline_wrap_chain(opt::<Vec<de::model::InlineWrap>>(args, 0)?.as_deref(), opt::<Vec<de::model::InlineWrap>>(args, 1)?.as_deref()));
        "sdtCheckboxGlyphs" => val(de::checkbox_control::sdt_checkbox_glyphs(rstr(args, 0)?));
        "sdtCheckboxIsChecked" => val(de::checkbox_control::sdt_checkbox_is_checked(rstr(args, 0)?, rstr(args, 1)?));
        "sectionFromSectPr" => val(de::section::read::section_from_sect_pr(rstr(args, 0)?, num(args, 1)?, num(args, 2)?, opt::<bool>(args, 3)?));
        "sectionSettingsFromXml" => val(de::section::read::section_settings_from_xml(rstr(args, 0)?, opt::<bool>(args, 1)?));
        "setParaMarkRevision" => val(de::generate::props::set_para_mark_revision(rstr(args, 0)?, rstr(args, 1)?));
        "setPPrChange" => raw { let p0 = rstr(args, 0)?; let p1 = rstr(args, 1)?; let r = de::generate::props::set_p_pr_change(p0, p1).map_err(|error| error.to_string())?; Ok(Some(to_json(&r)?)) };
        "sfntLineMetrics" => route(routes::sfnt_line_metrics);
        "shadowCompare" => val(de::resolve::shadow_compare(opt::<serde_json::Value>(args, 0)?.as_ref(), opt::<serde_json::Value>(args, 1)?.as_ref(), opt::<Vec<String>>(args, 2)?.as_deref()));
        "splitInstruction" => val(de::save::features::mail_merge::split_instruction(rstr(args, 0)?));
        "splitXmlChildren" => err(de::generate::split_xml_children(rstr(args, 0)?));
        "standaloneNoteParagraphReader" => raw { let p_xml: String = req(args, 0)?; put( de::parse::text::notes_part::read_note_paragraph_standalone(&p_xml) .map_err(|error| error.to_string())?, ) };
        "staysVanished" => val(de::props::stays_vanished(rstr(args, 0)?));
        "stripInkRuns" => val(de::ink::strip_ink_runs(rstr(args, 0)?));
        "stripParaMarkColor" => val(de::generate::props::strip_para_mark_color(rstr(args, 0)?));
        "stripParaMarkRevision" => val(de::generate::props::strip_para_mark_revision(rstr(args, 0)?, rstr(args, 1)?));
        "stripPPrChange" => val(de::generate::props::strip_p_pr_change(rstr(args, 0)?));
        "stripTextboxes" => val(de::props::strip_textboxes(rstr(args, 0)?));
        "styleRunFormat" => route(routes::style_run_format);
        "substituteBullet" => val(de::list_markers::substitute_bullet(rstr(args, 0)?));
        "swapAnchorWrap" => val(de::generate::drawing_patch::swap_anchor_wrap(rstr(args, 0)?, req::<de::model::ImageWrap>(args, 1)?, onum(args, 2)?));
        "symbolGlyph" => val(de::symbol_fonts::symbol_glyph(rstr(args, 0)?, rstr(args, 1)?));
        "symbolPuaChar" => val(de::symbol_fonts::symbol_pua_char(rstr(args, 0)?));
        "textWatermarkBoxPt" => val(de::watermark::text_watermark_box_pt(&req::<de::watermark::WatermarkSpec>(args, 0)?));
        "textWatermarkPreviewImage" => val(de::watermark::text_watermark_preview_image(&req::<de::watermark::WatermarkSpec>(args, 0)?));
        "themeLangEaSlotFont" => val(de::props::theme_lang_ea_slot_font(&req::<de::theme::ThemeFonts>(args, 0)?, ostr(args, 1)?));
        "tocLevelOf" => val(de::fields::toc_level_of(rstr(args, 0)?, opt::<jscompat::JsMap<de::styles::StyleInfo>>(args, 1)?.as_ref()));
        "toSymbolPua" => val(de::symbol_fonts::to_symbol_pua(rstr(args, 0)?));
        "usableNumber" => val(de::save::save::xml_number_usable::usable_number(num(args, 0)?, num(args, 1)?));
        "usablePictureSize" => val(de::save::save::xml_number_usable::usable_picture_size(num(args, 0)?, num(args, 1)?));
        "usablePositionOffset" => val(de::save::save::xml_number_usable::usable_position_offset(num(args, 0)?, num(args, 1)?));
        "valueOf" => val(de::save::features::mail_merge::value_of(&req::<de::save::features::mail_merge::MergeRecord>(args, 0)?, rstr(args, 1)?));
        "verifyProtectionPassword" => raw { let password: String = req(args, 0)?; let record = args.get(1).ok_or("TypeError: protection is missing")?; let record = de::protection::ProtectionRecord { hash: field(record, "hash")?, salt: field(record, "salt")?, spin_count: spin_count(record.get("spinCount")), algorithm_sid: field(record, "algorithmSid")?, }; put( de::protection::verify_protection_password(&password, &record) .map_err(|error| error.to_string())?, ) };
        "vmlColorHex" => val(de::vml::vml_color_hex(ostr(args, 0)?));
        "vmlFraction" => val(de::vml::vml_fraction(ostr(args, 0)?));
        "vmlLengthPx" => val(de::parse::drawings::vml::vml_length_px(ostr(args, 0)?));
        "vmlRotationDeg" => val(de::vml::vml_rotation_deg(rstr(args, 0)?));
        "vmlShapeSvg" => val(de::vml::shape::vml_shape_svg(rstr(args, 0)?, opt::<jscompat::JsMap<jscompat::JsObject<String>>>(args, 1)?.as_ref()));
        "vmlShapeTypeTable" => val(de::vml::shape::vml_shape_type_table(rstr(args, 0)?));
        "vmlStyleProp" => err(de::vml::vml_style_prop(rstr(args, 0)?, rstr(args, 1)?));
        "w3cdtfStamp" => route(routes::w3cdtf_stamp);
        "withheldBlockLabel" => val(de::withheld::withheld_block_label(rstr(args, 0)?));
        "withheldLabelOf" => val(de::withheld::withheld_label_of(ostr(args, 0)?));
        "withheldNode" => raw { let node = xnode(args, 0)?; Ok(Some( de::withheld::withheld_node(&node) .as_ref() .map_or(Value::Null, node_value), )) };
        "withheldText" => raw { let node = xnode(args, 0)?; let host = &*env; let failed: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None); let ask = |name: &str, arguments: Value| -> Value { host.callback(name, &arguments).unwrap_or_else(|error| { failed.borrow_mut().get_or_insert(error); Value::Null }) }; let text_of = |view: &ooxml_xml::XNode| -> String { match ask("textOf", json!([node_value(view)])) { Value::String(text) => text, other => other.to_string(), } }; let read = de::withheld::withheld_text(&node, &text_of); if let Some(error) = failed.into_inner() { return Err(error); } put(read) };
        "xmlFlagOn" => err(de::section::xml_flag_on(rstr(args, 0)?, rstr(args, 1)?));
    }
}
