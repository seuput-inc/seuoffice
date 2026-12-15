//! Estimate paint and foreground colors from an opaque PDFium render.
use super::*;

const MAX_PIXELS: usize = 16 * 1024 * 1024;
const MAX_SAMPLED_PIXELS: usize = 128 * 1024 * 1024;
// Bound histogram work independently of pixel area, even for clipped regions.
const MAX_SAMPLES: usize = 16_384;
const MAX_BACKGROUNDS: usize = 65_536;
// Keep the expanded ring and projected coordinates within exact integer
// range for f64, even at the largest permitted scale.
const MAX_POINTS: f64 = 1e9;
const MIN_INK_CONTRAST: f64 = 80.;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Render {
    width: usize,
    height: usize,
    scale: f64,
    height_pt: f64,
    samples: Vec<Sample>,
}

fn brightness([r, g, b]: Color) -> f64 {
    f64::from(r) * 0.299 + f64::from(g) * 0.587 + f64::from(b) * 0.114
}
fn readable(ink: Color, background: Color) -> Color {
    let l = brightness(background);
    if (brightness(ink) - l).abs() >= MIN_INK_CONTRAST {
        ink
    } else if l > 128. {
        [0; 3]
    } else {
        [255; 3]
    }
}

#[derive(Clone, Copy)]
struct PixelRect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}
impl PixelRect {
    fn count(self) -> usize {
        self.x1.saturating_sub(self.x0) * self.y1.saturating_sub(self.y0)
    }
}

fn valid_rect(r: &Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1]
        .into_iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_POINTS)
}

impl Render {
    fn validate(&self, byte_len: usize) -> Result<(), String> {
        let count = self.width.saturating_mul(self.height);
        if count == 0
            || count > MAX_PIXELS
            || count * 4 != byte_len
            || !self.scale.is_finite()
            || !(1e-6..=1e6).contains(&self.scale)
            || !self.height_pt.is_finite()
            || self.height_pt <= 0.
            || self.height_pt > MAX_POINTS
        {
            return Err("invalid PDFium render dimensions".into());
        }
        if self.samples.len() > MAX_SAMPLES {
            return Err("writeback sample limit exceeded".into());
        }
        let mut remaining = MAX_BACKGROUNDS;
        for sample in &self.samples {
            remaining = remaining
                .checked_sub(sample.backgrounds.len())
                .ok_or("writeback background limit exceeded")?;
            if !valid_rect(&sample.ink) || !sample.backgrounds.iter().all(valid_rect) {
                return Err("invalid writeback sample coordinates".into());
            }
        }
        Ok(())
    }

    fn pixels(&self, r: Rect) -> PixelRect {
        PixelRect {
            x0: ((r.x0 * self.scale).floor() as usize).min(self.width),
            y0: (((self.height_pt - r.y1) * self.scale).floor() as usize).min(self.height),
            x1: ((r.x1 * self.scale).ceil() as usize).min(self.width),
            y1: (((self.height_pt - r.y0) * self.scale).ceil() as usize).min(self.height),
        }
    }
    fn ring(&self, r: Rect) -> PixelRect {
        self.pixels(r.expand((2. / self.scale).max((r.y1 - r.y0) * 0.2)))
    }
    // The upper median per channel over a ring. Sample long rows sparsely.
    fn background(&self, raw: &[u8], r: Rect) -> Color {
        let outer = self.ring(r);
        if outer.count() == 0 {
            return [255; 3];
        }
        let inner = self.pixels(r);
        let step = (outer
            .x1
            .saturating_sub(outer.x0)
            .max(outer.y1.saturating_sub(outer.y0))
            / 200)
            .max(1);
        let mut channels = [[0u32; 256]; 3];
        let mut count = 0;
        for y in outer.y0..outer.y1 {
            let middle = y >= inner.y0 && y < inner.y1;
            for x in (outer.x0..outer.x1).step_by(if middle { 1 } else { step }) {
                if middle && x >= inner.x0 && x < inner.x1 {
                    continue;
                }
                for (hist, value) in channels.iter_mut().zip(pixel(raw, y * self.width + x)) {
                    if let Some(n) = hist.get_mut(value as usize) {
                        *n += 1
                    }
                }
                count += 1;
            }
        }
        channels.map(|hist| {
            let mut sum = 0;
            for (c, n) in hist.into_iter().enumerate() {
                sum += n;
                if sum > count / 2 {
                    return c as u8;
                }
            }
            255
        })
    }
    // Median of the darkest tenth. Pixel order breaks luminance ties like
    // the stable JS sort, while selection keeps the cost linear in the crop.
    fn ink(&self, raw: &[u8], r: Rect) -> Color {
        let area = self.pixels(r);
        if area.count() == 0 {
            return [0; 3];
        }
        let mut order = Vec::with_capacity(area.count());
        for y in area.y0..area.y1 {
            order.extend((area.x0..area.x1).map(|x| (y * self.width + x) as u32));
        }
        let at = order.len() / 20;
        let (_, index, _) = order.select_nth_unstable_by(at, |&a, &b| {
            brightness(pixel(raw, a as usize))
                .total_cmp(&brightness(pixel(raw, b as usize)))
                .then_with(|| a.cmp(&b))
        });
        pixel(raw, *index as usize)
    }
}

fn pixel(raw: &[u8], i: usize) -> Color {
    raw.get(4 * i..)
        .and_then(|p| p.first_chunk())
        .copied()
        .unwrap_or_default()
}

pub(super) fn sample(raw: &[u8], metadata: &str) -> Result<Vec<u8>, String> {
    let render: Render = serde_json::from_str(metadata).map_err(|e| e.to_string())?;
    render.validate(raw.len())?;
    let mut budget = MAX_SAMPLED_PIXELS;
    let mut out = Vec::new();
    for sample in &render.samples {
        let ink = render.pixels(sample.ink);
        for area in sample
            .backgrounds
            .iter()
            .map(|r| render.ring(*r))
            .chain([ink])
        {
            budget = budget
                .checked_sub(area.count())
                .ok_or("writeback sample limit exceeded")?;
        }
        let colors: Vec<_> = sample
            .backgrounds
            .iter()
            .map(|r| render.background(raw, *r))
            .collect();
        let background = colors.first().ok_or("empty writeback sample")?;
        out.push((readable(render.ink(raw, sample.ink), *background), colors));
    }
    crate::checked_output(serde_json::to_vec(&out).map_err(|e| e.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn render_data() -> Value {
        let r = json!({"x0":-10,"y0":-10,"x1":-10,"y1":-10});
        json!({"width":1,"height":1,"heightPt":1,"scale":1,
            "samples":[{"ink":r,"backgrounds":[r],"required":true}]})
    }

    #[test]
    fn non_finite_values_are_rejected_before_pixel_math() -> Result<(), String> {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut render: Render = decode(&render_data())?;
            render.scale = value;
            assert!(render.validate(4).is_err());
            render.scale = 1.;
            render.height_pt = value;
            assert!(render.validate(4).is_err());
            assert!(!valid_rect(&Rect {
                x0: value,
                ..Rect::default()
            }));
        }
        Ok(())
    }

    #[test]
    fn invalid_scale_and_page_geometry_are_rejected() {
        for (field, value) in [
            ("scale", 1e-310),
            ("scale", 1e308),
            ("heightPt", -1.),
            ("heightPt", 1e308),
        ] {
            let mut data = render_data();
            data[field] = json!(value);
            assert!(
                sample(&[0; 4], &data.to_string()).is_err(),
                "{field} = {value}"
            );
        }
    }

    #[test]
    fn extreme_coordinates_are_rejected_before_projection() {
        for key in ["x0", "x1", "y0", "y1"] {
            let mut data = render_data();
            data["scale"] = json!(4);
            data["samples"][0]["ink"][key] = json!(1e308);
            assert!(sample(&[0; 4], &data.to_string()).is_err());
            let mut data = render_data();
            data["samples"][0]["backgrounds"][0][key] = json!(-1e308);
            assert!(sample(&[0; 4], &data.to_string()).is_err());
        }
    }

    #[test]
    fn zero_area_samples_have_a_count_limit() {
        let mut data = render_data();
        let entry = data["samples"][0].clone();
        data["samples"] = Value::Array(vec![entry; MAX_SAMPLES + 1]);
        assert!(sample(&[0; 4], &data.to_string()).is_err());
    }

    #[test]
    fn zero_area_backgrounds_are_limited_across_samples() {
        let mut data = render_data();
        let mut entry = data["samples"][0].clone();
        let rect = entry["backgrounds"][0].clone();
        entry["backgrounds"] = Value::Array(vec![rect; MAX_BACKGROUNDS / 2 + 1]);
        data["samples"] = Value::Array(vec![entry; 2]);
        assert!(sample(&[0; 4], &data.to_string()).is_err());
    }

    #[test]
    fn sampled_ink_and_contrast() -> Result<(), String> {
        let r = json!({"x0":1,"x1":2,"y0":1,"y1":2});
        let data = json!({"width":3,"height":3,"heightPt":3,"scale":1,
            "samples":[{"ink":r,"backgrounds":[r],"required":true}]})
        .to_string();
        let mut bytes = [255; 36];
        if let Some(pixel) = bytes.get_mut(16..19) {
            pixel.copy_from_slice(&[20, 10, 50]);
        }
        let result: Value =
            serde_json::from_slice(&sample(&bytes, &data)?).map_err(|e| e.to_string())?;
        assert_eq!(result, json!([[[20, 10, 50], [[255, 255, 255]]]]));
        assert_eq!(readable([1; 3], [3; 3]), [255; 3]);
        assert!(sample(&[], &data).is_err());
        Ok(())
    }
}
