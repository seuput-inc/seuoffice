//! `invoke` for the xlsx save planner of `@seuoffice/xlsx-gateway`
//! (`xlsxSave.plan`): crates/xlsx-save-planner over the binding's entry source.
//!
//! The binding's source reads asynchronously (a JSZip archive, the xlsx
//! sidecar, the web engine) and the engine cannot wait for it. So the planner
//! asks the binding's reader, a callback on slot [`READER_SLOT`], which
//! answers from what it has fetched so far. What it has not fetched is
//! recorded as a miss and the reply is `{ need: [...] }`; the binding fetches
//! those and calls again. Planning is deterministic, so a pass that misses
//! nothing plans exactly what one with a synchronous source would. A pass
//! that misses a part goes on with it empty, so it finds the parts it reads
//! after that one too.
//!
//! The reader takes `{"op", "path", "needle"?}` as JSON and answers text, not
//! JSON, so a worksheet crosses once, unescaped:
//! - `read`: `T` and the text, `E` and the message the source threw, or `?`
//! - `canPatch`, `contains`: `1`, `0`, `E` and a message, or `?`
//! - `release`: nothing
//! - `localMonth` (`ms`): `year,month` in the host's time zone, or nothing
//!
//! The plan answers its texts as reply blobs (UTF-8). A refusal is
//! `{ refused: { stage, message } }`: the binding throws the error class the
//! stage's TypeScript threw.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use xlsx_save_planner::{EntrySource, MutationPlan};

use crate::invoke::{Args, InvokeEnv, host};

/// The callback slot of the binding's entry reader.
pub const READER_SLOT: u32 = 1;

/// What a route answers: `None` is `undefined`.
type Out = Result<Option<Value>, String>;

/// Asks the binding's reader; its raw answer.
pub type Reader<'r> = dyn FnMut(&Value) -> Result<String, String> + 'r;

/// The error a check the binding has not fetched yet returns. The pass that
/// sees it is thrown away, so the planner's handling of it never shows.
const NOT_FETCHED: &str = "xlsxSave: entry not fetched yet";

struct HostSource<'r, 'a> {
    paths: Vec<String>,
    names: HashSet<String>,
    short_date: String,
    reader: &'r mut Reader<'a>,
    /// What the binding has not fetched, in the order the planner asked.
    missed: Vec<Value>,
}

impl HostSource<'_, '_> {
    fn ask(&mut self, query: Value) -> Result<Option<String>, String> {
        let answer = (self.reader)(&query)?;
        if answer == "?" {
            if !self.missed.contains(&query) {
                self.missed.push(query);
            }
            return Ok(None);
        }
        Ok(Some(answer))
    }

    fn flag(&mut self, query: Value) -> Result<bool, String> {
        match self.ask(query)?.as_deref() {
            None => Err(NOT_FETCHED.to_owned()),
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            Some(other) => match other.strip_prefix('E') {
                Some(message) => Err(message.to_owned()),
                None => Err(format!("xlsxSave: the reader answered {other:?}")),
            },
        }
    }
}

impl EntrySource for HostSource<'_, '_> {
    fn paths(&mut self) -> Result<Vec<String>, String> {
        Ok(self.paths.clone())
    }

    fn has(&mut self, path: &str) -> Result<bool, String> {
        Ok(self.names.contains(path))
    }

    fn read_text(&mut self, path: &str) -> Result<Arc<String>, String> {
        let answer = self.ask(json!({ "op": "read", "path": path }))?;
        let Some(mut answer) = answer else {
            // the pass goes on with an empty part, which the planner reads
            // as it reads one in a file, to find the other reads it misses:
            // a part read late (a worksheet after its relationships) is not
            // one more pass. The pass is thrown away.
            return Ok(Arc::new(String::new()));
        };
        match answer.chars().next() {
            Some('T') => {
                answer.remove(0);
                Ok(Arc::new(answer))
            }
            Some('E') => Err(answer[1..].to_owned()),
            _ => Err(format!("xlsxSave: the reader answered {answer:?}")),
        }
    }

    fn can_patch(&mut self, path: &str) -> Result<bool, String> {
        self.flag(json!({ "op": "canPatch", "path": path }))
    }

    fn contains_text(&mut self, path: &str, needle: &str) -> Result<bool, String> {
        self.flag(json!({ "op": "contains", "path": path, "needle": needle }))
    }

    fn short_date_pattern(&mut self) -> Result<String, String> {
        Ok(self.short_date.clone())
    }

    fn release_text(&mut self, path: &str) {
        // a failed release costs memory, never correctness
        let _ = (self.reader)(&json!({ "op": "release", "path": path }));
    }
}

/// The exports of the planner by name.
pub fn invoke(env: &mut InvokeEnv<'_>, name: &str, args: Args<'_>) -> Out {
    match name {
        "gateway" => {
            let args = args.resolved()?;
            let name = args
                .first()
                .and_then(Value::as_str)
                .ok_or("gateway: missing name")?;
            let request = args
                .get(1)
                .and_then(Value::as_str)
                .ok_or("gateway: missing arguments")?;
            Ok(Some(Value::String(xlsx_save_planner::gateway_call(
                name, request,
            )?)))
        }
        "plan" => {
            let mut reader = |query: &Value| -> Result<String, String> {
                let input = serde_json::to_string(query).map_err(|error| error.to_string())?;
                host::call_host_text(READER_SLOT, &input)
            };
            let args = args.resolved()?;
            xlsx_save_planner::with_local_month(Box::new(host_month), || {
                plan(env, &args, &mut reader)
            })
        }
        _ => Err(format!("no function xlsxSave.{name}")),
    }
}

/// `plan(request, source)`: `source` is `{ paths, shortDatePattern }`.
pub fn plan(env: &mut InvokeEnv<'_>, args: &[Value], reader: &mut Reader<'_>) -> Out {
    let request = args.first().unwrap_or(&Value::Null);
    let source = args.get(1).unwrap_or(&Value::Null);
    let paths: Vec<String> = source
        .get("paths")
        .and_then(Value::as_array)
        .ok_or("TypeError: xlsxSave.plan: source.paths is not a list")?
        .iter()
        .map(|path| {
            path.as_str()
                .map(str::to_owned)
                .ok_or("TypeError: xlsxSave.plan: an entry path is not a string")
        })
        .collect::<Result<_, _>>()?;
    let short_date = source
        .get("shortDatePattern")
        .and_then(Value::as_str)
        .unwrap_or("m/d/yyyy")
        .to_owned();
    let mut host = HostSource {
        names: paths.iter().cloned().collect(),
        paths,
        short_date,
        reader,
        missed: Vec::new(),
    };
    let result = xlsx_save_planner::plan_staged(&mut host, request);
    if !host.missed.is_empty() {
        // whatever the pass answered, it ran on reads it did not have
        return Ok(Some(json!({ "need": host.missed })));
    }
    match result {
        Ok(plan) => Ok(Some(json!({ "plan": plan_json(env, plan) }))),
        Err(error) => Ok(Some(json!({
            "refused": { "stage": error.stage, "message": error.message }
        }))),
    }
}

/// The year and month of `ms` in the binding's time zone; UTC where it does not answer.
fn host_month(ms: f64) -> Option<(i32, u32)> {
    let query = json!({ "op": "localMonth", "ms": ms }).to_string();
    host::call_host_text(READER_SLOT, &query)
        .ok()
        .and_then(|text| parse_month(&text))
        .or_else(|| {
            jscompat::utc_date_parts(ms).map(|(year, month, _)| (year as i32, month as u32 + 1))
        })
}

fn parse_month(text: &str) -> Option<(i32, u32)> {
    let (year, month) = text.split_once(',')?;
    Some((year.parse().ok()?, month.parse().ok()?))
}

/// The plan as the binding reads it: texts as reply blobs.
fn plan_json(env: &mut InvokeEnv<'_>, plan: MutationPlan) -> Value {
    let texts = |entries: Vec<(String, String)>, env: &mut InvokeEnv<'_>| -> Value {
        Value::Array(
            entries
                .into_iter()
                .map(|(path, text)| json!([path, env.put_blob(text.into_bytes())]))
                .collect(),
        )
    };
    let mut out = Map::new();
    out.insert("replaced".into(), texts(plan.replaced, env));
    out.insert("added".into(), texts(plan.added, env));
    out.insert(
        "addedBinary".into(),
        Value::Array(
            plan.added_binary
                .into_iter()
                .map(|(path, bytes)| json!([path, env.put_blob(bytes)]))
                .collect(),
        ),
    );
    out.insert("removedEntries".into(), json!(plan.removed_entries));
    out.insert("addedEntries".into(), json!(plan.added_entries));
    out.insert("touchedEntries".into(), json!(plan.touched_entries));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env() -> InvokeEnv<'static> {
        InvokeEnv::new(&[], HashMap::new(), 0.0, Default::default())
    }

    const WORKBOOK: &str = "<workbook><sheets></sheets></workbook>";

    #[test]
    fn a_read_not_fetched_asks_for_it_and_a_full_source_plans() {
        let source = json!({ "paths": ["xl/workbook.xml"] });
        let mut fetched = false;
        let mut reader = |query: &Value| -> Result<String, String> {
            assert_eq!(query["op"], "read");
            Ok(if fetched {
                format!("T{WORKBOOK}")
            } else {
                "?".into()
            })
        };
        let first = plan(&mut env(), &[json!({}), source.clone()], &mut reader).unwrap();
        assert_eq!(
            first,
            Some(json!({ "need": [{ "op": "read", "path": "xl/workbook.xml" }] }))
        );
        fetched = true;
        let mut reader = |_: &Value| -> Result<String, String> { Ok(format!("T{WORKBOOK}")) };
        let mut env = env();
        let second = plan(&mut env, &[json!({}), source], &mut reader)
            .unwrap()
            .unwrap();
        assert!(fetched);
        assert_eq!(second["plan"]["touchedEntries"], json!(["xl/workbook.xml"]));
        assert_eq!(second["plan"]["replaced"][0][1], json!({ "$blob": 0 }));
        let (blobs, _) = env.into_reply_blobs();
        assert_eq!(
            String::from_utf8(blobs[0].clone()).unwrap(),
            "<workbook><sheets></sheets><calcPr fullCalcOnLoad=\"1\"/></workbook>"
        );
    }

    #[test]
    fn an_error_the_source_threw_is_the_plans_error() {
        let source = json!({ "paths": ["xl/workbook.xml"] });
        let mut reader = |_: &Value| -> Result<String, String> { Ok("Eboom".into()) };
        assert_eq!(
            plan(&mut env(), &[json!({}), source], &mut reader),
            Ok(Some(
                json!({ "refused": { "stage": "workbook", "message": "boom" } })
            ))
        );
    }
}
