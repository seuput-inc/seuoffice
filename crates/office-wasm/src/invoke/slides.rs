//! Shared synchronous bindings for the slide renderer and editing transactions.
use super::{Args, InvokeEnv, Out};
use serde_json::Value;
use std::cell::RefCell;

struct RenderHost<'a> {
    env: &'a InvokeEnv<'a>,
    error: RefCell<Option<String>>,
}
impl pptx_render::wire::Host for RenderHost<'_> {
    fn ask(&self, slot: &str, args: Value) -> Value {
        if self.error.borrow().is_some() {
            return Value::Null;
        }
        self.env.callback(slot, &args).unwrap_or_else(|error| {
            self.error.replace(Some(error));
            Value::Null
        })
    }
}

pub fn invoke(env: &InvokeEnv<'_>, name: &str, args: Args<'_>) -> Out {
    if let Some(op) = name.strip_prefix("ops.") {
        return pptx_ops::call(op, &args.resolved()?, &|slot, params| {
            env.callback(slot, &params)
        })
        .map(Some);
    }
    let func = name
        .strip_prefix("render.")
        .ok_or("missing renderer name")?;
    if matches!(
        func,
        "imageDpiFromBytes" | "imageSizeFromBytes" | "jpegSize"
    ) {
        let bytes = env.blob(super::at(args, 0))?;
        return Ok(Some(pptx_render::image_dpi::from_bytes(func, bytes)));
    }
    let host = RenderHost {
        env,
        error: RefCell::new(None),
    };
    let result = pptx_render::wire::call(func, &args.resolved()?, &host);
    match host.error.into_inner() {
        Some(error) => Err(error),
        None => result.map(Some),
    }
}
