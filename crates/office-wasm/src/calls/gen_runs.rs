use docx_engine::generate::runs::inline_runs_xml;
use docx_engine::model::Run;
use serde_json::Value;

use super::{Returned, required};

pub fn dispatch(function: &str, _text: &str, args: &Value) -> Returned {
    wasm_fn! { function;
        "inlineRunsXml" => val(inline_runs_xml(&required::<Vec<Run>>(args, "runs")?) .map_err(|limit| limit.to_string())?,);
        _ => Err(format!("unknown function {function}"));
    }
}
