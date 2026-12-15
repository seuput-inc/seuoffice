use super::*;

fn hangul(c: char) -> bool {
    matches!(c as u32,0x1100..=0x11ff|0x3130..=0x318f|0xac00..=0xd7af)
}
fn kana(c: char) -> bool {
    matches!(c as u32,0x3040..=0x30ff|0x31f0..=0x31ff)
}
fn cjk(c: char) -> bool {
    hangul(c)
        || kana(c)
        || matches!(c as u32,0x2e80..=0x2fdf|0x3000..=0x30ff|0x3400..=0x9fff|0xa960..=0xa97f|0xd7b0..=0xd7ff|0xf900..=0xfaff|0xff00..=0xffef|0x20000..=0x3134f)
}

#[derive(Default)]
pub(super) struct Script {
    total: usize,
    cjk: usize,
    kana: usize,
    hangul: usize,
}
impl Script {
    fn add(&mut self, r: &V) {
        for c in r.s("text").chars() {
            self.total += c.len_utf16();
            self.cjk += usize::from(cjk(c));
            self.kana += usize::from(kana(c));
            self.hangul += usize::from(hangul(c) && !matches!(c as u32, 0x3130..=0x318f));
        }
    }
    fn walk(&mut self, n: &V) {
        for r in n.a("runs") {
            self.add(r);
        }
        for key in ["children", "items", "rows", "cells"] {
            for item in n.a(key) {
                if let Some(a) = item.as_array() {
                    for r in a {
                        self.add(r);
                    }
                } else {
                    self.walk(item);
                }
            }
        }
    }
    pub(super) fn count(ir: &[V]) -> Self {
        let mut s = Self::default();
        for n in ir {
            if !matches!(
                n.s("type"),
                "headerpart" | "footerpart" | "docsettings" | "pagebg"
            ) {
                s.walk(n);
            }
        }
        s
    }
    pub(super) fn is_cjk(&self) -> bool {
        self.cjk * 20 > self.total
    }
    pub(super) fn east(&self, lang: &str) -> &'static str {
        let l = lang.to_lowercase();
        match l.split('-').next() {
            Some("ko") => "ko-KR",
            Some("ja") => "ja-JP",
            Some("zh") => {
                if ["hant", "tw", "hk", "mo"].iter().any(|s| l.contains(s)) {
                    "zh-TW"
                } else {
                    "zh-CN"
                }
            }
            _ if self.hangul > self.kana && self.hangul > 10 => "ko-KR",
            _ if self.kana > 10 => "ja-JP",
            _ => "zh-CN",
        }
    }
}
pub(super) fn bidi(lang: &str) -> &str {
    match lang.to_lowercase().split('-').next() {
        Some("he") => "he-IL",
        Some("fa") => "fa-IR",
        Some("ur") => "ur-PK",
        Some("ar") => "ar-SA",
        _ if lang.contains('-') => lang,
        _ => "ar-SA",
    }
}
pub(super) fn bookmark(id: &str) -> String {
    let mut hash = id
        .chars()
        .fold(2166136261u32, |h, c| (h ^ c as u32).wrapping_mul(16777619));
    let mut safe: String = id
        .encode_utf16()
        .take(24)
        .map(|c| {
            char::from_u32(c.into())
                .filter(char::is_ascii_alphanumeric)
                .unwrap_or('_')
        })
        .collect();
    if safe.is_empty() {
        safe = "anchor".into();
    }
    let mut digits = String::new();
    loop {
        digits.insert(0, char::from_digit(hash % 36, 36).unwrap_or('0'));
        hash /= 36;
        if hash == 0 {
            break;
        }
    }
    format!("h2d_{safe}_{digits}")
}
pub(super) fn tabs(width: f64, runs: &[V]) -> Vec<V> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in runs.iter().filter(|r| r.s("text").contains('\t')) {
        let left = r.num("tabFrac", 1.) < 0.75;
        let pos = if left {
            round(r.n("tabFrac") * width).max(0.)
        } else {
            width
        };
        if seen.insert((left, pos.to_bits())) {
            out.push(json!({"type":if left{"left"}else{"right"},"position":pos}));
        }
    }
    out
}
pub(super) fn image(node: &V, w: f64, h: f64, floating: V) -> V {
    let px = |v: f64| {
        if v.is_finite() {
            round(v).clamp(1., 1_000_000.)
        } else {
            1.
        }
    };
    component(
        "ImageRun",
        json!({
            "type": "png",
            "shotId": node["shotId"],
            "transformation": {"width": px(w), "height": px(h)},
            "floating": floating,
        }),
    )
}
pub(super) fn hyperlink(child: V, r: &V) -> V {
    if r.b("anchor") {
        component(
            "InternalHyperlink",
            json!({"children":[child],"anchor":bookmark(r.s("anchor"))}),
        )
    } else if r.b("href") {
        component(
            "ExternalHyperlink",
            json!({"children":[child],"link":r.s("href")}),
        )
    } else {
        child
    }
}

impl Generator<'_> {
    pub(super) fn font(&self, r: &V, for_run: bool) -> V {
        if r.b("mono") {
            return json!("Consolas");
        }
        let family = r.s("fontFamily").to_lowercase();
        let mut font = self
            .rules
            .iter()
            .find(|pair| {
                pair[0]
                    .as_str()
                    .is_some_and(|s| s.split('|').any(|name| family.contains(name)))
            })
            .and_then(|p| p[1].as_str())
            .unwrap_or("Arial");
        let text = r.s("text");
        if text.chars().any(cjk) {
            let (sans, serif) = if text.chars().any(hangul) {
                ("Malgun Gothic", "Batang")
            } else if text.chars().any(kana) {
                ("Yu Gothic", "Yu Mincho")
            } else {
                ("Microsoft YaHei", "SimSun")
            };
            font = match font {
                "Arial" => sans,
                "Times New Roman" => serif,
                _ => font,
            };
        }
        if for_run {
            let latin = match font {
                "Microsoft YaHei" | "Malgun Gothic" | "Yu Gothic" => "Arial",
                "SimSun" | "Batang" | "Yu Mincho" => "Times New Roman",
                _ => return json!(font),
            };
            return json!({"ascii":latin,"hAnsi":latin,"cs":latin,"eastAsia":font});
        }
        json!(font)
    }

    pub(super) fn runs(&mut self, node: &V, inset: bool) -> Vec<V> {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        for id in node.a("bookmarks").iter().filter_map(V::as_str) {
            self.bookmark_id += 1;
            out.push(component(
                "BookmarkStart",
                json!([bookmark(id), self.bookmark_id]),
            ));
            ends.push(component("BookmarkEnd", json!(self.bookmark_id)));
        }
        let runs = node.a("runs");
        let pad = node["style"].n("borderLeftSpacePx");
        if inset && pad > 0. {
            let sample = runs.iter().find(|r| r.b("text")).unwrap_or(&V::Null);
            let size = sample.or("sizePx", 16.).max(1.);
            let count = (pad / (size * 0.65)).ceil().clamp(1., 1024.) as usize;
            out.push(run(json!({
                "text": "\u{a0}".repeat(count),
                "size": self.hp(size),
                "font": self.font(sample, true),
                "noProof": true,
            })));
        }
        for r in runs {
            if self.fields
                && let Some(pieces) = page_fields(r)
            {
                for piece in pieces {
                    self.add_run(&piece, &mut out);
                }
            } else {
                self.add_run(r, &mut out);
            }
        }
        out.extend(ends.into_iter().rev());
        out
    }
    fn add_run(&self, r: &V, out: &mut Vec<V>) {
        if r["contentControl"] == "checkbox" {
            out.push(component(
                "CheckBox",
                json!({
                    "checked": r.b("checked"),
                    "alias": r.val("alias").and_then(V::as_str).unwrap_or("Checkbox"),
                }),
            ));
            return;
        }
        if r.b("inlineImage") {
            if self.has_image(r) {
                out.push(image(r, r.n("width"), r.n("height"), V::Null));
            }
            return;
        }
        let mut style = json!({
            "bold": r.val("bold"),
            "italics": r.val("italic"),
            "color": r.val("color"),
            "size": r.b("sizePx").then(||self.hp(r.n("sizePx"))),
            "font": self.font(r, true),
        });
        if r.b("pageNumberField") {
            style["children"] = json!([if r["pageNumberField"] == "total" {
                "TOTAL_PAGES"
            } else {
                "CURRENT"
            }]);
            out.push(run(style));
            return;
        }
        if r.b("emoji") {
            style["font"] = V::Null;
        } else if r.b("symbol") {
            style["font"] = json!("Arial Unicode MS");
        }
        for (key, attr) in [
            ("strike", "strike"),
            ("superscript", "superScript"),
            ("subscript", "subScript"),
            ("uppercase", "allCaps"),
            ("rtl", "rightToLeft"),
        ] {
            if r.b(key) {
                style[attr] = json!(true);
            }
        }
        if r.b("underline") {
            style["underline"] = json!({
                "type": match r.s("underlineStyle"){"dotted"=>Some("dotted"), "dashed"=>None, _=>Some("single")},
                "color": r.val("underlineColor"),
            });
        }
        if r.n("letterSpacing") > 0.5 {
            style["characterSpacing"] = json!(self.tw(r.n("letterSpacing")));
        }
        if r.b("highlight") {
            style["shading"] = shade(&r["highlight"]);
        }
        if r.b("charBorder") {
            style["border"] = self.border(&r["charBorder"], false);
            style["border"]["space"] = json!(1);
        }
        style["noProof"] = json!(true);
        let text = match &r["text"] {
            V::Null => String::new(),
            V::String(s) => s.clone(),
            v => v.to_string(),
        };
        for (i, line) in text.split('\n').enumerate() {
            for (j, part) in line.split('\t').enumerate() {
                if i == 0 && j == 0 && part.is_empty() {
                    continue;
                }
                let mut children = Vec::new();
                if j > 0 {
                    children.push(component("Tab", V::Null));
                }
                if !part.is_empty() {
                    children.push(json!(part));
                }
                style["children"] = V::Array(children);
                style["break"] = json!((i > 0 && j == 0).then_some(1));
                out.push(hyperlink(run(style.clone()), r));
            }
        }
    }
}
