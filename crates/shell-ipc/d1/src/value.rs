//! Reading a handler's arguments and building its answer, delegated to
//! [`shell_ipc_common::value`] with D1's `to_json` semantics.

pub use shell_ipc_common::value::{
    Args, as_bool, as_bytes, as_num, as_str, buffer, field, from_json, is_nullish, num, obj,
    or_null, string, thrown, to_json_d1 as to_json, truthy,
};

#[cfg(test)]
mod tests {
    use super::*;
    use shell_contract::IpcValue;

    #[test]
    fn json_round_trip_drops_undefined_properties_and_refuses_bytes() {
        let value = obj([
            ("a", num(1.0)),
            ("gone", IpcValue::Undefined),
            (
                "list",
                IpcValue::Array(vec![IpcValue::Undefined, string("x")]),
            ),
        ]);
        let json = to_json(&value).unwrap();
        assert_eq!(
            from_json(&json),
            obj([
                ("a", num(1.0)),
                ("list", IpcValue::Array(vec![IpcValue::Null, string("x")])),
            ])
        );
        assert_eq!(to_json(&obj([("b", buffer(vec![1]))])), None);
    }

    #[test]
    fn missing_arguments_and_fields_read_as_undefined() {
        let args = Args::new(vec![string("p"), IpcValue::Null]);
        assert_eq!(args.str(0), Some("p"));
        assert_eq!(args.str(1), None);
        assert_eq!(args.get(5), &IpcValue::Undefined);
        assert_eq!(field(&IpcValue::Null, "x"), &IpcValue::Undefined);
        assert!(!truthy(&num(f64::NAN)));
        assert!(truthy(&IpcValue::Array(vec![])));
    }
}
