//! Functions of the engines called by name, for the gate. Each group of ported
//! modules has a module here that answers to `<group>.<TypeScript name>`.

use ooxml_pkg::Package;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Declarative dispatch macro for `calls/*` modules.
///
/// Forms:
/// - `wasm_fn! { func, text, args; ... }` -> `Returned` (default `_ => Err(format!("no function {func}"))`, or trailing `_ => expr;`)
/// - `wasm_fn! { opt; func, text, args; ... }` -> `Option<Returned>` (`_ => None`)
/// - `wasm_fn! { deck; func, opened, args; ... }` -> `Result<Value, String>` (for `deck_op` closures)
macro_rules! wasm_fn {
    (@arm val ($e:expr $(,)?)) => { crate::calls::value($e) };
    (@arm opt ($e:expr $(,)?)) => { crate::calls::optional($e) };
    (@arm err ($e:expr $(,)?)) => { crate::calls::value($e.map_err(|error| error.to_string())?) };
    (@arm opt_err ($e:expr $(,)?)) => { crate::calls::optional($e.map_err(|error| error.to_string())?) };
    (@arm raw $b:block) => { $b };
    (@arm call ($e:expr $(,)?)) => { $e };

    (@darm val ($e:expr $(,)?)) => { crate::calls::to_val($e) };
    (@darm err ($e:expr $(,)?)) => { crate::calls::to_val($e.map_err(|error| error.to_string())?) };
    (@darm raw $b:block) => { $b };
    (@darm call ($e:expr $(,)?)) => { $e };

    (opt; $func:ident; $( $key:literal => $kind:ident $body:tt );* $(;)?) => {
        match $func {
            $( $key => Some(wasm_fn!(@arm $kind $body)), )*
            _ => None,
        }
    };
    (deck; $func:ident; $( $key:literal => $kind:ident $body:tt );* $(;)? _ => $fb:expr $(;)?) => {
        match $func {
            $( $key => wasm_fn!(@darm $kind $body), )*
            _ => $fb,
        }
    };
    (deck; $func:ident; $( $key:literal => $kind:ident $body:tt );* $(;)?) => {
        match $func {
            $( $key => wasm_fn!(@darm $kind $body), )*
            _ => Err(format!("no function {}", $func)),
        }
    };
    ($func:ident; $( $key:literal => $kind:ident $body:tt );* $(;)? _ => $fb:expr $(;)?) => {
        match $func {
            $( $key => wasm_fn!(@arm $kind $body), )*
            _ => $fb,
        }
    };
    ($func:ident; $( $key:literal => $kind:ident $body:tt );* $(;)?) => {
        match $func {
            $( $key => wasm_fn!(@arm $kind $body), )*
            _ => Err(format!("no function {}", $func)),
        }
    };
}

/// Declarative constant lookup table returning `Returned`.
#[allow(unused_macros)]
macro_rules! const_dispatch {
    ($name:expr; $( $key:literal => $val:expr ),* $(,)?) => {
        match $name {
            $( $key => crate::calls::value($val), )*
            other => Err(format!("no constant {other}")),
        }
    };
}

macro_rules! calls_groups {
    ( $( $(#[$meta:meta])* $vis:vis mod $m:ident => $key:literal; )* ) => {
        $( $(#[$meta])* $vis mod $m; )*

        /// `None` where no group of that name is built in.
        pub fn dispatch(name: &str, text: &str, args: &Value) -> Option<Returned> {
            let (group, function) = name.split_once('.')?;
            match group {
                $( $key => Some($m::dispatch(function, text, args)), )*
                _ => None,
            }
        }
    };
}

mod pptx_deck;

calls_groups! {
    mod altchunk => "altchunk";
    mod blank => "blank";
    mod blockpasses => "blockpasses";
    mod char_class => "charclass";
    mod chart => "chart";
    mod checkbox => "checkbox";
    mod docprops => "docprops";
    mod drawing => "drawing";
    mod fielddisplay => "fielddisplay";
    mod fields => "fields";
    mod gen_drawing => "genDrawing";
    mod gen_drawing_build => "genDrawingBuild";
    mod gen_fields => "genFields";
    mod gen_paragraph => "genParagraph";
    mod gen_props => "genProps";
    mod gen_rpr => "genRpr";
    mod gen_runs => "genRuns";
    mod gen_table => "genTable";
    mod gen_text => "genText";
    mod hidden_content => "hiddenContent";
    mod images => "images";
    mod ink => "ink";
    mod markers => "markers";
    mod math => "math";
    mod odt_assemble => "odtAssemble";
    mod odt_core => "odtCore";
    mod odt_objects => "odtObjects";
    mod odt_page => "odtPage";
    mod odt_table => "odtTable";
    mod odt_text => "odtText";
    mod parse => "parse";
    mod pptx_anim => "pptxAnim";
    mod pptx_bytes => "pptxBytes";
    mod pptx_chart => "pptxChart";
    mod pptx_deckcore => "pptxDeckcore";
    mod pptx_deckgroups => "pptxDeckgroups";
    mod pptx_deckshape => "pptxDeckshape";
    mod pptx_deckslides => "pptxDeckslides";
    mod pptx_decktables => "pptxDecktables";
    mod pptx_decktext => "pptxDecktext";
    mod pptx_generate => "pptxGenerate";
    mod pptx_geom => "pptxGeom";
    mod pptx_ident => "pptxIdent";
    mod pptx_insert => "pptxInsert";
    mod pptx_layout => "pptxLayout";
    mod pptx_layouts => "pptxLayouts";
    mod pptx_leaves => "pptxLeaves";
    mod pptx_media => "pptxMedia";
    mod pptx_mtx => "pptxMtx";
    mod pptx_package => "pptxPackage";
    mod pptx_packageparts => "pptxPackageparts";
    mod pptx_parse => "pptxParse";
    mod pptx_placeholder => "pptxPlaceholder";
    mod pptx_roundtrip => "pptxRoundtrip";
    mod pptx_tables => "pptxTables";
    mod pptx_tablestyle => "pptxTablestyle";
    mod pptx_theme => "pptxTheme";
    mod pptx_xml => "pptxXml";
    mod resolve => "resolve";
    mod revision => "revision";
    pub(crate) mod save => "save";
    mod section => "section";
    mod vml => "vml";
    mod withheld => "withheld";
    mod xml_tag => "xmltag";
}

/// What a call gives: a value, nothing where the TypeScript function returns
/// `undefined`, or an error where it throws.
pub type Returned = Result<Option<Value>, String>;

/// A returned value. A `None` inside it is `null`.
pub fn value(result: impl Serialize) -> Returned {
    serde_json::to_value(result)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// Serializes `result` to a JSON `Value`.
#[allow(dead_code)]
pub fn to_val(result: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(result).map_err(|error| error.to_string())
}

/// For a function that returns `undefined` where Rust has `None`.
pub fn optional(result: Option<impl Serialize>) -> Returned {
    result.map_or(Ok(None), value)
}

/// The argument `key`; `None` where it is absent or null.
pub fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<Option<T>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| format!("the {key} argument: {error}")),
    }
}

pub fn required<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T, String> {
    arg(args, key)?.ok_or_else(|| format!("the {key} argument is missing"))
}

#[allow(dead_code)]
pub fn req_str(args: &Value, key: &str) -> Result<String, String> {
    required(args, key)
}

#[allow(dead_code)]
pub fn opt_str(args: &Value, key: &str) -> Result<Option<String>, String> {
    arg(args, key)
}

/// The package of `args.parts`, a list of `[name, text]` pairs: what the
/// TypeScript side builds with `zipOf`.
pub fn package(args: &Value) -> Result<Package, String> {
    let parts: Vec<(String, String)> = required(args, "parts")?;
    Ok(Package::from_parts(parts))
}

/// The byte offset of a UTF-16 offset argument of the odt groups. An offset
/// past the end of the text counts on past it, as a JavaScript index does,
/// so that two offsets past the end keep their order and distance.
pub fn byte_past_end(idx: &odt_engine::offset::IndexedText, units: f64) -> usize {
    let units = if units.is_nan() || units < 0.0 {
        0.0
    } else {
        units.trunc()
    };
    let len = f64::from(idx.len_u16().0);
    if units <= len {
        idx.to_byte(odt_engine::offset::U16(units as u32))
    } else {
        idx.text.len() + (units - len) as usize
    }
}

/// The UTF-16 offset of a byte offset of a result, past the end counting on
/// as in `byte_past_end`.
pub fn u16_past_end(idx: &odt_engine::offset::IndexedText, byte: usize) -> u32 {
    let len = idx.text.len();
    if byte > len {
        return idx.len_u16().0 + (byte - len) as u32;
    }
    idx.to_u16(byte).0
}
