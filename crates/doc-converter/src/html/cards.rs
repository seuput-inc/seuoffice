use super::*;
use tables::*;

fn flatten(n: &V, depth: usize) -> bool {
    if depth != 0
        || !n.b("allowSplit")
        || n.n("heightPx") <= 561.
        || n.a("children").len() <= 1
        || n.b("border")
    {
        return false;
    }
    if n.b("shading")
        && !color(&n["shading"]).is_some_and(|s| {
            [0, 2, 4]
                .iter()
                .all(|&i| u8::from_str_radix(&s[i..i + 2], 16).is_ok_and(|v| v >= 0xdd))
        })
    {
        return false;
    }
    let kids = n.a("children");
    kids.iter()
        .any(|x| matches!(x.s("type"), "table" | "kpirow"))
        || kids
            .iter()
            .all(|x| matches!(x.s("type"), "para" | "heading" | "list" | "spacer" | "hr"))
}
fn fill(n: &mut V, k: &str, v: &V) {
    if n[k].is_null() {
        n.set(k, v.clone());
    }
}
fn paint(mut kid: V, n: &V, out: &mut Vec<V>) {
    let shading = &n["shading"];
    let rail = &n["borderLeft"];
    let inset = n["padPx"].num("left", 8.).min(24.);
    let painted = n.b("shading") || n.b("borderLeft");
    match kid.s("type") {
        "para" | "heading" => {
            let mut s = kid["style"].clone();
            if !s.is_object() {
                s = json!({});
            }
            fill(&mut s, "shading", shading);
            s["indentLeftPx"] =
                json!(s.n("indentLeftPx") + if n.b("shading") { 0. } else { inset });
            if n.b("borderLeft") {
                fill(&mut s, "borderLeft", rail);
                fill(&mut s, "borderLeftSpacePx", &json!(inset));
            }
            let spacer =
                |px: f64| json!({"type":"spacer","px":px,"shading":shading,"borderLeft":rail});
            let after = s.n("spacingAfterPx");
            if painted {
                if s.b("spacingBeforePx") {
                    out.push(spacer(s.n("spacingBeforePx")));
                }
                s["spacingBeforePx"] = json!(0);
                s["spacingAfterPx"] = json!(0);
            }
            kid.set("style", s);
            out.push(kid);
            if painted && after > 0. {
                out.push(spacer(after));
            }
            return;
        }
        _ if !painted => (),
        "spacer" => {
            fill(&mut kid, "shading", shading);
            fill(&mut kid, "borderLeft", rail);
        }
        "list" => {
            if let Some(items) = kid.get_mut("items").and_then(V::as_array_mut) {
                for item in items {
                    if item.is_array() {
                        *item = json!({"runs":item});
                    }
                    if !item["style"].is_object() {
                        item.set("style", json!({}));
                    }
                    if let Some(s) = item.get_mut("style") {
                        fill(s, "shading", shading);
                        fill(s, "borderLeft", rail);
                    }
                }
            }
        }
        "kpirow" => {
            kid.set("ambientShading", shading.clone());
            fill(&mut kid, "gapShading", shading);
            if let Some(cells) = kid.get_mut("cells").and_then(V::as_array_mut) {
                for c in cells {
                    fill(c, "shading", shading);
                }
            }
        }
        "table" => {
            kid.set("ambientShading", shading.clone());
            fill(&mut kid, "shading", shading);
        }
        "card" | "hr" => kid.set("ambientShading", shading.clone()),
        _ => (),
    }
    out.push(kid);
}

impl Generator<'_> {
    pub(super) fn margins(&self, pad: &V) -> V {
        json!({
            "top": self.tw(pad.num("top", 8.)),
            "bottom": self.tw(pad.num("bottom", 8.)),
            "left": self.tw(pad.num("left", 8.)),
            "right": self.tw(pad.num("right", 8.)),
        })
    }
    pub(super) fn card(&mut self, n: &V, depth: usize) -> Vec<V> {
        let mut card = n.clone();
        carry(&mut card, n.a("bookmarks"));
        card.set("bookmarks", V::Null);
        if depth >= 3 {
            return self.render(card.a("children"), depth);
        }
        let width = if n.b("widthPx") {
            self.layout.width.min(self.tw(n.n("widthPx")).max(240.))
        } else {
            self.layout.width
        };
        let flat = flatten(n, depth);
        let pad = &n["padPx"];
        let margins = self.margins(pad);
        let content = width - margins.n("left") - margins.n("right");
        let col = if flat { self.layout.width } else { content } / 15.;
        let mut overlays = Vec::new();
        let mut children = Vec::new();
        let mut cap = 24_f64;
        let left = pad.num("left", 8.);
        let top = pad.num("top", 8.);
        for kid in card.a("children") {
            if kid["type"] == "floatimg" && kid.b("inParent") && self.has_image(kid) {
                let rel = &kid["inParent"];
                let scale =
                    (col / (rel.n("parentWpx") - left - pad.num("right", 8.)).max(1.)).min(1.);
                let w = round(kid.n("width") * scale).max(1.);
                let h = round(kid.n("height") * scale).max(1.);
                let x = round((rel.n("xPx") - left) * scale)
                    .min(round(col - w))
                    .max(0.);
                let y = rel.n("yPx");
                if y < pad.n("top") {
                    cap = cap.max(y + h + 8.);
                }
                overlays.push((kid, w, h, x, y));
            } else if flat {
                paint(kid.clone(), n, &mut children);
            } else {
                children.push(kid.clone());
            }
        }
        let cap = if pad.n("top") > 2. { cap.min(top) } else { 0. };
        let art: Vec<_> = overlays
            .into_iter()
            .map(|(kid, w, h, x, y)| {
                let y = if flat && top > 0. {
                    if y <= top {
                        round(y * cap / top).max(0.)
                    } else {
                        round(y - top + cap)
                    }
                } else {
                    round(y - top).max(0.)
                };
                image(
                    kid,
                    w,
                    h,
                    json!({
                        "horizontalPosition": {"relative": "column", "offset": x*9525.},
                        "verticalPosition": {"relative": "paragraph", "offset": y*9525.},
                        "wrap": {"type": 0},
                        "allowOverlap": true,
                    }),
                )
            })
            .collect();
        let mut before = n.n("spacingBeforePx");
        if flat {
            let mut out = Vec::new();
            if before > 0. {
                out.push(self.gap(before, &V::Null));
            }
            if !art.is_empty() {
                out.push(anchor(art));
            }
            let gap = |px| self.spacer(px, &n["shading"], &n["borderLeft"], false);
            if cap > 0. {
                out.push(gap(cap));
            }
            out.extend(self.render(&children, depth + 1));
            if pad.n("bottom") > 2. {
                out.push(self.spacer(
                    pad.n("bottom").min(24.),
                    &n["shading"],
                    &n["borderLeft"],
                    false,
                ));
            }
            if n.b("spacingAfterPx") {
                out.push(self.gap(n.n("spacingAfterPx"), &V::Null));
            }
            return out;
        }
        if n.n("heightPx") > 700. && !n.b("allowSplit") {
            before = before.min(8.);
        }
        let mut borders = if n.b("border") && n.n("radiusPx") <= 12. {
            frame(&self.border(&n["border"], true))
        } else {
            frame(&none())
        };
        for (key, side) in [
            ("borderLeft", "left"),
            ("borderRight", "right"),
            ("borderTop", "top"),
        ] {
            if n.b(key) {
                borders[side] = self.border(&n[key], false);
            }
        }
        card.set("children", V::Array(children));
        let mut kids = self.contents(&card, depth, (content - 80.).max(240.), self.layout.force);
        if !art.is_empty() {
            kids.insert(0, anchor(art));
        }
        let single = cell(
            json!({"width":dxa(width),"borders":borders,"shading":shade(&n["shading"]),"margins":margins}),
            kids,
        );
        let mut table = table_node(
            vec![row(vec![single], !n.b("allowSplit"), V::Null)],
            width,
            vec![width],
            true,
        );
        if depth == 0 {
            table["options"]["indent"] = dxa(60.);
        }
        self.surround(
            table,
            before,
            n.num("spacingAfterPx", 8.),
            &n["ambientShading"],
        )
    }

    pub(super) fn bar(&mut self, n: &V) -> Vec<V> {
        let s = &n["style"];
        let width = self.layout.width;
        let h = self.tw(s.n("exactLineHeightPx"));
        let p = para(json!({
            "children": self.runs(n, false),
            "alignment": s.val("align").filter(|x|**x=="center"||**x=="right"),
            "bidirectional": s.val("rtl"),
            "keepNext": true,
            "spacing": {"before": 0, "after": 0, "line": h, "lineRule": "exact"},
        }));
        let left = if s.b("barInsetLeftPx") {
            self.tw(s.n("barInsetLeftPx"))
        } else {
            60.
        };
        let c = cell(
            json!({
                "shading": shade(&s["shading"]),
                "borders": frame(&none()),
                "verticalAlign": "center",
                "margins": {"top": 0, "bottom": 0, "left": left, "right": 60},
            }),
            vec![p],
        );
        let table = table_node(
            vec![row(vec![c], true, json!({"value":h,"rule":"exact"}))],
            width,
            vec![width],
            false,
        );
        let mut out = self.surround(table, s.n("spacingBeforePx"), 0., &V::Null);
        out.push(self.spacer(s.or("spacingAfterPx", 4.), &V::Null, &V::Null, true));
        out
    }
    pub(super) fn rule(&self, n: &V) -> Vec<V> {
        let fraction = n.or("widthFrac", 1.).clamp(0.05, 1.);
        let color = n.val("color").and_then(V::as_str).unwrap_or("CCCCCC");
        let before = n.n("spacingBeforePx");
        let after = n.or("spacingAfterPx", 2.);
        let height = n.or("heightPx", 2.);
        if n.b("short") {
            let w = round(self.layout.width * fraction).max(120.);
            let c = cell(
                json!({"shading":shade(&json!(color)),"borders":frame(&none()),"margins":frame(&json!(0))}),
                vec![para(json!({"spacing":{"before":0,"after":0}}))],
            );
            let table = table_node(
                vec![row(
                    vec![c],
                    false,
                    json!({"value":self.tw(height),"rule":"exact"}),
                )],
                w,
                vec![w],
                true,
            );
            return self.surround(table, before, after, &n["ambientShading"]);
        }
        let spare = round(self.layout.width * (1. - fraction));
        let left = if n["align"] == "center" {
            round(spare / 2.)
        } else {
            0.
        };
        vec![para(json!({
            "indent": {"left": left, "right": spare-left},
            "shading": shade(&n["ambientShading"]),
            "children": [run(json!({"text": "", "size": 2, "noProof": true}))],
            "spacing": {"before": self.tw(before), "after": self.tw(after), "line": self.tw(height.max(2.)), "lineRule": "exact"},
            "border": {"bottom": {"style": "single", "size": round(n.n("heightPx")*8.).max(6.), "color": color}},
        }))]
    }

    pub(super) fn field(&mut self, n: &V) -> Vec<V> {
        let kind = n.s("controlType");
        let alias = n.val("alias").or_else(|| n.val("name")).and_then(V::as_str);
        if matches!(kind, "checkbox" | "radio") {
            let control = if kind == "checkbox" {
                component(
                    "CheckBox",
                    json!({"alias":alias.unwrap_or("Checkbox"),"checked":n.b("checked")}),
                )
            } else {
                run(json!({"text":if n.b("checked"){"\u{25c9}"}else{"\u{25cb}"},"noProof":true}))
            };
            let mut opts = self.options(&n["style"]);
            opts["children"] = json!([control]);
            return vec![para(opts)];
        }
        let xml = |tag: &str, attrs: V, kids: Vec<V>| component("Xml", json!([tag, attrs, kids]));
        let mut props = Vec::new();
        if let Some(a) = alias {
            props.push(xml("w:alias", json!({"w:val":a}), vec![]));
        }
        if n.b("name") {
            props.push(xml("w:tag", json!({"w:val":n["name"]}), vec![]));
        }
        props.push(xml(
            "w:id",
            json!({"w:val":self.control_id.to_string()}),
            vec![],
        ));
        self.control_id += 1;
        if kind == "dropdown" {
            let items = n
                .a("options")
                .iter()
                .map(|o| {
                    xml(
                        "w:listItem",
                        json!({"w:displayText":o["label"],"w:value":o["value"]}),
                        vec![],
                    )
                })
                .collect();
            props.push(xml("w:dropDownList", V::Null, items));
        } else {
            props.push(xml(
                "w:text",
                json!({"w:multiLine":if kind=="multiline"{"1"}else{"0"}}),
                vec![],
            ));
        }
        let r = run(json!({
            "text": n.val("value").and_then(V::as_str).unwrap_or("\u{a0}"),
            "noProof": true,
            "color": n.val("valueColor"),
        }));
        let control = xml(
            "w:sdt",
            V::Null,
            vec![
                xml("w:sdtPr", V::Null, props),
                xml("w:sdtContent", V::Null, vec![r]),
            ],
        );
        if n["mode"] == "line" {
            return vec![para(json!({
                "children": [control],
                "border": {"bottom": self.border(&n["borders"]["bottom"], true)},
                "spacing": {"before": 0, "after": 0, "line": 240},
            }))];
        }
        let width = self
            .layout
            .width
            .min(self.tw(n.or("width", 100.)).max(300.));
        let mut borders = json!({});
        let mut margins = json!({});
        for key in ["left", "right", "top", "bottom"] {
            borders[key] = self.border(&n["borders"][key], true);
            margins[key] = json!(self.tw(n["padPx"].or(
                key,
                if matches!(key, "left" | "right") {
                    6.
                } else {
                    4.
                }
            )));
        }
        let p = para(json!({"children":[control],"spacing":{"before":0,"after":0}}));
        let c = cell(
            json!({"borders":borders,"margins":margins,"shading":shade(&n["shading"])}),
            vec![p],
        );
        let h = if n.b("height") {
            json!({"value":self.tw(n.n("height")),"rule":"atLeast"})
        } else {
            V::Null
        };
        vec![
            table_node(vec![row(vec![c], true, h)], width, vec![width], false),
            self.gap(2., &V::Null),
        ]
    }
}
