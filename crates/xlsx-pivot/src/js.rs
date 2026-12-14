//! The JavaScript operations the pivot code leans on, with their semantics.
use std::collections::HashMap;
use std::hash::Hash;

/// `String(x)` of a number
pub fn num_str(value: f64) -> String {
    jscompat::number_to_string(value)
}

/// `Number(text)`
pub fn to_number(text: &str) -> f64 {
    jscompat::to_number(text)
}

/// `text.trim()`
pub fn trim(text: &str) -> &str {
    jscompat::trim(text)
}

/// `text.toLowerCase()`
pub fn lower(text: &str) -> String {
    text.to_lowercase()
}

/// `list[index]` for a JavaScript number: an own element only where the
/// number is an integer in range (-0 reads element 0, as JavaScript does).
pub fn at<T>(list: &[T], index: f64) -> Option<&T> {
    if index.fract() != 0.0 || index < 0.0 || index >= list.len() as f64 {
        return None;
    }
    list.get(index as usize)
}

/// `list.indexOf(value)` over numbers (`===`: NaN is never found).
pub fn index_of_num(list: &[f64], value: f64) -> Option<usize> {
    list.iter().position(|item| *item == value)
}

/// A number as a `Map`/`Set` key: SameValueZero, so -0 and +0 are one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NumKey(u64);

impl NumKey {
    pub fn of(value: f64) -> NumKey {
        if value == 0.0 {
            NumKey(0)
        } else if value.is_nan() {
            NumKey(f64::NAN.to_bits())
        } else {
            NumKey(value.to_bits())
        }
    }
}

/// A `Map` that keeps the order keys were first set in, as JavaScript's does.
#[derive(Clone, Debug)]
pub struct OrderedMap<K, V> {
    keys: Vec<K>,
    values: HashMap<K, V>,
}

impl<K: Clone + Eq + Hash, V> Default for OrderedMap<K, V> {
    fn default() -> Self {
        OrderedMap {
            keys: Vec::new(),
            values: HashMap::new(),
        }
    }
}

impl<K: Clone + Eq + Hash, V> OrderedMap<K, V> {
    pub fn get(&self, key: &K) -> Option<&V> {
        self.values.get(key)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.values.get_mut(key)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.values.contains_key(key)
    }

    /// `map.set(key, value)`: a new key goes last, an existing one keeps its place.
    pub fn set(&mut self, key: K, value: V) {
        if self.values.insert(key.clone(), value).is_none() {
            self.keys.push(key);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.keys.iter()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.keys.iter().map(|key| (key, &self.values[key]))
    }
}

/// `String.prototype.slice(start, end)` over UTF-16 units, a pair cut in two
/// giving U+FFFD for its half (the wire cannot carry a lone surrogate).
pub fn slice_units(chars: &[char], start_unit: usize, end_unit: usize) -> String {
    let mut out = String::new();
    let mut unit = 0usize;
    for ch in chars {
        let width = ch.len_utf16();
        let (from, to) = (unit, unit + width);
        unit = to;
        if to <= start_unit {
            continue;
        }
        if from >= end_unit {
            break;
        }
        if from >= start_unit && to <= end_unit {
            out.push(*ch);
        } else {
            out.push('\u{FFFD}');
        }
    }
    out
}
