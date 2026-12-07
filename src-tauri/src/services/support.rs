use serde_json::Value;

use crate::llm::{model_protocol, ModelProtocol, ResolvedModelConfig};

/// 判断本次调用是否发往 Gemini 原生协议或 Google AI Studio 官方 OpenAI 兼容端点。
/// 只依据已解析协议与官方受控域名判断，绝不根据 provider 展示文案或未知代理域名猜测。
pub(crate) fn is_gemini_model_target(model: &ResolvedModelConfig) -> bool {
    match model_protocol(model) {
        ModelProtocol::GeminiNative => true,
        ModelProtocol::OpenAiChat => reqwest::Url::parse(model.api_url.trim())
            .ok()
            .is_some_and(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some("generativelanguage.googleapis.com")
                    && url.port_or_known_default() == Some(443)
            }),
        ModelProtocol::AnthropicMessages | ModelProtocol::OllamaNative => false,
    }
}

/// 早期 Gemini 1.x / 2.0 系列在 AI Studio 上的输出上限为 8192，传入更大值会触发 400 INVALID_ARGUMENT。
pub(crate) fn is_legacy_8k_gemini_model(model_name: &str) -> bool {
    let normalized = model_name.trim().to_ascii_lowercase();
    let id = normalized.strip_prefix("models/").unwrap_or(&normalized);
    id.starts_with("gemini-1.0")
        || id.starts_with("gemini-1.5")
        || id.starts_with("gemini-2.0")
        || matches!(id, "gemini-pro" | "gemini-pro-vision" | "gemini-ultra")
}

/// Gemini 2.5 / 3 默认开启思考，且 maxOutputTokens 同时计入 thoughtsTokenCount 与正文 token；
/// 对原本硬编码较小上限的交互/核验环节放宽到兼容思考的预算，同时保护非 Gemini 模型原有行为不变。
pub(crate) fn gemini_output_budget(
    model: &ResolvedModelConfig,
    default_tokens: u32,
    gemini_tokens: u32,
) -> u32 {
    if !is_gemini_model_target(model) {
        return default_tokens;
    }
    if is_legacy_8k_gemini_model(&model.name) {
        gemini_tokens.min(8192).max(default_tokens)
    } else {
        gemini_tokens
    }
}

/// 官方 Google AI Studio 原生协议上的 Gemini 3 系列支持 thinkingLevel ("low" | "medium" | "high")。
/// 短交互回合（旁白、NPC 台词与语气合并判定、自述核验）无需长链推理；未显式配置 thinkingConfig 时默认设为 low，
/// 不影响共创/作者核验，也不触碰其它提供方或代理地址。
pub(crate) fn apply_gemini_low_thinking_default(
    model: &ResolvedModelConfig,
    params: Option<Value>,
) -> Option<Value> {
    if model_protocol(model) != ModelProtocol::GeminiNative {
        return params;
    }
    let official_ai_studio = reqwest::Url::parse(model.api_url.trim())
        .ok()
        .is_some_and(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("generativelanguage.googleapis.com")
                && url.port_or_known_default() == Some(443)
        });
    if !official_ai_studio {
        return params;
    }
    let normalized = model.name.trim().to_ascii_lowercase();
    let id = normalized.strip_prefix("models/").unwrap_or(&normalized);
    if !id.starts_with("gemini-3") {
        return params;
    }
    let mut params = params.unwrap_or_else(|| serde_json::json!({}));
    let Some(root) = params.as_object_mut() else {
        return Some(params);
    };
    let has_thinking = root.contains_key("thinkingConfig")
        || root
            .get("generationConfig")
            .and_then(Value::as_object)
            .is_some_and(|cfg| cfg.contains_key("thinkingConfig"));
    if !has_thinking {
        let cfg = root
            .entry("generationConfig")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(cfg_obj) = cfg.as_object_mut() {
            cfg_obj.insert(
                "thinkingConfig".into(),
                serde_json::json!({"thinkingLevel": "low"}),
            );
        }
    }
    Some(params)
}

pub fn slugify(input: &str) -> String {
    let mut result = String::new();
    let mut last_dash = false;

    for ch in input.trim().chars().flat_map(|ch| ch.to_lowercase()) {
        let is_chinese = ('\u{4e00}'..='\u{9fa5}').contains(&ch);
        if ch.is_ascii_alphanumeric() || is_chinese {
            result.push(ch);
            last_dash = false;
        } else if !last_dash && !result.is_empty() {
            result.push('-');
            last_dash = true;
        }
    }

    while result.ends_with('-') {
        result.pop();
    }

    result
}

pub fn validate_optional_json_text(
    value: Option<String>,
    field_label: &str,
) -> Result<Option<String>, String> {
    match value.and_then(trim_optional_string) {
        Some(text) => {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{field_label} 不是合法 JSON：{error}"))?;
            serde_json::to_string_pretty(&parsed)
                .map(Some)
                .map_err(|error| format!("格式化 {field_label} 失败：{error}"))
        }
        None => Ok(None),
    }
}

pub fn trim_optional_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(test)]
mod gemini_budget_tests {
    use super::*;

    fn model(name: &str, url: &str, protocol: Option<&str>) -> ResolvedModelConfig {
        ResolvedModelConfig {
            name: name.into(),
            provider: Some("OpenAI DeepSeek Gemini".into()),
            api_url: url.into(),
            api_key: None,
            protocol: protocol.map(str::to_owned),
            network_mode: None,
        }
    }

    #[test]
    fn gemini_budget_applies_only_to_gemini_native_and_official_ai_studio_openai_endpoint() {
        for target in [
            model("gemini-2.5-flash", "https://generativelanguage.googleapis.com", None),
            model("models/gemini-2.5-pro", "https://generativelanguage.googleapis.com/v1beta", Some("gemini-native")),
            model("gemini-3.1-pro-preview", "https://generativelanguage.googleapis.com/v1beta/openai", None),
            model("gemini-3-flash-preview", "http://127.0.0.1:18080", Some("gemini-native")),
        ] {
            assert!(is_gemini_model_target(&target), "{}", target.api_url);
            assert_eq!(gemini_output_budget(&target, 4096, 32768), 32768);
            assert_eq!(gemini_output_budget(&target, 1024, 8192), 8192);
        }

        for legacy in [
            model("gemini-2.0-flash", "https://generativelanguage.googleapis.com", Some("gemini-native")),
            model("models/gemini-1.5-pro", "https://generativelanguage.googleapis.com", None),
        ] {
            assert!(is_gemini_model_target(&legacy));
            assert_eq!(gemini_output_budget(&legacy, 4096, 32768), 8192);
            assert_eq!(gemini_output_budget(&legacy, 1024, 8192), 8192);
        }

        for other in [
            model("deepseek-flash", "https://api.deepseek.com", Some("openai-chat")),
            model("gpt-5", "https://api.openai.com/v1", Some("openai-chat")),
            model("gemini-2.5-pro", "https://proxy.invalid/v1", Some("openai-chat")),
            model("gemini-2.5-pro", "http://generativelanguage.googleapis.com/v1beta/openai", Some("openai-chat")),
            model("claude-sonnet-4-5", "https://api.anthropic.com", Some("anthropic-messages")),
            model("qwen2.5", "http://127.0.0.1:11434", Some("ollama-native")),
        ] {
            assert!(!is_gemini_model_target(&other), "{}", other.api_url);
            assert_eq!(gemini_output_budget(&other, 4096, 32768), 4096);
            assert_eq!(gemini_output_budget(&other, 1024, 8192), 1024);
        }
    }

    #[test]
    fn gemini_low_thinking_default_is_scoped_to_official_gemini_3_native_without_overriding_explicit_config() {
        let g3 = model("gemini-3.8-flash", "https://generativelanguage.googleapis.com", Some("gemini-native"));
        let applied = apply_gemini_low_thinking_default(&g3, Some(serde_json::json!({"max_tokens": 8192}))).unwrap();
        assert_eq!(
            applied["generationConfig"]["thinkingConfig"],
            serde_json::json!({"thinkingLevel": "low"})
        );

        // 显式指定 thinkingConfig 时原样保留
        let explicit = serde_json::json!({"generationConfig": {"thinkingConfig": {"thinkingLevel": "high"}}});
        let kept = apply_gemini_low_thinking_default(&g3, Some(explicit.clone())).unwrap();
        assert_eq!(kept, explicit);

        // Gemini 2.5、OpenAI 兼容模式、本地回环、DeepSeek 均不注入 thinkingLevel
        for untouched in [
            model("gemini-2.5-flash", "https://generativelanguage.googleapis.com", Some("gemini-native")),
            model("gemini-3.8-flash", "https://generativelanguage.googleapis.com/v1beta/openai", Some("openai-chat")),
            model("gemini-3.8-flash", "http://127.0.0.1:18080", Some("gemini-native")),
            model("deepseek-flash", "https://api.deepseek.com", Some("openai-chat")),
        ] {
            let out = apply_gemini_low_thinking_default(&untouched, Some(serde_json::json!({"max_tokens": 8192}))).unwrap();
            assert!(out.get("generationConfig").is_none(), "{:?}", untouched.name);
        }
    }
}
