//! Calendar months of cell values (`parseDateParts` of pivot-grouping).
//!
//! A text that names its zone ("Tue Mar 05 2024 10:00 GMT+0900") is an
//! instant, and the TypeScript read its month with `getMonth()`, in the
//! host's time zone, which the wasm build does not have. Such a month is
//! asked of the host: a pass that meets an instant it has no answer for goes
//! on with the UTC month, records the instant, and [`with_months`] hands the
//! list back so the binding answers and calls again. Everything else is the
//! same in every zone.
use std::cell::RefCell;
use std::collections::HashMap;

use crate::js::{at, to_number};
use crate::wire::Cell;

#[derive(Default)]
struct Months {
    known: HashMap<u64, (f64, f64)>,
    need: Vec<f64>,
}

thread_local! {
    static MONTHS: RefCell<Option<Months>> = const { RefCell::new(None) };
}

/// Runs `body` with the host's answers `known` (instant in ms to year and
/// month); also returns the instants it lacked, in the order it met them.
pub fn with_months<R>(known: Vec<(f64, (f64, f64))>, body: impl FnOnce() -> R) -> (R, Vec<f64>) {
    struct Restore(Option<Months>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            MONTHS.with(|slot| *slot.borrow_mut() = previous);
        }
    }
    let fresh = Months {
        known: known
            .into_iter()
            .map(|(ms, ym)| (ms.to_bits(), ym))
            .collect(),
        need: Vec::new(),
    };
    let restore = Restore(MONTHS.with(|slot| slot.borrow_mut().replace(fresh)));
    let result = body();
    let need = MONTHS.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|months| std::mem::take(&mut months.need))
            .unwrap_or_default()
    });
    drop(restore);
    (result, need)
}

/// `new Date(ms).getFullYear()` and `getMonth() + 1` in the host's zone.
fn local_month(ms: f64) -> Option<(f64, f64)> {
    let answered = MONTHS.with(|slot| {
        let mut slot = slot.borrow_mut();
        let months = slot.as_mut()?;
        if let Some(found) = months.known.get(&ms.to_bits()) {
            return Some(Some(*found));
        }
        if !months
            .need
            .iter()
            .any(|seen| seen.to_bits() == ms.to_bits())
        {
            months.need.push(ms);
        }
        Some(None)
    });
    match answered {
        Some(Some(found)) => Some(found),
        // unanswered, or outside a request: the UTC month
        _ => utc_month(ms),
    }
}

fn utc_month(ms: f64) -> Option<(f64, f64)> {
    jscompat::utc_date_parts(ms).map(|(year, month, _)| (year, month + 1.0))
}

/// Excel's 1900 epoch, 1899-12-30 (`Date.UTC(1899, 11, 30)`).
const EXCEL_EPOCH_UTC: f64 = -2_209_161_600_000.0;
const DAY_MS: f64 = 86_400_000.0;
/// The phantom 1900-02-29 of Excel's 1900 system.
const EXCEL_PHANTOM_LEAP_SERIAL: f64 = 60.0;

/// `parseDateParts(value)`: year and month (1 to 12) of a number (an Excel
/// serial date) or a text; `None` for anything else or what does not parse.
pub fn parse_date_parts(value: &Cell) -> Option<(f64, f64)> {
    match value {
        Cell::Num(number) => serial_parts(*number),
        Cell::Str(text) => text_parts(text),
        _ => None,
    }
}

fn serial_parts(value: f64) -> Option<(f64, f64)> {
    if !value.is_finite() || !(0.0..=2_958_465.0).contains(&value) {
        return None;
    }
    let serial = value.floor();
    if serial == EXCEL_PHANTOM_LEAP_SERIAL {
        return Some((1900.0, 2.0));
    }
    let shift = if serial < EXCEL_PHANTOM_LEAP_SERIAL {
        1.0
    } else {
        0.0
    };
    utc_month(EXCEL_EPOCH_UTC + (serial + shift) * DAY_MS)
}

fn text_parts(text: &str) -> Option<(f64, f64)> {
    // /^\s*(\d{4})[-/](\d{1,2})(?:[-/](\d{1,2}))?/: digits read directly
    if let Some((year, month)) = direct_year_month(text) {
        return (1.0..=12.0).contains(&month).then_some((year, month));
    }
    let (ms, zoned) = jscompat::date_parse_zoned(text);
    if !ms.is_finite() {
        return None;
    }
    if zoned {
        local_month(ms)
    } else {
        // read as UTC: its UTC fields are the local ones the TypeScript read
        utc_month(ms)
    }
}

fn direct_year_month(text: &str) -> Option<(f64, f64)> {
    let rest = jscompat::trim_start(text).as_bytes();
    let digits = |from: usize, most: usize| {
        rest.get(from..)
            .map(|tail| {
                tail.iter()
                    .take(most)
                    .take_while(|b| b.is_ascii_digit())
                    .count()
            })
            .unwrap_or(0)
    };
    if digits(0, 4) != 4 || !matches!(rest.get(4), Some(b'-' | b'/')) {
        return None;
    }
    let month_digits = digits(5, 2);
    if month_digits == 0 {
        return None;
    }
    let field = |from: usize, length: usize| {
        to_number(std::str::from_utf8(&rest[from..from + length]).unwrap_or(""))
    };
    Some((field(0, 4), field(5, month_digits)))
}

/// Month labels of the date grouping.
pub const MONTH_LABELS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `MONTH_LABELS[month - 1]`
pub fn month_label(month: f64) -> Option<&'static str> {
    at(&MONTH_LABELS, month - 1.0).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(value: Cell) -> Option<(f64, f64)> {
        with_months(Vec::new(), || parse_date_parts(&value)).0
    }

    #[test]
    fn serials_keep_excel_1900_phantom_day() {
        assert_eq!(parts(Cell::Num(1.0)), Some((1900.0, 1.0)));
        assert_eq!(parts(Cell::Num(59.0)), Some((1900.0, 2.0)));
        assert_eq!(parts(Cell::Num(60.0)), Some((1900.0, 2.0)));
        assert_eq!(parts(Cell::Num(61.0)), Some((1900.0, 3.0)));
        assert_eq!(parts(Cell::Num(45_292.0)), Some((2024.0, 1.0)));
        assert_eq!(parts(Cell::Num(-1.0)), None);
        assert_eq!(parts(Cell::Num(2_958_466.0)), None);
    }

    #[test]
    fn texts_read_digits_first_then_date_parse() {
        assert_eq!(parts(Cell::Str(" 2024/3/5".into())), Some((2024.0, 3.0)));
        assert_eq!(parts(Cell::Str("2024-13-01".into())), None);
        assert_eq!(parts(Cell::Str("2024-123".into())), Some((2024.0, 12.0)));
        assert_eq!(
            parts(Cell::Str("March 5, 2024".into())),
            Some((2024.0, 3.0))
        );
        assert_eq!(parts(Cell::Str("not a date".into())), None);
        assert_eq!(parts(Cell::Bool(true)), None);
    }

    #[test]
    fn a_zoned_text_asks_the_host_for_its_month() {
        let text = Cell::Str("Thu, 01 Feb 2024 00:30:00 GMT+0100".into());
        let (first, need) = with_months(Vec::new(), || parse_date_parts(&text));
        assert_eq!(first, Some((2024.0, 1.0)));
        assert_eq!(need.len(), 1);
        let (answered, again) =
            with_months(vec![(need[0], (2024.0, 2.0))], || parse_date_parts(&text));
        assert_eq!(answered, Some((2024.0, 2.0)));
        assert!(again.is_empty());
    }
}
