//! Moving between the IPC value and the JSON values `main-core` takes,
//! backed by `shell_ipc_common::value`.

#[cfg(test)]
pub use shell_ipc_common::value::from_json;
pub use shell_ipc_common::value::{
    arg, as_num as as_number, as_str, field, from_serde, is_plain_or_array as is_object,
    obj as object, string, strings, to_json_lossy as to_json, to_serde_lossy as to_serde,
};

#[cfg(test)]
mod tests {
    use super::*;
    use shell_contract::IpcValue;

    #[test]
    fn undefined_drops_an_object_key_and_is_null_in_an_array() {
        let value = IpcValue::Object(vec![
            ("a".into(), IpcValue::Undefined),
            (
                "b".into(),
                IpcValue::Array(vec![IpcValue::Undefined, IpcValue::Number(f64::NAN)]),
            ),
        ]);
        let json = to_json(&value).unwrap();
        assert_eq!(
            from_json(&json),
            object([("b", IpcValue::Array(vec![IpcValue::Null, IpcValue::Null]))])
        );
        assert_eq!(
            to_serde(&value).unwrap(),
            serde_json::json!({ "b": [null, null] })
        );
    }

    #[test]
    fn keys_keep_their_order_both_ways() {
        let value = object([("z", IpcValue::Number(1.0)), ("a", string("x"))]);
        assert_eq!(from_json(&to_json(&value).unwrap()), value);
        assert_eq!(from_serde(&to_serde(&value).unwrap()), value);
    }
}
