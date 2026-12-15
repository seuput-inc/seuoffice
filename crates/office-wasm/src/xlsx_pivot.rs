//! `invoke` for the pivot engine of `@seuoffice/xlsx-gateway`
//! (`xlsxPivot.call`): crates/xlsx-pivot, which the sheets renderer also
//! links into its synchronous `sheet-ops` reactor.
//!
//! `call(fn, request)` takes the name of a pivot-*.ts export and its request
//! as JSON text, and answers the reply as JSON text (see xlsx-pivot's wire):
//! the binding writes and reads both itself, so `undefined`, NaN and -0
//! cross the same way on either host.
use serde_json::Value;

use crate::invoke::Args;

/// The exports of the pivot engine by name.
pub fn invoke(name: &str, args: Args<'_>) -> Result<Option<Value>, String> {
    match name {
        "call" => {
            let args = args.resolved()?;
            let function = args
                .first()
                .and_then(Value::as_str)
                .ok_or("TypeError: xlsxPivot.call: the function name is not a text")?;
            let request = args
                .get(1)
                .and_then(Value::as_str)
                .ok_or("TypeError: xlsxPivot.call: the request is not a text")?;
            Ok(Some(Value::String(xlsx_pivot::call(function, request))))
        }
        _ => Err(format!("no function xlsxPivot.{name}")),
    }
}
