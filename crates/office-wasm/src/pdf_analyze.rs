//! Synchronous geometry operations. Input bitmaps stay with the caller. New
//! panels cross as RGBA blobs for the host's existing PNG encoder.
use crate::invoke::{Args, InvokeEnv};
use crate::pdf_convert::read;
use pdf_analyzer::{
    analyze::{
        self, blocks, canvas, cards, columns, confidence, decor, floats, footnotes, form, frames,
        furniture, lists, panels, pictures, shapes, spacing, stream, styling, table, toc,
        units::{self, LineUnit},
        vector, zones,
    },
    chars,
    geometry::Rect,
    ir::{ExtractedPage, IrPage, PageBlock, PageSection, PageShapes, PdfChar, Stroke, TableBlock},
    lines, rtl, spans, words,
};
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
    // Avoid materializing and reviving a second object tree for large
    // line arrays. These two operations contain no nested media blobs.
    fn text_reply(env: &mut InvokeEnv<'_>, value: &impl serde::Serialize) -> Result<Value, String> {
        Ok(env.put_blob(serde_json::to_vec(value).map_err(|e| e.to_string())?))
    }
    use pdf_analyzer::geometry as geo;
    use pdf_converter::pipeline;
    let out = match name {
        "ink" => json!(pipeline::ink(&read(args, 0)?)),
        "stitches" => json!(pipeline::stitches(&mut read::<Vec<_>>(args, 0)?)),
        "minimum" | "maximum" => {
            let values = read::<Vec<jscompat::JsNum>>(args, 0)?
                .into_iter()
                .map(|n| n.0);
            let n = if name == "minimum" {
                geo::min_f64(values)
            } else {
                geo::max_f64(values)
            };
            json!(jscompat::number_to_string(n))
        }
        "approx" => json!(geo::approx_eq(
            read(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )),
        "gte" => json!(read::<f64>(args, 0)? >= read::<f64>(args, 1)? - read::<f64>(args, 2)?),
        "lte" => json!(read::<f64>(args, 0)? <= read::<f64>(args, 1)? + read::<f64>(args, 2)?),
        "rectWidth" => json!(read::<Rect>(args, 0)?.width()),
        "rectHeight" => json!(read::<Rect>(args, 0)?.height()),
        "rectArea" => json!(read::<Rect>(args, 0)?.area()),
        "centerX" => json!(read::<Rect>(args, 0)?.center_x()),
        "centerY" => json!(read::<Rect>(args, 0)?.center_y()),
        "intersectArea" => json!(read::<Rect>(args, 0)?.intersection_area(read(args, 1)?)),
        "overlapRatio" => json!(read::<Rect>(args, 0)?.overlap_ratio(read(args, 1)?)),
        "verticalOverlapRatio" => {
            json!(read::<Rect>(args, 0)?.vertical_overlap_ratio(read(args, 1)?))
        }
        "coversBox" => json!(read::<Rect>(args, 0)?.covers(read(args, 1)?, read(args, 2)?)),
        "unionAll" => json!(geo::rect_union_all(&read::<Vec<_>>(args, 0)?)),
        "bbox" => json!(geo::bbox_of_points(&read::<Vec<_>>(args, 0)?)),
        "mergeIntervals" => json!(geo::merge_intervals(
            &read::<Vec<_>>(args, 0)?,
            read(args, 1)?
        )),
        "intersectIntervals" => json!(geo::intersect_intervals(
            &read::<Vec<_>>(args, 0)?,
            &read::<Vec<_>>(args, 1)?
        )),
        "complementIntervals" => json!(geo::complement_intervals(
            &read::<Vec<_>>(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )),
        "median" => json!(geo::median(&read::<Vec<_>>(args, 0)?)),
        "coverage" => json!(geo::coverage_ratio(
            &read::<Vec<_>>(args, 0)?,
            read(args, 1)?,
            read(args, 2)?
        )),
        "printBox" => json!(geo::print_content_box(
            read(args, 0)?,
            &read::<Vec<_>>(args, 1)?,
            read(args, 2)?,
            read(args, 3)?
        )),
        "page" => {
            let mut raw: ExtractedPage = read(args, 0)?;
            mark_sources(&mut raw.chars);
            let mut seq = read(args, 1)?;
            let absolute = read(args, 2)?;
            let mut page = analyze::one_page(&mut raw, absolute, &mut seq)?;
            // Decide before dropping panel pixels, using the normalized glyphs
            // already resident in the analyzer.
            let fallback = pipeline::fallback(&raw, &page, raw.cell_data, absolute);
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
            json!({"fallback":fallback,"page":page,"seq":seq,"counts":counts,"pixels":pixels,"chars":glyph_updates(&raw.chars)})
        }

        "cluster" => text_reply(
            env,
            &lines::cluster_combining_marks(&read::<Vec<_>>(args, 0)?),
        )?,
        "lines" => text_reply(env, &lines::group_into_lines(&read::<Vec<_>>(args, 0)?))?,
        "words" => {
            let mut glyphs = read::<Vec<PdfChar>>(args, 0)?;
            mark_sources(&mut glyphs);
            let words = words::group_into_words(&glyphs, read(args, 1)?);
            let result: Vec<_> = words
                .iter()
                .map(|w| {
                    let text: String = w.chars.iter().map(|c| c.text.as_str()).collect();
                    let bounds = w.chars.iter().map(|c| c.bounds).reduce(Rect::union);
                    let indices: Vec<_> = w.chars.iter().map(|c| c.source_index).collect();
                    json!({
                        "chars": indices,
                        "text": text,
                        "box": bounds,
                        "spaceBefore": w.space_before,
                        "spaceAdvancePt": w.space_advance_pt
                    })
                })
                .collect();
            text_reply(env, &result)?
        }
        "spaceGap" => json!(words::space_gap_threshold(read(args, 0)?, read(args, 1)?)),
        "letterSpaced" => json!(words::letter_spaced(&read::<Vec<_>>(args, 0)?)),
        "medianGap" => json!(words::median_char_gap(&read::<Vec<_>>(args, 0)?)),
        "spans" => text_reply(env, &spans::build_spans(&read::<Vec<_>>(args, 0)?))?,
        "bold" => json!(spans::bold(&read(args, 0)?)),
        "arabic" => text_reply(env, &rtl::normalize_arabic_forms(&read::<Vec<_>>(args, 0)?))?,
        "logical" => text_reply(
            env,
            &rtl::reorder_visual_to_logical(&read::<Vec<_>>(args, 0)?),
        )?,
        "rtl" => json!(rtl::has_rtl(&read::<Vec<_>>(args, 0)?)),
        "direction" => json!(rtl::first_strong_dir(&read::<Vec<_>>(args, 0)?)),
        "columnGap" => json!(units::column_gap_threshold(read(args, 0)?, read(args, 1)?)),
        "units" => {
            let lines = read::<Vec<lines::RawLine>>(args, 0)?;
            let groups: Vec<_> = lines
                .iter()
                .map(|line| units::split_into_units(std::slice::from_ref(line)))
                .collect();
            text_reply(env, &groups)?
        }
        "rows" => {
            let rows = units::cluster_unit_rows(&read::<Vec<_>>(args, 0)?);
            let result: Vec<_> = rows
                .iter()
                .map(|row| {
                    let units: Vec<_> = row.units.iter().map(|u| u.id).collect();
                    json!({"box": row.bounds, "baseline": row.baseline, "units": units})
                })
                .collect();
            text_reply(env, &result)?
        }
        "sections" => {
            #[derive(serde::Deserialize)]
            struct Element {
                #[serde(rename = "box")]
                bounds: Rect,
                unit: Option<LineUnit>,
                block: Option<PageBlock>,
            }
            let source = read::<Vec<Element>>(args, 0)?;
            let elements: Vec<_> = source
                .iter()
                .enumerate()
                .map(|(source, e)| columns::SectionElement {
                    source,
                    bounds: e.bounds,
                    unit: e.unit.as_ref(),
                    block: e.block.as_ref(),
                })
                .collect();
            text_reply(
                env,
                &columns::detect_sections(&elements, read(args, 1)?, read(args, 2)?),
            )?
        }
        "mergeSections" => text_reply(
            env,
            &columns::merge_twin_sections(&read::<Vec<_>>(args, 0)?),
        )?,
        "marker" => json!(lists::parse(&read(args, 0)?)),
        "lists" => {
            let mut seq = read(args, 1)?;
            let blocks = lists::detect_list_blocks(read(args, 0)?, &mut seq, read(args, 2)?);
            text_reply(env, &(blocks, seq))?
        }
        "toc" => text_reply(env, &toc::detect_toc_blocks(read(args, 0)?))?,
        "leader" => json!(toc::has_dot_leader_run(&read::<Vec<_>>(args, 0)?)),
        "tocRows" => {
            let (blocks, units) = toc::detect_toc_rows(&read::<Vec<_>>(args, 0)?);
            text_reply(
                env,
                &(blocks, units.iter().map(|u| u.id).collect::<Vec<_>>()),
            )?
        }
        "styles" => {
            let styled = styling::apply(
                &read::<Vec<_>>(args, 0)?,
                &read(args, 1)?,
                &read::<Vec<_>>(args, 2)?,
                read(args, 3)?,
            );
            text_reply(
                env,
                &(styled.chars, styled.warnings, styled.consumed_strokes),
            )?
        }
        "footnotes" => {
            let notes = footnotes::detect_footnotes(
                &read::<Vec<_>>(args, 0)?,
                &mut read(args, 1)?,
                read(args, 2)?,
                read(args, 3)?,
                read(args, 4)?,
            )?;
            text_reply(env, &(notes.body_chars, notes.footnotes, notes.separator))?
        }
        "emptyFrames" => text_reply(
            env,
            &frames::detect_empty_frames(
                &read::<Vec<_>>(args, 0)?,
                &read::<Vec<_>>(args, 1)?,
                &read::<Vec<_>>(args, 2)?,
            ),
        )?,
        "spacing" => {
            let mut sections = read::<Vec<PageSection>>(args, 0)?;
            let warnings = spacing::apply(&mut sections);
            let gaps: Vec<_> = sections
                .iter()
                .flat_map(|s| &s.columns)
                .flat_map(|c| &c.blocks)
                .map(|b| match b {
                    PageBlock::Text(t) => t.spacing_before_pt,
                    PageBlock::Image(i) => i.spacing_before_pt,
                    PageBlock::Table(t) => t.spacing_before_pt,
                })
                .collect();
            text_reply(env, &(warnings, gaps))?
        }
        "decor" => {
            let mut sections = read::<Vec<PageSection>>(args, 0)?;
            let result = decor::apply_decor_borders(
                &mut sections,
                &read::<Vec<_>>(args, 1)?,
                &read::<Vec<_>>(args, 2)?,
                &read(args, 3)?,
            );
            text_reply(
                env,
                &(
                    sections,
                    result.inserted,
                    result.ignored_vertical,
                    result.dropped_bars,
                ),
            )?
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
    fn rejects_oversized_text_blob_before_parsing_json() -> Result<(), String> {
        let text = vec![b' '; (64 << 20) + 1];
        let blobs: &[&[u8]] = &[&text];
        let mut env = InvokeEnv::new(blobs, Default::default(), 0., Default::default());
        let mut values = [json!({"$text":0})];
        let args = Args::new(&mut values, blobs)?;
        let error = invoke(&mut env, "page", &args)
            .err()
            .ok_or("expected rejection")?;
        assert!(error.contains("exceeds limit"), "{error}");
        Ok(())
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
