//! Axis units, tick placement, and chart text wrapping.
use jscompat::{is_js_space, math_pow, math_round};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct Axis {
    pub min: f64,
    pub max: f64,
    pub ticks: Vec<f64>,
}

#[derive(Default)]
pub(super) struct Units {
    pub legacy: bool,
    pub max_intervals: Option<f64>,
    pub no_headroom: bool,
    pub major_unit: Option<f64>,
}

pub(super) fn round12(x: f64) -> f64 {
    math_round(x * 1e12) / 1e12
}

fn magnitude(x: f64) -> f64 {
    math_pow(10., libm::log10(x.max(1e-12)).floor())
}

fn unit(range: f64, legacy: bool) -> f64 {
    if legacy {
        // Horizontal, scatter and radar axes round span/8 up the 1/2/5 ladder.
        let x = range / 8.;
        let p = magnitude(x);
        let f = x / p;
        p * if f <= 1. {
            1.
        } else if f <= 2. {
            2.
        } else if f <= 5. {
            5.
        } else {
            10.
        }
    } else {
        let p = magnitude(range);
        let ratio = range / p;
        if ratio >= 5. {
            p
        } else if ratio >= 2. {
            p / 2.
        } else {
            p / 5.
        }
    }
}

/// PowerPoint leaves headroom only at automatic ends. Explicit units take
/// priority over the interval limit, except for degenerate tiny units.
pub(super) fn linear(
    raw_min: f64,
    raw_max: f64,
    auto_min: bool,
    auto_max: bool,
    opts: Units,
) -> Axis {
    let mut lo = if auto_min { raw_min.min(0.) } else { raw_min };
    let mut hi = if raw_max <= lo { lo + 1. } else { raw_max };
    let head = (hi - lo) * 0.05;
    let high = if auto_max && hi > 0. && !opts.no_headroom {
        hi + head
    } else {
        hi
    };
    let low = if auto_min && lo < 0. { lo - head } else { lo };
    let range = high - low;
    let explicit = opts.major_unit.filter(|&x| x > 0. && range / x <= 200.);
    let mut step = explicit.unwrap_or_else(|| unit(range, opts.legacy));
    if let Some(cap) = opts
        .max_intervals
        .filter(|&x| x >= 1. && explicit.is_none())
    {
        while (range / step).ceil() > cap {
            let p = magnitude(step);
            let f = step / p;
            let next = p * if f < 1.5 {
                2.
            } else if f < 3.5 {
                5.
            } else {
                10.
            };
            if next <= step || !next.is_finite() {
                break;
            }
            step = next;
        }
    }
    if !range.is_finite() || !step.is_finite() {
        return Axis {
            min: lo,
            max: hi,
            ticks: vec![lo],
        };
    }
    if auto_min {
        lo = (low / step).floor() * step;
    }
    if auto_max {
        hi = (high / step).ceil() * step;
    }
    let mut ticks = Vec::new();
    let mut value = lo;
    // At most 200 explicit intervals plus two rounded endpoints.
    while value <= hi + step * 1e-6 && ticks.len() < 203 {
        let t = round12(value);
        if !t.is_finite() {
            break;
        }
        ticks.push(t);
        if value + step <= value {
            break;
        }
        value += step;
    }
    Axis {
        min: lo,
        max: hi,
        ticks,
    }
}

const MAX_LOG_TICKS: usize = 200;

pub(super) fn log_ticks(
    data_min: f64,
    data_max: f64,
    min: Option<f64>,
    max: Option<f64>,
    base: f64,
) -> Axis {
    let base = if (2.0..=1000.0).contains(&base) {
        base
    } else {
        10.
    };
    let log = |v: f64| libm::log(v) / libm::log(base);
    let positive = if data_min.is_finite() && data_min > 0. {
        data_min
    } else {
        1.
    };
    let mut lo = min
        .filter(|&x| x > 0.)
        .unwrap_or_else(|| math_pow(base, (log(positive) + 1e-9).floor()));
    if !lo.is_finite() || lo <= 0. {
        lo = base;
    }
    let mut hi = max
        .filter(|&x| x > lo && x.is_finite())
        .unwrap_or_else(|| math_pow(base, (log(data_max.max(lo * base)) - 1e-9).ceil()));
    if !hi.is_finite() || hi <= lo {
        hi = (lo * base).min(f64::MAX);
    }
    let mut ticks = Vec::new();
    if (log(lo) - math_round(log(lo))).abs() > 1e-9 {
        ticks.push(lo);
    }
    let cap = (hi * (1. + 1e-9)).min(f64::MAX);
    let mut exp = (log(lo) - 1e-9).ceil();
    while ticks.len() < MAX_LOG_TICKS {
        let v = math_pow(base, exp);
        let tick = round12(v);
        if v > cap || !tick.is_finite() {
            break;
        }
        ticks.push(tick);
        exp += 1.;
    }
    if ticks.is_empty() {
        ticks.push(lo);
    }
    Axis {
        min: lo,
        max: hi,
        ticks,
    }
}

pub(super) fn log_minors(min: f64, max: f64, base: f64) -> Vec<f64> {
    let mut out = Vec::new();
    if !(2.0..=1000.0).contains(&base) || !max.is_finite() || min <= 0. || max <= min {
        return out;
    }
    let start = (libm::log(min) / libm::log(base) + 1e-9).floor();
    // At base 2 a finite f64 spans at most 2098 binary exponents.
    for i in 0..2100 {
        let power = math_pow(base, start + f64::from(i));
        if power >= max || out.len() as f64 >= MAX_LOG_TICKS as f64 * base {
            break;
        }
        for k in 2..base.ceil() as u32 {
            let v = f64::from(k) * power;
            if v > min * (1. + 1e-9) && v < max * (1. - 1e-9) && round12(v).is_finite() {
                out.push(round12(v));
            }
        }
    }
    out
}

pub(super) fn truncate(text: &str, max: f64, measure: impl Fn(&str) -> f64) -> String {
    if !max.is_finite() || measure(text) <= max {
        return text.into();
    }
    let mut lo = 0;
    let mut hi = text.chars().count().saturating_sub(1);
    let prefix = |n| text.chars().take(n).collect::<String>();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&(prefix(mid) + "…")) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}…", prefix(lo).trim_end_matches(is_js_space))
}

const KINSOKU_NO_START: &str =
    "、。，．）」』】〕〉》｝］ーぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ・々？！：；";
const KINSOKU_NO_END: &str = "（「『【〔〈《｛［";

pub(super) fn cjk(ch: char) -> bool {
    matches!(ch as u32,0x3000..=0x30ff|0x3400..=0x4dbf|0x4e00..=0x9fff|0xf900..=0xfaff|0xff00..=0xffef|0xac00..=0xd7af)
}

struct Lines<F> {
    max: f64,
    measure: F,
    current: String,
    lines: Vec<String>,
}
impl<F: Fn(&str) -> f64> Lines<F> {
    fn flush(&mut self) {
        if !self.current.is_empty() {
            self.lines.push(std::mem::take(&mut self.current));
        }
    }

    fn fits(&self, unit: &str) -> bool {
        (self.measure)(&(self.current.clone() + unit)) <= self.max
    }

    fn place(&mut self, unit: &str) {
        if !self.current.is_empty() && !self.fits(unit) {
            // Walk the break back past the entire cluster of closing marks.
            let mut next = unit.chars().next();
            let mut boundary = self.current.len();
            for (index, ch) in self.current.char_indices().rev() {
                if index == 0
                    || (!next.is_some_and(|c| KINSOKU_NO_START.contains(c))
                        && !KINSOKU_NO_END.contains(ch))
                {
                    break;
                }
                next = Some(ch);
                boundary = index;
            }
            let carry = self.current.split_off(boundary);
            self.flush();
            self.current = carry;
        }
        // Katakana runs are words. Only split one that overflows by itself.
        if unit.chars().nth(1).is_some() && !self.fits(unit) {
            for c in unit.chars() {
                self.place(c.encode_utf8(&mut [0; 4]));
            }
        } else {
            self.current.push_str(unit);
        }
    }
}

pub(super) fn wrap(text: &str, max: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    if measure(text) <= max {
        return vec![text.into()];
    }
    let mut rows = Lines {
        max,
        measure,
        current: String::new(),
        lines: Vec::new(),
    };
    for word in text.split(is_js_space).filter(|w| !w.is_empty()) {
        if !rows.current.is_empty() {
            if rows.fits(&format!(" {word}")) {
                rows.current.push(' ');
            } else {
                rows.flush();
            }
        }
        rows.current.push_str(word);
        if (rows.measure)(&rows.current) > max && rows.current.chars().any(cjk) {
            let current = std::mem::take(&mut rows.current);
            let mut chars = current.chars().peekable();
            let katakana = |c: char| (0x30a0..=0x30ff).contains(&(c as u32));
            while let Some(ch) = chars.next() {
                let mut unit = ch.to_string();
                if katakana(ch) {
                    while let Some(c) = chars.next_if(|c| katakana(*c)) {
                        unit.push(c);
                    }
                }
                rows.place(&unit);
            }
        }
    }
    rows.flush();
    rows.lines
}

pub(super) fn linear_minors(
    min: f64,
    max: f64,
    ticks: &[serde_json::Value],
    unit: Option<f64>,
) -> Vec<f64> {
    let major = match ticks {
        [a, b, ..] => (b.as_f64().unwrap_or_default() - a.as_f64().unwrap_or_default()).abs(),
        _ => 1.,
    };
    let step = unit
        .filter(|&x| x > 0. && (max - min) / x <= 200.)
        .unwrap_or(major / 5.);
    if major <= 0. || step <= 0. {
        return Vec::new();
    }
    // Five subdivisions per major interval, with two intervals of slack
    // for rounding of the automatic endpoints.
    (1..=1010)
        .map(|k| min + f64::from(k) * step)
        .take_while(|&v| v <= max - step * 1e-6)
        .filter(|v| {
            let r = (v - min).abs() % major;
            r.min(major - r) >= step * 1e-3
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn major_ticks() {
        assert_eq!(
            linear(
                0.,
                24.,
                true,
                true,
                Units {
                    legacy: true,
                    ..Units::default()
                }
            )
            .ticks,
            [0., 5., 10., 15., 20., 25., 30.]
        );
        assert_eq!(
            linear(
                -2.,
                2.,
                false,
                false,
                Units {
                    major_unit: Some(1.),
                    max_intervals: Some(2.),
                    ..Units::default()
                }
            )
            .ticks,
            [-2., -1., 0., 1., 2.]
        );
        assert_eq!(
            log_ticks(9., 960., None, None, 10.).ticks,
            [1., 10., 100., 1000.]
        );
        assert_eq!(
            log_ticks(2., 90., Some(2.), Some(90.), 10.).ticks,
            [2., 10.]
        );
    }
    #[test]
    fn bounded_ticks() {
        let huge = log_ticks(1.5e308, 1.5e308, None, None, 10.);
        assert!(
            huge.max.is_finite()
                && !huge.ticks.is_empty()
                && huge.ticks.iter().all(|t| t.is_finite())
        );
        assert!(log_minors(1., 10., f64::MAX).is_empty());
        assert!(
            linear(
                0.,
                10.,
                true,
                true,
                Units {
                    major_unit: Some(-1.),
                    ..Units::default()
                }
            )
            .ticks
            .len()
                < 20
        );
        assert!(log_minors(f64::MIN_POSITIVE, f64::MAX, 2.).is_empty());
    }
    #[test]
    fn truncate_codepoints() {
        assert_eq!(
            truncate("🙂 a longer label", 3., |t| t.chars().count() as f64),
            "🙂…"
        );
    }
}
