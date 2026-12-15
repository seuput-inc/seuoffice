//! Shape paths, picture clipping and scene composition.
use super::*;
use jscompat::{math_round, number_to_string as num, to_number};

fn scale_path(d: &str, w: f64, h: f64) -> ResultNode {
    if d.len() > 1_048_576 {
        return Err("custom path exceeds 1 MiB".into());
    }
    let mut x = true;
    let mut out = String::new();
    for (i, token) in d.split(' ').enumerate() {
        if i > 0 {
            out.push(' ')
        }
        let v = to_number(token);
        if v.is_finite() {
            let dim = if x { w } else { h };
            out.push_str(&num(math_round(v * dim * 100.) / 100.));
            x = !x;
        } else {
            out.push_str(token)
        }
    }
    Ok(Value::String(out))
}

fn metafile(url: &str) -> bool {
    if let Some(mime) = url.strip_prefix("data:image/") {
        return mime
            .strip_prefix("x-")
            .unwrap_or(mime)
            .split_once([';', ','])
            .is_some_and(|(m, _)| matches!(m, "emf" | "emz" | "wmf" | "wmz"));
    }
    let prefix = url
        .get(..url.len().min(50))
        .unwrap_or_default()
        .to_ascii_lowercase();
    (prefix.starts_with("seuoffice-slide-media:")
        || prefix.starts_with("http://seuoffice-slide-media.localhost/"))
        && url.split(['?', '&']).skip(1).any(|s| {
            ["emf", "wmf", "x-emf", "x-wmf"]
                .iter()
                .any(|m| s.eq_ignore_ascii_case(&format!("mime=image%2F{m}")))
        })
}

impl Slide<'_> {
    fn geometry(&self, el: &Value, b: &Value, clip: bool) -> ResultNode {
        let mut out = json!({});
        let [w, h] = ["w", "h"].map(|k| n(&b[k]));
        let custom = &el["customGeometry"];
        if custom.is_object() {
            if clip {
                if let Some(path) = custom["path"]
                    .as_str()
                    .or_else(|| custom["fillPath"].as_str())
                    .filter(|v| !v.is_empty())
                {
                    return Ok(json!({"pathData":scale_path(path,w,h)?}));
                }
            } else {
                for key in ["path", "fillPath", "strokePath"] {
                    if let Some(d) = custom[key].as_str().filter(|d| !d.is_empty()) {
                        out[format!("{key}Data")] = scale_path(d, w, h)?
                    }
                }
                return Ok(out);
            }
        }
        let p = &el["presetGeometry"];
        let preset = text(p);
        if matches!(preset, "" | "rect") {
            return Ok(out);
        }
        let adjust = &el["adjust"];
        let args = [
            p.clone(),
            json!(w),
            json!(h),
            adjust.clone(),
            self.options["fusedTrig"].clone(),
        ];
        if preset == "roundRect" {
            out["cornerRadiusPx"] = json!(
                w.min(h) * adjust["adj"].as_f64().unwrap_or(16667.).clamp(0., 50000.) / 100000.
            );
        } else if call("isPillPreset", std::slice::from_ref(p), self.host)? == true {
            out["cornerRadiusPx"] = json!(w.min(h) / 2.);
        } else if clip && preset == "ellipse" {
            let (rx, ry) = (num(w / 2.), num(h / 2.));
            out["pathData"] = json!(format!(
                "M 0 {ry} A {rx} {ry} 0 1 0 {} {ry} A {rx} {ry} 0 1 0 0 {ry} Z",
                num(w)
            ));
        } else if !clip && call("isConnectorPreset", std::slice::from_ref(p), self.host)? == true {
            let points = call(
                "connectorPoints",
                &[
                    p.clone(),
                    json!(w),
                    json!(h),
                    b["flipH"].clone(),
                    b["flipV"].clone(),
                    adjust.clone(),
                ],
                self.host,
            )?;
            let mut line = json!({});
            if preset.starts_with("curvedConnector") {
                let bezier = call("connectorBezier", std::slice::from_ref(&points), self.host)?;
                if !array(&bezier).is_empty() {
                    line["bezier"] = bezier
                }
            }
            line["points"] = points;
            let stroke = &el["stroke"];
            let lw = px(stroke["width"].as_f64().unwrap_or(12700.), self.scale).max(1.);
            let dim = |v: &Value| {
                (lw * match text(v) {
                    "sm" => 2.,
                    "lg" => 5.,
                    _ => 3.,
                })
                .max(4.)
            };
            for end in ["headEnd", "tailEnd"] {
                let e = &stroke[end];
                if e.is_object() {
                    line[end] =
                        json!({"type":e["type"],"widthPx":dim(&e["w"]),"lengthPx":dim(&e["len"])})
                }
            }
            out["line"] = line;
        } else {
            let poly = call("presetPolygon", &args, self.host)?;
            if !poly.is_null() {
                out["polygonPoints"] = poly
            } else {
                let path = call("presetPath", &args, self.host)?;
                for key in ["path", "fillPath", "strokePath"] {
                    if (!clip || key == "path") && value_truthy(path.get(key)) {
                        out[format!("{key}Data")] = path[key].clone()
                    }
                }
            }
        }
        Ok(out)
    }

    fn effects(&self, node: &mut Value, el: &Value) -> Result<(), String> {
        if value_truthy(el.get("softEdge")) {
            node["softEdgePx"] = json!(px(n(&el["softEdge"]), self.scale))
        }
        for (k, f) in [
            ("stroke", "resolveStroke"),
            ("shadow", "resolveShadow"),
            ("glow", "resolveGlow"),
            ("reflection", "resolveReflection"),
        ] {
            if el[k].is_null() || (k == "stroke" && el["noGeometry"] == true) {
                continue;
            }
            set(
                node,
                k,
                call(f, &[el[k].clone(), self.vp.clone()], self.host)?,
            );
        }
        Ok(())
    }

    pub(super) fn picture(&self, el: &Value, b: &Value) -> ResultNode {
        let mut node = base(el, b, "picture");
        let url = if el["dataUrl"].is_string() {
            el["dataUrl"].clone()
        } else if value_truthy(el.get("mediaRef")) && !self.media.is_null() {
            self.host.ask("media", json!([el["mediaRef"]]))
        } else {
            Value::Null
        };
        let clip = self.geometry(el, b, true)?;
        if clip.as_object().is_some_and(|m| !m.is_empty()) {
            node["clip"] = clip
        }
        if el["scene3d"].is_object() {
            let mirror = call(
                "flatCameraMirror",
                std::slice::from_ref(&el["scene3d"]),
                self.host,
            )?;
            if mirror.is_object() {
                for key in ["flipH", "flipV"] {
                    node["box"][key] = json!(b[key] != mirror[key])
                }
                node["box"]["rotationDeg"] =
                    json!(n(&b["rotationDeg"]) + n(&mirror["rotationDeg"]));
            }
        }
        copy(
            &mut node,
            el,
            &[
                "srcRect",
                "redact",
                "name",
                "descr",
                "duotone",
                "lum",
                "clrChange",
            ],
        );
        for k in ["opacity", "biLevel"] {
            set(&mut node, k, el[k].clone())
        }
        set(&mut node, "media", el["media"]["kind"].clone());
        set(&mut node, "model3d", el["model3d"]["rot"].clone());
        if el["fill"].is_object() && el["fill"]["type"] != "none" {
            node["fill"] = self.fill(&el["fill"], &Value::Null)?
        } else if metafile(text(&url)) {
            let cc = &el["clrChange"];
            if !text(&cc["from"])
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("#ffffff"))
            {
                node["bgColor"] = json!("#FFFFFF")
            } else {
                let target = text(&cc["to"]);
                if target.len() < 9
                    || target
                        .get(7..9)
                        .and_then(|s| u8::from_str_radix(s, 16).ok())
                        .is_some_and(|a| a != 0)
                {
                    node["bgColor"] = json!(target)
                }
            }
        }
        if !text(&url).is_empty() {
            node["dataUrl"] = url
        }
        self.effects(&mut node, el)?;
        Ok(node)
    }

    pub(super) fn shape(&self, el: &Value, b: &Value, sub: bool) -> ResultNode {
        let mut node = base(el, b, text(&el["type"]));
        let fill = if sub && el["useBgFill"] == true && !self.background.is_null() {
            self.background
        } else {
            &el["fill"]
        };
        node["fill"] = self.fill(fill, &Value::Null)?;
        if el["fillOverlay"].is_object() {
            node["fillOverlay"] = self.fill(&el["fillOverlay"], &Value::Null)?
        }
        copy(
            &mut node,
            el,
            &["placeholder", "txBox", "presetGeometry", "adjust"],
        );
        if let Value::Object(geom) = self.geometry(el, b, false)? {
            for (key, value) in geom {
                node[key] = value
            }
        }
        if node["line"].is_object() {
            node["box"]["flipH"] = json!(false);
            node["box"]["flipV"] = json!(false)
        }
        if el["noGeometry"] == true {
            node["fill"] = json!({"kind":"none"})
        }
        self.effects(&mut node, el)?;
        if el["scene3d"].is_object() && node["line"].is_null() {
            self.scene(&mut node, &el["scene3d"])?
        }
        if !array(&el["text"]["paragraphs"]).is_empty() {
            node["text"] = self.layout(&el["text"], n(&b["w"]), n(&b["h"]), false, sub)?
        }
        Ok(node)
    }

    fn scene(&self, node: &mut Value, scene: &Value) -> Result<(), String> {
        let spin = call("inPlaneRotationDeg", std::slice::from_ref(scene), self.host)?;
        let depth = px(n(&scene["extrusionEmu"]), self.scale);
        let [w, h] = ["w", "h"].map(|k| n(&node["box"][k]));
        let rings = if let Some(path) = node.get("pathData").or_else(|| node.get("fillPathData")) {
            call("flattenSvgPath", std::slice::from_ref(path), self.host)?
        } else if node["polygonPoints"].is_array() {
            json!([node["polygonPoints"]])
        } else if matches!(text(&node["presetGeometry"]), "ellipse" | "circle") {
            json!([call("ellipseRing", &[json!(w), json!(h)], self.host)?])
        } else if node["cornerRadiusPx"].is_number() {
            json!([call(
                "roundRectRing",
                &[json!(w), json!(h), node["cornerRadiusPx"].clone()],
                self.host
            )?])
        } else {
            json!([[0, 0, w, 0, w, h, 0, h]])
        };
        if array(&rings).is_empty() {
            return Ok(());
        }
        let fill = &node["fill"];
        let solid = fill["kind"] == "solid";
        let stops = array(&fill["stops"]);
        let front = fill["color"]
            .as_str()
            .or_else(|| stops.get(stops.len() / 2)?.get("color")?.as_str())
            .unwrap_or("#FFFFFF");
        let stroke = &node["stroke"];
        let mut input = json!({"w":w,"h":h,"frontColor":front,"scene":scene});
        input["rings"] = rings;
        if !solid {
            input["frontUsesFill"] = json!(true)
        }
        if stroke.is_object() {
            input["strokeColor"] = stroke["color"].clone();
            input["strokeWidthPx"] = stroke["widthPx"].clone()
        }
        if let Some(spin) = spin.as_f64() {
            if depth <= 0. && fill["kind"] != "none" {
                let mut bevel = Value::Null;
                if scene["bevelTop"].is_object() {
                    input["bevelPx"] = json!(px(n(&scene["bevelTop"]["wEmu"]), self.scale));
                    bevel = call("buildBevelFaces", &[input], self.host)?;
                }
                if !bevel.is_null() {
                    node["extrusion"] = bevel
                } else if solid {
                    node["fill"]["color"] = call(
                        "bevelMaterialFaceColor",
                        &[json!(front), scene.clone()],
                        self.host,
                    )?
                }
            }
            if spin != 0. {
                node["box"]["rotationDeg"] = json!(n(&node["box"]["rotationDeg"]) + spin)
            }
        } else {
            input["sideColor"] = json!(
                scene["extrusionColor"]
                    .as_str()
                    .or_else(|| stroke["color"].as_str())
                    .unwrap_or(front)
            );
            input["depthPx"] = json!(depth);
            input["zPx"] = json!(px(n(&scene["zEmu"]), self.scale));
            set(
                node,
                "extrusion",
                call("buildExtrusion", &[input], self.host)?,
            );
        }
        Ok(())
    }
}
