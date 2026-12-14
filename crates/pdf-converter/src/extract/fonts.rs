//! PostScript name aliases, style suffixes and subset prefixes.
use jscompat::{is_js_space, trim};
fn name(s: &str) -> &str {
    trim(
        if let Some((a, b)) = s.split_once('+')
            && a.len() == 6
            && a.bytes().all(|c| c.is_ascii_uppercase())
        {
            b
        } else {
            s
        },
    )
}
fn split(s: &str) -> String {
    let mut lower = false;
    let mut out = String::new();
    for c in s.chars() {
        if lower && c.is_ascii_uppercase() {
            out.push(' ')
        }
        out.push(c);
        lower = c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    out
}
fn bold(s: &str) -> bool {
    matches!(
        s,
        "bold"
            | "semibold"
            | "demibold"
            | "extrabold"
            | "ultrabold"
            | "black"
            | "heavy"
            | "demi"
            | "bd"
            | "blk"
    )
}
fn regular(s: &str) -> bool {
    matches!(
        s,
        "regular"
            | "roman"
            | "normal"
            | "book"
            | "plain"
            | "light"
            | "thin"
            | "extralight"
            | "ultralight"
            | "medium"
            | "reg"
            | "lt"
            | "md"
    )
}
fn slanted(s: &str) -> bool {
    matches!(s, "italic" | "oblique" | "ital" | "it" | "obl")
}
fn style(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    bold(&s)
        || regular(&s)
        || slanted(&s)
        || s.strip_prefix('w')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}
pub fn strip(s: &str) -> String {
    let mut words: Vec<_> = s.split(is_js_space).filter(|s| !s.is_empty()).collect();
    while words.len() > 1 && words.last().is_some_and(|s| style(s)) {
        words.pop();
    }
    words.join(" ")
}
pub fn weight(s: &str) -> Option<&'static str> {
    let mut parts = name(s).split(['-', ',']);
    let base = split(parts.next().unwrap_or_default());
    if base.contains(' ')
        && base
            .rsplit(' ')
            .next()
            .is_some_and(|t| bold(&t.to_ascii_lowercase()))
    {
        return Some("bold");
    }
    let mut result = None;
    for segment in parts {
        for word in split(segment).split(|c| is_js_space(c) || c == '.') {
            let word = word.to_ascii_lowercase();
            if bold(&word) {
                return Some("bold");
            }
            if regular(&word) {
                result = Some("regular")
            }
        }
    }
    result
}
pub fn italic(s: &str) -> bool {
    name(s).split(['-', ',']).skip(1).any(|p| {
        split(p)
            .split(|c| is_js_space(c) || c == '.')
            .any(|t| slanted(&t.to_ascii_lowercase()))
    })
}
pub fn family(s: &str) -> String {
    let s = name(s);
    if s == "DFKaiShu-SB-Estd-BF" {
        return "DFKai-SB".into();
    }
    if s.contains(' ')
        || matches!(
            s,
            "DFKai-SB"
                | "KaiU"
                | "PMingLiU"
                | "PMingLiU-ExtB"
                | "MingLiU"
                | "MingLiU-ExtB"
                | "MingLiU_HKSCS"
                | "SimSun"
                | "SimSun-ExtB"
                | "NSimSun"
                | "SimHei"
                | "FangSong"
                | "FangSong_GB2312"
                | "KaiTi"
                | "KaiTi_GB2312"
                | "DengXian"
                | "YouYuan"
                | "LiSu"
        )
    {
        return s.to_string();
    }
    let mut words = Vec::new();
    for (i, p) in s.split(['-', ',']).enumerate() {
        let split = split(p);
        let seg = split
            .split(' ')
            .filter(|t| !matches!(*t, "" | "MT" | "PS" | "PSMT"));
        if i == 0 || !seg.clone().all(style) {
            words.extend(seg.map(str::to_string))
        }
    }
    let mut out = Vec::new();
    for word in words {
        if word == "Fang" && out.last().is_some_and(|w| w == "Ping") {
            out.pop();
            out.push("PingFang".to_string())
        } else {
            out.push(word)
        }
    }
    out.join(" ")
}
