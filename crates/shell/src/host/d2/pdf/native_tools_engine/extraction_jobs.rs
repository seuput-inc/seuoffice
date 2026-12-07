//! Structure job execution and collision-safe image output.

use shell_contract::{IpcValue, runtime::CancelToken};
use shell_ipc_d2::pdf::tools::{JobFailure, JobOutcome};

use super::super::{
    binary_job,
    image_output::{self, ExtractedImage},
    job_source::{self, ipc_field, ipc_num, ipc_obj, ipc_str},
};
use super::structure;

fn fail(msg: &str) -> JobFailure {
    JobFailure::new("failed", Some(msg))
}

fn images(value: IpcValue) -> Result<Vec<ExtractedImage>, JobFailure> {
    let err = || fail("invalid PDF image result");
    let Some(IpcValue::Array(images)) = ipc_field(&value, "images") else {
        return Err(err());
    };
    images
        .iter()
        .map(|image| {
            let Some(IpcValue::Bytes(_, png)) = ipc_field(image, "png") else {
                return Err(err());
            };
            Ok(ExtractedImage {
                page: ipc_num(image, "page").ok_or_else(err)?,
                width: ipc_num(image, "width").ok_or_else(err)?,
                height: ipc_num(image, "height").ok_or_else(err)?,
                png: png.clone(),
            })
        })
        .collect()
}

pub(super) fn run(
    job: &IpcValue,
    progress: &(dyn Fn(f64, f64) + Sync),
    cancel: &CancelToken,
) -> Option<JobOutcome> {
    let op = ipc_str(job, "op")?;
    if matches!(op, "encrypt" | "decrypt" | "repair") {
        return Some(binary_job::run(job, cancel));
    }
    if !matches!(op, "tree" | "fingerprints" | "blankPages" | "images") {
        return None;
    }
    Some((|| {
        let source = job_source::load(job, cancel)?;
        let result = structure::extract(job, &source, op, progress, cancel)?;
        if cancel.is_cancelled() {
            return Err(JobFailure::new("cancelled", None));
        }
        if op == "images" {
            let dir = ipc_str(job, "outDir").ok_or_else(|| fail("invalid structure job"))?;
            let base = ipc_str(job, "baseName").ok_or_else(|| fail("invalid structure job"))?;
            let written =
                image_output::write_images(dir, base, &images(result)?, progress, cancel)?;
            return Ok(ipc_obj! {
                "docHash" => IpcValue::String(source.doc_hash),
                "outDir" => IpcValue::String(dir.to_owned()),
                "images" => written,
            });
        }
        if op == "blankPages" {
            return Ok(result);
        }
        let IpcValue::Object(mut fields) = result else {
            return Err(fail("invalid PDF structure response"));
        };
        fields.retain(|(key, _)| key != "docHash");
        fields.push(("docHash".into(), IpcValue::String(source.doc_hash)));
        Ok(IpcValue::Object(fields))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_tree_job_never_opens_its_source() {
        let cancel = CancelToken::default();
        cancel.cancel();
        let job = IpcValue::Object(vec![
            ("op".into(), IpcValue::String("tree".into())),
            (
                "source".into(),
                IpcValue::Object(vec![(
                    "pdfPath".into(),
                    IpcValue::String("/does-not-exist.pdf".into()),
                )]),
            ),
        ]);
        let failure = run(&job, &|_, _| {}, &cancel).unwrap().unwrap_err();
        assert_eq!(failure.error, "cancelled");
    }
}
