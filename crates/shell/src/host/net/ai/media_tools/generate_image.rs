//! Image generation using the configured provider and the shared AI runtime.

use std::time::Duration;

use jscompat::{JsObject, JsonValue};
use main_core::packages::ai_provider::image_backend::AiImageBackend;
use main_core::packages::ai_provider::jsval::js_string_checked;
use main_core::packages::ai_provider::media_protocols::{
    GenerateImageInput, generate_image_with_provider,
};
use main_core::packages::ai_search::tool_routing::{
    AiToolCallPath, image_generation_unavailable_message, resolve_image_route,
};
use main_core::packages::electron_utils::generated_images::store_generated_image;
use main_core::slides::ai_ipc::MediaToolOptions;
use shell_contract::runtime::CancelToken;
use shell_ipc_a::app_ai_image::CodexImage;

use super::super::{load_normalized_settings, run_subscription_task, tool_routing_state};
use super::{
    acquire_headless_turn, context, failure, field, provider_config, provider_failure, refs,
    task_failure, text,
};
use crate::host::net::now_ms;

const MODEL_NOTE: &str = "The `model` option is no longer supported and was ignored: special-purpose image models (background removal, upscaling, outpainting, text removal) are gone, and the image was generated with the configured image backend.";
const CODEX_NO_REFERENCES: &str = "Reference images are not supported when images are generated through the Codex subscription. Call again without referenceImageUrls, or select an image provider key under Settings > AI > Advanced to edit images.";

fn answer(op: &JsonValue, image: CodexImage) -> JsonValue {
    let url = match image {
        CodexImage::Url(url) => url,
        CodexImage::Bytes { bytes, mime } => {
            match store_generated_image(
                &std::env::temp_dir().to_string_lossy(),
                now_ms(),
                Some(&bytes),
                Some(&mime),
            ) {
                Ok(url) => url,
                Err(error) => return failure(error.message(), None),
            }
        }
    };
    let mut result = JsObject::new();
    result.set("url", JsonValue::String(url));
    if field(op, "model").is_some_and(JsonValue::truthy) {
        result.set("note", JsonValue::String(MODEL_NOTE.into()));
    }
    JsonValue::Object(result)
}

pub(crate) fn generate_image(
    settings_path: &str,
    op: &JsonValue,
    options: &MediaToolOptions,
    cancel: &CancelToken,
) -> Result<JsonValue, JsonValue> {
    let prompt = match field(op, "prompt") {
        None | Some(JsonValue::Null) => String::new(),
        Some(value) => js_string_checked(value).map_err(|error| JsonValue::String(error.0))?,
    };
    let prompt = jscompat::trim(&prompt).to_owned();
    if prompt.is_empty() {
        return Ok(failure("prompt must not be empty", None));
    }
    let settings = load_normalized_settings(settings_path);
    let context = context(&options.context);
    let routing = tool_routing_state();
    let route = resolve_image_route(&routing, &settings, &context);
    let (provider, config) = match route {
        AiImageBackend::Key { provider, config } => (provider.to_owned(), provider_config(&config)),
        AiImageBackend::None => {
            return Ok(failure(
                image_generation_unavailable_message(&routing, &settings, &context),
                Some("unavailable"),
            ));
        }
        AiImageBackend::Codex => {
            let has_references = match field(op, "referenceImageUrls") {
                Some(JsonValue::Array(items)) => !items.is_empty(),
                Some(JsonValue::String(items)) => !items.is_empty(),
                _ => false,
            };
            if has_references {
                return Ok(failure(CODEX_NO_REFERENCES, None));
            }
            let dir = (context.path == AiToolCallPath::Headless)
                .then(|| context.data_dir.as_deref().filter(|dir| !dir.is_empty()))
                .flatten();
            let turn = match acquire_headless_turn(dir, cancel) {
                Ok(turn) => turn,
                Err(err) => return Ok(err),
            };
            let request = super::super::codex_image::CodexImageRequest {
                prompt,
                aspect_ratio: text(field(op, "aspectRatio")).map(str::to_owned),
                image_size: text(field(op, "imageSize")).map(str::to_owned),
                transparent: matches!(
                    field(op, "transparentBackground"),
                    Some(JsonValue::Bool(true))
                ),
            };
            let result = super::super::codex_image::generate(&request, cancel);
            drop(turn);
            return Ok(match result {
                Ok(image) => answer(op, image),
                Err(error) => provider_failure(&error),
            });
        }
    };
    let references = match field(op, "referenceImageUrls") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(JsonValue::Array(items)) => {
            let mut refs = Vec::with_capacity(items.len());
            for item in items {
                refs.push(js_string_checked(item).map_err(|error| JsonValue::String(error.0))?);
            }
            refs
        }
        _ => return Ok(failure("referenceImageUrls must be an array", None)),
    };
    let references = match refs::load(
        &references,
        &options.media_roots,
        cancel,
        &super::super::fetch::media_download,
    ) {
        Ok(references) => references,
        Err(error) => return Ok(failure(error, None)),
    };
    let input = GenerateImageInput {
        prompt,
        aspect_ratio: text(field(op, "aspectRatio")).map(str::to_owned),
        references: Some(references),
        transparent: Some(matches!(
            field(op, "transparentBackground"),
            Some(JsonValue::Bool(true))
        )),
    };
    let result = run_subscription_task(
        cancel,
        Some(Duration::from_secs(610)),
        false,
        move |_, driver, rt, signal| {
            let providers = driver.providers();
            async move {
                generate_image_with_provider(
                    &rt,
                    &providers.fx,
                    &provider,
                    &config,
                    &input,
                    Some(&signal),
                    &shell_ipc_a::app_ai_image::registrable_domain,
                )
                .await
            }
        },
    );
    Ok(match result {
        Ok(image) => answer(
            op,
            CodexImage::Bytes {
                bytes: image.bytes,
                mime: image.mime,
            },
        ),
        Err(error) => task_failure(error, "Image generation timed out"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_prompt_returns_tool_error_before_provider_selection() {
        let mut op = JsObject::new();
        op.set("prompt", JsonValue::String("  \n ".into()));
        let options = MediaToolOptions {
            media_roots: vec![],
            context: JsonValue::Null,
        };
        let result = generate_image(
            "",
            &JsonValue::Object(op),
            &options,
            &CancelToken::default(),
        )
        .unwrap();
        assert_eq!(
            field(&result, "error"),
            Some(&JsonValue::String("prompt must not be empty".into()))
        );
    }

    #[test]
    fn returned_url_preserves_the_ignored_model_note() {
        let mut op = JsObject::new();
        op.set("model", JsonValue::String("old-model".into()));
        let result = answer(
            &JsonValue::Object(op),
            CodexImage::Url("https://example.test/image".into()),
        );
        assert_eq!(
            field(&result, "url"),
            Some(&JsonValue::String("https://example.test/image".into()))
        );
        assert_eq!(
            field(&result, "note"),
            Some(&JsonValue::String(MODEL_NOTE.into()))
        );
    }
}
