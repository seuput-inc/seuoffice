use jscompat::JsNum;
use pptx_engine::insert::{self, NewPictureOptions};
use pptx_engine::media_insert::{
    self, MediaBytes, Model3dView, NewMediaKind, NewMediaOptions, NewModel3dOptions,
};
use pptx_engine::narration::{self, NarrationAudio};
use pptx_engine::types::{Model3dRotation, SlideElement};
use shell_contract::IpcValue;
use shell_ipc_d1::slides::engine::TxnRecord;

use super::super::registry::{
    OpContext, SlideTarget, decode_media_bytes, ensure_op, field, is_true, nonempty_str, now_ms,
    num_field, op_name, parse_emu_rect, present, record, resolve_element, resolve_element_id,
    resolve_media_ext, resolve_slide, slide_elements, str_field, text,
};

fn poster(op: &IpcValue) -> Result<Option<MediaBytes>, String> {
    let Some(p) = field(op, "poster").filter(|p| {
        !matches!(
            p,
            IpcValue::Null | IpcValue::Undefined | IpcValue::Bool(false)
        )
    }) else {
        return Ok(None);
    };
    let data = field(p, "bytes");
    let extension = resolve_media_ext(data, field(p, "ext"), true);
    let data = decode_media_bytes(data, "addMedia", "poster.bytes")?;
    let ext = extension
        .ok_or_else(|| "op \"addMedia\" needs \"poster.ext\" when a poster is given.".to_owned())?;
    Ok(Some(MediaBytes { bytes: data, ext }))
}

fn known(name: &str) -> bool {
    matches!(
        name,
        "addPicture"
            | "replacePicture"
            | "addMedia"
            | "addNarration"
            | "clearNarration"
            | "addModel3d"
            | "setModel3dView"
    )
}

fn media_ext(op: &IpcValue, name: &str) -> Option<String> {
    if matches!(name, "addPicture" | "replacePicture" | "addMedia") {
        resolve_media_ext(field(op, "bytes"), field(op, "ext"), true)
    } else {
        nonempty_str(op, "ext").map(str::to_owned)
    }
}

fn validate_inner(op: &IpcValue, ctx: &mut OpContext<'_>) -> Result<(), String> {
    let name = op_name(op);
    if matches!(name, "replacePicture" | "setModel3dView") {
        let (target, index) = resolve_element(ctx, op, false)?;
        if name == "setModel3dView" {
            let el = &slide_elements(ctx.slide(&target))[index];
            ensure_op!(
                matches!(el, SlideElement::Picture(p) if p.model3d.is_some()),
                "op \"setModel3dView\": element \"{}\" is not a 3D model.",
                el.id()
            );
            for axis in ["ax", "ay", "az"] {
                ensure_op!(
                    num_field(op, axis).is_some_and(f64::is_finite),
                    "op \"setModel3dView\": \"{axis}\" must be a finite number."
                );
            }
            if let Some(p) = field(op, "poster").filter(|v| present(Some(v))) {
                decode_media_bytes(Some(p), name, "poster")?;
                ensure_op!(
                    nonempty_str(op, "posterExt").is_some(),
                    "op \"setModel3dView\" needs \"posterExt\" with \"poster\"."
                );
            }
            return Ok(());
        }
    } else {
        resolve_slide(ctx, op, false)?;
    }
    if name == "clearNarration" {
        return Ok(());
    }
    if matches!(name, "addPicture" | "addMedia" | "addModel3d") {
        parse_emu_rect(op, "offset", false)?;
    }
    decode_media_bytes(field(op, "bytes"), name, "bytes")?;
    ensure_op!(
        name != "addMedia" || matches!(str_field(op, "kind"), Some("audio" | "video")),
        "op \"addMedia\" needs \"kind\": \"video\" or \"audio\"."
    );
    if media_ext(op, name).is_none() {
        return Err(match name {
            "addPicture" => {
                "op \"addPicture\" needs \"ext\": the image extension (png/jpg/…).".into()
            }
            "replacePicture" => "op \"replacePicture\" needs \"ext\": the image extension.".into(),
            _ => format!("op \"{name}\" needs \"ext\"."),
        });
    }
    if name == "addMedia" {
        poster(op)?;
    }
    ensure_op!(
        name != "addNarration" || num_field(op, "durationMs").is_some_and(f64::is_finite),
        "op \"addNarration\": \"durationMs\" must be a finite number."
    );
    Ok(())
}

pub(super) fn validate(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<(), String>> {
    known(op_name(op)).then(|| validate_inner(op, ctx))
}

pub(super) fn apply(op: &IpcValue, ctx: &mut OpContext<'_>) -> Option<Result<TxnRecord, String>> {
    known(op_name(op)).then(|| {
        validate_inner(op, ctx)?;
        let name = op_name(op);
        let mut result = record(op);
        let (target, id) = if matches!(name, "replacePicture" | "setModel3dView") {
            let (target, _, id) = resolve_element_id(ctx, op, false)?;
            (target, id)
        } else {
            (resolve_slide(ctx, op, false)?, String::new())
        };
        let SlideTarget::Slide(index) = target else { unreachable!() };
        if name == "clearNarration" {
            narration::clear_narration(ctx.opened, index)?;
            return Ok(result);
        }
        let uuid = jscompat::random_uuid();
        if name == "setModel3dView" {
            let poster = field(op, "poster")
                .filter(|v| present(Some(v)))
                .map(|v| {
                    Ok::<_, String>(MediaBytes {
                        bytes: decode_media_bytes(Some(v), name, "poster")?,
                        ext: str_field(op, "posterExt").unwrap_or("").into(),
                    })
                })
                .transpose()?;
            let view = Model3dView {
                rot: Model3dRotation {
                    ax: JsNum(num_field(op, "ax").unwrap_or_default()),
                    ay: JsNum(num_field(op, "ay").unwrap_or_default()),
                    az: JsNum(num_field(op, "az").unwrap_or_default()),
                },
                poster,
            };
            ensure_op!(
                media_insert::set_model3d_view(ctx.opened, index, &id, &view)?,
                "op \"setModel3dView\": element \"{id}\" could not be turned."
            );
            return Ok(result);
        }
        let data = decode_media_bytes(field(op, "bytes"), name, "bytes")?;
        let extension = media_ext(op, name).unwrap_or_default();
        let label = nonempty_str(op, "name").map(str::to_owned);
        let created = match name {
            "addPicture" => {
                let opts = NewPictureOptions {
                    bytes: data,
                    ext: extension.clone(),
                    offset: parse_emu_rect(op, "offset", false)?,
                    name: label,
                    descr: nonempty_str(op, "descr").map(str::to_owned),
                };
                let picture = insert::add_picture(ctx.opened, index, &opts, &uuid, now_ms()?)?
                    .ok_or_else(|| format!("op \"addPicture\": unsupported image format \".{extension}\" (png/jpg/jpeg/gif/bmp/webp/tif supported)."))?;
                Some(picture.id.as_deref().expect("inserted picture has an id").to_owned())
            }
            "replacePicture" => {
                ensure_op!(
                    pptx_engine::deck::shape::replace_picture_bytes(
                        ctx.opened, index, &id, &data, &extension, is_true(op, "keepSrcRect"),
                    )?,
                    "op \"replacePicture\": element \"{id}\" is not a picture or the format \".{extension}\" is unsupported."
                );
                None
            }
            "addMedia" => {
                let opts = NewMediaOptions {
                    kind: if str_field(op, "kind") == Some("video") { NewMediaKind::Video } else { NewMediaKind::Audio },
                    bytes: data,
                    ext: extension,
                    poster: poster(op)?,
                    offset: parse_emu_rect(op, "offset", false)?,
                    name: label,
                };
                Some(media_insert::add_media(ctx.opened, index, &opts, &uuid)?
                    .ok_or_else(|| "op \"addMedia\": the media could not be embedded.".to_owned())?)
            }
            "addNarration" => {
                let audio = NarrationAudio {
                    bytes: data,
                    ext: extension,
                    duration_ms: JsNum(num_field(op, "durationMs").unwrap_or_default()),
                };
                let id = narration::add_narration(ctx.opened, index, &audio, &uuid)?
                    .ok_or_else(|| "op \"addNarration\": the narration could not be embedded.".to_owned())?;
                narration::set_show_narration(ctx.opened)?;
                Some(id)
            }
            "addModel3d" => {
                let model_poster: Option<MediaBytes> = field(op, "poster")
                    .filter(|v| !matches!(v, IpcValue::Undefined | IpcValue::Null | IpcValue::Bool(false)))
                    .map(super::ipc_de::decode)
                    .transpose()?;
                let opts = NewModel3dOptions {
                    bytes: data,
                    ext: extension,
                    poster: model_poster,
                    offset: parse_emu_rect(op, "offset", false)?,
                    name: label,
                    rot: None,
                };
                Some(media_insert::add_model3d(ctx.opened, index, &opts, &uuid)?
                    .ok_or_else(|| "op \"addModel3d\": the model could not be embedded.".to_owned())?)
            }
            _ => unreachable!(),
        };
        result.created = created.map(|id| vec![text(id)]);
        Ok(result)
    })
}

#[cfg(test)]
mod tests {
    use super::super::super::registry::ipc_obj;
    use super::*;

    #[test]
    fn media_data_urls_decode_and_hint_extension() {
        let input = text("data:image/png;base64, aGk= ");
        assert_eq!(
            decode_media_bytes(Some(&input), "addPicture", "bytes").unwrap(),
            b"hi"
        );
        assert_eq!(
            resolve_media_ext(Some(&input), None, true).as_deref(),
            Some("png")
        );
        assert_eq!(
            resolve_media_ext(Some(&text("data:image/svg+xml;base64,aGk=")), None, true),
            None
        );
        assert!(
            decode_media_bytes(Some(&text("!!!!")), "addMedia", "bytes")
                .unwrap_err()
                .contains("bytes")
        );
    }

    #[test]
    fn image_data_url_lands_and_unsupported_image_reports_format() {
        let bytes = pptx_engine::blank::create_blank_pptx(0.0).unwrap();
        let mut opened = pptx_engine::deck::open_pptx(&bytes).unwrap();
        let mut ctx = OpContext::new(&mut opened);
        let input = ipc_obj! {
            "op" => text("addPicture"),
            "target" => ipc_obj! { "slide" => IpcValue::Number(0.0) },
            "offset" => ipc_obj! {
                "x" => IpcValue::Number(0.0), "y" => IpcValue::Number(0.0),
                "cx" => IpcValue::Number(100.0), "cy" => IpcValue::Number(100.0),
            },
            "bytes" => text("data:image/png;base64,aGk="),
        };
        validate(&input, &mut ctx).unwrap().unwrap();
        let record = apply(&input, &mut ctx).unwrap().unwrap();
        assert_eq!(record.created.unwrap().len(), 1);
        let mut unsupported = input.clone();
        if let IpcValue::Object(fields) = &mut unsupported {
            fields.push(("ext".into(), text("svg")));
        }
        let error = apply(&unsupported, &mut ctx).unwrap().unwrap_err();
        assert!(error.contains("unsupported image format \".svg\""));
    }
}
