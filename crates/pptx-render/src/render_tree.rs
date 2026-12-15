//! JSON render nodes use the same optional fields as the canvas adapter.
use serde_json::Value;

pub(crate) fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
pub(crate) fn set(v: &mut Value, key: &str, value: Value) {
    if !value.is_null()
        && let Some(map) = v.as_object_mut()
    {
        map.insert(key.into(), value);
    }
}
pub(crate) fn copy(v: &mut Value, src: &Value, keys: &[&str]) {
    for &key in keys {
        if jscompat::value_truthy(src.get(key)) {
            set(v, key, src[key].clone())
        }
    }
}
