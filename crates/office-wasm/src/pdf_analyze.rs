//! Synchronous geometry operations. Input bitmaps stay with the caller. New
//! panels cross as RGBA blobs for the host's existing PNG encoder.
use crate::invoke::{Args, InvokeEnv};
use pdf_analyzer::{
    analyze::{
        self, blocks, canvas, cards, confidence, floats, form, furniture, panels, pictures, shapes,
        stream, table, units::LineUnit, vector, zones,
    },
    chars,
    ir::{ExtractedPage, IrPage, PageBlock, PageShapes, PdfChar, Stroke, TableBlock},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

// Normalization only changes four fields. Preserve the original JS glyph
// objects for references held by the extractor and avoid returning all boxes.
fn mark_sources(chars: &mut [PdfChar]) {
    for (i, c) in chars.iter_mut().enumerate() {
        c.source_index = i;
    }
}
fn glyph_updates(chars: &[PdfChar]) -> Value {
    Value::Array(
        chars
            .iter()
            .map(|c| json!([c.source_index, c.code, c.text, c.font_size, c.font_family]))
            .collect(),
    )
}

pub fn invoke(
    env: &mut InvokeEnv<'_>,
    name: &str,
    args: &Args<'_>,
) -> Result<Option<Value>, String> {
    // One JSON text blob per argument avoids a second tree of Values for
    // large glyph arrays and paths.
    fn read<T: DeserializeOwned>(args: &Args<'_>, index: usize) -> Result<T, String> {
        serde_json::from_str(
            args.text(index)?
                .or_else(|| args.get(index).and_then(Value::as_str))
                .ok_or("missing PDF analysis argument")?,
        )
        .map_err(|e| format!("PDF argument {index}: {e}"))
    }
    // Avoid materializing and reviving a second object tree for large
    // line arrays. These two operations contain no nested media blobs.
    fn text_reply(env: &mut InvokeEnv<'_>, value: &impl serde::Serialize) -> Result<Value, String> {
        Ok(env.put_blob(serde_json::to_vec(value).map_err(|e| e.to_string())?))
    }
    let out = match name {
        "page" => {
            let mut raw: ExtractedPage = read(args, 0)?;
            mark_sources(&mut raw.chars);
            let mut seq = read(args, 1)?;
            let mut page = analyze::one_page(&mut raw, read(args, 2)?, &mut seq)?;
            // A column and the flat reading order share their block objects
            // in JS. Send each block once, in reading order, plus column sizes.
            let counts: Vec<_> = page
                .sections
                .iter_mut()
                .flat_map(|s| &mut s.columns)
                .map(|c| std::mem::take(&mut c.blocks).len())
                .collect();
            let pixels: Vec<_> = page
                .background_panels
                .iter_mut()
                .map(|p| env.put_blob(std::mem::take(&mut p.data)))
                .collect();
            json!({"page":page,"seq":seq,"counts":counts,"pixels":pixels,"chars":glyph_updates(&raw.chars)})
        }

        "chars" => text_reply(env, &chars::analyze_chars(&read::<Vec<_>>(args, 0)?))?,
        "fontSizes" | "dedupe" | "fonts" | "dashes" => {
            let mut glyphs = read::<Vec<PdfChar>>(args, 0)?;
            mark_sources(&mut glyphs);
            match name {
                "fontSizes" => chars::calibrate_font_sizes(&mut glyphs),
                "dedupe" => chars::dedupe_double_drawn(&mut glyphs),
                "fonts" => chars::normalize_regional_fonts(&mut glyphs),
                _ => chars::normalize_cjk_dashes(&mut glyphs),
            }
            glyph_updates(&glyphs)
        }
        "tables" => {
            let mut glyphs = read::<Vec<PdfChar>>(args, 1)?;
            mark_sources(&mut glyphs);
            let result = table::detect_tables(
                &read(args, 0)?,
                &glyphs,
                read(args, 2)?,
                read(args, 3)?,
                &analyze::build_blocks,
            )?;
            let remaining: Vec<_> = result
                .remaining_chars
                .iter()
                .map(|c| c.source_index)
                .collect();
            json!({"tables":result.tables,"remaining":remaining})
        }
        "groupStrokes" => json!(table::group_strokes(&read::<Vec<_>>(args, 0)?)),
        "grid" => {
            let strokes = read::<Vec<Stroke>>(args, 0)?;
            json!(table::solve_grid(
                &strokes.iter().collect::<Vec<_>>(),
                read(args, 1)?
            ))
        }
        "lattice" => json!(table::solve_lattice_grids(&read::<Vec<_>>(args, 0)?)),
        "pageGrids" => json!(table::solve_page_grids(&read(args, 0)?)),
        "vAlign" => json!(table::detect_cell_v_align(
            read(args, 0)?,
            &read::<Vec<_>>(args, 1)?
        )),
        "cells" | "trimGrid" => {
            let grid: table::TableGrid = read(args, 0)?;
            if grid.xs.len() < 2
                || grid.ys.len() < 2
                || grid.xs.len() != grid.v_lines.len()
                || grid.ys.len() != grid.h_lines.len()
            {
                return Err("invalid PDF table grid".into());
            }
            if name == "trimGrid" {
                json!(table::trim_ghost_edge_columns(
                    grid,
                    &read::<Vec<_>>(args, 1)?,
                    &read::<Vec<_>>(args, 2)?
                ))
            } else {
                let cells = table::layout_cells(&grid);
                let mut spans: Vec<_> = cells.span_of.into_iter().collect();
                spans.sort_unstable();
                json!({"rows":cells.rows,"cols":cells.cols,"anchors":cells.anchor_of,"spans":spans})
            }
        }
        "frame" => {
            let mut image =
                pictures::frame(read(args, 0)?, &read::<String>(args, 1)?, read(args, 2)?)?;
            json!({"pixels":env.put_blob(std::mem::take(&mut image.data)),"image":image})
        }
        "cards" => {
            let mut page: IrPage = read(args, 0)?;
            cards::detect(&mut page, &read::<Vec<_>>(args, 1)?);
            let ids: Vec<_> = page
                .blocks
                .iter()
                .map(|b| {
                    if let PageBlock::Text(t) = b {
                        t.card_id
                    } else {
                        None
                    }
                })
                .collect();
            let panels: Vec<_> = page.background_panels.iter().map(|p| p.card_id).collect();
            json!({"cards":page.cards,"ids":ids,"panels":panels})
        }
        "blocks" => text_reply(
            env,
            &blocks::group_into_blocks(
                &read::<Vec<_>>(args, 0)?,
                read(args, 1)?,
                blocks::BlockOptions {
                    pin_open_leaded_breaks: read(args, 2)?,
                },
            )?,
        )?,
        "body" => json!(blocks::body_context_of(&read::<Vec<_>>(args, 0)?)),
        "verse" => json!(blocks::is_verse_stack(&read::<Vec<_>>(args, 0)?)?),
        "panels" => json!(panels::merge_side_by_side_panels(read(args, 0)?)),
        "rect" => json!(shapes::rect_of_subpath(&read(args, 0)?)),
        "shapes" => json!(shapes::normalize_shapes(
            &read::<Vec<_>>(args, 0)?,
            read(args, 1)?
        )),
        "nearWhite" => json!(shapes::is_near_white(&read::<String>(args, 0)?)),
        "luminance" => json!(shapes::hex_luminance(&read::<String>(args, 0)?)),
        "tiles" => {
            let mut shapes: PageShapes = read(args, 0)?;
            let tiles = shapes::extract_full_bleed_tiles(
                &mut shapes,
                read(args, 1)?,
                read(args, 2)?,
                read(args, 3)?,
            );
            json!([shapes, tiles])
        }
        "background" | "backgroundPanels" | "backdrops" => {
            let mut fills = read(args, 0)?;
            let result = match name {
                "background" => json!(shapes::extract_page_background(
                    &mut fills,
                    read(args, 1)?,
                    read(args, 2)?,
                    read(args, 3)?
                )),
                "backgroundPanels" => json!(shapes::extract_background_panels(
                    &mut fills,
                    &read::<Vec<_>>(args, 1)?,
                    read(args, 2)?,
                    read(args, 3)?,
                    read(args, 4)?
                )),
                _ => json!(shapes::extract_text_backdrops(
                    &mut fills,
                    &read::<Vec<_>>(args, 1)?,
                    &read::<Vec<_>>(args, 2)?,
                    read(args, 3)?,
                    read(args, 4)?,
                    &read::<Vec<_>>(args, 5)?,
                    read(args, 6)?
                )),
            };
            json!([fills, result])
        }
        "checkboxes" => json!(form::detect_checkbox_squares(&read::<Vec<_>>(args, 0)?)),
        "shadow" => json!(floats::suppress_text_shadow_images(
            &read::<Vec<_>>(args, 0)?,
            &read::<Vec<_>>(args, 1)?
        )),
        "floats" => json!(floats::classify(
            &read::<Vec<_>>(args, 0)?,
            &read::<Vec<_>>(args, 1)?,
            read(args, 2)?,
            read(args, 3)?
        )),
        "stream" | "zones" | "form" => {
            let units = read::<Vec<LineUnit>>(args, 0)?;
            let shapes = read(args, 1)?;
            let boxes = read::<Vec<_>>(args, 2)?;
            let mut consumed = Vec::new();
            let (tables, remaining) = match name {
                "stream" => {
                    let r = stream::detect_stream_tables(
                        &units,
                        &shapes,
                        &boxes,
                        read(args, 3)?,
                        read(args, 4)?,
                    )?;
                    (r.tables, r.remaining_units)
                }
                "form" => {
                    let r =
                        form::detect_form_tables(&units, &shapes, &boxes, &analyze::build_blocks)?;
                    (r.tables, r.remaining_units)
                }
                _ => {
                    let r = zones::detect_rule_separated_zones(
                        &units,
                        &shapes,
                        &boxes,
                        read(args, 3)?,
                        read(args, 4)?,
                    );
                    consumed.extend(r.consumed_strokes);
                    consumed.sort_unstable();
                    (r.tables, r.remaining_units)
                }
            };
            let ids: Vec<_> = remaining.iter().map(|u| u.id).collect();
            json!({"tables":tables,"remaining":ids,"consumed":consumed})
        }
        "vector" => json!(vector::detect_vector_regions(
            &read::<Vec<_>>(args, 0)?,
            &read::<Vec<_>>(args, 1)?,
            read(args, 2)?
        )),
        "furniture" => {
            let result = furniture::detect_furniture(&read::<Vec<_>>(args, 0)?, read(args, 1)?);
            let indices: Vec<_> = result
                .drop_indices
                .into_iter()
                .map(|set| {
                    let mut v: Vec<_> = set.into_iter().collect();
                    v.sort_unstable();
                    v
                })
                .collect();
            json!({"drop":indices,"hf":result.hf,"droppedLines":result.dropped_lines})
        }
        "classifyPages" => {
            let mut pages: Vec<IrPage> = read(args, 0)?;
            let prior = canvas::classify_pages(&mut pages, &read(args, 1)?)?;
            let flags: Vec<_> = pages.iter().map(|p| p.canvas).collect();
            json!({"prior":prior,"flags":flags})
        }
        "prior" => json!(canvas::compute_canvas_prior(
            &read::<Vec<_>>(args, 0)?,
            &read(args, 1)?
        )?),
        "classify" => json!(canvas::classify_page(&read(args, 0)?, &read(args, 1)?)?),
        "newsletter" => json!(canvas::is_newsletter_strong_page(&read(args, 0)?)),
        "slideProducer" => json!(canvas::is_slide_producer(&read(args, 0)?)?),
        "texProducer" => json!(canvas::is_tex_producer(&read(args, 0)?)?),
        "beamer" => json!(canvas::is_beamer_page_size(read(args, 0)?, read(args, 1)?)),
        "slideSize" => json!(canvas::is_slide_sized_page(read(args, 0)?, read(args, 1)?)),
        "slideAspect" => json!(canvas::is_slide_aspect(read(args, 0)?, read(args, 1)?)),
        "confidence" => json!(confidence::page_confidence(
            read(args, 0)?,
            &read::<Vec<_>>(args, 1)?,
            read(args, 2)?
        )),
        "flowWarning" => json!(confidence::is_flow_only_warning(&read::<String>(args, 0)?)),
        "rowBoundaries" => json!(read::<TableBlock>(args, 0)?.row_boundaries()),
        "cellAlign" => json!(analyze::cell_alignment(
            read(args, 0)?,
            &read::<Vec<_>>(args, 1)?
        )),
        _ => return Err(format!("no function pdfAnalyze.{name}")),
    };
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fallback_page_preserves_the_list_state_and_reason() {
        let mut env = InvokeEnv::new(&[], Default::default(), 0., Default::default());
        let mut args = [
            json!(r#"{"index":3,"degraded":true,"degradedReason":"rotated"}"#),
            json!(r#"{"next":7}"#),
            json!("false"),
        ];
        let result = invoke(&mut env, "page", &Args::new(&mut args, &[]).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(result["seq"]["next"], 7);
        assert_eq!(result["page"]["degradedReason"], "rotated");
        assert_eq!(result["page"]["blocks"], json!([]));
        assert_eq!(result["counts"], json!([]));
    }

    #[test]
    fn malformed_page_is_an_error() {
        let mut env = InvokeEnv::new(&[], Default::default(), 0., Default::default());
        assert!(
            invoke(
                &mut env,
                "page",
                &Args::new(&mut [json!(r#"{"chars":false}"#)], &[]).unwrap()
            )
            .is_err()
        );
    }
}
