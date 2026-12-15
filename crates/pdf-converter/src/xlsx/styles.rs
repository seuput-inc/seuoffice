//! Deduplicate workbook components in first-use order.
use super::*;
use std::collections::HashMap;
#[derive(Default)]
struct Pool {
    ids: HashMap<String, usize>,
    xml: Vec<String>,
}
impl Pool {
    fn insert(&mut self, key: String, xml: impl FnOnce(usize) -> String) -> usize {
        *self.ids.entry(key).or_insert_with(|| {
            let id = self.xml.len();
            self.xml.push(xml(id));
            id
        })
    }
    fn group(&self, tag: &str) -> String {
        format!(
            r#"<{tag} count="{}">{}</{tag}>"#,
            self.xml.len(),
            self.xml.concat()
        )
    }
}
#[derive(Default)]
pub(super) struct Styles {
    formats: Pool,
    fonts: Pool,
    fills: Pool,
    borders: Pool,
    xfs: Pool,
}
fn rgb(value: &Value) -> Option<&str> {
    let color = trim(value.as_str()?);
    (color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit())).then_some(color)
}
fn font_xml(font: &Value) -> String {
    let mut xml = String::from("<font>");
    if font["bold"] == true {
        xml.push_str("<b/>")
    }
    if font["italic"] == true {
        xml.push_str("<i/>")
    }
    xml += &format!(r#"<sz val="{}"/>"#, font["sizePt"].as_f64().unwrap_or(11.));
    if let Some(color) = rgb(&font["color"]) {
        xml += &format!(r#"<color rgb="FF{}"/>"#, color.to_ascii_uppercase())
    }
    xml += &format!(
        r#"<name val="{}"/></font>"#,
        escape(font["name"].as_str().unwrap_or("Calibri"))
    );
    xml
}
fn border_xml(edges: &Value) -> String {
    let mut xml = String::from("<border>");
    for side in ["left", "right", "top", "bottom"] {
        if let Some(c) = rgb(&edges[side]) {
            xml += &format!(
                r#"<{side} style="thin"><color rgb="FF{}"/></{side}>"#,
                c.to_ascii_uppercase()
            )
        } else {
            xml += &format!("<{side}/>")
        }
    }
    xml + "<diagonal/></border>"
}
impl Styles {
    pub(super) fn new() -> Self {
        let mut styles = Self::default();
        for fill in ["none", "gray125"] {
            styles.fills.insert(fill.into(), |_| {
                format!(r#"<fill><patternFill patternType="{fill}"/></fill>"#)
            });
        }
        styles.id(&json!({}));
        styles
    }
    pub(super) fn id(&mut self, style: &Value) -> usize {
        let fmt = match style["numFmt"].as_str().unwrap_or("General") {
            "General" => 0,
            "#,##0" => 3,
            "#,##0.00" => 4,
            "0%" => 9,
            "0.00%" => 10,
            code => {
                164 + self.formats.insert(code.into(), |i| {
                    format!(
                        r#"<numFmt numFmtId="{}" formatCode="{}"/>"#,
                        164 + i,
                        escape(code)
                    )
                })
            }
        };
        let empty = json!({});
        let font = style.get("font").unwrap_or(&empty);
        let font = self.fonts.insert(font.to_string(), |_| font_xml(font));
        let fill = rgb(&style["fill"]).map_or(0, |fill| {
            self.fills.insert(fill.into(), |_| {
                let c = fill.to_ascii_uppercase();
                format!(r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{c}"/><bgColor rgb="FF{c}"/></patternFill></fill>"#)
            })
        });
        let border = style.get("border").unwrap_or(&empty);
        let border = self
            .borders
            .insert(border.to_string(), |_| border_xml(border));
        let mut align = String::new();
        for key in ["horizontal", "vertical"] {
            if let Some(s) = style["align"][key].as_str() {
                align += &format!(r#" {key}="{}""#, escape(s))
            }
        }
        if style["align"]["wrapText"] == true {
            align += r#" wrapText="1""#
        }
        let mut xml = format!(
            r#"<xf numFmtId="{fmt}" fontId="{font}" fillId="{fill}" borderId="{border}" xfId="0""#
        );
        for (enabled, attr) in [
            (fmt != 0, "NumberFormat"),
            (font != 0, "Font"),
            (fill > 1, "Fill"),
            (border != 0, "Border"),
            (!align.is_empty(), "Alignment"),
        ] {
            if enabled {
                xml += &format!(r#" apply{attr}="1""#)
            }
        }
        if align.is_empty() {
            xml += "/>"
        } else {
            xml += &format!("><alignment{align}/></xf>")
        }
        self.xfs.insert(xml.clone(), |_| xml)
    }
    pub(super) fn xml(&self) -> String {
        let mut xml = format!(r#"{DECL}<styleSheet xmlns="{MAIN}">"#);
        if !self.formats.xml.is_empty() {
            xml += &self.formats.group("numFmts")
        }
        xml += &self.fonts.group("fonts");
        xml += &self.fills.group("fills");
        xml += &self.borders.group("borders");
        xml += r#"<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#;
        xml += &self.xfs.group("cellXfs");
        xml + r#"<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    }
}
