//! OfficeArt records and shape anchors. Rectangles use twips until emitted.
use crate::{Doc, images::Picture, u16_at, u32_at};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};
type Props = HashMap<u16, u32>;
type Rect = [i64; 4];
pub const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";

#[derive(Clone, Copy)]
struct Record<'a> {
    kind: u16,
    instance: u16,
    data: &'a [u8],
    whole: &'a [u8],
}
fn records(mut b: &[u8]) -> impl Iterator<Item = Record<'_>> {
    std::iter::from_fn(move || {
        let instance = u16_at(b, 0)? >> 4;
        let kind = u16_at(b, 2)?;
        let n = (u32_at(b, 4)? as usize).min(b.len() - 8);
        let (whole, tail) = b.split_at(8 + n);
        b = tail;
        Some(Record {
            instance,
            kind,
            data: &whole[8..],
            whole,
        })
    })
}
pub fn blip(bytes: &[u8], warnings: &mut Vec<String>) -> Option<(Vec<u8>, &'static str)> {
    let rec = records(bytes).next()?;
    let ext = match rec.kind {
        0xf01a => "emf",
        0xf01b => "wmf",
        0xf01c => {
            warnings.push("a picture uses an unsupported format (PICT) and was omitted".into());
            return None;
        }
        0xf01d | 0xf02a => "jpeg",
        0xf01e => "png",
        0xf01f => "bmp",
        0xf029 => "tiff",
        _ => return None,
    };
    let uid = if matches!(
        rec.instance,
        0x3d5 | 0x217 | 0x46b | 0x6e3 | 0x6e1 | 0x7a9 | 0x6e5
    ) {
        32
    } else {
        16
    };
    let data = rec.data.get(uid..)?;
    let payload = if rec.kind <= 0xf01b {
        let size = u32_at(data, 28)? as usize;
        let raw = data.get(34..)?;
        let raw = &raw[..size.min(raw.len())];
        if data[32] == 0 {
            const LIMIT: u64 = 64 << 20;
            let mut out = vec![];
            if flate2::read::ZlibDecoder::new(raw)
                .take(LIMIT + 1)
                .read_to_end(&mut out)
                .is_err()
            {
                warnings.push(
                    "a compressed metafile picture could not be decompressed and was omitted"
                        .into(),
                );
                return None;
            }
            if out.len() as u64 > LIMIT {
                warnings.push(
                    "a compressed metafile picture expands past the import limit and was omitted"
                        .into(),
                );
                return None;
            }
            out
        } else {
            raw.to_vec()
        }
    } else {
        if u32_at(bytes, 4)? as usize > rec.data.len() {
            if ext != "jpeg" {
                warnings.push("a picture record is truncated and was omitted".into());
                return None;
            }
            warnings.push("a JPEG picture is truncated; the available data was kept".into());
        }
        let data = data.get(1..)?;
        if ext == "bmp" {
            if data.len() < 40 {
                return None;
            }
            let mut out = vec![0; 14];
            out[..2].copy_from_slice(b"BM");
            out[2..6].copy_from_slice(&((data.len() + 14) as u32).to_le_bytes());
            let h = u32_at(data, 0)?;
            let bits = u16_at(data, 14)?;
            let colors = u32_at(data, 32)?;
            let mut offset = 14u64 + h as u64;
            if bits <= 8 {
                offset += 4 * if colors == 0 {
                    1 << bits
                } else {
                    colors as u64
                }
            }
            if h == 40 && u32_at(data, 16) == Some(3) {
                offset += 12
            }
            out[10..14].copy_from_slice(&(offset as u32).to_le_bytes());
            out.extend_from_slice(data);
            out
        } else {
            data.to_vec()
        }
    };
    (!payload.is_empty()).then_some((payload, ext))
}
pub fn inline_crop(b: &[u8]) -> Option<[i64; 4]> {
    let i = b
        .windows(8)
        .take(505)
        .position(|w| w[0] & 15 == 15 && u16_at(w, 2) == Some(0xf004))?;
    crop(&shape(records(&b[i..]).next()?).props)
}
fn crop(p: &Props) -> Option<[i64; 4]> {
    let c = [258, 256, 259, 257].map(|k| {
        let n = p.get(&k).copied().unwrap_or(0) as i32 as i64;
        if n.abs() >= 65536 {
            0
        } else {
            (n * 100000 + 32768).div_euclid(65536)
        }
    });
    (c != [0; 4] && c[0] + c[2] < 100000 && c[1] + c[3] < 100000).then_some(c)
}

#[derive(Default)]
struct Shape {
    id: u32,
    flags: u32,
    kind: u16,
    props: Props,
    bounds: Rect,
    anchor: Rect,
    children: Vec<Shape>,
}
fn rect(b: &[u8]) -> Rect {
    [0, 4, 8, 12].map(|i| u32_at(b, i).unwrap_or_default() as i32 as i64)
}
fn shape(rec: Record) -> Shape {
    let mut s = Shape::default();
    for r in records(rec.data) {
        match r.kind {
            0xf00a => {
                s.kind = r.instance;
                s.id = u32_at(r.data, 0).unwrap_or_default();
                s.flags = u32_at(r.data, 4).unwrap_or_default();
            }
            0xf009 => s.bounds = rect(r.data),
            0xf00f => s.anchor = rect(r.data),
            0xf00b | 0xf121 | 0xf122 => {
                for p in r.data.as_chunks::<6>().0.iter().take(r.instance as usize) {
                    s.props
                        .insert(u16_at(p, 0).unwrap() & 0x3fff, u32_at(p, 2).unwrap());
                }
            }
            _ => (),
        }
    }
    s
}
fn group(data: &[u8], depth: usize) -> Vec<Shape> {
    let mut out = vec![];
    if depth > 24 {
        return out;
    }
    for r in records(data) {
        match r.kind {
            0xf004 => out.push(shape(r)),
            0xf003 => {
                let mut shapes = group(r.data, depth + 1).into_iter();
                if let Some(mut parent) = shapes.next() {
                    parent.children = shapes.collect();
                    out.push(parent);
                }
            }
            _ => (),
        }
    }
    out
}
fn index<'a>(shapes: &'a [Shape], map: &mut HashMap<u32, &'a Shape>) {
    for s in shapes {
        map.insert(s.id, s);
        index(&s.children, map)
    }
}
fn leaves<'a>(s: &'a Shape, outer: Rect, out: &mut Vec<(&'a Shape, Rect)>) {
    if s.flags & 8 != 0 {
        return;
    }
    if s.flags & 1 == 0 {
        out.push((s, outer));
        return;
    }
    let b = s.bounds;
    if b[2] <= b[0] || b[3] <= b[1] {
        return;
    }
    for child in &s.children {
        let bounds = [0, 1, 2, 3].map(|i| {
            let j = i % 2;
            let ratio = (outer[j + 2] - outer[j]) as f64 / (b[j + 2] - b[j]) as f64;
            (outer[j] as f64 + (child.anchor[i] - b[j]) as f64 * ratio + 0.5)
                .floor()
                .clamp(i32::MIN as f64, i32::MAX as f64) as i64
        });
        leaves(child, bounds, out);
    }
}
pub struct Drawing {
    pub cp: usize,
    flags: u16,
    rect: Rect,
    pub image: Option<Picture>,
    pub story: Option<(usize, usize)>,
    props: Props,
    kind: u16,
}
pub fn parse(doc: &Doc, warnings: &mut Vec<String>) -> crate::Result<Vec<Drawing>> {
    let mut budget = crate::MEDIA_BUDGET;
    let mut out = vec![];
    let b = doc.part(50).unwrap_or_default();
    let Some(root) = records(b).next().filter(|r| r.kind == 0xf000) else {
        return Ok(out);
    };
    let mut store = vec![];
    for r in records(root.data).filter(|r| r.kind == 0xf001) {
        for item in records(r.data) {
            let data = item.data;
            let media = if item.kind == 0xf007 {
                data.get(36 + data.get(33).copied().unwrap_or(0) as usize..)
                    .filter(|p| p.len() >= 8)
                    .or_else(|| doc.word.get(u32_at(data, 28)? as usize..))
                    .unwrap_or_default()
            } else {
                item.whole
            };
            store.push(media);
        }
    }
    let mut rest = &b[root.whole.len()..];
    let mut claimed = HashSet::new();
    let mut skipped = false;
    while let Some((&label, tail)) = rest.split_first() {
        let Some(dg) = records(tail).next().filter(|r| r.kind == 0xf002) else {
            break;
        };
        rest = &tail[dg.whole.len()..];
        if label > 1 {
            continue;
        }
        let label = label as usize;
        let shapes = group(dg.data, 0);
        let mut map = HashMap::new();
        index(&shapes, &mut map);
        let spa = doc.part(40 + label).unwrap_or_default();
        if spa.len() % 30 != 4 || spa.len() / 30 > 65536 {
            continue;
        }
        let boxes = doc.part(56 + 2 * label).unwrap_or_default();
        let box_base = [3, 4, 5, 7, 8, 9]
            .into_iter()
            .take(5 + label)
            .fold(0usize, |a, i| a.saturating_add(doc.ccp[i]));
        let mut stories = HashMap::new();
        if boxes.len() % 26 == 4 && box_base.saturating_add(doc.ccp[9 + label]) <= doc.raw.len() {
            for (i, entry) in boxes[4 * (boxes.len() / 26 + 1)..]
                .as_chunks::<22>()
                .0
                .iter()
                .enumerate()
            {
                if u16_at(entry, 8) != Some(0) {
                    continue;
                }
                let id = u32_at(entry, 14).unwrap();
                let at =
                    |j| box_base + (u32_at(boxes, j * 4).unwrap() as usize).min(doc.ccp[9 + label]);
                let (a, mut z) = (at(i), at(i + 1));
                if id == 0 || z <= a {
                    continue;
                }
                if doc.raw[z - 1] == 13 {
                    z -= 1
                }
                stories.insert(id, (i, a, z, id));
            }
        }
        for (i, anchor) in spa[4 * (spa.len() / 30 + 1)..]
            .as_chunks::<26>()
            .0
            .iter()
            .enumerate()
        {
            let Some(s) = map.get(&u32_at(anchor, 0).unwrap()) else {
                continue;
            };
            let cp = (u32_at(spa, i * 4).unwrap() as usize).saturating_add(if label == 1 {
                doc.ccp[3].saturating_add(doc.ccp[4])
            } else {
                0
            });
            let flags = u16_at(anchor, 20).unwrap();
            let mut found = vec![];
            leaves(s, rect(&anchor[4..]), &mut found);
            for (s, r) in found {
                if r[2] <= r[0] || r[3] <= r[1] {
                    continue;
                }
                let story = stories.get(&s.id).or_else(|| {
                    let id = (s.props.get(&128)? >> 16).checked_sub(1)? as usize;
                    stories.values().find(|(i, _, _, _)| *i == id)
                });
                let mut item = Drawing {
                    cp,
                    flags,
                    rect: r,
                    image: None,
                    story: None,
                    props: s.props.clone(),
                    kind: s.kind,
                };
                if let Some(&id) = s.props.get(&260).filter(|&&v| v > 0) {
                    if let Some(&(i, _, _, _)) = story {
                        claimed.insert((label, i));
                    }
                    let Some(media) = store.get(id as usize - 1).filter(|m| !m.is_empty()) else {
                        warnings.push(
                            "a floating picture references a missing image and was omitted".into(),
                        );
                        continue;
                    };
                    let Some((bytes, ext)) = blip(media, warnings) else {
                        continue;
                    };
                    budget = budget.checked_sub(bytes.len()).ok_or("limits_exceeded")?;
                    item.image = Some(Picture {
                        bytes,
                        ext,
                        cx: (r[2] - r[0]) * 635,
                        cy: (r[3] - r[1]) * 635,
                        crop: crop(&s.props).unwrap_or_default(),
                    });
                } else if let Some(&(i, a, z, owner)) = story {
                    item.story = Some(
                        if (s.id != owner && map.contains_key(&owner))
                            || !claimed.insert((label, i))
                        {
                            warnings.push("a linked text box continues another box; its text stays in the first box".into());
                            (a, a)
                        } else {
                            (a, z)
                        },
                    );
                } else {
                    skipped = true;
                    continue;
                }
                if out.len() >= 65536 {
                    return Err("limits_exceeded");
                }
                out.push(item);
            }
        }
        if stories
            .values()
            .any(|(i, _, _, _)| !claimed.contains(&(label, *i)))
        {
            warnings.push("a text box story has no shape anchor; its text is omitted".into());
        }
    }
    if skipped {
        warnings
            .push("floating shapes other than pictures and text boxes are not converted".into());
    }
    Ok(out)
}
impl Drawing {
    pub fn xml(&self, id: usize, graphic: String, header: bool) -> String {
        let [x, y, r, b] = self.rect.map(|v| v * 635);
        let (cx, cy) = (r - x, b - y);
        let flags = self.flags;
        let h = ["margin", "page", "column", "column"][(flags >> 1 & 3) as usize];
        let v = match flags >> 3 & 3 {
            0 => "margin",
            1 => "page",
            _ if header => "page",
            _ => "paragraph",
        };
        let wrap = match flags >> 5 & 15 {
            _ if header => "<wp:wrapNone/>",
            1 => "<wp:wrapTopAndBottom/>",
            3 => "<wp:wrapNone/>",
            _ => r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        };
        let z = 251658240 + id;
        let behind = u8::from(flags & 0x4000 != 0);
        format!(
            r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{z}" behindDoc="{behind}" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="{h}"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="{v}"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}{graphic}</wp:anchor></w:drawing></w:r>"#
        )
    }
    pub fn textbox(&self, id: usize, content: String) -> String {
        let [x, y, r, b] = self.rect.map(|v| v * 635);
        let (cx, cy) = (r - x, b - y);
        let get = |k, d| self.props.get(&k).copied().unwrap_or(d);
        let flag = |k, mask: u32, d: bool| {
            let v = get(k, 0);
            if v & (mask << 16) == 0 {
                d
            } else {
                v & mask != 0
            }
        };
        let color = |k, d| {
            let v = get(k, d);
            crate::format::rgb(&if v & 0x19000000 != 0 { d } else { v }.to_le_bytes())
        };
        let geometry = match self.kind {
            2 => "roundRect",
            3 => "ellipse",
            _ => "rect",
        };
        let fill = if flag(447, 16u32, true) {
            format!(
                r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#,
                color(385, 0xffffff)
            )
        } else {
            "<a:noFill/>".into()
        };
        let line = if flag(511, 8, true) {
            format!(
                r#"<a:ln w="{}"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:ln>"#,
                get(459, 9525),
                color(448, 0)
            )
        } else {
            "<a:ln><a:noFill/></a:ln>".into()
        };
        let [l, t, r, b] = [129, 130, 131, 132].map(|k| {
            let d = if k % 2 == 1 { 91440 } else { 45720 };
            let v = get(k, d);
            if v > i32::MAX as u32 { d } else { v }
        });
        let vert = match get(136, 0) {
            2 => "vert270",
            1 | 3 | 5 => "vert",
            _ => "horz",
        };
        let anchor = ["t", "ctr", "b"][(get(135, 0) % 3) as usize];
        let fit = if flag(191, 2, false) {
            "<a:spAutoFit/>"
        } else {
            "<a:noAutofit/>"
        };
        format!(
            r#"<wp:docPr id="{id}" name="Text Box {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="{WPS}"><wps:wsp><wps:cNvPr id="{id}" name="Text Box {id}"/><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="{geometry}"><a:avLst/></a:prstGeom>{fill}{line}</wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr rot="0" vert="{vert}" wrap="square" lIns="{l}" tIns="{t}" rIns="{r}" bIns="{b}" anchor="{anchor}" anchorCtr="0" upright="1">{fit}</wps:bodyPr></wps:wsp></a:graphicData></a:graphic>"#
        )
    }
}
