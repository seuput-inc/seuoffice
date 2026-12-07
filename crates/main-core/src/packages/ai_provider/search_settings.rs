//! `packages/ai-provider/src/search-settings.ts`

use super::jsval::{Obj, as_str, coalesce, prop, prop2, text};
use jscompat::JsonValue;

dto! {
    /// `AiSearchProviderMeta`
    #[derive(Debug, Clone, Copy)] pub struct AiSearchProviderMeta { pub id: &'static str, pub label: &'static str, pub key_placeholder: &'static str, pub image_search: bool }
}

/// `AI_SEARCH_PROVIDERS`
pub const AI_SEARCH_PROVIDERS: &[AiSearchProviderMeta] = {
    macro_rules! rows {
        ($($id:literal, $label:literal, $ph:literal, $img:literal;)*) => {
            &[$(AiSearchProviderMeta { id: $id, label: $label, key_placeholder: $ph, image_search: $img }),*]
        };
    }
    rows! {
        "serper", "Serper", "Serper API key", true;
        "serply", "Serply", "Serply API key", true;
        "searchapi", "SearchApi", "SearchApi API key", true;
        "tavily", "Tavily", "tvly-...", false;
        "parallel", "Parallel", "Parallel API key", false;
        "exa", "Exa", "Exa API key", false;
        "firecrawl", "Firecrawl", "fc-...", false;
        "keenable", "Keenable", "Keenable API key", false;
    }
};

impl AiSearchProviderMeta {
    pub fn to_json(&self) -> JsonValue {
        jobj! { "id" => text(self.id), "label" => text(self.label), "keyPlaceholder" => text(self.key_placeholder), "imageSearch" => self.image_search }
    }
}

/// `defaultAiSearchSettings()`
pub fn default_ai_search_settings() -> JsonValue {
    let mut providers = Obj::new();
    for meta in AI_SEARCH_PROVIDERS {
        providers.set(meta.id, jobj! { "apiKey" => "" });
    }
    jobj! { "provider" => "parallel", "providers" => JsonValue::Object(providers) }
}

/// `resolveAiSearchSettings(stored)`: `stored` is anything the settings
/// file held in `search`, `None` for `undefined`.
pub fn resolve_ai_search_settings(stored: Option<&JsonValue>) -> JsonValue {
    let defaults = default_ai_search_settings();
    // `if (!stored)`
    let Some(stored) = stored.filter(|s| s.truthy()) else {
        return defaults;
    };
    let default_providers = prop(&defaults, "providers")
        .cloned()
        .unwrap_or(JsonValue::Null);
    let JsonValue::Object(mut providers) = default_providers else {
        return defaults;
    };
    for meta in AI_SEARCH_PROVIDERS {
        let key = prop2(prop(stored, "providers"), meta.id, "apiKey");
        if let Some(key) = as_str(key) {
            providers.set(meta.id, jobj! { "apiKey" => text(jscompat::trim(key)) });
        }
    }
    let provider = coalesce(prop(stored, "provider"), prop(&defaults, "provider"));
    jobj! { "provider" => provider.cloned().unwrap_or(JsonValue::Null), "providers" => JsonValue::Object(providers) }
}
