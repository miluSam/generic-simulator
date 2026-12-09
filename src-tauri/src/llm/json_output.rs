//! Opt-in defaults for calls whose local contract requires a JSON object.
//! This does not infer provider capabilities from model/provider display names,
//! alter stored settings, retry requests, or replace local output validation.
use serde_json::{json, Value};

use super::{model_protocol, ModelProtocol, ResolvedModelConfig};

/// Fill only an absent output-format setting on verified native endpoints.
/// Both transport modes must use the same result. Explicit formats (including
/// text or null) remain the user's choice and may still fail the JSON contract.
pub fn json_object_params(
    model: &ResolvedModelConfig,
    params: Option<Value>,
) -> Result<Option<Value>, String> {
    if params.as_ref().is_some_and(|value| !value.is_object()) {
        return Err("模型生成参数必须是 JSON 对象".into());
    }
    if params.as_ref().is_some_and(has_explicit_format) {
        return Ok(params);
    }
    let Ok(url) = reqwest::Url::parse(&model.api_url) else {
        // Endpoint validation belongs to the actual adapter.
        return Ok(params);
    };
    let protocol = model_protocol(model);
    let host = url.host_str().unwrap_or_default();
    let known_endpoint = match protocol {
        ModelProtocol::OpenAiChat => {
            url.scheme() == "https"
                && matches!(
                    host,
                    "api.deepseek.com"
                        | "api.openai.com"
                        | "generativelanguage.googleapis.com"
                )
        }
        ModelProtocol::GeminiNative => {
            url.scheme() == "https" && host == "generativelanguage.googleapis.com"
        }
        ModelProtocol::OllamaNative => {
            matches!(url.scheme(), "http" | "https")
                && matches!(host, "localhost" | "127.0.0.1" | "[::1]")
        }
        // Claude requires a model-supported JSON schema, not json_object.
        // Its existing explicit output_config path stays unchanged.
        ModelProtocol::AnthropicMessages => false,
    };
    if !known_endpoint {
        return Ok(params);
    }

    let mut params = params.unwrap_or_else(|| json!({}));
    match protocol {
        ModelProtocol::OpenAiChat => params["response_format"] = json!({"type":"json_object"}),
        ModelProtocol::GeminiNative => {
            let config = params
                .as_object_mut()
                .expect("object checked above")
                .entry("generationConfig")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or("Gemini generationConfig 必须是 JSON 对象")?;
            config.insert("responseMimeType".into(), json!("application/json"));
        }
        ModelProtocol::OllamaNative => params["format"] = json!("json"),
        ModelProtocol::AnthropicMessages => unreachable!("not an automatic JSON endpoint"),
    }
    Ok(Some(params))
}

fn has_explicit_format(params: &Value) -> bool {
    const FORMAT_KEYS: &[&str] = &[
        "response_format",
        "format",
        "responseMimeType",
        "responseSchema",
        "responseJsonSchema",
        "responseFormat",
        "output_format",
    ];
    FORMAT_KEYS.iter().any(|key| params.get(*key).is_some())
        || params
            .get("output_config")
            .is_some_and(|config| config.get("format").is_some())
        || params
            .get("generationConfig")
            .is_some_and(|config| FORMAT_KEYS.iter().any(|key| config.get(*key).is_some()))
}

/// Defaults for short interactive JSON workflows, explicitly opted into by the
/// caller. DeepSeek's current official models otherwise default to high effort
/// and a large thinking budget. Never infer these capabilities for a proxy or
/// silently replace advanced settings, including explicit null values.
pub fn interactive_json_params(
    model: &ResolvedModelConfig,
    params: Option<Value>,
    default_max_tokens: u32,
) -> Result<Option<Value>, String> {
    let mut params = json_object_params(model, params)?;
    let official_deepseek = reqwest::Url::parse(&model.api_url).ok().is_some_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("api.deepseek.com")
            && url.port_or_known_default() == Some(443)
    });
    if !official_deepseek
        || model_protocol(model) != ModelProtocol::OpenAiChat
        || !matches!(model.name.as_str(), "deepseek-flash" | "deepseek-v4-pro")
    {
        return Ok(params);
    }
    let values = params
        .get_or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("JSON object validated above");
    if !["thinking", "reasoning_effort", "reasoning"]
        .iter()
        .any(|key| values.contains_key(*key))
    {
        values.insert("reasoning_effort".into(), json!("low"));
    }
    if !["max_tokens", "max_completion_tokens", "max_output_tokens"]
        .iter()
        .any(|key| values.contains_key(*key))
    {
        values.insert("max_tokens".into(), json!(default_max_tokens));
    }
    Ok(params)
}

/// Co-authoring needs room for a complete playable world. On the same verified
/// DeepSeek allowlist, prefer a direct JSON answer unless the author explicitly
/// chose reasoning settings. This is a request default, not a saved preference.
pub fn worldbuilding_json_params(
    model: &ResolvedModelConfig,
    params: Option<Value>,
) -> Result<Option<Value>, String> {
    let explicit_reasoning = params.as_ref().is_some_and(|value| {
        ["thinking", "reasoning_effort", "reasoning"]
            .iter()
            .any(|key| value.get(*key).is_some())
    });
    let mut resolved = interactive_json_params(model, params, 16384)?;
    // Only the allowlisted path above adds this default; never infer capability
    // from a display name or change a proxy's/other adapter's reasoning options.
    if !explicit_reasoning {
        if let Some(values) = resolved.as_mut().and_then(Value::as_object_mut) {
            if values.get("reasoning_effort") == Some(&json!("low")) {
                values.remove("reasoning_effort");
                values.insert("thinking".into(), json!({"type":"disabled"}));
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(url: &str, protocol: Option<&str>) -> ResolvedModelConfig {
        ResolvedModelConfig {
            network_mode: None,
            name: "deepseek-flash".into(),
            provider: Some("OpenAI DeepSeek Gemini Ollama".into()),
            api_url: url.into(),
            api_key: None,
            protocol: protocol.map(str::to_owned),
            max_tokens: None,
            thinking_mode: None,
        }
    }

    #[test]
    fn interactive_defaults_are_limited_to_current_official_deepseek_models() {
        let official = model("https://api.deepseek.com/v1", Some("openai-chat"));
        let expected = json!({"response_format":{"type":"json_object"},"reasoning_effort":"low","max_tokens":16384});
        assert_eq!(
            interactive_json_params(&official, None, 16384).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            interactive_json_params(&official, Some(expected.clone()), 2048).unwrap(),
            Some(expected)
        );
        for (url, protocol, name) in [
            (
                "https://proxy.invalid",
                Some("openai-chat"),
                "deepseek-flash",
            ),
            (
                "https://api.deepseek.com.proxy.invalid",
                None,
                "deepseek-flash",
            ),
            ("http://api.deepseek.com", None, "deepseek-flash"),
            ("https://api.deepseek.com:444", None, "deepseek-flash"),
            (
                "https://api.deepseek.com/anthropic",
                Some("anthropic-messages"),
                "deepseek-flash",
            ),
            ("https://api.deepseek.com", None, "deepseek-chat"),
            ("https://api.deepseek.com", None, "unknown-model"),
            ("https://api.openai.com/v1", None, "deepseek-flash"),
        ] {
            let mut config = model(url, protocol);
            config.name = name.into();
            assert_eq!(
                interactive_json_params(&config, None, 16384).unwrap(),
                json_object_params(&config, None).unwrap()
            );
        }
    }

    #[test]
    fn interactive_defaults_preserve_explicit_advanced_choices_and_limits() {
        let config = model("https://api.deepseek.com", None);
        for overrides in [
            json!({"thinking":{"type":"disabled"},"max_tokens":4096}),
            json!({"thinking":{"type":"enabled"},"max_completion_tokens":8000}),
            json!({"reasoning_effort":"max","max_output_tokens":20000}),
            json!({"thinking":null,"max_tokens":null}),
            json!({"reasoning_effort":null,"max_completion_tokens":null}),
            json!({"reasoning":{"effort":"high"},"max_tokens":2048}),
        ] {
            assert_eq!(
                interactive_json_params(&config, Some(overrides.clone()), 16384).unwrap(),
                json_object_params(&config, Some(overrides)).unwrap()
            );
        }
        assert!(interactive_json_params(&config, Some(Value::Null), 16384).is_err());
    }

    #[test]
    fn worldbuilding_defaults_preserve_explicit_reasoning_limits_and_formats() {
        let config = model("https://api.deepseek.com/v1", None);
        let expected = json!({"response_format":{"type":"json_object"},"thinking":{"type":"disabled"},"max_tokens":16384});
        assert_eq!(
            worldbuilding_json_params(&config, None).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            worldbuilding_json_params(&config, Some(expected.clone())).unwrap(),
            Some(expected)
        );
        for overrides in [
            json!({"thinking":{"type":"enabled"},"max_tokens":8000}),
            json!({"reasoning_effort":"low","max_completion_tokens":8000}),
            json!({"reasoning_effort":"max","max_output_tokens":20000}),
            json!({"thinking":null,"max_tokens":null,"response_format":null}),
            json!({"reasoning_effort":null,"max_completion_tokens":null}),
            json!({"reasoning":{"effort":"high"},"max_tokens":2048,"temperature":0.3}),
        ] {
            assert_eq!(
                worldbuilding_json_params(&config, Some(overrides.clone())).unwrap(),
                json_object_params(&config, Some(overrides)).unwrap()
            );
        }
        for (url, protocol, name) in [
            ("https://proxy.invalid", None, "deepseek-flash"),
            (
                "https://api.deepseek.com.proxy.invalid",
                None,
                "deepseek-flash",
            ),
            ("http://api.deepseek.com", None, "deepseek-flash"),
            ("https://api.deepseek.com:444", None, "deepseek-flash"),
            (
                "https://api.deepseek.com",
                Some("anthropic-messages"),
                "deepseek-flash",
            ),
            ("https://api.deepseek.com", None, "unknown-model"),
            ("https://api.openai.com", None, "deepseek-flash"),
        ] {
            let mut other = model(url, protocol);
            other.name = name.into();
            assert_eq!(
                worldbuilding_json_params(&other, None).unwrap(),
                json_object_params(&other, None).unwrap()
            );
        }
        assert!(worldbuilding_json_params(&config, Some(Value::Null)).is_err());
    }

    #[test]
    fn json_defaults_require_verified_endpoint_and_selected_protocol() {
        for (url, protocol, expected) in [
            (
                "https://api.deepseek.com",
                None,
                json!({"response_format":{"type":"json_object"}}),
            ),
            (
                "https://api.openai.com/v1",
                Some("openai-chat"),
                json!({"response_format":{"type":"json_object"}}),
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta",
                None,
                json!({"generationConfig":{"responseMimeType":"application/json"}}),
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai",
                None,
                json!({"response_format":{"type":"json_object"}}),
            ),
            ("http://localhost:11434", None, json!({"format":"json"})),
            (
                "http://127.0.0.1:13450",
                Some("ollama-native"),
                json!({"format":"json"}),
            ),
            (
                "http://[::1]:11434/api",
                Some("ollama-native"),
                json!({"format":"json"}),
            ),
        ] {
            let config = model(url, protocol);
            assert_eq!(
                json_object_params(&config, None).unwrap(),
                Some(expected),
                "{url}"
            );
        }
        for (url, protocol) in [
            ("https://proxy.invalid", None),
            (
                "https://api.deepseek.com.proxy.invalid",
                Some("openai-chat"),
            ),
            ("https://proxy.invalid/gemini", Some("gemini-native")),
            ("https://ollama.com", Some("ollama-native")),
            ("http://localhost:11434/v1", None),
            ("https://api.deepseek.com", Some("anthropic-messages")),
            ("https://api.anthropic.com", None),
            ("http://api.deepseek.com", None),
        ] {
            let config = model(url, protocol);
            assert_eq!(json_object_params(&config, None).unwrap(), None, "{url}");
            let params = json!({"temperature":0.4,"max_tokens":2048});
            assert_eq!(
                json_object_params(&config, Some(params.clone())).unwrap(),
                Some(params),
                "{url}"
            );
        }
    }

    #[test]
    fn every_explicit_format_is_preserved_including_text_null_and_native_schema() {
        for url in [
            "https://api.deepseek.com",
            "https://generativelanguage.googleapis.com",
            "http://localhost:11434",
        ] {
            for format in [
                json!({"response_format":{"type":"text"}}),
                json!({"response_format":null}),
                json!({"response_format":{"type":"json_schema","json_schema":{"schema":{"type":"object"}}}}),
                json!({"format":"json"}),
                json!({"format":null}),
                json!({"generationConfig":{"responseMimeType":"text/plain"}}),
                json!({"generationConfig":{"responseSchema":{"type":"OBJECT"}}}),
                json!({"generationConfig":{"responseFormat":{"text":{"mimeType":"application/json"}}}}),
                json!({"responseJsonSchema":{"type":"object"}}),
                json!({"output_config":{"format":null}}),
            ] {
                assert_eq!(
                    json_object_params(&model(url, None), Some(format.clone())).unwrap(),
                    Some(format)
                );
            }
        }
    }

    #[test]
    fn json_defaults_preserve_other_settings_and_are_idempotent() {
        let config = model("https://generativelanguage.googleapis.com", None);
        let params = json!({"temperature":0.3,"max_tokens":1024,"narrativeStyle":{"voice":"克制"},"generationConfig":{"thinkingConfig":{"thinkingBudget":100}}});
        let output = json_object_params(&config, Some(params.clone())).unwrap();
        let value = output.as_ref().unwrap();
        for key in ["temperature", "max_tokens", "narrativeStyle"] {
            assert_eq!(value[key], params[key]);
        }
        assert_eq!(
            value["generationConfig"]["thinkingConfig"],
            params["generationConfig"]["thinkingConfig"]
        );
        assert_eq!(json_object_params(&config, output.clone()).unwrap(), output);
        for malformed in [Value::Null, json!([]), json!("text")] {
            assert!(json_object_params(&config, Some(malformed)).is_err());
        }
        assert!(json_object_params(&config, Some(json!({"generationConfig":false}))).is_err());
    }
}
