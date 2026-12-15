//! Resolve bookmark, printed contents and font evidence in priority order.
use super::build::{Draft, PageMap};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_LINES: usize = 3;
const MAX_CHARS: usize = 200;
const BOLD_MAX_CHARS: usize = 80;
const HEADING_SIZE_RATIO: f64 = 1.15;
type Tier = (i64, bool);

#[derive(Default, Clone, Copy)]
pub(super) struct Style {
    pub size: i64,
    bold: bool,
    chars: usize,
}
impl Style {
    pub fn read(lines: &[V]) -> Self {
        let mut counts = HashMap::<i64, usize>::new();
        let mut chars = 0;
        let mut bold = true;
        for span in lines.iter().flat_map(|l| arr(&l["spans"])) {
            let count = s(&span["text"])
                .chars()
                .filter(|c| !is_js_space(*c))
                .map(char::len_utf16)
                .sum::<usize>();
            if count == 0 {
                continue;
            }
            *counts
                .entry((n(&span["fontSize"]) * 2.).round() as i64)
                .or_default() += count;
            chars += count;
            bold &= span["bold"] == true;
        }
        let size = counts
            .into_iter()
            .max_by_key(|&(size, count)| (count, size))
            .map(|(size, _)| size)
            .unwrap_or_default();
        Self {
            size,
            bold: bold && chars > 0,
            chars,
        }
    }
    fn tier(self) -> Tier {
        (self.size, self.bold)
    }
}
fn keys(title: &str) -> Vec<String> {
    static PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::with_flags(r"^\s*(?:(?:chapter|section|part)\s+)?(?:[0-9]+(?:\.[0-9]+)*[.):]?|[ivxlc]+[.):]|[a-z][.)])\s+|^\s*제\s*[0-9]+\s*[장절편부]\s*","iu").ok()
    });
    static PART: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::with_flags(r"[\p{L}\p{N}]+", "u").ok());
    let stripped = PREFIX
        .as_ref()
        .and_then(|re| re.find(title))
        .and_then(|m| title.get(m.range.end..));
    std::iter::once(title)
        .chain(stripped)
        .filter_map(|t| {
            let lower = icu_normalizer::ComposingNormalizerBorrowed::new_nfkc()
                .normalize(t)
                .to_lowercase();
            let key = PART
                .as_ref()?
                .find_iter(&lower)
                .filter_map(|m| lower.get(m.range))
                .collect::<String>();
            (!key.is_empty()).then_some(key)
        })
        .collect()
}
fn label(entry: &V) -> Option<f64> {
    let x = s(&entry["pageLabel"]);
    (!x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))
        .then(|| x.parse::<f64>().ok().filter(|v| v.is_finite()))
        .flatten()
}

pub(super) fn assign(
    drafts: &mut [Draft<'_>],
    pages: &PageMap,
    bookmarks: &[V],
    toc: &mut [V],
) -> Result<(), String> {
    let mut index = HashMap::<String, Vec<usize>>::new();
    if !bookmarks.is_empty() || !toc.is_empty() {
        for (i, d) in drafts.iter().enumerate().filter(|(_, d)| d.eligible()) {
            for key in keys(&d.text) {
                index.entry(key).or_default().push(i);
            }
        }
    }
    let mut budget = 16_000_000usize;
    let mut matching = |title: &str| -> Result<BTreeSet<usize>, String> {
        let mut hits = BTreeSet::new();
        for k in keys(title) {
            if let Some(ids) = index.get(&k) {
                budget = budget
                    .checked_sub(ids.len())
                    .ok_or("Too many PDF heading matches")?;
                hits.extend(ids);
            }
        }
        Ok(hits)
    };
    for b in bookmarks {
        let Some(p) = pages.analyzed(b) else { continue };
        if let Some(d) = matching(s(&b["title"]))?
            .iter()
            .find_map(|&i| {
                drafts
                    .get(i)
                    .filter(|d| d.page == p && d.eligible())
                    .map(|_| i)
            })
            .and_then(|i| drafts.get_mut(i))
        {
            d.set_heading(n(&b["level"]) as usize, "bookmark");
        }
    }
    // Infer the front matter offset only from unambiguous numeric labels.
    let mut offsets = Vec::new();
    let mut candidates = Vec::new();
    for entry in toc.iter() {
        let hits = matching(s(&entry["title"]))?
            .into_iter()
            .filter(|&i| {
                drafts
                    .get(i)
                    .is_some_and(|d| d.eligible() && d.page > n(&entry["tocPageIndex"]) as usize)
            })
            .collect::<Vec<_>>();
        if let [i] = hits.as_slice()
            && let Some(d) = drafts.get(*i)
            && let Some(number) = label(entry)
        {
            offsets.push(pages.number(d.page) as f64 - number);
        }
        candidates.push(hits);
    }
    offsets.sort_by(f64::total_cmp);
    let offset = offsets.get(offsets.len() / 2).copied().unwrap_or_default();
    for (entry, hits) in toc.iter_mut().zip(candidates) {
        let target = label(entry).map(|v| v + offset);
        let pick = hits
            .into_iter()
            .filter_map(|i| {
                drafts.get(i).filter(|d| d.eligible()).map(|d| {
                    (
                        i,
                        target.map_or(0., |v| (pages.number(d.page) as f64 - v).abs()),
                    )
                })
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(d) = pick.and_then(|(i, _)| drafts.get_mut(i)) {
            d.set_heading(n(&entry["level"]) as usize, "toc");
            put(entry, "targetPage", pages.number(d.page));
        }
        if let Some(o) = entry.as_object_mut() {
            o.remove("tocPageIndex");
        }
    }
    font_levels(drafts);
    Ok(())
}

fn font_levels(drafts: &mut [Draft<'_>]) {
    let mut counts = HashMap::<i64, (usize, usize, usize)>::new();
    let mut votes = BTreeMap::<Tier, BTreeMap<usize, usize>>::new();
    for (i, d) in drafts
        .iter()
        .enumerate()
        .filter(|(_, d)| d.role != "caption")
    {
        let st = d.style;
        let totals = counts.entry(st.size).or_insert((0, 0, i));
        totals.0 += st.chars;
        if st.bold {
            totals.1 += st.chars;
        }
        if d.role == "heading" {
            *votes
                .entry(st.tier())
                .or_default()
                .entry(d.level)
                .or_default() += 1;
        }
    }
    let Some((body, (count, bold, _))) = counts
        .into_iter()
        .max_by_key(|(_, (total, _, i))| (*total, std::cmp::Reverse(*i)))
    else {
        return;
    };
    if body <= 0 {
        return;
    }
    let candidate = |d: &Draft<'_>| {
        if !d.eligible() {
            return false;
        }
        let t = trim(&d.text);
        let len = t.encode_utf16().count();
        static LETTER: LazyLock<Option<Regex>> =
            LazyLock::new(|| Regex::with_flags(r"\p{L}", "u").ok());
        if len > MAX_CHARS || !LETTER.as_ref().is_some_and(|re| re.find(t).is_some()) {
            return false;
        }
        let st = d.style;
        st.size as f64 >= body as f64 * HEADING_SIZE_RATIO
            || (bold * 2 <= count
                && st.bold
                && st.size as f64 >= body as f64 * 0.98
                && d.lines.len() == 1
                && len <= BOLD_MAX_CHARS
                && !t.ends_with(['.', ',', ';', ':', '!', '?', '。', '，', '；', '：']))
    };
    let tiers: BTreeSet<Tier> = drafts
        .iter()
        .filter(|d| candidate(d))
        .map(|d| d.style.tier())
        .collect();
    let mut levels = HashMap::new();
    let mut prev = 0;
    for tier in tiers.into_iter().rev() {
        prev = votes
            .get(&tier)
            .and_then(|v| v.iter().rev().max_by_key(|(_, count)| **count))
            .map_or(prev + 1, |(level, _)| *level)
            .min(6);
        levels.insert(tier, prev);
    }
    for d in drafts.iter_mut().filter(|d| candidate(d)) {
        if let Some(&level) = levels.get(&d.style.tier()) {
            d.set_heading(level, "font");
        }
    }
}
