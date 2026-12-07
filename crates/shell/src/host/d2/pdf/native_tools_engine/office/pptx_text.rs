//! Editable slide and table-cell text from analyzed PDF text blocks.
use super::ir::{Alignment, Direction, Span, TextBlock};
use super::script::no_space;
use jscompat::JsNum;
use pptx_engine::types::{Paragraph, TextAlign, TextRun};

fn from_span(span: &Span, scale: f64) -> Option<TextRun> {
    if span.invisible {
        return None;
    }
    let mut r = TextRun::default();
    r.text.set(span.text.clone());
    macro_rules! flag { ($($f:ident),*) => { $(if span.$f { r.$f.set(true); })* }; }
    flag!(bold, italic, underline, strike);
    if span.font_size > 0.0 {
        r.font_size.set(JsNum(span.font_size * scale));
    }
    if !span.font_family.is_empty() {
        r.font_family.set(span.font_family.clone());
    }
    let color = if span.color.is_empty() {
        "000000"
    } else {
        &span.color
    };
    r.color.set(format!("#{color}"));
    if let Some(color) = span.highlight.as_ref().filter(|s| !s.is_empty()) {
        r.highlight.set(format!("#{color}"));
    }
    if let Some(spacing) = span.char_spacing_pt.filter(|v| *v != 0.0) {
        r.letter_spacing.set(JsNum(spacing * scale));
    }
    Some(r)
}
fn same_style(a: &TextRun, b: &TextRun) -> bool {
    macro_rules! eq_all { ($($f:ident),*) => { $(*a.$f == *b.$f)&&* }; }
    eq_all!(
        bold,
        italic,
        underline,
        strike,
        font_size,
        font_family,
        color,
        highlight,
        letter_spacing
    )
}
fn append_text(run: &mut TextRun, text: &str) {
    if let Some(value) = run.text.as_mut() {
        value.push_str(text);
    }
}
fn push_run(runs: &mut Vec<TextRun>, run: TextRun) {
    if let Some(last) = runs.last_mut()
        && same_style(last, &run)
    {
        append_text(last, run.text.as_deref().unwrap_or(""));
        return;
    }
    runs.push(run);
}
pub(super) fn block_runs(block: &TextBlock, scale: f64, hard_breaks: bool) -> Vec<TextRun> {
    let mut runs: Vec<TextRun> = Vec::new();
    for (i, line) in block.lines.iter().enumerate() {
        if i > 0 {
            let prev = &block.lines[i - 1];
            if hard_breaks || line.hard_break_before {
                if let Some(last) = runs.last_mut() {
                    append_text(last, "\n");
                } else {
                    let mut r = TextRun::default();
                    r.text.set("\n".into());
                    runs.push(r);
                }
            } else if prev.ends_with_hyphen && !runs.is_empty() {
                if let Some(text) = runs.last_mut().and_then(|r| r.text.as_mut())
                    && matches!(text.chars().next_back(), Some('-' | '\u{ad}' | '\u{2010}'))
                {
                    text.pop();
                }
            } else if let (Some(last), Some(previous), Some(next)) =
                (runs.last_mut(), prev.spans.last(), line.spans.first())
                && !no_space(previous.script)
                && !no_space(next.script)
            {
                append_text(last, " ");
            }
        }
        for span in &line.spans {
            if let Some(run) = from_span(span, scale) {
                push_run(&mut runs, run);
            }
        }
    }
    runs.retain(|r| r.text.as_deref().is_some_and(|s| !s.is_empty()));
    runs
}
pub(super) fn text_block_paragraph(block: &TextBlock, scale: f64, hard_breaks: bool) -> Paragraph {
    let mut runs = block_runs(block, scale, hard_breaks);
    if let (Some(info), Some(first)) = (&block.list, runs.first()) {
        let mut marker = first.clone();
        marker.text.set(format!(
            "{} ",
            info.marker.trim_end_matches(jscompat::is_js_space)
        ));
        runs.insert(0, marker);
    }
    if let (Some(toc), Some(last)) = (&block.toc_entry, runs.last()) {
        let mut page = last.clone();
        page.text.set(format!("\t{}", toc.page_number));
        runs.push(page);
    }
    let mut p = Paragraph::default();
    p.runs.set(runs);
    match block.align {
        Alignment::Left => {}
        Alignment::Center => p.align.set(TextAlign::Center),
        Alignment::Right => p.align.set(TextAlign::Right),
        Alignment::Justify => p.align.set(TextAlign::Justify),
    }
    if block.direction == Direction::Rtl {
        p.rtl.set(true);
        if p.align.is_none() {
            p.align.set(TextAlign::Right);
        }
    }
    if !block.lines.is_empty() {
        let pitch = block.bounds.height() / block.lines.len() as f64 * scale;
        if pitch > 0.0 {
            p.line_exact.set(JsNum(pitch));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::super::geometry::Rect;
    use super::super::ir::Line;
    use super::super::script::Script;
    use super::*;
    fn span(text: &str, script: Script) -> Span {
        Span {
            text: text.into(),
            font_size: 12.0,
            font_family: "Arial".into(),
            color: "000000".into(),
            script,
            ..Default::default()
        }
    }
    fn block(a: Span, b: Span, hyphen: bool) -> TextBlock {
        let line = |span, ends| Line {
            spans: vec![span],
            ends_with_hyphen: ends,
            ..Default::default()
        };
        TextBlock {
            lines: vec![line(a, hyphen), line(b, false)],
            bounds: Rect::new(0.0, 0.0, 40.0, 20.0),
            ..Default::default()
        }
    }
    #[test]
    fn line_join_distinguishes_hyphens_cjk_and_slide_breaks() {
        let hyphen = block(
            span("inter-", Script::Latin),
            span("national", Script::Latin),
            true,
        );
        assert_eq!(
            block_runs(&hyphen, 1.0, false)[0].text.as_deref(),
            Some("international")
        );
        assert_eq!(
            block_runs(&hyphen, 1.0, true)[0].text.as_deref(),
            Some("inter-\nnational")
        );
        let cjk = block(span("中", Script::Cjk), span("文", Script::Cjk), false);
        assert_eq!(
            block_runs(&cjk, 1.0, false)[0].text.as_deref(),
            Some("中文")
        );
    }
}
