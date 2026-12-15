//! Synchronous operations shared by the web and desktop spreadsheet renderers.

pub(crate) mod clipboard;
mod duplicate;
mod moves;
mod rows;

use serde_json::Value;
use std::cell::RefCell;

fn dispatch(bytes: &[u8]) -> Result<Value, String> {
    let (operation, request): (String, Value) =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    match operation.as_str() {
        "duplicate" => duplicate::run(request),
        "move" => moves::run(request),
        "rows" => rows::run(request),
        "clipboard" => clipboard::run(request),
        "pivot" => pivot(request),
        "gateway" => {
            let name = request
                .get("fn")
                .and_then(Value::as_str)
                .ok_or("gateway: missing name")?;
            let args = request
                .get("json")
                .and_then(Value::as_str)
                .ok_or("gateway: missing arguments")?;
            xlsx_save_planner::gateway_call(name, args).map(Value::String)
        }
        _ => Err(format!("Unknown sheet operation {operation}")),
    }
}

/// `{ fn, json }`: one export of crates/xlsx-pivot, answered as its JSON text.
fn pivot(request: Value) -> Result<Value, String> {
    let function = request["fn"].as_str().ok_or("pivot: no function")?;
    let json = request["json"].as_str().ok_or("pivot: no request")?;
    Ok(Value::String(xlsx_pivot::call(function, json)))
}

// The host owns this buffer until the next synchronous call. Replacing it
// on each request releases large sheet snapshots before parsing new ones.
thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn seu_alloc(length: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| {
        *buffer = vec![0; length];
        buffer.as_mut_ptr()
    })
}

/// Returns the response pointer in the high 32 bits and length in the low 32.
#[unsafe(no_mangle)]
pub extern "C" fn seu_call() -> u64 {
    BUFFER.with_borrow_mut(|buffer| {
        let result = dispatch(buffer);
        *buffer = serde_json::to_vec(&result).expect("JSON value");
        ((buffer.as_ptr() as u64) << 32) | buffer.len() as u64
    })
}
