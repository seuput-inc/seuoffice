//! IPC values to and from `main-core`'s JSON values, which hold what the
//! TypeScript handlers saw as plain objects. `undefined` is `None` at the top
//! and, as `JSON.stringify` writes it, dropped from objects and `null` in
//! arrays. Bytes and dates have no JSON form; a handler that takes them reads
//! the `IpcValue` itself.

use jscompat::JsonValue;
use shell_contract::IpcValue;

pub use shell_ipc_common::value::{from_json, to_json_strict as to_json};

/// The `index`th argument, `None` when absent or `undefined`
pub fn arg(args: &[IpcValue], index: usize) -> Option<JsonValue> {
    args.get(index).and_then(to_json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undefined_leaves_objects_and_is_null_in_arrays() {
        let value = IpcValue::Object(vec![
            ("a".into(), IpcValue::Undefined),
            (
                "b".into(),
                IpcValue::Array(vec![IpcValue::Undefined, IpcValue::Number(1.0)]),
            ),
        ]);
        let json = to_json(&value).unwrap();
        assert_eq!(
            from_json(&json),
            IpcValue::Object(vec![(
                "b".into(),
                IpcValue::Array(vec![IpcValue::Null, IpcValue::Number(1.0)])
            )])
        );
        assert_eq!(to_json(&IpcValue::Undefined), None);
    }
}
