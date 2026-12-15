//! Stateless operations shared by native PDF hosts and office-wasm.
mod export;
mod store;
mod structured;
mod tree;
mod writeback;

use sha2::{Digest, Sha256};

const MAX_JSON: usize = 64 << 20;

pub fn hash(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 512 << 20 {
        return Err("PDF hash input too large".into());
    }
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

// A byte limit alone permits millions of empty objects, each of which
// would allocate its own map. Count containers and separators before parsing.
fn check_json(input: &str) -> Result<(), String> {
    if input.len() > MAX_JSON {
        return Err("PDF structure input too large".into());
    }
    let mut quoted = false;
    let mut escaped = false;
    let mut tokens = 0usize;
    let mut depth = 0usize;
    for b in input.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            _ if quoted => continue,
            b'{' | b'[' => {
                tokens += 1;
                depth += 1;
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' => tokens += 1,
            _ => continue,
        }
        if tokens > 2_000_000 || depth > 96 {
            return Err("PDF structure exceeds complexity limit".into());
        }
    }
    Ok(())
}

pub fn samples(raw: &[u8], metadata: &str) -> Result<Vec<u8>, String> {
    if raw.len() > MAX_JSON {
        return Err("PDF sample image too large".into());
    }
    check_json(metadata)?;
    writeback::samples(raw, metadata)
}

/// One bounded JSON document per call. The default serde recursion limit
/// applies. No document data or PDFium handles are retained across calls.
pub fn invoke(name: &str, input: &str) -> Result<Vec<u8>, String> {
    check_json(input)?;
    let args = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let value = match name.split_once('.') {
        Some(("tree", op)) => tree::dispatch(op, &args),
        Some(("writeback", op)) => writeback::dispatch(op, &args),
        Some(("export", op)) => export::dispatch(op, &args),
        Some(("store", "decode")) => Ok(args),
        Some(("store", op)) => store::dispatch(op, &args),
        Some(("structured", op)) => structured::dispatch(op, &args),
        _ => Err(format!("Unknown PDF structure operation {name}")),
    }?;
    let bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    checked_output(bytes)
}

fn checked_output(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.len() > MAX_JSON {
        return Err("PDF structure output too large".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn serialized_output_is_limited_in_bytes() {
        assert!(checked_output(vec![0; MAX_JSON]).is_ok());
        assert_eq!(
            checked_output(vec![0; MAX_JSON + 1]).err(),
            Some("PDF structure output too large".into())
        );
    }

    #[test]
    fn sample_metadata_obeys_json_complexity_limits() {
        let base = r#"{"width":1,"height":1,"heightPt":1,"scale":1,"samples":[],"extra":"#;
        for extra in [
            format!("{}0{}", "[".repeat(97), "]".repeat(97)),
            format!("[{}0]", "0,".repeat(2_000_000)),
        ] {
            let input = format!("{base}{extra}}}");
            assert_eq!(
                samples(&[0; 4], &input),
                Err("PDF structure exceeds complexity limit".into())
            );
        }
    }

    #[test]
    fn sample_metadata_cannot_exceed_the_byte_limit() {
        let mut input = r#"{"width":1,"height":1,"heightPt":1,"scale":1,"samples":[]}"#.to_string();
        input.extend(std::iter::repeat_n(' ', MAX_JSON + 1 - input.len()));
        assert_eq!(
            samples(&[0; 4], &input),
            Err("PDF structure input too large".into())
        );
    }

    #[test]
    fn legacy_contract() -> Result<(), String> {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../parity.json")).map_err(|e| e.to_string())?;
        for c in cases {
            let op = c["op"].as_str().ok_or("missing operation")?;
            let output = invoke(op, &c["args"].to_string())?;
            let actual: Value = serde_json::from_slice(&output).map_err(|e| e.to_string())?;
            // JS has a single Number type, so compare numeric leaves as doubles.
            assert!(
                same(&actual, &c["expected"]),
                "{op}: {actual} != {}",
                c["expected"]
            );
        }
        Ok(())
    }

    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
            }
            _ => a == b,
        }
    }

    #[test]
    fn malformed_input_and_table_growth_are_refused() {
        assert!(
            invoke(
                "store.decode",
                &format!("{}0{}", "[".repeat(100), "]".repeat(100))
            )
            .is_err()
        );
        let input =
            json!({"blocks":[{"kind":"table","table":{"rowCount":1000000,"colCount":1000000}}]});
        assert!(invoke("structured.page", &input.to_string()).is_err());
        assert!(
            invoke(
                "store.decode",
                &json!({"text":"[".repeat(1000)}).to_string()
            )
            .is_ok()
        );
    }

    #[test]
    fn migration_honors_kept_keys_without_filtering_highlights() -> Result<(), String> {
        let key = json!({"pageFingerprint":"fp","textHash":"h","occurrence":0});
        let input = json!({"pageFingerprints":["fp"],"keepBlockKeys":[],"records":[
            {"kind":"translation","key":key},{"kind":"highlight","key":key},
            {"kind":"meta","savedAt":100,"current":100},{"kind":"insights","pageFingerprints":["fp","lost"]},
            {"kind":"run","savedAt":30,"current":10}
        ]});
        assert_eq!(invoke("store.migration", &input.to_string())?, b"[1,4]");
        Ok(())
    }
}
