use pptx_engine::deck::{ElementFontPatch, ParagraphFormatPatch};
use shell_contract::IpcValue;

use super::super::registry::{
    bool_field, ensure_op, field, finite_num, is_hex_digits, nonnull, num, num_field,
    parse_text_align, present, str_field, string,
};

fn hex(value: Option<&IpcValue>, op: &str, name: &str) -> Result<(), String> {
    if value
        .and_then(string)
        .is_some_and(|s| is_hex_digits(s.trim(), true))
    {
        return Ok(());
    }
    let got = match value {
        Some(IpcValue::String(s)) => serde_json::to_string(s).unwrap_or_default(),
        Some(IpcValue::Number(n)) if n.is_finite() => jscompat::number_to_string(*n),
        Some(IpcValue::Bool(b)) => b.to_string(),
        Some(IpcValue::Null | IpcValue::Number(_)) => "null".into(),
        None | Some(IpcValue::Undefined) => "undefined".into(),
        Some(IpcValue::Array(_)) => "[]".into(),
        _ => "{}".into(),
    };
    Err(format!(
        "op \"{op}\": \"{name}\" must be a hex color \"#RRGGBB\" (or \"#RRGGBBAA\"), got {got}."
    ))
}

pub(super) fn validate_font(op: &IpcValue) -> Result<(), String> {
    let Some(font @ (IpcValue::Object(_) | IpcValue::Array(_))) = field(op, "font") else {
        return Err("op \"setFont\" needs \"font\": an ElementFontPatch object.".into());
    };
    if present(field(font, "color")) {
        hex(field(font, "color"), "setFont", "font.color")?;
    }
    if nonnull(field(font, "highlight")) {
        hex(field(font, "highlight"), "setFont", "font.highlight")?;
    }
    if nonnull(field(font, "letterSpacingPt")) {
        let n = finite_num(
            field(font, "letterSpacingPt"),
            "setFont",
            "font.letterSpacingPt",
        )?;
        ensure_op!(
            n.abs() <= 4000.0,
            "op \"setFont\": \"font.letterSpacingPt\" must be -4000..4000 (points)."
        );
    }
    if present(field(font, "fontSizePt")) {
        let n = finite_num(field(font, "fontSizePt"), "setFont", "font.fontSizePt")?;
        ensure_op!(
            (1.0..=4000.0).contains(&n),
            "op \"setFont\": \"font.fontSizePt\" must be 1..4000 (points)."
        );
    }
    if present(field(font, "fontSizeStep")) {
        let step = field(font, "fontSizeStep");
        ensure_op!(
            !present(field(font, "fontSizePt"))
                && matches!(step.and_then(|s| num_field(s, "dir")), Some(1.0 | -1.0))
                && matches!(
                    step.and_then(|s| str_field(s, "mode")),
                    Some("point" | "ladder")
                ),
            "op \"setFont\": \"font.fontSizeStep\" must be {{ dir: 1 | -1, mode: \"ladder\" | \"point\" }} and cannot be combined with \"font.fontSizePt\"."
        );
    }
    Ok(())
}

pub(super) fn font_patch(font: &IpcValue) -> ElementFontPatch {
    let nullable_string =
        |v: Option<&IpcValue>| present(v).then(|| v.and_then(string).map(str::to_owned));
    let nullable_number = |v: Option<&IpcValue>| present(v).then(|| num(v));
    ElementFontPatch {
        font_family: str_field(font, "fontFamily").map(str::to_owned),
        font_size_pt: num_field(font, "fontSizePt"),
        strike: bool_field(font, "strike"),
        bold: bool_field(font, "bold"),
        italic: bool_field(font, "italic"),
        underline: bool_field(font, "underline"),
        color: str_field(font, "color").map(str::to_owned),
        highlight: nullable_string(field(font, "highlight")),
        letter_spacing_pt: nullable_number(field(font, "letterSpacingPt")),
    }
}

pub(super) fn font_step(step: &IpcValue, value: Option<f64>) -> f64 {
    const LADDER: &[f64] = &[
        8., 9., 10., 10.5, 11., 12., 14., 16., 18., 20., 24., 28., 32., 36., 40., 44., 48., 54.,
        60., 66., 72., 80., 88., 96.,
    ];
    let from = value.filter(|n| n.is_finite()).unwrap_or(18.0);
    let dir = num_field(step, "dir").unwrap_or(1.0);
    if str_field(step, "mode") == Some("point") {
        return (from + dir).clamp(1.0, 4000.0);
    }
    if dir > 0.0 {
        if from >= 96.0 {
            (from + 8.0).min(4000.0)
        } else if from < 8.0 {
            (from + 1.0).min(8.0)
        } else {
            LADDER.iter().copied().find(|n| *n > from).unwrap_or(18.0)
        }
    } else if from > 96.0 {
        (from - 8.0).max(96.0)
    } else if from <= 8.0 {
        (from - 1.0).max(1.0)
    } else {
        LADDER
            .iter()
            .rev()
            .copied()
            .find(|n| *n < from)
            .unwrap_or(8.0)
    }
}

pub(super) fn validate_format(op: &IpcValue) -> Result<(), String> {
    let Some(fmt @ (IpcValue::Object(_) | IpcValue::Array(_))) = field(op, "format") else {
        return Err(
            "op \"setParagraphFormat\" needs \"format\": a ParagraphFormatPatch object.".into(),
        );
    };
    for (key, min, max) in [
        ("lineSpacingPct", 0., 13200.),
        ("spaceBeforePt", 0., 1584.),
        ("spaceAfterPt", 0., 1584.),
        ("bulletSizePct", 25., 400.),
        ("bulletHangEmu", 0., 51206400.),
    ] {
        if present(field(fmt, key)) {
            let label = format!("format.{key}");
            let n = finite_num(field(fmt, key), "setParagraphFormat", &label)?;
            ensure_op!(
                (min..=max).contains(&n),
                "op \"setParagraphFormat\": \"{label}\" must be {min}..{max}."
            );
        }
    }
    if present(field(fmt, "bulletColor")) {
        hex(
            field(fmt, "bulletColor"),
            "setParagraphFormat",
            "format.bulletColor",
        )?;
    }
    for key in ["bulletChar", "bulletFont", "numType"] {
        ensure_op!(
            !present(field(fmt, key)) || str_field(fmt, key).is_some(),
            "op \"setParagraphFormat\": \"format.{key}\" must be a string."
        );
    }
    if present(field(fmt, "startAt")) {
        let n = finite_num(
            field(fmt, "startAt"),
            "setParagraphFormat",
            "format.startAt",
        )?;
        ensure_op!(
            n >= 1.0 && n.fract() == 0.0,
            "op \"setParagraphFormat\": \"format.startAt\" must be an integer >= 1."
        );
    }
    if str_field(fmt, "bullet") == Some("blip") {
        let image = field(fmt, "bulletImage");
        ensure_op!(
            image.and_then(|i| str_field(i, "base64")).is_some()
                && image.and_then(|i| str_field(i, "ext")).is_some(),
            "op \"setParagraphFormat\": bullet \"blip\" needs \"format.bulletImage\": {{ base64, ext }}."
        );
    }
    ensure_op!(
        !present(field(fmt, "rtl")) || bool_field(fmt, "rtl").is_some(),
        "op \"setParagraphFormat\": \"format.rtl\" must be a boolean."
    );
    Ok(())
}

pub(super) fn paragraph_patch(fmt: &IpcValue) -> ParagraphFormatPatch {
    let s = |key| str_field(fmt, key).map(str::to_owned);
    ParagraphFormatPatch {
        bullet: s("bullet"),
        num_type: s("numType"),
        start_at: num_field(fmt, "startAt"),
        bullet_blip: None,
        bullet_char: s("bulletChar"),
        bullet_font: s("bulletFont"),
        bullet_hang_emu: num_field(fmt, "bulletHangEmu"),
        bullet_size_pct: num_field(fmt, "bulletSizePct"),
        bullet_color: s("bulletColor"),
        line_spacing_pct: num_field(fmt, "lineSpacingPct"),
        space_before_pt: num_field(fmt, "spaceBeforePt"),
        space_after_pt: num_field(fmt, "spaceAfterPt"),
        align: parse_text_align(fmt),
        rtl: bool_field(fmt, "rtl"),
        indent_delta: num_field(fmt, "indentDelta"),
    }
}
