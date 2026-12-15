//! Two-phase executor. All validation sees the pre-transaction deck. The
//! live model and journal stay on the host, addressed by operation index.
use super::{Callback, Value, json};

const MAX_OPS: u64 = 65_536;
const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;
const ATOMIC: &str =
    " Nothing was applied (atomic) — fix this op and resend the whole transaction.";

fn failure(reply: &Value, index: u64, atomic: bool, planning: bool) -> Option<Value> {
    let mut error = reply.get("error")?.as_str()?.to_owned();
    if atomic && !planning {
        error.push_str(ATOMIC)
    }
    if let Some(usage) = reply
        .get("usage")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        error.push('\n');
        error.push_str(usage);
    }
    if atomic && planning {
        error.push_str(ATOMIC)
    }
    Some(json!({"index":index,"error":error}))
}

fn charge(size: &mut usize, text: &str) -> Result<(), String> {
    *size = size
        .checked_sub(text.len())
        .ok_or("transaction report exceeds size limit")?;
    Ok(())
}

pub fn execute(request: &Value, host: &Callback<'_>) -> Result<Value, String> {
    let count = request.get("count").and_then(Value::as_u64).unwrap_or(0);
    if count == 0 {
        return Ok(
            json!({"applied":false,"failures":[{"index":0,"error":"ops must be a non-empty array."}]}),
        );
    }
    if count > MAX_OPS {
        return Err("too many operations in transaction".into());
    }
    let dry = request
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let atomic = request.get("isolation").and_then(Value::as_str) != Some("per_op");
    let mut remaining = MAX_REPORT_BYTES;
    let mut plan = Vec::new();
    let mut failures = Vec::new();
    let mut valid = Vec::new();
    for index in 0..count {
        let reply = host("txn", json!(["validate", index]))?;
        if let Some(f) = failure(&reply, index, atomic && !dry, true) {
            charge(
                &mut remaining,
                f.get("error").and_then(Value::as_str).unwrap_or_default(),
            )?;
            failures.push(f);
        } else if dry {
            let name = reply
                .get("name")
                .and_then(Value::as_str)
                .ok_or("missing operation name")?;
            let mut line = format!("[{index}] {name}");
            if let Some(target) = reply.get("target") {
                line.push_str(" s");
                line.push_str(
                    target
                        .get("slide")
                        .and_then(Value::as_str)
                        .unwrap_or("undefined"),
                );
                if let Some(el) = target.get("el").and_then(Value::as_str) {
                    line.push('/');
                    line.push_str(el);
                }
            }
            charge(&mut remaining, &line)?;
            plan.push(line);
        } else {
            valid.push(index);
        }
    }
    if dry {
        return Ok(if failures.is_empty() {
            json!({"applied":false,"dryRun":true,"plan":plan})
        } else {
            json!({"applied":false,"dryRun":true,"plan":plan,"failures":failures})
        });
    }
    if atomic && !failures.is_empty() {
        return Ok(json!({"applied":false,"failures":failures}));
    }
    host("txn", json!(["begin", atomic]))?;
    let mut applied = false;
    for index in valid {
        let reply = host("txn", json!(["apply", index]))?;
        if let Some(f) = failure(&reply, index, atomic, false) {
            if atomic {
                host("txn", json!(["rollback"]))?;
                return Ok(json!({"applied":false,"failures":[f]}));
            }
            charge(
                &mut remaining,
                f.get("error").and_then(Value::as_str).unwrap_or_default(),
            )?;
            failures.push(f);
        } else {
            applied = true;
        }
    }
    if applied {
        host("txn", json!(["flush"]))?;
    }
    if failures.is_empty() {
        return Ok(json!({"applied":applied,"records":[]}));
    }
    failures.sort_unstable_by_key(|f| f.get("index").and_then(Value::as_u64));
    Ok(json!({"applied":applied,"records":[],"failures":failures}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn apply_failure_rolls_back_before_reporting() {
        let events = RefCell::new(Vec::new());
        let answer = execute(&json!({"count":3}), &|_, args| {
            events.borrow_mut().push(args.clone());
            if args == json!(["apply", 1]) {
                Ok(json!({"error":"conflict","usage":"choose another shape"}))
            } else {
                Ok(Value::Null)
            }
        });
        assert_eq!(
            answer,
            Ok(
                json!({"applied":false,"failures":[{"index":1,"error":format!("conflict{ATOMIC}\nchoose another shape")}]})
            )
        );
        assert_eq!(
            *events.borrow(),
            vec![
                json!(["validate", 0]),
                json!(["validate", 1]),
                json!(["validate", 2]),
                json!(["begin", true]),
                json!(["apply", 0]),
                json!(["apply", 1]),
                json!(["rollback"])
            ]
        );
    }

    #[test]
    fn partial_failure_orders_by_input_and_flushes_only_applied_edits() {
        let events = RefCell::new(Vec::new());
        let answer = execute(&json!({"count":3,"isolation":"per_op"}), &|_, args| {
            events.borrow_mut().push(args.clone());
            if args == json!(["apply", 0]) {
                Ok(json!({"error":"stale"}))
            } else if args == json!(["validate", 2]) {
                Ok(json!({"error":"invalid"}))
            } else {
                Ok(Value::Null)
            }
        });
        assert_eq!(
            answer,
            Ok(
                json!({"applied":true,"records":[],"failures":[{"index":0,"error":"stale"},{"index":2,"error":"invalid"}]})
            )
        );
        assert_eq!(
            *events.borrow(),
            vec![
                json!(["validate", 0]),
                json!(["validate", 1]),
                json!(["validate", 2]),
                json!(["begin", false]),
                json!(["apply", 0]),
                json!(["apply", 1]),
                json!(["flush"])
            ]
        );
    }

    #[test]
    fn over_limit_never_calls_host() {
        assert!(execute(&json!({"count":MAX_OPS+1}), &|_, _| unreachable!()).is_err());
    }
}
