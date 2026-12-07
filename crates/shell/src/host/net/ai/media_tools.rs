//! Media analysis over the configured provider and the shell's guarded transport.

mod chat_analysis;
pub(crate) mod generate_image;
mod refs;

use std::sync::Arc;
use std::time::Duration;

use jscompat::{JsObject, JsonValue};
use main_core::packages::ai_provider::jsval::js_string_checked;
use main_core::packages::ai_provider::media_protocols::{
    AiMediaProviderConfig, AnalyzeMediaInput, analyze_media_with_provider,
};
use main_core::packages::ai_provider::providers::max_output_tokens_of;
use main_core::packages::ai_provider::run_error::ai_stream_error_fields_of;
use main_core::packages::ai_provider::task::JsError;
use main_core::packages::ai_search::headless_ledger::{self, AcquireError};
use main_core::packages::ai_search::tool_routing::{
    AiImageAnalysisRoute, AiToolCallContext, AiToolCallPath, AiVideoAnalysisRoute,
    resolve_image_analysis_route, resolve_video_analysis_route,
};
use main_core::slides::ai_ipc::MediaToolOptions;
use shell_contract::runtime::CancelToken;

use super::{RunTaskError, load_normalized_settings, run_subscription_task};
use crate::host::net::{json_obj, now_ms};

enum Route {
    Key {
        provider: String,
        config: AiMediaProviderConfig,
    },
    Chat {
        provider: String,
        config: JsonValue,
        max_tokens: f64,
    },
}

fn field<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
    match value {
        JsonValue::Object(object) => object.get(key),
        _ => None,
    }
}
fn text(value: Option<&JsonValue>) -> Option<&str> {
    match value {
        Some(JsonValue::String(value)) => Some(value),
        _ => None,
    }
}
fn context(value: &JsonValue) -> AiToolCallContext {
    AiToolCallContext {
        path: if text(field(value, "path")) == Some("headless") {
            AiToolCallPath::Headless
        } else {
            AiToolCallPath::Screen
        },
        statuses: field(value, "statuses").cloned(),
        data_dir: text(field(value, "dataDir")).map(str::to_owned),
    }
}
fn provider_config(value: &JsonValue) -> AiMediaProviderConfig {
    AiMediaProviderConfig {
        api_key: text(field(value, "apiKey")).unwrap_or("").into(),
        base_url: text(field(value, "baseUrl")).map(str::to_owned),
        image_model: text(field(value, "imageModel")).unwrap_or("").into(),
        analysis_model: text(field(value, "analysisModel")).unwrap_or("").into(),
    }
}
fn failure(message: impl Into<String>, code: Option<&str>) -> JsonValue {
    let mut value = JsObject::new();
    value.set("error", JsonValue::String(message.into()));
    if let Some(code) = code {
        value.set("errorCode", JsonValue::String(code.into()));
    }
    JsonValue::Object(value)
}
fn provider_failure(error: &JsError) -> JsonValue {
    let fields = ai_stream_error_fields_of(error, now_ms());
    let mut value = JsObject::new();
    value.set("error", JsonValue::String(error.message.clone()));
    if let Some(code) = fields.get("errorCode") {
        value.set("errorCode", code.clone());
    }
    if let Some(resets) = fields.get("errorResetsAt") {
        value.set("resetsAt", resets.clone());
    }
    JsonValue::Object(value)
}
fn task_failure(error: RunTaskError, timeout_msg: &str) -> JsonValue {
    match error {
        RunTaskError::Provider(error) => provider_failure(&error),
        RunTaskError::Unavailable => failure("AI runtime is unavailable", None),
        RunTaskError::Aborted => failure("This operation was aborted", None),
        RunTaskError::TimedOut => failure(timeout_msg, None),
    }
}
fn acquire_headless_turn(
    dir: Option<&str>,
    cancel: &CancelToken,
) -> Result<Option<impl Send + 'static>, JsonValue> {
    let Some(dir) = dir else {
        return Ok(None);
    };
    let token = cancel.clone();
    match headless_ledger::acquire(
        std::path::Path::new(dir),
        Arc::new(move || token.is_cancelled()),
    ) {
        Ok(turn) => Ok(Some(turn)),
        Err(AcquireError::Cancelled) => Err(failure("This operation was aborted", None)),
        Err(AcquireError::Timeout) => Err(failure(
            "Timed out waiting for another subscription request from the command line or an integration to finish",
            Some("timeout"),
        )),
        Err(AcquireError::Io(error)) => Err(failure(error, None)),
    }
}

pub(crate) fn analyze_media(
    settings_path: &str,
    op: &JsonValue,
    options: &MediaToolOptions,
    cancel: &CancelToken,
) -> Result<JsonValue, JsonValue> {
    let references = match field(op, "mediaUrls") {
        Some(JsonValue::Array(items)) => {
            let mut refs = Vec::with_capacity(items.len());
            for item in items {
                let reference =
                    js_string_checked(item).map_err(|error| JsonValue::String(error.0))?;
                if !reference.is_empty() {
                    refs.push(reference);
                }
            }
            refs
        }
        None | Some(JsonValue::Null) => Vec::new(),
        _ => return Err(JsonValue::String("mediaUrls.map is not a function".into())),
    };
    let requirements = match field(op, "requirements") {
        None | Some(JsonValue::Null) => String::new(),
        Some(value) => js_string_checked(value).map_err(|error| JsonValue::String(error.0))?,
    };
    let requirements = jscompat::trim(&requirements).to_owned();
    if references.is_empty() {
        return Ok(failure("mediaUrls must not be empty", None));
    }
    if requirements.is_empty() {
        return Ok(failure("requirements must not be empty", None));
    }
    let media = match refs::load(
        &references,
        &options.media_roots,
        cancel,
        &super::fetch::media_download,
    ) {
        Ok(media) => media,
        Err(error) => return Ok(failure(error, None)),
    };
    let settings = load_normalized_settings(settings_path);
    let context = context(&options.context);
    let mut subscription_dir = None;
    let route = if media.iter().any(|blob| !blob.mime.starts_with("image/")) {
        match resolve_video_analysis_route(&settings) {
            AiVideoAnalysisRoute::Key(route) => Route::Key {
                provider: route.provider.into(),
                config: provider_config(&route.config),
            },
            AiVideoAnalysisRoute::None { message } => {
                return Ok(failure(message, Some("unavailable")));
            }
        }
    } else {
        match resolve_image_analysis_route(&settings, &context) {
            Err(error) => return Ok(failure(error, None)),
            Ok(AiImageAnalysisRoute::None { message }) => {
                return Ok(failure(message, Some("unavailable")));
            }
            Ok(AiImageAnalysisRoute::Key(route)) => Route::Key {
                provider: route.provider.into(),
                config: provider_config(&route.config),
            },
            Ok(AiImageAnalysisRoute::Chat { provider, billing }) => {
                if billing == "subscription" && context.path == AiToolCallPath::Headless {
                    subscription_dir = context.data_dir.clone();
                }
                let config = field(&settings, "providers")
                    .and_then(|providers| field(providers, &provider))
                    .cloned()
                    .unwrap_or(JsonValue::Null);
                Route::Chat {
                    provider,
                    config,
                    max_tokens: max_output_tokens_of(Some(&settings)),
                }
            }
        }
    };
    let turn = match acquire_headless_turn(subscription_dir.as_deref(), cancel) {
        Ok(turn) => turn,
        Err(err) => return Ok(err),
    };
    let result = run_subscription_task(
        cancel,
        Some(Duration::from_secs(310)),
        false,
        move |subscription, driver, rt, signal| {
            let mut providers = driver.providers();
            if let Some(connection) = subscription.chatgpt_connection() {
                providers.chatgpt.connection = Some(Some(connection));
            }
            async move {
                let _turn = turn;
                match route {
                    Route::Key { provider, config } => {
                        analyze_media_with_provider(
                            &rt,
                            &providers.fx,
                            &provider,
                            &config,
                            &AnalyzeMediaInput {
                                media,
                                requirements,
                            },
                            Some(&signal),
                        )
                        .await
                    }
                    Route::Chat {
                        provider,
                        config,
                        max_tokens,
                    } => {
                        chat_analysis::analyze(
                            &rt,
                            &providers,
                            &provider,
                            &config,
                            &media,
                            &requirements,
                            max_tokens,
                            &signal,
                        )
                        .await
                    }
                }
            }
        },
    );
    Ok(match result {
        Ok(answer) => json_obj! { "text" => JsonValue::String(answer) },
        Err(error) => task_failure(error, "Image analysis timed out"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_media_and_requirements_report_validation_errors_without_a_provider() {
        let options = MediaToolOptions {
            media_roots: Vec::new(),
            context: JsonValue::Object(JsObject::new()),
        };
        let cancel = CancelToken::default();
        let mut op = JsObject::new();
        op.set("mediaUrls", JsonValue::Array(Vec::new()));
        op.set("requirements", JsonValue::String("inspect".into()));
        let result = analyze_media(
            "missing-synthetic-settings.json",
            &JsonValue::Object(op),
            &options,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            text(field(&result, "error")),
            Some("mediaUrls must not be empty")
        );

        let mut op = JsObject::new();
        op.set(
            "mediaUrls",
            JsonValue::Array(vec![JsonValue::String("data:image/png;base64,YQ==".into())]),
        );
        op.set("requirements", JsonValue::String("  ".into()));
        let result = analyze_media(
            "missing-synthetic-settings.json",
            &JsonValue::Object(op),
            &options,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            text(field(&result, "error")),
            Some("requirements must not be empty")
        );
    }
}
