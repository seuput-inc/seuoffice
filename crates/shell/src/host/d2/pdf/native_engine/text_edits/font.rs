//! Resolve, subset and prepare the installed fonts used by inserted PDF text.
use crate::host::d2::pdf::native_callbacks::{font_env, subset_font};
use main_core::pdf::{
    font_cmap::font_covers_text,
    font_locate::{FontLocator, is_truetype},
    font_subset::identity_cff_charset,
};
use shell_contract::runtime::CancelToken;

pub(super) struct InsertFont {
    pub bytes: Vec<u8>,
    pub truetype: bool,
    pub synthetic_bold: bool,
}
macro_rules! font_paths {
    ($(($id:literal, $b:literal, $i:literal) => [$mac:literal, $win:literal, $lin:literal];)*) => {
        fn selected_paths(id: &str, bold: bool, italic: bool) -> Option<[&'static str; 3]> {
            match (id, bold, italic) {
                $(($id, $b, $i) => Some([
                    concat!("/System/Library/Fonts/Supplemental/", $mac, ".ttf"),
                    concat!("C:\\Windows\\Fonts\\", $win, ".ttf"),
                    concat!("/usr/share/fonts/truetype/liberation/Liberation", $lin, ".ttf"),
                ]),)*
                _ => None,
            }
        }
    };
}
font_paths! {
    ("arial", false, false) => ["Arial", "arial", "Sans-Regular"];
    ("arial", true, false) => ["Arial Bold", "arialbd", "Sans-Bold"];
    ("arial", false, true) => ["Arial Italic", "ariali", "Sans-Italic"];
    ("arial", true, true) => ["Arial Bold Italic", "arialbi", "Sans-BoldItalic"];
    ("times", false, false) => ["Times New Roman", "times", "Serif-Regular"];
    ("times", true, false) => ["Times New Roman Bold", "timesbd", "Serif-Bold"];
    ("times", false, true) => ["Times New Roman Italic", "timesi", "Serif-Italic"];
    ("times", true, true) => ["Times New Roman Bold Italic", "timesbi", "Serif-BoldItalic"];
    ("courier", false, false) => ["Courier New", "cour", "Mono-Regular"];
    ("courier", true, false) => ["Courier New Bold", "courbd", "Mono-Bold"];
    ("courier", false, true) => ["Courier New Italic", "couri", "Mono-Italic"];
    ("courier", true, true) => ["Courier New Bold Italic", "courbi", "Mono-BoldItalic"];
}
pub(super) fn chosen(id: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
    selected_paths(id, bold, italic)?
        .into_iter()
        .find_map(|p| std::fs::read(p).ok())
}
pub(super) fn fallback(text: &str) -> Option<Vec<u8>> {
    for path in [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "C:\\Windows\\Fonts\\arialuni.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path)
            && font_covers_text(&bytes, text)
        {
            return Some(bytes);
        }
    }
    let mut locator = FontLocator::new(font_env());
    macro_rules! pairs { ($($a:literal => $b:literal),* $(,)?) => { [$(($a, $b)),*] }; }
    for (ps, family) in pairs!(
        "ArialMT" => "Arial", "SegoeUI" => "Segoe UI", "Helvetica" => "Helvetica",
        "MicrosoftYaHei" => "Microsoft YaHei", "SimSun" => "SimSun",
        "PingFangSC-Regular" => "PingFang SC", "HiraginoSans-W3" => "Hiragino Sans",
        "YuGothic-Regular" => "Yu Gothic", "MSGothic" => "MS Gothic",
        "MalgunGothic" => "Malgun Gothic", "AppleSDGothicNeo-Regular" => "Apple SD Gothic Neo",
        "NotoSansCJKsc-Regular" => "Noto Sans CJK SC", "DejaVuSans" => "DejaVu Sans",
        "LiberationSans-Regular" => "Liberation Sans",
    ) {
        if let Some(bytes) = locator.find_system_font(ps, family)
            && font_covers_text(&bytes, text)
        {
            return Some(bytes);
        }
    }
    locator.find_font_covering(text)
}
pub(super) fn subset(font: &[u8], text: &str, cancel: &CancelToken) -> Result<Vec<u8>, String> {
    subset_font(font, text, cancel, "invalid PDF font subset response")
}
pub(super) fn resolve_insert(
    id: Option<&str>,
    bold: bool,
    italic: bool,
    text: &str,
    cancel: &CancelToken,
) -> Result<InsertFont, String> {
    let drawn = text.replace('\n', "");
    if let Some(id) = id.filter(|s| !s.is_empty()) {
        let variants = if bold || italic {
            vec![(bold, italic), (false, false)]
        } else {
            vec![(false, false)]
        };
        for (is_bold, is_italic) in variants {
            if let Some(bytes) =
                chosen(id, is_bold, is_italic).filter(|b| font_covers_text(b, &drawn))
            {
                let bytes = subset(&bytes, &drawn, cancel)?;
                return Ok(InsertFont {
                    truetype: is_truetype(&bytes),
                    bytes,
                    synthetic_bold: bold && !is_bold,
                });
            }
        }
    }
    let bytes =
        fallback(&drawn).ok_or("the replacement contains characters no available font can draw")?;
    let bytes = subset(&bytes, &drawn, cancel)?;
    let truetype = is_truetype(&bytes);
    let bytes = match identity_cff_charset(&bytes) {
        Ok(v) => v,
        Err(_) if truetype => bytes,
        Err(_) => return Err("the fallback font for this text could not be embedded".into()),
    };
    Ok(InsertFont {
        bytes,
        truetype,
        synthetic_bold: bold,
    })
}
