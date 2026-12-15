//! Host buffers for PDF extraction.
use super::{Args, InvokeEnv, Value, json, read};
use pdf_converter::extract::{art, background, fonts, page, pixels, text};
pub(super) fn invoke(
    env: &mut InvokeEnv<'_>,
    name: &str,
    args: &Args<'_>,
) -> Result<Option<Value>, String> {
    let bytes = || {
        let data = env.blob(args.get(0).ok_or("missing image")?)?;
        if data.len() > 128 << 20 {
            return Err("Image exceeds PDF limit".to_string());
        }
        Ok(data)
    };
    let out = match name {
        "family" => json!(fonts::family(&read::<String>(args, 0)?)),
        "strip" => json!(fonts::strip(&read::<String>(args, 0)?)),
        "italic" => json!(fonts::italic(&read::<String>(args, 0)?)),
        "weight" => json!(fonts::weight(&read::<String>(args, 0)?)),
        "mojibake" => json!(page::mojibake(&read::<Vec<_>>(args, 0)?)),
        "safe" => json!(text::safe(&read::<String>(args, 0)?)),
        "field" => json!(text::field(
            read(args, 0)?,
            &read::<String>(args, 1)?,
            read(args, 2)?,
            read(args, 3)?
        )?),
        "glyphs" => {
            let glyphs = text::glyphs(read(args, 0)?, &read::<Vec<_>>(args, 1)?, read(args, 2)?)?;
            env.put_blob(serde_json::to_vec(&glyphs).map_err(|e| e.to_string())?)
        }
        "background" => json!(background::stack(&read::<Vec<_>>(args, 0)?, read(args, 1)?)),
        "ink" => json!(
            bytes()?
                .as_chunks::<4>()
                .0
                .iter()
                .any(|&[r, g, b, _]| r.max(g).max(b) <= 120)
        ),
        "probes" => json!(text::probes(&read::<Vec<_>>(args, 0)?)),
        "prepare" => {
            let result = text::prepare(
                read(args, 0)?,
                read(args, 1)?,
                read(args, 2)?,
                read(args, 3)?,
            );
            env.put_blob(serde_json::to_vec(&result).map_err(|e| e.to_string())?)
        }
        "finish" => {
            let result = read::<page::Page>(args, 0)?.finish(
                read(args, 1)?,
                read(args, 2)?,
                read(args, 3)?,
                read(args, 4)?,
            );
            env.put_blob(serde_json::to_vec(&result).map_err(|e| e.to_string())?)
        }
        "image" => match pixels::image(bytes()?, read(args, 1)?, read(args, 2)?, read(args, 3)?)? {
            Some((b, w, h)) => json!({"data":env.put_blob(b),"width":w,"height":h}),
            None => Value::Null,
        },
        "compose" => json!(art::compose(read(args, 0)?, read(args, 1)?)),
        "map" => json!(art::mapped(read(args, 0)?, read(args, 1)?)),
        "mirror" => json!(art::mirror(read(args, 0)?, read(args, 1)?)),
        "gain" => json!(art::gain(
            read(args, 0)?,
            read(args, 1)?,
            read(args, 2)?,
            read(args, 3)?
        )),
        "dimensions" => json!(read::<art::Crop>(args, 0)?.dimensions(
            read(args, 1)?,
            read(args, 2)?,
            read(args, 3)?
        )),
        "placement" => json!(art::placement(
            read(args, 0)?,
            read(args, 1)?,
            read(args, 2)?,
            read(args, 3)?,
            read(args, 4)?
        )),
        "png" => env.put_blob(pixels::png(bytes()?, read(args, 1)?, read(args, 2)?)?),
        "rgba" => match pixels::rgba(
            bytes()?,
            read(args, 1)?,
            read(args, 2)?,
            read(args, 3)?,
            read(args, 4)?,
        ) {
            Some(b) => env.put_blob(b),
            None => Value::Null,
        },
        "transform" => {
            match pixels::transform(bytes()?, read(args, 1)?, read(args, 2)?, read(args, 3)?)? {
                Some((b, w, h)) => json!({"rgba":env.put_blob(b),"width":w,"height":h}),
                None => Value::Null,
            }
        }
        "jpeg" => json!(pixels::jpeg(bytes()?)),
        "probe" => json!(pixels::probe(bytes()?, read(args, 1)?)),
        "white" => json!(pixels::white(bytes()?)),
        "transparent" => json!(pixels::transparent(bytes()?, read(args, 1)?)),
        _ => return Err(format!("Unknown PDF extraction operation {name}")),
    };
    Ok(Some(out))
}
