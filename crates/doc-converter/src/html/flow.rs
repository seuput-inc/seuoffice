use super::*;
use tables::*;
fn blank(r: &V) -> bool {
    r.b("underline")
        && r.b("preserveWhitespace")
        && !r.s("text").is_empty()
        && r.s("text").chars().all(|c| c == '\u{a0}')
}

impl Generator<'_> {
    pub(super) fn border(&self, b: &V, cell: bool) -> V {
        if b.is_null() {
            return none();
        }
        let style = if cell && matches!(b.s("style"), "dotted" | "dashed" | "double") {
            b.s("style")
        } else {
            "single"
        };
        json!({
            "style": style,
            "size": self.eighths(b.n("widthPx")).max(if cell{6.}else{4.}),
            "color": b["color"],
        })
    }
    pub(super) fn options(&self, s: &V) -> V {
        let mut opts =
            json!({"spacing":{},"bidirectional":yes(s.b("rtl")),"shading":shade(&s["shading"])});
        match s.s("align") {
            "center" | "right" => opts["alignment"] = s["align"].clone(),
            "left" if s.b("rtl") => opts["alignment"] = json!("left"),
            "justify" => opts["alignment"] = json!("both"),
            _ => (),
        }
        if s.b("indentLeftPx") || s.b("indentHangingPx") {
            let h = self.tw(s.n("indentHangingPx"));
            opts["indent"] =
                json!({"left":self.tw(s.n("indentLeftPx"))+h,"hanging":(h!=0.).then_some(h)});
        } else if s.b("firstLineIndentPx") {
            opts["indent"] = json!({"firstLine":self.tw(s.n("firstLineIndentPx"))});
        }
        let spacing = &mut opts["spacing"];
        for (key, attr) in [("spacingAfterPx", "after"), ("spacingBeforePx", "before")] {
            if s.b(key) {
                spacing[attr] = json!(self.tw(s.n(key)));
            }
        }
        if s.b("lineRatio") {
            spacing["line"] = json!(round(
                (s.n("lineRatio") / if s.b("cjk") { 1.3 } else { 1.15 }).max(1.) * 240.
            ));
        }
        if s.b("exactLineHeightPx") {
            spacing["line"] = json!(self.tw(s.n("exactLineHeightPx")));
            spacing["lineRule"] = json!(if s.b("borderLeft") || s.b("borderRight") {
                "atLeast"
            } else {
                "exact"
            });
        }
        for (key, side, space) in [
            ("borderLeft", "left", "borderLeftOutsetPx"),
            ("borderRight", "right", "borderRightSpacePx"),
            ("borderTop", "top", ""),
            ("borderBottom", "bottom", ""),
        ] {
            if !s.b(key) {
                continue;
            }
            let mut border = self.border(&s[key], false);
            if side == "bottom" && matches!(s[key].s("style"), "dashed" | "dotted") {
                border["style"] = s[key]["style"].clone();
            }
            if space.is_empty() {
                border["space"] = json!(4);
            } else if s.b(space) {
                let n = round(s.n(space) * 0.75 * self.scale()).max(1.);
                border["space"] = json!(if side == "left" { n.min(31.) } else { n });
            }
            opts["border"][side] = border;
        }
        opts
    }
    pub(super) fn spacer(&self, px: f64, shading: &V, rail: &V, keep: bool) -> V {
        let child = run(json!({"text":if px>=24.{"\u{200b}"}else{""},"size":2,"noProof":true}));
        let mut p = para(json!({
            "children": [child],
            "keepNext": yes(keep),
            "shading": shade(shading),
            "border": (!rail.is_null()).then(||json!({"left": self.border(rail, false)})),
            "spacing": {"before": 0, "after": 0, "line": self.tw(px.max(2.)), "lineRule": "exact"},
        }));
        p["gap"] = json!(px);
        p
    }
    pub(super) fn gap(&self, px: f64, shade: &V) -> V {
        self.spacer(px, shade, &V::Null, false)
    }
    pub(super) fn surround(&self, child: V, before: f64, after: f64, shade: &V) -> Vec<V> {
        let mut out = Vec::new();
        if before > 0. {
            out.push(self.gap(before, shade));
        }
        out.push(child);
        if after > 0. {
            out.push(self.gap(after, shade));
        }
        out
    }
    pub(super) fn render(&mut self, nodes: &[V], depth: usize) -> Vec<V> {
        let mut out = Vec::new();
        let mut chain = false;
        let mut lede = false;
        for (i, n) in nodes.iter().enumerate() {
            let next = nodes.get(i + 1).unwrap_or(&V::Null);
            let allow = !self.layout.suppress;
            let tall = next["type"] == "card" && next.n("heightPx") > 700.;
            let heading = n["type"] == "heading";
            let mut block = if n["type"] == "spacer" {
                let px = n.n("px");
                let bind = chain || (!tall && n.b("bindsNeighbors") && allow);
                let rail = if bind || tall {
                    &V::Null
                } else {
                    &n["borderLeft"]
                };
                vec![self.spacer(
                    if tall { px.min(8.) } else { px },
                    &n["shading"],
                    rail,
                    bind || (!tall && self.layout.force),
                )]
            } else {
                let before_gap = n["type"] == "para"
                    && allow
                    && next["type"] == "spacer"
                    && next.b("bindsNeighbors");
                let bind = chain
                    && lede
                    && n["type"] == "para"
                    && !before_gap
                    && nodes[i + 1..]
                        .iter()
                        .find(|x| x["type"] != "spacer")
                        .is_some_and(|x| x["type"] != "heading");
                let mut items = match n.s("type") {
                    "heading" | "para" => self.paragraph(n, heading, bind || before_gap),
                    "pagebreak" => vec![anchor(vec![component("PageBreak", V::Null)])],
                    "list" => self.list(n),
                    "code" => n
                        .a("lines")
                        .iter()
                        .map(|line| {
                            let r = run(json!({
                                "text": line.as_str().filter(|s|!s.is_empty()).unwrap_or(" "),
                                "font": "Consolas",
                                "size": if n.b("sizePx"){self.hp(n.n("sizePx"))}else{18.},
                                "color": n.val("color").filter(|c|**c!="000000"),
                                "noProof": true,
                            }));
                            para(json!({"children":[r],"shading":{"type":"clear","fill":n["shading"]}}))
                        })
                        .collect(),
                    "image" => self.render_image(n),
                    "floatimg" => {
                        self.float(n);
                        Vec::new()
                    }
                    "table" => self.table(n, depth),
                    "card" => self.card(n, depth),
                    "kpirow" => self.kpi(n, depth),
                    "hr" => self.rule(n),
                    "formfield" => self.field(n),
                    _ => vec![],
                };
                if let Some(spacer) = if heading && allow {
                    items.last_mut()
                } else if chain && !bind {
                    items.first_mut()
                } else {
                    None
                } && spacer.b("gap")
                {
                    spacer["options"]["keepNext"] = json!(true);
                }
                lede = heading;
                chain = heading && allow || bind;
                items
            };
            if tall
                && !next.b("allowSplit")
                && let Some(last) = block.last_mut()
                && last.n("gap") > 8.
            {
                *last = self.gap(8., &last["options"]["shading"]["fill"]);
            }
            out.append(&mut block);
        }
        out
    }

    fn fit(&self, node: &mut V, heading: bool) {
        let width = self.layout.width / 15. / self.scale();
        let one = node["style"].n("oneLineWidthPx");
        let min_size = if heading || node["style"].b("keepLines") {
            14.
        } else {
            24.
        };
        let Some(runs) = node.get_mut("runs").and_then(V::as_array_mut) else {
            return;
        };
        if !heading && runs.iter().any(blank) {
            let mut text = 0.;
            let mut blanks = 0.;
            for r in runs.iter() {
                let len = r.s("text").encode_utf16().count() as f64;
                let size = r.or("sizePx", 14.);
                if blank(r) {
                    blanks += len * (size * 0.45).max(3.);
                } else {
                    text += len * size * 0.6;
                }
            }
            if text + blanks > width * 0.92 {
                let scale = ((width * 0.92 - text).max(0.) / blanks).min(1.);
                for r in runs.iter_mut().filter(|r| blank(r)) {
                    let count =
                        ((r.s("text").chars().count() as f64 * scale).floor() as usize).max(3);
                    r.set("text", json!("\u{a0}".repeat(count)));
                }
            }
        }
        if one > width * 0.94 && runs.iter().any(|r| r.n("sizePx") >= min_size) {
            let fit = (width * 0.94 / one).max(0.55);
            for r in runs.iter_mut().filter(|r| r.b("sizePx")) {
                r.set("sizePx", json!(r.n("sizePx") * fit));
            }
        }
    }
    fn paragraph(&mut self, node: &V, heading: bool, bind: bool) -> Vec<V> {
        if !heading && node.a("runs").is_empty() {
            return vec![];
        }
        if node["style"].b("shading") && node["style"].b("colorBar") {
            return self.bar(node);
        }
        let mut n = node.clone();
        self.fit(&mut n, heading);
        let s = &n["style"];
        let mut opts = self.options(s);
        let rail = s.b("borderLeft") || s.b("borderRight");
        if rail {
            opts["spacing"]["before"] = V::Null;
            opts["spacing"]["after"] = V::Null;
        }
        if heading {
            let level = n.n("level").min(6.) as usize;
            if level > 0 {
                opts["heading"] = json!(format!("Heading{level}"));
            }
            for key in ["before", "after"] {
                if opts["spacing"][key].is_null() {
                    opts["spacing"][key] = json!(0);
                }
            }
        } else if s.b("bullet") {
            opts["numbering"] = json!({"reference":"h2d-ul","level":0});
        }
        let stops = tabs(self.page.n("contentDxa"), n.a("runs"));
        if !stops.is_empty() {
            opts["tabStops"] = V::Array(stops);
        }
        let keep = bind
            || if heading {
                s["keepNext"] != false
            } else {
                s.b("keepNext")
            };
        opts["keepNext"] = json!(yes(self.layout.force || keep && !self.layout.suppress));
        opts["keepLines"] = json!(yes(heading || s.b("keepLines")));
        opts["children"] = V::Array(self.runs(&n, true));
        if rail {
            self.surround(
                para(opts),
                s.n("spacingBeforePx"),
                s.n("spacingAfterPx"),
                &s["shading"],
            )
        } else {
            vec![para(opts)]
        }
    }

    fn list(&mut self, n: &V) -> Vec<V> {
        let mut instances = [None; 9];
        let mut out = Vec::new();
        for entry in n.a("items") {
            let item = if entry.is_array() {
                &json!({"runs":entry})
            } else {
                entry
            };
            let mut opts = self.options(&item["style"]);
            let left = self.tw(item.or("indentLeftPx", n.or("indentLeftPx", 22.)));
            opts["indent"] = json!({"left":left});
            if n.b("rtl") {
                opts["bidirectional"] = json!(true);
            }
            if self.layout.force {
                opts["keepNext"] = json!(true);
            }
            let level = item.n("level").clamp(0., 8.) as usize;
            instances[level + 1..].fill(None);
            let ordered = item["ordered"].as_bool().unwrap_or(n.b("ordered"));
            let ref_name = reference(item.s("markerType"), ordered);
            let numbered = ref_name.starts_with("h2d-ol");
            if numbered && instances[level].is_none() {
                instances[level] = Some(self.list_id);
                self.list_id += 1;
            }
            if !item.b("continuation") {
                opts["indent"]["hanging"] =
                    json!(self.tw((item["runs"][0].or("sizePx", 14.) * 0.8).clamp(10., 16.)));
                opts["numbering"] = json!({
                    "reference": ref_name,
                    "level": if numbered{0}else{level},
                    "instance": if numbered{instances[level]}else{None},
                });
            }
            opts["children"] = V::Array(self.runs(item, true));
            out.push(para(opts));
        }
        out
    }
    fn render_image(&self, n: &V) -> Vec<V> {
        if !self.has_image(n) {
            let text = n
                .val("fallbackText")
                .or_else(|| n.val("href"))
                .and_then(V::as_str)
                .unwrap_or("Unavailable embedded content");
            let r = run(json!({
                "text": text,
                "color": if n.b("href"){"0563C1"}else{"666666"},
                "underline": n.b("href").then(||json!({})),
                "noProof": true,
            }));
            return vec![para(json!({"children":[hyperlink(r,n)]}))];
        }
        let left = n.n("bleedLeftPx");
        let right = n.n("bleedRightPx");
        let max = ((self.layout.width + self.tw(left + right)) / 15.).floor();
        let page = n.b("pageComposition");
        let mut scale = self.scale().min(max / n.n("width"));
        if page {
            scale = scale.min((self.height() / 15. - 45.).max(0.01) / n.n("height"));
        }
        let w = round(n.n("width") * scale).max(1.);
        let h = round(n.n("height") * scale).max(1.);
        let align = if page || n["align"] == "center" {
            Some("center")
        } else {
            (n["align"] == "right").then_some("right")
        };
        let p = para(
            json!({"children":[hyperlink(image(n,w,h,V::Null),n)],"keepNext":yes(!self.layout.suppress&&!page&&w>=self.layout.width/15.*0.85&&h<=220.),"alignment":align,
        "indent":(left!=0.||right!=0.).then(||json!({"left":-self.tw(left),"right":-self.tw(right)})),
        "spacing":{"before":0,"after":0,"line":h*15.,"lineRule":"atLeast"},
        "border":n.b("topEdgeFill").then(||json!({"top":{"style":"single","size":48,"color":n["topEdgeFill"],"space":0}}))}),
        );
        let gap = |k| if !page && n.n(k) > 2. { n.n(k) } else { 0. };
        self.surround(p, gap("spacingBeforePx"), gap("spacingAfterPx"), &V::Null)
    }
    fn float(&mut self, n: &V) {
        if !self.has_image(n)
            || n.b("inParent") && n.n("yPx") + n.n("height") > n.or("pageHpx", 1123.)
        {
            return;
        }
        let sx = if n.b("pageWpx") {
            self.page.n("contentDxa") / 15. / n.n("pageWpx")
        } else {
            1.
        };
        let sy = if n.b("pageHpx") {
            (self.page.n("pageHeightDxa") - 2268.) / 15. / n.n("pageHpx")
        } else {
            1.
        };
        let vertical = if n.b("atPageBottom") {
            json!({"relative":"page","align":"bottom"})
        } else {
            json!({"relative":"margin","offset":round(n.n("yPx")*sy.min(1.)*9525.)})
        };
        self.floats.push(image(
            n,
            n.n("width") * sx,
            n.n("height") * sx,
            json!({
                "horizontalPosition": {"relative": "margin", "offset": round(n.n("xPx")*sx*9525.)},
                "verticalPosition": vertical,
                "behindDocument": n.b("behindText"),
                "wrap": {"type": 0},
            }),
        ));
    }
}
