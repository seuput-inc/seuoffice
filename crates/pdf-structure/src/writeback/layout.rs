//! Translation line breaking. Advances are sums in em units, in reading order.
use super::*;
use jscompat::is_js_space;

#[derive(Deserialize, Serialize)]
pub(super) struct Font {
    pub ascent: f64,
    pub descent: f64,
    pub widths: HashMap<char, f64>,
}

impl Font {
    fn advance(&self, c: char) -> f64 {
        self.widths.get(&c).copied().unwrap_or_default()
    }
    pub fn ink(&self, line: &Line, size: f64) -> Rect {
        Rect {
            x0: line.x,
            y0: line.y - self.descent.min(0.15) * size,
            x1: line.x + line.text.chars().map(|c| self.advance(c)).sum::<f64>() * size,
            y1: line.y + self.ascent.min(0.8) * size,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Line {
    #[serde(rename = "box")]
    pub part: usize,
    pub x: f64,
    pub y: f64,
    pub text: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Layout {
    pub size: f64,
    pub lines: Vec<Line>,
    pub overflowed: bool,
    overflow_box: usize,
}

fn cjk(c: char) -> bool {
    matches!(c as u32,0x2e80..=0x30ff|0x31f0..=0x31ff|0x3400..=0x4dbf|0x4e00..=0x9fff|0xf900..=0xfaff|0xff00..=0xffef|0x20000..=0x2fa1f)
}

fn closes(c: char) -> bool {
    "、。，．,.!?！？:;：；)]}）」』〕］｝〉》・ー々ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ%％'\"’”".contains(c)
}
fn opens(c: char) -> bool {
    "([{（「『〔［｛〈《‘“".contains(c)
}

fn tokenize(para: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut space = false;
    let push = |words: &mut Vec<String>, word: &mut String| {
        if word.is_empty() {
            return;
        }
        if word.starts_with(closes)
            && let Some(last) = words.last_mut()
        {
            last.push_str(word);
            word.clear();
        } else {
            words.push(std::mem::take(word));
        }
    };
    for ch in para.chars() {
        if is_js_space(ch) {
            push(&mut words, &mut word);
            space = !words.is_empty();
            continue;
        }
        if !word.is_empty()
            && (if cjk(ch) {
                !word.ends_with(opens)
            } else {
                word.ends_with(cjk) && !closes(ch)
            })
        {
            push(&mut words, &mut word);
        }
        if space {
            word.push(' ');
            space = false
        }
        word.push(ch);
    }
    push(&mut words, &mut word);
    words
}

const WIDTH_SLACK_EM: f64 = 0.15;
const HEIGHT_SLACK_EM: f64 = 0.25;

// A wide token splits on a character boundary. Always take at least one
// scalar, even when the box is narrower than a single glyph.
fn next_line<'a>(
    tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    font: &Font,
    width: f64,
    size: f64,
    remainder: &mut Option<&'a str>,
) -> (String, f64) {
    let mut line = String::new();
    let mut em = 0.;
    while let Some(raw) = remainder.take().or_else(|| tokens.next()) {
        let token = if line.is_empty() {
            raw.trim_start_matches(is_js_space)
        } else {
            raw
        };
        let mut sum = em;
        for (i, c) in token.char_indices() {
            let next = sum + font.advance(c);
            if next * size > width {
                if line.is_empty() {
                    let n = if i == 0 { c.len_utf8() } else { i };
                    if let Some((left, right)) = token.split_at_checked(n) {
                        line.push_str(left);
                        *remainder = Some(right);
                        em = if i == 0 { next } else { sum };
                    }
                } else {
                    *remainder = Some(raw);
                }
                return (line, em);
            }
            sum = next;
        }
        line.push_str(token);
        em = sum;
    }
    (line, em)
}

pub(super) fn layout(
    text: &str,
    boxes: &[Rect],
    size: f64,
    font: &Font,
    line_height: f64,
    center: bool,
) -> Option<Layout> {
    let mut part = 0;
    let mut rect = boxes.first()?;
    let mut y = rect.y1 - font.ascent * size;
    let mut lines = Vec::new();
    let mut used = false;
    let mut overflowed = false;
    for para in text.split('\n') {
        let words = tokenize(para);
        let mut tokens = words.iter().map(String::as_str).peekable();
        let mut remainder = None;
        loop {
            let fits =
                |rect: &Rect, y: f64| y - font.descent * size >= rect.y0 - HEIGHT_SLACK_EM * size;
            if used
                && !fits(rect, y)
                && let Some(next) = boxes.get(part + 1)
            {
                part += 1;
                rect = next;
                y = rect.y1 - font.ascent * size;
            }
            overflowed |= !fits(rect, y);
            let width = rect.x1 - rect.x0;
            let (text, em) = next_line(
                &mut tokens,
                font,
                width + WIDTH_SLACK_EM * size,
                size,
                &mut remainder,
            );
            let x = if center {
                (rect.x0 + (width - em * size) / 2.).max(rect.x0)
            } else {
                rect.x0
            };
            if lines.len() >= 100_000 {
                return None;
            }
            lines.push(Line { part, x, y, text });
            used = true;
            y -= size * line_height;
            if remainder.is_none() && tokens.peek().is_none() {
                break;
            }
        }
    }
    Some(Layout {
        size,
        lines,
        overflowed,
        overflow_box: boxes.len() - 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn punctuation_and_words() {
        assert_eq!(
            tokenize(" 가나   abc あ「い」! 😀"),
            ["가나", " abc", " あ", "「い」!", " 😀"]
        );
        assert_eq!(tokenize("あいう、abc"), ["あ", "い", "う、", "abc"]);
    }
}
