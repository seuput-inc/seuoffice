//! `packages/ai-provider/src/media.ts`: the catalog and the settings
//! block; what only the request path reads (`activeMediaProvider`,
//! `mediaConfigUsable`) is not here.

use super::jsval::{Obj, as_str, assign, coalesce, entries_of, object, prop, text};
use jscompat::{JsonValue, trim};

/// `AiMediaProviderMeta`
#[derive(Debug, Clone, Copy)]
pub struct AiMediaProviderMeta {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub key_placeholder: &'static str,
    pub needs_base_url: bool,
    pub default_base_url: &'static str,
    /// `None`: the provider does not generate images
    pub image_protocol: Option<&'static str>,
    pub image_models: &'static [&'static str],
    pub default_image_model: &'static str,
    /// `None`: the provider does not analyze media
    pub analysis_protocol: Option<&'static str>,
    pub analysis_models: &'static [&'static str],
    pub default_analysis_model: &'static str,
    pub video_analysis: bool,
}

pub const OPENAI_IMAGES_BASE_URL: &str = "https://api.openai.com/v1";
pub const GEMINI_MEDIA_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const ARK_BASE_URL: &str = "https://ark.cn-beijing.volces.com/api/v3";
pub const ZHIPU_BASE_URL: &str = "https://open.bigmodel.cn/api/paas/v4";
pub const XAI_BASE_URL: &str = "https://api.x.ai/v1";
/// DashScope root: images ride /api/v1/services/aigc/..., understanding rides /compatible-mode/v1
pub const DASHSCOPE_BASE_URL: &str = "https://dashscope.aliyuncs.com";
pub const MINIMAX_BASE_URL: &str = "https://api.minimax.io/v1";
pub const STABILITY_BASE_URL: &str = "https://api.stability.ai";
pub const BFL_BASE_URL: &str = "https://api.bfl.ai";
/// DeepSeek's OpenAI-compatible root
pub const DEEPSEEK_MEDIA_BASE_URL: &str = "https://api.deepseek.com/v1";

/// `AI_MEDIA_PROVIDERS` (the comments of the TypeScript catalog are in
/// `packages/ai-provider/src/media.ts`)
pub const AI_MEDIA_PROVIDERS: &[AiMediaProviderMeta] = {
    macro_rules! rows {
        ($($id:literal, $label:literal, $desc:literal, $ph:literal, $nbu:literal, $url:literal, $ip:expr, [$($im:literal),*], $dim:literal, $ap:expr, [$($am:literal),*], $dam:literal, $va:literal;)*) => {
            &[$(AiMediaProviderMeta { id: $id, label: $label, description: $desc, key_placeholder: $ph, needs_base_url: $nbu, default_base_url: $url, image_protocol: $ip, image_models: &[$($im),*], default_image_model: $dim, analysis_protocol: $ap, analysis_models: &[$($am),*], default_analysis_model: $dam, video_analysis: $va }),*]
        };
    }
    rows! {
        "openai", "OpenAI", "GPT Image for generation and editing; GPT chat models for image analysis", "sk-...", false, "https://api.openai.com/v1", Some("openai-images"), ["gpt-image-2.5-sunburst", "gpt-image-2.5-flare", "gpt-image-2", "gpt-image-1.5", "gpt-image-1", "gpt-image-1-mini"], "gpt-image-2", Some("openai-chat"), ["gpt-6.1-terra", "gpt-6-sol", "gpt-6-luna", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna", "gpt-5.5", "gpt-5.4-mini"], "gpt-5.6-luna", false;
        "gemini", "Gemini", "Gemini native image output (the Nano Banana family); Gemini reads images, video and audio", "AIza...", false, "https://generativelanguage.googleapis.com/v1beta", Some("gemini"), ["gemini-nano-banana-2.1", "gemini-3.1-flash-image", "gemini-3-pro-image", "gemini-3.1-flash-lite-image", "gemini-2.5-flash-image"], "gemini-nano-banana-2.1", Some("gemini"), ["gemini-4-argon", "gemini-3.8-flash", "gemini-3.7-flash", "gemini-3.1-pro-preview", "gemini-3.6-flash"], "gemini-3.8-flash", true;
        "doubao", "Doubao (Volcengine Ark)", "Seedream image generation and editing; Doubao Seed reads images and video", "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx", false, "https://ark.cn-beijing.volces.com/api/v3", Some("openai-images"), ["doubao-seedream-5-0-pro-260628", "doubao-seedream-5-0-flash-260915", "doubao-seedream-5-0-260128"], "doubao-seedream-5-0-pro-260628", Some("openai-chat"), ["doubao-seed-2-1-pro-260915", "doubao-seed-2-1-pro-260628", "doubao-seed-2-1-turbo-260628"], "doubao-seed-2-1-pro-260915", true;
        "glm", "GLM (Zhipu)", "CogView image generation; GLM-V reads images and video", "xxxxxxxx.xxxxxxxx", false, "https://open.bigmodel.cn/api/paas/v4", Some("openai-images"), ["glm-image", "cogview-4-250304", "cogview-3-flash"], "glm-image", Some("openai-chat"), ["glm-4.6v", "glm-4.6v-flash"], "glm-4.6v", true;
        "xai", "Grok (xAI)", "Grok Imagine image generation; Grok reads images", "xai-...", false, "https://api.x.ai/v1", Some("openai-images"), ["grok-imagine-image-2.0", "grok-2-image-1212"], "grok-imagine-image-2.0", Some("openai-chat"), ["grok-4.6", "grok-4.5"], "grok-4.6", false;
        "qwen", "Qwen (Alibaba Cloud)", "Qwen-Image generation; Qwen-VL reads images and video (DashScope)", "sk-...", false, "https://dashscope.aliyuncs.com", Some("dashscope"), ["qwen-image-3.0-pro", "qwen-image-3.0", "qwen-image-2.0-pro", "qwen-image-2.0", "qwen-image-plus", "qwen-image"], "qwen-image-3.0-pro", Some("openai-chat"), ["qwen3-vl-plus", "qwen3-vl-flash", "qwen3.8-max", "qwen3.7-plus"], "qwen3-vl-plus", true;
        "minimax", "MiniMax", "Image generation; MiniMax-M3 reads images and video (use api.minimaxi.com/v1 for CN)", "eyJ...", false, "https://api.minimax.io/v1", Some("minimax"), ["image-01"], "image-01", Some("openai-chat"), ["MiniMax-M3"], "MiniMax-M3", true;
        "stability", "Stability AI", "Stable Image Ultra/Core and Stable Diffusion 3.5 through the Stability REST API", "sk-...", false, "https://api.stability.ai", Some("stability"), ["stable-image-ultra", "stable-image-core", "sd3.5-large", "sd3.5-medium"], "stable-image-ultra", None, [], "", false;
        "bfl", "FLUX (Black Forest Labs)", "FLUX image generation through the Black Forest Labs API", "API key", false, "https://api.bfl.ai", Some("bfl"), ["flux-2-pro", "flux-3-image", "flux-pro-1.1"], "flux-2-pro", None, [], "", false;
        "microsoft", "Microsoft (MAI-Image)", "MAI-Image generation and editing through Microsoft Foundry; base URL is your resource endpoint (https://<resource>.services.ai.azure.com)", "API key", true, "", Some("mai"), ["MAI-Image-2.6", "MAI-Image-2.6-Flash", "MAI-Image-2.5-Pro", "MAI-Image-2.5-Flash", "MAI-Image-2.5"], "MAI-Image-2.6", None, [], "", false;
        "deepseek", "DeepSeek", "DeepSeek V4.1 Flash reads images (native multimodal); no image generation", "sk-...", false, "https://api.deepseek.com/v1", None, [], "", Some("openai-chat"), ["deepseek-flash"], "deepseek-flash", false;
        "custom", "Custom", "Any OpenAI-compatible endpoint: /images/generations and /chat/completions", "API Key", true, "", Some("openai-images"), [], "", Some("openai-chat"), [], "", false;
    }
};

plain_enum! {
    /// `MediaCapability`
    #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum MediaCapability { Image, Analysis, Video, }
}

/// `getMediaProviderMeta(id)`: `None` for the selection values that name no
/// catalog entry (`codex`, `chat`, `none`).
pub fn get_media_provider_meta(id: &JsonValue) -> Option<&'static AiMediaProviderMeta> {
    let id = as_str(Some(id))?;
    AI_MEDIA_PROVIDERS.iter().find(|m| m.id == id)
}

/// `providerHasCapability(meta, capability)`
pub fn provider_has_capability(meta: &AiMediaProviderMeta, capability: MediaCapability) -> bool {
    match capability {
        MediaCapability::Image => meta.image_protocol.is_some(),
        MediaCapability::Video => meta.analysis_protocol.is_some() && meta.video_analysis,
        MediaCapability::Analysis => meta.analysis_protocol.is_some(),
    }
}

/// `defaultAiMediaSettings()`
pub fn default_ai_media_settings() -> JsonValue {
    let mut providers = Obj::new();
    for meta in AI_MEDIA_PROVIDERS {
        let mut entries = vec![
            ("apiKey", text("")),
            ("imageModel", text(meta.default_image_model)),
            ("analysisModel", text(meta.default_analysis_model)),
        ];
        if meta.needs_base_url {
            entries.push(("baseUrl", text("")));
        }
        providers.set(meta.id, object(entries));
    }
    jobj! { "imageProvider" => "codex", "analysisProvider" => "chat", "videoAnalysisProvider" => "none", "providers" => JsonValue::Object(providers) }
}

/// `str(v, fallback)` of `resolveAiMediaSettings`
fn str_or(value: Option<&JsonValue>, fallback: &str) -> String {
    match as_str(value) {
        Some(t) => trim(t).to_owned(),
        None => fallback.to_owned(),
    }
}

/// `resolveAiMediaSettings(stored)`: a stored media block over the defaults,
/// pasted whitespace trimmed. `stored` is anything the file held, `None` for
/// `undefined`.
pub fn resolve_ai_media_settings(stored: Option<&JsonValue>) -> JsonValue {
    let defaults = default_ai_media_settings();
    // `if (!stored)`
    let Some(stored) = stored.filter(|s| s.truthy()) else {
        return defaults;
    };
    let mut providers = match prop(&defaults, "providers") {
        Some(JsonValue::Object(p)) => p.clone(),
        _ => Obj::new(),
    };
    let stored_providers = coalesce(prop(stored, "providers"), None);
    let entries = stored_providers.map(entries_of).unwrap_or_default();
    for (id, config) in entries {
        // `!config || typeof config !== 'object'`
        if !matches!(config, JsonValue::Object(_) | JsonValue::Array(_)) {
            continue;
        }
        let base = providers.get(&id).cloned();
        let base_ref = base.as_ref();
        let base_str = |key: &str| -> String {
            as_str(base_ref.and_then(|b| prop(b, key)))
                .unwrap_or_default()
                .to_owned()
        };
        let mut entry = vec![
            (
                "apiKey",
                text(str_or(prop(&config, "apiKey"), &base_str("apiKey"))),
            ),
            (
                "imageModel",
                text(str_or(prop(&config, "imageModel"), &base_str("imageModel"))),
            ),
            (
                "analysisModel",
                text(str_or(
                    prop(&config, "analysisModel"),
                    &base_str("analysisModel"),
                )),
            ),
        ];
        if let Some(url) = prop(&config, "baseUrl") {
            entry.push(("baseUrl", text(str_or(Some(url), &base_str("baseUrl")))));
        } else if let Some(url) = base_ref.and_then(|b| prop(b, "baseUrl")) {
            entry.push(("baseUrl", url.clone()));
        }
        assign(&mut providers, &id, object(entry));
    }
    let legacy = prop(stored, "provider");
    let default_analysis = prop(&defaults, "analysisProvider");
    let analysis_provider = coalesce(
        prop(stored, "analysisProvider"),
        coalesce(legacy, default_analysis),
    )
    .cloned()
    .unwrap_or(JsonValue::Null);
    let image_provider = coalesce(
        prop(stored, "imageProvider"),
        coalesce(legacy, prop(&defaults, "imageProvider")),
    )
    .cloned()
    .unwrap_or(JsonValue::Null);
    let video_fallback = if as_str(Some(&analysis_provider)) == Some("chat") {
        text("none")
    } else {
        analysis_provider.clone()
    };
    let video = coalesce(prop(stored, "videoAnalysisProvider"), Some(&video_fallback))
        .cloned()
        .unwrap_or(JsonValue::Null);
    jobj! { "imageProvider" => image_provider, "analysisProvider" => analysis_provider, "videoAnalysisProvider" => video, "providers" => JsonValue::Object(providers) }
}

/// The ids of `AI_MEDIA_PROVIDERS`, in catalog order.
pub fn media_provider_ids() -> Vec<&'static str> {
    AI_MEDIA_PROVIDERS.iter().map(|m| m.id).collect()
}
