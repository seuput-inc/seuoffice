//! Parity against the frozen TypeScript (tools/pptx-diff/reference/render):
//! every case the TypeScript side dumped (`tools/pptx-diff/parity/run.ts`) is
//! called through [`pptx_render::wire::call`] and its answer compared with
//! what the TypeScript returned.
//!
//!   PPTX_RENDER_PARITY=tools/pptx-diff/out/parity cargo test -p pptx-render --test parity
//!
//! The variable names a `.jsonl` file or a directory of them; unset, the test
//! has nothing to compare. A line is `{ fn, args, out }` or `{ fn, args,
//! throws: true }`; `args` may hold callback markers, answered by
//! [`GateHost`] exactly as the TypeScript side's stand-ins answer them.

use std::fs;
use std::path::{Path, PathBuf};

use pptx_render::wire::{self, Host};
use serde_json::{Map, Value, json};

/// The stand-ins of tools/pptx-diff/parity/gate-host.ts, answered the same way.
struct GateHost<'a> {
    media: Option<&'a Map<String, Value>>,
}

fn num(value: &Value) -> f64 {
    value.as_f64().unwrap_or(f64::NAN)
}

fn style_of(args: &Value) -> (String, f64, bool, bool) {
    let style = args.get(match args.get(0).map(Value::is_string) {
        Some(true) => 1,
        _ => 0,
    });
    let style = style.unwrap_or(&Value::Null);
    (
        style
            .get("fontFamily")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        style.get("fontSizePx").map(num).unwrap_or(f64::NAN),
        style.get("bold").and_then(Value::as_bool).unwrap_or(false),
        style
            .get("italic")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    )
}

impl Host for GateHost<'_> {
    fn ask(&self, slot: &str, args: Value) -> Value {
        match slot {
            // GATE_METRICS of gate-host.ts
            "metricsOf" => {
                let (family, size, _, _) = style_of(&args);
                let wide = family.encode_utf16().count() % 3 == 0;
                let mut out = Map::new();
                out.insert("ascent".into(), json!(size * 0.75));
                out.insert("descent".into(), json!(size * 0.25));
                out.insert("lineHeight".into(), json!(size));
                if wide {
                    out.insert("externalLeading".into(), json!(size * 0.125));
                }
                Value::Object(out)
            }
            "measure" => {
                let text = args.get(0).and_then(Value::as_str).unwrap_or("");
                let (_, size, bold, italic) = style_of(&args);
                let units: f64 = text.encode_utf16().count() as f64;
                let factor =
                    0.5 + if bold { 0.0625 } else { 0.0 } + if italic { 0.03125 } else { 0.0 };
                json!(units * size * factor)
            }
            "displayFamily" => {
                let (family, _, _, _) = style_of(&args);
                if family.starts_with('X') {
                    json!(format!("{family} Display"))
                } else {
                    Value::Null
                }
            }
            "substituted" => {
                let (family, _, _, _) = style_of(&args);
                json!(family.starts_with('X'))
            }
            "media" => {
                let key = args.get(0).and_then(Value::as_str).unwrap_or("");
                self.media
                    .and_then(|media| media.get(key))
                    .cloned()
                    .unwrap_or(Value::Null)
            }
            _ => Value::Null,
        }
    }
}

/// The media map a case carries (`$media` beside its args), for slot `media`.
fn media_of(case: &Value) -> Option<&Map<String, Value>> {
    case.get("media").and_then(Value::as_object)
}

/// Where two JSON values differ, numbers compared as numbers; `None` when equal.
fn differ(path: &str, a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            );
            (x != y).then(|| format!("{path}: rust {x} ts {y}"))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: rust {} items ts {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (x, y))| differ(&format!("{path}[{i}]"), x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            for key in x.keys() {
                if !y.contains_key(key) {
                    return Some(format!("{path}.{key}: only in rust ({})", short(&x[key])));
                }
            }
            for key in y.keys() {
                if !x.contains_key(key) {
                    return Some(format!("{path}.{key}: only in ts ({})", short(&y[key])));
                }
            }
            x.iter()
                .find_map(|(key, x)| differ(&format!("{path}.{key}"), x, &y[key]))
        }
        _ => (a != b).then(|| format!("{path}: rust {} ts {}", short(a), short(b))),
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 160 {
        format!("{}...", text.chars().take(160).collect::<String>())
    } else {
        text
    }
}

fn files(at: &Path) -> Vec<PathBuf> {
    if at.is_file() {
        return vec![at.to_owned()];
    }
    let mut out: Vec<PathBuf> = fs::read_dir(at)
        .map(|dir| {
            dir.filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

#[test]
fn parity_with_the_typescript() {
    let Ok(at) = std::env::var("PPTX_RENDER_PARITY") else {
        return;
    };
    let only = std::env::var("PPTX_RENDER_PARITY_FN").ok();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let at = if Path::new(&at).is_absolute() {
        PathBuf::from(&at)
    } else {
        root.join(&at)
    };
    let mut cases = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut failed_by_fn: std::collections::BTreeMap<String, usize> = Default::default();
    for file in files(&at) {
        let text = fs::read_to_string(&file).expect("read the cases");
        for (line_no, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let case: Value = serde_json::from_str(line).expect("a case is JSON");
            let name = case["fn"].as_str().expect("fn").to_owned();
            if only.as_deref().is_some_and(|only| only != name) {
                continue;
            }
            cases += 1;
            let args = case["args"].as_array().cloned().unwrap_or_default();
            let host = GateHost {
                media: media_of(&case),
            };
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                wire::call(&name, &args, &host)
            }));
            let where_ = format!(
                "{}:{}",
                file.file_name().unwrap().to_string_lossy(),
                line_no + 1
            );
            let problem = match (
                got,
                case.get("throws").and_then(Value::as_bool).unwrap_or(false),
            ) {
                (Err(_), _) => Some("rust panicked".to_owned()),
                (Ok(Err(error)), false) => Some(format!("rust threw: {error}")),
                (Ok(Err(_)), true) => None,
                (Ok(Ok(value)), true) => Some(format!("ts threw, rust answered {}", short(&value))),
                (Ok(Ok(value)), false) => differ("$", &value, &case["out"]),
            };
            if let Some(problem) = problem {
                *failed_by_fn.entry(name.clone()).or_default() += 1;
                if failures.len() < 40 {
                    failures.push(format!("{where_} {name}: {problem}"));
                }
            }
        }
    }
    let failed: usize = failed_by_fn.values().sum();
    eprintln!("pptx-render parity: {cases} cases, {failed} differ");
    for (name, count) in &failed_by_fn {
        eprintln!("  {name}: {count}");
    }
    for failure in &failures {
        eprintln!("{failure}");
    }
    assert!(cases > 0, "no cases at {}", at.display());
    assert_eq!(failed, 0, "cases differ from the TypeScript");
}
