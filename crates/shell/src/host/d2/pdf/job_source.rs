//! Read a structure job's already-authorized source on the native side.

use sha2::{Digest, Sha256};
use shell_contract::{IpcValue, runtime::CancelToken};
use shell_ipc_d2::pdf::tools::JobFailure;

pub(super) struct Source {
    pub bytes: Vec<u8>,
    pub doc_hash: String,
}

pub(crate) fn ipc_field<'a>(value: &'a IpcValue, key: &str) -> Option<&'a IpcValue> {
    match value {
        IpcValue::Object(fields) => fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value),
        _ => None,
    }
}
pub(crate) fn ipc_as_str(value: Option<&IpcValue>) -> Option<&str> {
    match value {
        Some(IpcValue::String(value)) => Some(value),
        _ => None,
    }
}
pub(crate) fn ipc_as_num(value: Option<&IpcValue>) -> Option<f64> {
    match value {
        Some(IpcValue::Number(value)) => Some(*value),
        _ => None,
    }
}
pub(crate) fn ipc_as_bool(value: Option<&IpcValue>) -> Option<bool> {
    match value {
        Some(IpcValue::Bool(value)) => Some(*value),
        _ => None,
    }
}
pub(crate) fn ipc_as_array(value: Option<&IpcValue>) -> &[IpcValue] {
    match value {
        Some(IpcValue::Array(values)) => values,
        _ => &[],
    }
}
pub(crate) fn ipc_str<'a>(value: &'a IpcValue, key: &str) -> Option<&'a str> {
    ipc_as_str(ipc_field(value, key))
}
pub(crate) fn ipc_num(value: &IpcValue, key: &str) -> Option<f64> {
    ipc_as_num(ipc_field(value, key))
}
pub(crate) fn ipc_array<'a>(value: &'a IpcValue, key: &str) -> &'a [IpcValue] {
    ipc_as_array(ipc_field(value, key))
}
pub(crate) fn ipc_field_or<'a>(value: &'a IpcValue, key: &str) -> &'a IpcValue {
    ipc_field(value, key).unwrap_or(&IpcValue::Undefined)
}
pub(crate) fn ipc_str_or<'a>(value: &'a IpcValue, key: &str) -> &'a str {
    ipc_str(value, key).unwrap_or("")
}
pub(crate) fn ipc_num_or(value: &IpcValue, key: &str) -> f64 {
    ipc_num(value, key).unwrap_or(0.0)
}
pub(crate) fn ipc_flag(value: &IpcValue, key: &str) -> bool {
    matches!(ipc_field(value, key), Some(IpcValue::Bool(true)))
}
pub(crate) fn ipc_as_rect(value: Option<&IpcValue>) -> Option<[f64; 4]> {
    let values = ipc_as_array(value);
    if values.len() != 4 {
        return None;
    }
    Some([
        ipc_as_num(values.first())?,
        ipc_as_num(values.get(1))?,
        ipc_as_num(values.get(2))?,
        ipc_as_num(values.get(3))?,
    ])
}
pub(crate) fn ipc_page_index(value: Option<&IpcValue>) -> Option<usize> {
    let n = ipc_as_num(value)?;
    if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 {
        Some(n as usize)
    } else {
        None
    }
}
macro_rules! ipc_obj {
    ($($key:expr => $val:expr),* $(,)?) => {
        shell_contract::IpcValue::Object(vec![$(($key.into(), $val)),*])
    };
}
pub(crate) use ipc_obj;

pub(super) fn load(job: &IpcValue, cancel: &CancelToken) -> Result<Source, JobFailure> {
    if cancel.is_cancelled() {
        return Err(JobFailure::new("cancelled", None));
    }
    let path = ipc_field(job, "source").and_then(|source| ipc_field(source, "pdfPath"));
    let Some(IpcValue::String(path)) = path else {
        return Err(JobFailure::new("failed", Some("invalid PDF job source")));
    };
    let bytes = std::fs::read(path).map_err(|error| {
        JobFailure::new(
            "failed",
            Some(&main_core::node_fs::node_error(&error, "open", path).message),
        )
    })?;
    if cancel.is_cancelled() {
        return Err(JobFailure::new("cancelled", None));
    }
    let doc_hash = format!("{:x}", Sha256::digest(&bytes));
    Ok(Source { bytes, doc_hash })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_job_does_not_open_source() {
        let token = CancelToken::default();
        token.cancel();
        let job = IpcValue::Object(vec![(
            "source".into(),
            IpcValue::Object(vec![(
                "pdfPath".into(),
                IpcValue::String("/missing.pdf".into()),
            )]),
        )]);
        let failure = match load(&job, &token) {
            Ok(_) => panic!("cancelled job read a source"),
            Err(failure) => failure,
        };
        assert_eq!(failure.error, "cancelled");
    }
}
