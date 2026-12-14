//! Word 97 layout defaults, language selection and font substitution hints.
use crate::{DECL, Doc, W, escape, u16_at, u32_at};
use serde_json::Value;
use std::fmt::Write;

pub fn fonts(doc: &Doc, warnings: &mut Vec<String>) -> (Vec<String>, String) {
    let mut names = Vec::new();
    let mut xml = format!(r#"{DECL}<w:fonts xmlns:w="{W}">"#);
    let mut b = doc.part(15).unwrap_or_default();
    let mut warn = |s: String| {
        warnings.push(format!(
            "the font table is invalid ({s}); font names after that point are unknown"
        ))
    };
    if b.is_empty() {
        return (names, String::new());
    }
    if b.len() < 4 {
        warn("its range lies outside the table stream".into());
        return (names, String::new());
    }
    let count = u16_at(b, 0).unwrap();
    if count > 32767 {
        warn(format!("it declares {count} fonts"));
        return (names, String::new());
    }
    let extra = u16_at(b, 2).unwrap() as usize;
    b = &b[4..];
    let mut seen = std::collections::HashSet::new();
    for i in 0..count {
        let Some(&size) = b.first() else {
            warn(format!("font {i} is missing"));
            break;
        };
        let Some((f, tail)) = b.split_at_checked(size as usize + 1) else {
            warn(format!("font {i} overruns the table"));
            break;
        };
        b = tail.get(extra..).unwrap_or_default();
        let strings: Vec<_> = f
            .get(40..)
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|x| u16_at(x, 0).unwrap())
            .collect();
        let mut strings = strings.split(|&u| u == 0).map(String::from_utf16_lossy);
        let name = strings.next().unwrap_or_default();
        names.push(name.clone());
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let flags = f.get(1).copied().unwrap_or(0);
        let family = ["auto", "roman", "swiss", "modern", "script", "decorative"]
            .get((flags as usize >> 4) & 7)
            .unwrap_or(&"auto");
        let pitch = ["default", "fixed", "variable", "default"][flags as usize & 3];
        let charset = f.get(4).copied().unwrap_or(0);
        write!(xml, r#"<w:font w:name="{}">"#, escape(&name)).unwrap();
        if let Some(alt) = strings
            .next()
            .filter(|s| !s.is_empty() && f.get(5).copied().unwrap_or_default() != 0)
        {
            write!(xml, r#"<w:altName w:val="{}"/>"#, escape(&alt)).unwrap();
        }
        let header = f.get(..40).unwrap_or(&[0; 40]);
        let panose = header[6..16]
            .iter()
            .map(|v| format!("{v:02X}"))
            .collect::<String>();
        write!(xml,r#"<w:panose1 w:val="{panose}"/><w:charset w:val="{charset:02X}"/><w:family w:val="{family}"/><w:pitch w:val="{pitch}"/><w:sig"#).unwrap();
        for (i, k) in ["usb0", "usb1", "usb2", "usb3", "csb0", "csb1"]
            .iter()
            .enumerate()
        {
            write!(
                xml,
                r#" w:{k}="{:08X}""#,
                u32_at(header, 16 + 4 * i).unwrap()
            )
            .unwrap();
        }
        xml.push_str("/></w:font>");
    }
    xml.push_str("</w:fonts>");
    if names.is_empty() {
        xml.clear()
    }
    (names, xml)
}

pub fn settings(doc: &Doc, even: bool, notes: &[&str]) -> String {
    let mut xml = format!(r#"{DECL}<w:settings xmlns:w="{W}">"#);
    let dop = doc.part(31).unwrap_or_default();
    if let Some(tab @ 1..=31680) = u16_at(dop, 10) {
        write!(xml, r#"<w:defaultTabStop w:val="{tab}"/>"#).unwrap();
    }
    if even {
        xml.push_str("<w:evenAndOddHeaders/>");
    }
    for kind in notes {
        write!(
            xml,
            r#"<w:{kind}Pr><w:{kind} w:id="-1"/><w:{kind} w:id="0"/></w:{kind}Pr>"#
        )
        .unwrap();
    }
    let flags = if dop.len() >= 540 && dop[508..510] == dop[8..10] {
        &dop[508..540]
    } else {
        &[0, 240, 16, 0, 223, 223, 3, 2][..]
    };
    xml.push_str("<w:compat>");
    for (name, byte, bit, inverted) in [
        ("useSingleBorderforContiguousCells", 1, 0, false),
        ("wpJustification", 3, 6, false),
        ("noTabHangInd", 0, 0, false),
        ("noLeading", 2, 3, false),
        ("spaceForUL", 2, 4, true),
        ("noColumnBalance", 0, 5, false),
        ("balanceSingleByteDoubleByteWidth", 1, 7, true),
        ("noExtraLineSpacing", 3, 3, false),
        ("doNotLeaveBackslashAlone", 1, 4, true),
        ("ulTrailSpace", 1, 6, true),
        ("doNotExpandShiftReturn", 1, 5, true),
        ("lineWrapLikeWord6", 3, 1, false),
        ("printBodyTextBeforeHeader", 2, 2, false),
        ("printColBlack", 0, 4, false),
        ("wpSpaceWidth", 3, 5, false),
        ("showBreaksInFrames", 1, 2, false),
        ("subFontBySize", 3, 0, false),
        ("suppressTopSpacing", 0, 7, false),
        ("suppressTopSpacingWP", 2, 0, false),
        ("suppressSpBfAfterPgBrk", 0, 2, false),
        ("swapBordersFacingPages", 1, 3, false),
        ("convMailMergeEsc", 0, 6, false),
        ("truncateFontHeightsLikeWP6", 2, 7, false),
        ("mwSmallCaps", 2, 5, false),
        ("usePrinterMetrics", 3, 7, false),
        ("doNotSuppressParagraphBorders", 3, 2, false),
        ("wrapTrailSpaces", 0, 3, false),
        ("footnoteLayoutLikeWW8", 4, 1, false),
        ("shapeLayoutLikeWW8", 4, 0, false),
        ("alignTablesRowByRow", 4, 6, false),
        ("forgetLastTabAlignment", 4, 4, false),
        ("adjustLineHeightInTable", 4, 3, true),
        ("autoSpaceLikeWord95", 4, 5, false),
        ("noSpaceRaiseLower", 0, 1, false),
        ("doNotUseHTMLParagraphAutoSpacing", 4, 2, false),
        ("layoutRawTableWidth", 4, 7, false),
        ("layoutTableRowsApart", 5, 0, false),
        ("useWord97LineBreakRules", 5, 1, false),
        ("doNotBreakWrappedTables", 5, 2, false),
        ("doNotSnapToGridInCell", 5, 3, false),
        ("selectFldWithFirstOrLastChar", 5, 4, false),
        ("applyBreakingRules", 5, 5, false),
        ("doNotWrapTextWithPunct", 5, 6, false),
        ("doNotUseEastAsianBreakRules", 5, 7, false),
        ("useWord2002TableStyleRules", 6, 0, false),
        ("growAutofit", 6, 1, false),
    ] {
        if (flags[byte] & (1 << bit) != 0) != inverted {
            write!(xml, "<w:{name}/>").unwrap();
        }
    }
    if doc.flags & 0x4000 != 0 {
        xml.push_str("<w:useFELayout/>");
    }
    xml.push_str(r#"<w:useNormalStyleForList/><w:doNotUseIndentAsNumberingTabStop/><w:useAltKinsokuLineBreakRules/><w:allowSpaceOfSameStyleInTable/><w:doNotSuppressIndentation/><w:doNotAutofitConstrainedTables/><w:autofitToFirstFixedWidthCell/>"#);
    if flags[7] & 2 != 0 {
        xml.push_str("<w:underlineTabInNumList/>");
    }
    xml.push_str(r#"<w:displayHangulFixedWidth/><w:splitPgBreakAndParaMark/><w:doNotVertAlignCellWithSp/><w:doNotBreakConstrainedForcedTable/><w:doNotVertAlignInTxbx/><w:useAnsiKerningPairs/><w:cachedColBalance/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="11"/></w:compat>"#);
    xml.push_str("</w:settings>");
    xml
}
fn language(id: u64) -> Option<&'static str> {
    Some(match id {
        0x0401 => "ar-SA",
        0x0404 => "zh-TW",
        0x0405 => "cs-CZ",
        0x0406 => "da-DK",
        0x0407 => "de-DE",
        0x0408 => "el-GR",
        0x0409 => "en-US",
        0x040a => "es-ES",
        0x040b => "fi-FI",
        0x040c => "fr-FR",
        0x040d => "he-IL",
        0x040e => "hu-HU",
        0x0410 => "it-IT",
        0x0411 => "ja-JP",
        0x0412 => "ko-KR",
        0x0413 => "nl-NL",
        0x0414 => "nb-NO",
        0x0415 => "pl-PL",
        0x0416 => "pt-BR",
        0x0419 => "ru-RU",
        0x041d => "sv-SE",
        0x041e => "th-TH",
        0x041f => "tr-TR",
        0x0421 => "id-ID",
        0x042a => "vi-VN",
        0x0804 => "zh-CN",
        0x0809 => "en-GB",
        0x080a => "es-MX",
        0x0816 => "pt-PT",
        0x0c04 => "zh-HK",
        0x0c0a => "es-ES",
        0x0c0c => "fr-CA",
        0x1004 => "zh-SG",
        0x0c09 => "en-AU",
        0x1009 => "en-CA",
        _ => return None,
    })
}
/// Track the dominant languages without retaining a second copy of the body.
#[derive(Default)]
pub struct Languages([Vec<(&'static str, usize)>; 2]);

impl Languages {
    pub fn record(&mut self, runs: &[Value]) {
        for (key, counts) in ["languageId", "eastAsianLanguageId"]
            .into_iter()
            .zip(&mut self.0)
        {
            for run in runs {
                if let Some(tag) = run["formatting"][key].as_u64().and_then(language) {
                    let weight = run["text"]
                        .as_str()
                        .unwrap_or_default()
                        .encode_utf16()
                        .count()
                        .max(1);
                    if let Some((_, n)) = counts.iter_mut().find(|(t, _)| *t == tag) {
                        *n += weight;
                    } else {
                        counts.push((tag, weight));
                    }
                }
            }
        }
    }
}

pub fn styles(mut xml: String, languages: &Languages, note_styles: &str) -> String {
    for (start, end, replacement) in [
        (
            "<w:pPrDefault><w:pPr><w:spacing ",
            "</w:pPr></w:pPrDefault>",
            r#"<w:pPrDefault><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/>"#,
        ),
        (
            "<w:sz w:val=",
            "</w:rPr></w:rPrDefault>",
            r#"<w:sz w:val="20"/><w:szCs w:val="20"/>"#,
        ),
    ] {
        if let Some(i) = xml.find(start)
            && let Some(j) = xml[i..].find(end)
        {
            xml.replace_range(i..i + j, replacement);
        }
    }
    let mut attrs = String::new();
    for (attr, counts) in ["val", "eastAsia"].into_iter().zip(&languages.0) {
        if let Some((tag, _)) = counts.iter().rev().max_by_key(|(_, n)| *n) {
            write!(attrs, r#" w:{attr}="{tag}""#).unwrap();
        }
    }
    if !attrs.is_empty() {
        xml = xml.replacen(
            "</w:rPr></w:rPrDefault>",
            &format!("<w:lang{attrs}/></w:rPr></w:rPrDefault>"),
            1,
        );
    }
    xml.replace("</w:styles>", &format!("{note_styles}</w:styles>"))
}
