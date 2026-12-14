use super::*;
use tables::*;

fn short(p: &V, max: usize) -> bool {
    p.a("runs")
        .iter()
        .map(|r| r.s("text").encode_utf16().count())
        .sum::<usize>()
        <= max
}
fn inline(parts: &[V], separator: &str) -> V {
    let mut style = parts
        .iter()
        .map(|p| &p["style"])
        .find(|s| s.as_object().is_some_and(|o| !o.is_empty()))
        .cloned()
        .unwrap_or_else(|| json!({}));
    if let Some(map) = style.as_object_mut() {
        for k in ["shading", "colorBar", "exactLineHeightPx"] {
            map.remove(k);
        }
    }
    let mut runs = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            runs.push(json!({"text":separator}));
        }
        runs.extend_from_slice(p.a("runs"));
    }
    json!({"type":"para","style":style,"runs":runs})
}
fn as_para(c: &V) -> Option<V> {
    let kids = c.a("children");
    let first = kids.first()?;
    if first["type"] == "formfield"
        && (matches!(first.s("controlType"), "checkbox" | "radio")
            || first["mode"] == "box"
                && first.or("width", 99.) <= 20.
                && first.or("height", 99.) <= 20.)
    {
        let mut runs =
            vec![json!({"text":"","contentControl":"checkbox","checked":first["checked"]})];
        if kids.len() == 2 && kids[1]["type"] == "para" {
            runs.push(json!({"text":" "}));
            runs.extend_from_slice(kids[1].a("runs"));
            return Some(json!({"type":"para","runs":runs,"style":kids[1]["style"]}));
        }
        if kids.len() == 1 {
            return Some(json!({"type":"para","runs":runs,"style":{}}));
        }
    }
    if kids.len() != 1 {
        return None;
    }
    match first.s("type") {
        "para" => Some(first.clone()),
        "kpirow" if !first.a("cells").is_empty() => {
            let parts = first
                .a("cells")
                .iter()
                .map(as_para)
                .collect::<Option<Vec<_>>>()?;
            Some(inline(&parts, " "))
        }
        _ => None,
    }
}
fn flat(n: &V) -> Vec<V> {
    let parts: Vec<_> = n.a("cells").iter().map(as_para).collect();
    if parts.len() > 1
        && parts
            .iter()
            .all(|p| p.as_ref().is_some_and(|x| short(x, 30)))
    {
        return vec![inline(
            &parts.into_iter().flatten().collect::<Vec<_>>(),
            "  ",
        )];
    }
    let mut kids: Vec<_> = n
        .a("cells")
        .iter()
        .flat_map(|c| c.a("children"))
        .cloned()
        .collect();
    if let Some(Some(icon)) = parts.first()
        && short(icon, 4)
        && kids.get(1).is_some_and(|x| x["type"] == "para")
    {
        kids.remove(0);
        let mut runs = icon.a("runs").to_vec();
        runs.push(json!({"text":" "}));
        runs.extend_from_slice(kids[0].a("runs"));
        kids[0].set("runs", V::Array(runs));
    }
    kids
}
struct Track<'a> {
    entry: Option<&'a V>,
    width: f64,
    need: f64,
}
impl Track<'_> {
    fn gap(width: f64) -> Self {
        Self {
            entry: None,
            width,
            need: 0.,
        }
    }
}
fn fit(tracks: &mut [Track<'_>], width: f64, explicit: bool) {
    let sum = tracks.iter().map(|t| t.width).sum::<f64>().max(1.);
    let content = tracks
        .iter()
        .filter(|t| t.entry.is_some())
        .map(|t| t.width)
        .sum::<f64>();
    for t in tracks.iter_mut() {
        if !explicit {
            t.width = round(t.width / sum * width);
        } else if sum > width {
            if content <= width && sum > content {
                if t.entry.is_none() {
                    t.width = round(t.width * ((width - content) / (sum - content))).max(0.);
                }
            } else {
                t.width = round(t.width * (width / sum)).max(40.);
            }
        }
    }
    for i in 0..tracks.len() {
        let mut deficit = tracks[i].need - tracks[i].width;
        if deficit <= 0. {
            continue;
        }
        for t in tracks.iter_mut().filter(|t| t.entry.is_none()) {
            let take = deficit.min((t.width - 60.).max(0.));
            t.width -= take;
            deficit -= take;
        }
        deficit -= (width - tracks.iter().map(|t| t.width).sum::<f64>()).clamp(0., deficit);
        if deficit > 0.
            && let Some((_, donor)) = tracks
                .iter_mut()
                .enumerate()
                .rev()
                .filter(|(j, t)| *j != i && t.entry.is_some())
                .max_by(|(_, a), (_, b)| a.width.total_cmp(&b.width))
        {
            let take = deficit.min((donor.width - donor.need.max(600.)).max(0.));
            donor.width -= take;
            deficit -= take;
        }
        tracks[i].width = tracks[i].need - deficit;
    }
}

impl Generator<'_> {
    pub(super) fn kpi(&mut self, n: &V, depth: usize) -> Vec<V> {
        if depth >= 3 {
            return self.render(&flat(n), depth);
        }
        let explicit = n.b("explicitGaps") || n.b("separateCells");
        let mut tracks = Vec::new();
        let leading = n["outerGapWidths"][0].as_f64().unwrap_or(0.);
        if explicit && leading >= 2. {
            tracks.push(Track::gap(self.tw(leading)));
        }
        for (i, c) in n.a("cells").iter().enumerate() {
            let children = c.a("children");
            let max = children
                .iter()
                .map(|x| x["style"].n("oneLineWidthPx"))
                .fold(0., f64::max);
            let text: String = children
                .iter()
                .flat_map(|x| x.a("runs"))
                .map(|r| r.s("text"))
                .collect();
            let allowance = if (1..=5).contains(&text.trim().encode_utf16().count()) {
                420.
            } else {
                260.
            };
            let need = if max > 0. {
                self.tw(round(max * 1.1)) + allowance
            } else {
                0.
            };
            let mut width = if explicit {
                self.tw(n["itemWidths"][i].as_f64().unwrap_or_default())
            } else {
                n["colWidths"][i]
                    .as_f64()
                    .filter(|w| *w != 0.)
                    .unwrap_or(1.)
            };
            if explicit
                && i + 1 == n.a("cells").len()
                && c["children"][0]["style"]["align"] == "right"
                && tracks.last().is_some_and(|t| t.entry.is_none())
                && let Some(t) = tracks.pop()
            {
                width += t.width;
            }
            tracks.push(Track {
                entry: Some(c),
                width,
                need,
            });
            let gap = n["gapWidths"][i].as_f64().unwrap_or(0.);
            if explicit && i + 1 < n.a("cells").len() && gap >= 2. {
                tracks.push(Track::gap(self.tw(gap)));
            }
        }
        fit(&mut tracks, self.layout.width, explicit);
        let mut cells = Vec::new();
        for (i, t) in tracks.iter().enumerate() {
            let mut borders = frame(&none());
            if i == 0 && n.b("rowBorderLeft") {
                borders["left"] = self.border(&n["rowBorderLeft"], false);
            }
            let (mut opts, kids) = if let Some(c) = t.entry {
                let kids = c.a("children");
                let card = kids.first().filter(|x| {
                    kids.len() == 1
                        && x["type"] == "card"
                        && !x.b("widthPx")
                        && !x.b("borderLeft")
                        && !x.b("borderRight")
                        && !x.b("borderTop")
                        && !c.b("shading")
                });
                let entry = card.unwrap_or(c);
                if let Some(b) = entry.val("border").or_else(|| c.val("border")) {
                    borders = frame(&self.border(b, false));
                }
                if c.b("borderTop") {
                    borders["top"] = self.border(&c["borderTop"], false);
                }
                let margin = if card.is_some() {
                    self.margins(&entry["padPx"])
                } else {
                    let h = if n.b("compact") || n.b("explicitGaps") {
                        20
                    } else {
                        140
                    };
                    json!({
                        "top": self.tw(n["padPx"].n("top")),
                        "bottom": self.tw(n["padPx"].n("bottom")),
                        "left": h,
                        "right": h,
                    })
                };
                let width = if card.is_some() {
                    t.width - margin.n("left") - margin.n("right")
                } else {
                    t.width
                };
                let mut copy = entry.clone();
                if card.is_some() {
                    carry(&mut copy, c.a("bookmarks"));
                }
                let children = self.contents(&copy, depth, width, self.layout.force);
                (
                    json!({
                        "shading": shade(&entry["shading"]),
                        "verticalAlign": (n["vAlign"]=="center"||c["vAlign"]=="center").then_some("center"),
                        "margins": margin,
                    }),
                    children,
                )
            } else {
                (
                    json!({"shading":shade(&n["gapShading"]),"margins":frame(&json!(0))}),
                    vec![para(json!({}))],
                )
            };
            if n.b("rowBorder") {
                let frame = self.border(&n["rowBorder"], true);
                borders["top"] = frame.clone();
                borders["bottom"] = frame.clone();
                if i == 0 {
                    borders["left"] = frame.clone();
                }
                if i + 1 == tracks.len() {
                    borders["right"] = frame;
                }
            }
            opts["width"] = dxa(t.width);
            opts["borders"] = borders;
            cells.push(cell(opts, kids));
        }
        let cols: Vec<_> = tracks.iter().map(|t| t.width).collect();
        let height = if n.b("heightPx") {
            json!({"rule":"atLeast","value":self.tw(n.n("heightPx")).min(self.height()-900.).max(1.)})
        } else {
            V::Null
        };
        let table = table_node(
            vec![row(cells, true, height)],
            cols.iter().sum(),
            cols,
            true,
        );
        self.surround(
            table,
            n.n("spacingBeforePx"),
            n.num("spacingAfterPx", 8.).max(1.),
            &n["ambientShading"],
        )
    }
}
