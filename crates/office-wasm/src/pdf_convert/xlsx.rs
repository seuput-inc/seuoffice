use super::{Args, InvokeEnv, read};
use pdf_converter::xlsx;
use serde_json::{Value, json};

pub(super) fn invoke(
    env: &mut InvokeEnv<'_>,
    name: &str,
    args: &Args<'_>,
) -> Result<Option<Value>, String> {
    let output = match name {
        "parse" => xlsx::parse(&read::<String>(args, 0)?),
        "flatten" => json!(xlsx::flatten(&read(args, 0)?)),
        "width" => json!(xlsx::width(read(args, 0)?)),
        "groups" => json!(xlsx::groups(&read::<Vec<_>>(args, 0)?)),
        "split" => json!(xlsx::split(read(args, 0)?)?),
        "normalize" | "worksheet" => {
            let mut sheet = read::<Value>(args, 0)?;
            let warnings = xlsx::normalize(&mut sheet);
            if name == "worksheet" {
                json!(xlsx::worksheet(&sheet)?)
            } else {
                json!({"sheet":sheet,"warnings":warnings})
            }
        }
        "rebuild" => {
            let pages = read::<Vec<_>>(args, 0)?;
            let furniture = read::<Vec<_>>(args, 1)?;
            let workbook = xlsx::rebuild(&pages, &furniture, env.now_ms)?;
            let mut result =
                json!({"xlsx":env.put_blob(workbook.bytes),"warnings":workbook.warnings});
            result["sheets"] = Value::Array(workbook.sheets);
            result
        }
        _ => return Err(format!("no function pdfConvert.xlsx.{name}")),
    };
    Ok(Some(output))
}
