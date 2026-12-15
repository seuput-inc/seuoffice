use super::*;

#[derive(Default)]
pub(super) struct Header<'a> {
    pub chars: HashMap<&'a str, V>,
    pub paras: HashMap<&'a str, &'a XNode>,
    pub borders: HashMap<&'a str, &'a XNode>,
    bullets: HashMap<&'a str, &'a XNode>,
    levels: HashMap<&'a str, HashMap<i64, &'a XNode>>,
    pub counts: V,
}

pub(super) fn color(s: &str) -> Option<String> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if !matches!(s.len(), 6 | 8) || !s.bytes().all(|v| v.is_ascii_hexdigit()) {
        return None;
    }
    Some(s[s.len() - 6..].to_uppercase())
}
impl<'a> Header<'a> {
    pub fn new(root: &'a XNode) -> Result<Self, String> {
        let mut budget = 32 * MIB;
        let mut fonts = HashMap::new();
        for face in root.descendants("hh:fontface") {
            for f in face.find_children("hh:font") {
                if let (Some(id), Some(name)) = (f.attr("id"), f.attr("face"))
                    && !name.is_empty()
                    && name.len() < 1024
                {
                    fonts.insert((face.a("lang"), id), name);
                }
            }
        }
        let by_id = |tag: &str| {
            root.descendants(tag)
                .into_iter()
                .filter_map(|n| Some((n.attr("id")?, n)))
                .collect::<HashMap<_, _>>()
        };
        let mut out = Self {
            paras: by_id("hh:paraPr"),
            borders: by_id("hh:borderFill"),
            bullets: by_id("hh:bullet"),
            counts: json!({}),
            ..Default::default()
        };
        for (id, n) in by_id("hh:numbering") {
            out.levels.insert(
                id,
                n.find_children("hh:paraHead")
                    .map(|h| (h.num("level", 1), h))
                    .collect(),
            );
        }
        for (id, n) in by_id("hh:charPr") {
            budget = budget.checked_sub(384).ok_or(LIMIT)?;
            let mut run = json!({});
            if n.n("height") > 0 {
                run["sizeHalfPoints"] = json!(round(n.n("height") as f64 / 50.).max(2))
            }
            for (attr, key, skip) in [
                ("textColor", "color", "000000"),
                ("shadeColor", "shading", "FFFFFF"),
            ] {
                if let Some(c) = color(n.a(attr))
                    && c != skip
                {
                    run[key] = json!(c)
                }
            }
            let f = n.child("hh:fontRef");
            let hangul = f.attr("hangul").and_then(|id| fonts.get(&("HANGUL", id)));
            let latin = f.attr("latin").and_then(|id| fonts.get(&("LATIN", id)));
            if let Some(face) = hangul.or(latin) {
                budget = budget
                    .checked_sub(face.len() * 2 + latin.unwrap_or(face).len())
                    .ok_or(LIMIT)?;
                run["font"] = json!(face);
                run["eastAsiaFont"] = json!(face);
                run["fontAscii"] = json!(latin.unwrap_or(face));
            }
            let scale = n.child("hh:ratio").n("hangul");
            if scale > 0 && scale != 100 {
                run["charScalePct"] = json!(scale.min(600))
            }
            run["spacingPct"] = json!(n.child("hh:spacing").n("hangul"));
            for child in n.children() {
                match child.tag() {
                    "hh:bold" => run["bold"] = json!(true),
                    "hh:italic" => run["italic"] = json!(true),
                    "hh:underline" if !matches!(child.a("type"), "" | "NONE") => {
                        run["underline"] = json!(true)
                    }
                    "hh:strikeout" if !matches!(child.a("shape"), "" | "NONE" | "3D") => {
                        run["strike"] = json!(true)
                    }
                    "hh:supscript" => run["vertAlign"] = json!("superscript"),
                    "hh:subscript" => run["vertAlign"] = json!("subscript"),
                    _ => (),
                }
            }
            out.chars.insert(id, run);
        }
        // Repeated labels can amplify a single long producer-controlled template.
        for node in root
            .descendants("hh:paraHead")
            .into_iter()
            .chain(root.descendants("hh:bullet"))
        {
            if node.a("char").len() > 4096 || node.text().len() > 4096 {
                return Err(LIMIT.into());
            }
        }
        Ok(out)
    }
    pub fn next(&mut self, kind: &str, id: &str, level: i64) -> Option<V> {
        let (layout, text) = if kind == "BULLET" {
            let n = self.bullets.get(id)?;
            (n.child("hh:paraHead"), n.a("char").to_owned())
        } else {
            let levels = self.levels.get(id)?;
            let level = level.clamp(0, 9) + 1;
            let head = *levels.get(&level)?;
            let mut counts = vec![0];
            for i in 1..=level {
                let start = levels.get(&i).map_or(1, |n| n.num("start", 1));
                let prev = self.counts[id][i as usize]
                    .as_i64()
                    .unwrap_or(start - 1)
                    .clamp(-1_000_000_000_000_000, 1_000_000_000_000_000);
                counts.push(prev + i64::from(i == level));
            }
            self.counts[id] = json!(counts);
            let template = head.text();
            let mut parts = template.split('^');
            let mut text = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let digits = part.bytes().take_while(u8::is_ascii_digit).count();
                if digits > 0 {
                    let l = part[..digits].parse::<i64>().unwrap_or(0);
                    let fmt = levels.get(&l).map_or("", |n| n.a("numFormat"));
                    text += &number(counts.get(l as usize).copied().unwrap_or(1).max(1), fmt);
                }
                text += &part[digits..];
            }
            (head, text)
        };
        if text.is_empty() {
            return None;
        }
        Some(
            json!({"text":text,"autoIndent":layout.a("autoIndent")=="1","textOffset":{"percent":matches!(layout.a("textOffsetType"),""|"PERCENT"),"value":layout.num("textOffset",50)}}),
        )
    }
}

pub(super) fn number_op(v: V) -> Result<V, String> {
    if let Some(fmt) = v["format"].as_str() {
        return Ok(json!(number(val(&v["n"]), fmt)));
    }
    let root = parse(v["xml"].as_str().ok_or(BAD)?)?;
    if v["readHeadings"] == true {
        let mut xml = String::new();
        for n in root
            .descendants("hh:bullet")
            .into_iter()
            .chain(root.descendants("hh:numbering"))
        {
            let part = ooxml_xml::serialize(n);
            if xml.len() + part.len() > 16 * MIB {
                return Err(LIMIT.into());
            }
            xml += &part;
        }
        return Ok(json!({"xml":xml}));
    }
    let mut header = Header::new(&root)?;
    if v["counts"].is_object() {
        header.counts = v["counts"].clone();
    }
    let head = header.next(
        v["kind"].as_str().unwrap_or_default(),
        v["id"].as_str().unwrap_or_default(),
        val(&v["level"]),
    );
    Ok(json!({"head":head,"counts":header.counts}))
}

fn number(n: i64, fmt: &str) -> String {
    if n < 1 {
        return n.to_string();
    }
    let alphabet = match fmt {
        "CIRCLED_DIGIT" if n <= 20 => "①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳",
        "CIRCLED_LATIN_SMALL" if n <= 26 => "ⓐⓑⓒⓓⓔⓕⓖⓗⓘⓙⓚⓛⓜⓝⓞⓟⓠⓡⓢⓣⓤⓥⓦⓧⓨⓩ",
        "LATIN_CAPITAL" => "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "LATIN_SMALL" => "abcdefghijklmnopqrstuvwxyz",
        "HANGUL_SYLLABLE" => "가나다라마바사아자차카타파하",
        "HANGUL_JAMO" => "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ",
        "CIRCLED_HANGUL_SYLLABLE" => "㉮㉯㉰㉱㉲㉳㉴㉵㉶㉷㉸㉹㉺㉻",
        "CIRCLED_HANGUL_JAMO" => "㉠㉡㉢㉣㉤㉥㉦㉧㉨㉩㉪㉫㉬㉭",
        "HANJA_DIGIT" if n <= 10 => {
            "\u{4e00}\u{4e8c}\u{4e09}\u{56db}\u{4e94}\u{516d}\u{4e03}\u{516b}\u{4e5d}\u{5341}"
        }
        "ROMAN_CAPITAL" | "ROMAN_SMALL" if n <= 3999 => {
            let mut left = n;
            let mut out = String::new();
            for (i, glyph) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while left >= i {
                    out += glyph;
                    left -= i
                }
            }
            if fmt == "ROMAN_SMALL" {
                out.make_ascii_lowercase()
            }
            return out;
        }
        _ => return n.to_string(),
    };
    alphabet
        .chars()
        .nth(((n - 1) % alphabet.chars().count() as i64) as usize)
        .map(|c| c.to_string())
        .unwrap_or_default()
}

pub(super) fn shape(node: &XNode) -> (V, i64, String, &XNode) {
    let find = |tag: &str| {
        node.children()
            .iter()
            .find_map(|child| {
                if child.tag() == tag {
                    return Some(child);
                }
                if child.tag() != "hp:switch" {
                    return None;
                }
                child
                    .find_children("hp:case")
                    .find(|c| c.a("hp:required-namespace").ends_with("HwpUnitChar"))
                    .or_else(|| child.find_child("hp:default"))
                    .or_else(|| child.find_child("hp:case"))
                    .and_then(|branch| branch.find_child(tag))
            })
            .unwrap_or(&EMPTY)
    };
    let mut f = json!({});
    let align = match find("hh:align").a("horizontal") {
        "LEFT" => "left",
        "RIGHT" => "right",
        "CENTER" => "center",
        "JUSTIFY" => "justify",
        "DISTRIBUTE" | "DISTRIBUTE_SPACE" => "distribute",
        _ => "",
    };
    if !align.is_empty() {
        f["align"] = json!(align)
    }
    let margin = find("hh:margin");
    if !margin.tag().is_empty() {
        let m = |k: &str| {
            let c = margin.child(k);
            if matches!(c.a("unit"), "" | "HWPUNIT") {
                tw(c.n("value"))
            } else {
                0
            }
        };
        let first = m("hc:intent");
        for (k, n) in [
            ("indentLeft", m("hc:left") - first.min(0)),
            ("indentRight", m("hc:right")),
            ("indentFirstLine", first),
        ] {
            if n != 0 {
                f[k] = json!(n)
            }
        }
        f["spaceBefore"] = json!(m("hc:prev").max(0));
        f["spaceAfter"] = json!(m("hc:next").max(0));
    }
    let line = find("hh:lineSpacing");
    let mut percent = 0;
    let value = line.num("value", 160);
    if value > 0 && !line.tag().is_empty() {
        match line.a("type") {
            "FIXED" | "AT_LEAST" => {
                f["lineRule"] = json!(if line.a("type") == "FIXED" {
                    "exact"
                } else {
                    "atLeast"
                });
                f["lineRawTwips"] = json!(tw(value))
            }
            "" | "PERCENT" => percent = value,
            _ => (),
        }
    }
    let br = find("hh:breakSetting");
    for (k, attr) in [
        ("pageBreakBefore", "pageBreakBefore"),
        ("keepNext", "keepWithNext"),
        ("keepLines", "keepLines"),
    ] {
        if br.a(attr) == "1" {
            f[k] = json!(true)
        }
    }
    let auto = find("hh:autoSpacing");
    let mut flags = String::new();
    if !node.tag().is_empty() {
        for (k, on) in [
            ("wordWrap", br.a("breakNonLatinWord") == "BREAK_WORD"),
            ("autoSpaceDE", auto.a("eAsianEng") == "1"),
            ("autoSpaceDN", auto.a("eAsianNum") == "1"),
        ] {
            if !on {
                flags += &format!(r#"<w:{k} w:val="0"/>"#)
            }
        }
    }
    (f, percent, flags, find("hh:heading"))
}
