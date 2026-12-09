use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};

const LLM_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

mod anthropic;
mod gemini;
pub mod jev;
mod json_output;
#[cfg(test)]
mod json_response_tests;
mod network;
#[cfg(test)]
mod network_tests;
mod ollama;
mod response;
mod security;

pub use self::json_output::{interactive_json_params, json_object_params, worldbuilding_json_params};
pub(crate) use self::network::{model_client_builder, normalize_network_mode};
use self::response::{message_content, SseTextDecoder};

pub(crate) use self::security::{
    decrypt_if_present, encrypt_if_present, has_secret, normalize_optional_string,
};

#[derive(Clone, Debug, Default)]
pub struct ResolvedModelConfig {
    pub name: String,
    pub provider: Option<String>,
    pub api_url: String,
    pub api_key: Option<String>,
    /// Stored in ModelConfig.callMethod; old values retain automatic detection.
    pub protocol: Option<String>,
    /// Per-model transport policy; absent legacy values retain environment routing.
    pub network_mode: Option<String>,
    /// Per-model optional output token cap (None = scene default).
    pub max_tokens: Option<u32>,
    /// Per-model thinking intensity: DEFAULT / OFF / LOW / MEDIUM / HIGH.
    pub thinking_mode: Option<String>,
}

pub(crate) const MIN_MODEL_MAX_TOKENS: u32 = 256;
pub(crate) const MAX_MODEL_MAX_TOKENS: u32 = 131_072;

pub(crate) fn normalize_thinking_mode(raw: Option<&str>) -> Result<&'static str, String> {
    let trimmed = raw.unwrap_or("DEFAULT").trim();
    if trimmed.is_empty() {
        return Ok("DEFAULT");
    }
    match trimmed.to_ascii_uppercase().as_str() {
        "DEFAULT" => Ok("DEFAULT"),
        "OFF" => Ok("OFF"),
        "LOW" => Ok("LOW"),
        "MEDIUM" => Ok("MEDIUM"),
        "HIGH" => Ok("HIGH"),
        _ => Err("思考模式无效，仅支持 DEFAULT、OFF、LOW、MEDIUM 或 HIGH".into()),
    }
}

pub(crate) fn validate_model_max_tokens(raw: Option<u32>) -> Result<Option<u32>, String> {
    match raw {
        None => Ok(None),
        Some(value) if (MIN_MODEL_MAX_TOKENS..=MAX_MODEL_MAX_TOKENS).contains(&value) => {
            Ok(Some(value))
        }
        Some(_) => Err(format!(
            "最大回复长度（Max Tokens）需在 {MIN_MODEL_MAX_TOKENS} 到 {MAX_MODEL_MAX_TOKENS} 之间，或留空使用自动设置"
        )),
    }
}

/// 将用户在「模型接入」中为单个模型配置的 Max Tokens 与思考程度（thinkingMode）统一注入到各协议请求参数。
/// 当 max_tokens 为 None 且 thinkingMode 为 DEFAULT/空时原样返回，保持所有默认场景 0 变更。
pub(crate) fn apply_model_generation_defaults(
    model: &ResolvedModelConfig,
    params: Option<Value>,
) -> Option<Value> {
    let thinking = normalize_thinking_mode(model.thinking_mode.as_deref()).unwrap_or("DEFAULT");
    if model.max_tokens.is_none() && thinking == "DEFAULT" {
        return params;
    }

    let mut obj = match params {
        Some(Value::Object(map)) => map,
        Some(other) => return Some(other),
        None => serde_json::Map::new(),
    };
    let protocol = model_protocol(model);

    if let Some(limit) = model.max_tokens {
        match protocol {
            ModelProtocol::GeminiNative => {
                obj.remove("max_tokens");
                obj.remove("max_completion_tokens");
                obj.remove("max_output_tokens");
                obj.remove("maxOutputTokens");
                let gen_cfg = obj
                    .entry("generationConfig".to_string())
                    .or_insert_with(|| json!({}));
                if let Some(map) = gen_cfg.as_object_mut() {
                    map.insert("maxOutputTokens".into(), json!(limit));
                }
            }
            ModelProtocol::OpenAiChat => {
                obj.remove("max_completion_tokens");
                obj.remove("max_output_tokens");
                obj.insert("max_tokens".into(), json!(limit));
            }
            ModelProtocol::AnthropicMessages | ModelProtocol::OllamaNative => {
                obj.insert("max_tokens".into(), json!(limit));
            }
        }
    }

    if thinking != "DEFAULT" {
        match protocol {
            ModelProtocol::OpenAiChat => {
                let host = reqwest::Url::parse(model.api_url.trim())
                    .ok()
                    .and_then(|url| url.host_str().map(|s| s.to_ascii_lowercase()));
                let effort = match thinking {
                    "OFF" => "none",
                    "LOW" => "low",
                    "MEDIUM" => "medium",
                    "HIGH" => "high",
                    _ => "none",
                };
                match host.as_deref() {
                    Some("api.deepseek.com") => {
                        if thinking == "OFF" {
                            obj.remove("reasoning_effort");
                            obj.insert("thinking".into(), json!({ "type": "disabled" }));
                        } else {
                            obj.insert("thinking".into(), json!({ "type": "enabled" }));
                            obj.insert("reasoning_effort".into(), json!(effort));
                        }
                    }
                    Some("api.openai.com" | "generativelanguage.googleapis.com") => {
                        obj.insert("reasoning_effort".into(), json!(effort));
                    }
                    _ => {
                        // 自部署 OpenAI 兼容服务端（llama-server / vLLM / SGLang / DashScope 等）：
                        // 同时写入 chat_template_kwargs.enable_thinking 与 reasoning_effort，兼容 Qwen3/Qwen4/R1。
                        obj.insert("reasoning_effort".into(), json!(effort));
                        let kwargs = obj
                            .entry("chat_template_kwargs".to_string())
                            .or_insert_with(|| json!({}));
                        if let Some(map) = kwargs.as_object_mut() {
                            map.insert("enable_thinking".into(), json!(thinking != "OFF"));
                        }
                    }
                }
            }
            ModelProtocol::GeminiNative => {
                obj.remove("thinkingConfig");
                let normalized = model.name.trim().to_ascii_lowercase();
                let id = normalized.strip_prefix("models/").unwrap_or(&normalized);
                let is_gemini_3 = id.starts_with("gemini-3");
                let cfg_value = match thinking {
                    "OFF" => json!({ "thinkingBudget": 0 }),
                    "LOW" if is_gemini_3 => json!({ "thinkingLevel": "low" }),
                    "MEDIUM" if is_gemini_3 => json!({ "thinkingLevel": "medium" }),
                    "HIGH" if is_gemini_3 => json!({ "thinkingLevel": "high" }),
                    "LOW" => json!({ "thinkingBudget": 1024 }),
                    "MEDIUM" => json!({ "thinkingBudget": 4096 }),
                    "HIGH" => json!({ "thinkingBudget": 16384 }),
                    _ => json!({ "thinkingBudget": 0 }),
                };
                let gen_cfg = obj
                    .entry("generationConfig".to_string())
                    .or_insert_with(|| json!({}));
                if let Some(map) = gen_cfg.as_object_mut() {
                    map.insert("thinkingConfig".into(), cfg_value);
                }
            }
            ModelProtocol::AnthropicMessages => {
                if thinking == "OFF" {
                    obj.insert("thinking".into(), json!({ "type": "disabled" }));
                } else {
                    let desired: u32 = match thinking {
                        "LOW" => 2048,
                        "MEDIUM" => 6144,
                        "HIGH" => 12288,
                        _ => 2048,
                    };
                    let max_tok = obj.get("max_tokens").and_then(Value::as_u64).map(|v| v as u32);
                    let budget = match max_tok {
                        Some(cap) if cap <= 1024 => 0,
                        Some(cap) => desired.min(cap.saturating_sub(512).max(1024)),
                        None => desired,
                    };
                    if budget >= 1024 {
                        obj.insert(
                            "thinking".into(),
                            json!({ "type": "enabled", "budget_tokens": budget }),
                        );
                    }
                }
            }
            ModelProtocol::OllamaNative => {
                obj.insert("think".into(), json!(thinking != "OFF"));
            }
        }
    }

    Some(Value::Object(obj))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelProtocol {
    OpenAiChat,
    AnthropicMessages,
    GeminiNative,
    OllamaNative,
}

pub fn model_protocol(model: &ResolvedModelConfig) -> ModelProtocol {
    match model
        .protocol
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "openai-chat" | "openai" | "openai-compatible" | "chat-completions" => {
            return ModelProtocol::OpenAiChat
        }
        "anthropic-messages" | "anthropic" => return ModelProtocol::AnthropicMessages,
        "gemini-native" | "gemini" => return ModelProtocol::GeminiNative,
        "ollama-native" | "ollama" => return ModelProtocol::OllamaNative,
        _ => {}
    }
    if let Ok(url) = reqwest::Url::parse(&model.api_url) {
        let path = url.path().trim_end_matches('/');
        let path_lower = path.to_ascii_lowercase();
        // Explicit compatible endpoints always keep their existing wire format.
        if path_lower.ends_with("/chat/completions")
            || path_lower.split('/').any(|part| part == "openai")
        {
            return ModelProtocol::OpenAiChat;
        }
        match url.host_str().unwrap_or("") {
            "api.anthropic.com" => return ModelProtocol::AnthropicMessages,
            "generativelanguage.googleapis.com" => return ModelProtocol::GeminiNative,
            "localhost" | "127.0.0.1" | "[::1]"
                if url.port() == Some(11434) && !path_lower.ends_with("/v1") =>
            {
                return ModelProtocol::OllamaNative
            }
            _ => {}
        }
    }
    ModelProtocol::OpenAiChat
}

/// 检测模型提供商是否支持前缀缓存，以及使用哪种协议
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum PrefixCacheProtocol {
    /// Anthropic: 使用 cache_control 块标记
    Anthropic,
    /// OpenAI/DeepSeek: 自动前缀缓存（确保 system prompt 稳定即可）
    OpenAiAutomatic,
    /// 不支持或无法识别
    None,
}

pub fn detect_prefix_cache_protocol(model: &ResolvedModelConfig) -> PrefixCacheProtocol {
    match model_protocol(model) {
        ModelProtocol::AnthropicMessages => return PrefixCacheProtocol::Anthropic,
        ModelProtocol::GeminiNative | ModelProtocol::OllamaNative => {
            return PrefixCacheProtocol::None
        }
        ModelProtocol::OpenAiChat => {}
    }
    let signature = format!(
        "{} {} {}",
        model.name.to_lowercase(),
        model.api_url.to_lowercase(),
        model.provider.as_deref().unwrap_or("").to_lowercase()
    );

    // OpenAI / DeepSeek / 通义千问 等自动支持前缀缓存
    if signature.contains("openai")
        || signature.contains("deepseek")
        || signature.contains("gpt-")
        || signature.contains("qwen")
        || signature.contains("dashscope")
        || signature.contains("aliyun")
    {
        return PrefixCacheProtocol::OpenAiAutomatic;
    }

    PrefixCacheProtocol::OpenAiAutomatic
}

#[derive(Clone, Debug)]
pub struct ModelCallResult {
    pub content: String,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
}

/// A complete HTTP JSON response can still be an unusable answer. Preserve
/// only its assistant content and reported usage for callers that audit a paid
/// attempt; never include reasoning, headers, request credentials or wire data.
#[derive(Debug)]
pub(crate) struct ModelCallFailure {
    pub message: String,
    pub response: Option<ModelCallResult>,
}

impl From<String> for ModelCallFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            response: None,
        }
    }
}

/// 在供应商没有返回 usage 时使用的保守估算。
/// 中文场景下字符数通常比英文 token 更接近实际消耗，至少能让观测面板反映调用规模。
pub fn estimate_token_count(text: &str) -> i64 {
    let visible_chars = text.chars().filter(|char| !char.is_whitespace()).count() as i64;
    visible_chars.max(1)
}

pub fn render_template(template: &str, variables: &HashMap<String, Value>) -> String {
    let mut rendered = template.to_string();
    for (key, value) in variables {
        let pattern = format!("{{{{{key}}}}}");
        rendered = rendered.replace(pattern.as_str(), value_to_template_text(value).as_str());
    }
    rendered
}

fn strip_think_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + "<think>".len()..];
        if let Some(end) = after_open.find("</think>") {
            rest = &after_open[end + "</think>".len()..];
        } else {
            // 未闭合的思考块不拼入 JSON 截取
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub fn extract_json_payload(content: &str) -> Result<Value, String> {
    let stripped = strip_think_blocks(content);
    let trimmed = stripped.trim();

    if let Ok(value) = try_parse_json(trimmed) {
        return Ok(value);
    }

    if let Some(start) = trimmed.find("```json") {
        let remain = &trimmed[start + 7..];
        if let Some(end) = remain.find("```") {
            if let Ok(value) = try_parse_json(remain[..end].trim()) {
                return Ok(value);
            }
        }
    }
    if let Some(start) = trimmed.find("```") {
        let remain = &trimmed[start + 3..];
        if let Some(end) = remain.find("```") {
            if let Ok(value) = try_parse_json(remain[..end].trim()) {
                return Ok(value);
            }
        }
    }
    if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            if end > start {
                if let Ok(value) = try_parse_json(&trimmed[start..=end]) {
                    return Ok(value);
                }
            }
        }
    }

    Err(format!(
        "模型输出中没有可解析的 JSON（原始输出前 500 字符：{}）",
        trimmed.chars().take(500).collect::<String>()
    ))
}

fn try_parse_json(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
        return Err("不是 JSON".to_string());
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Ok(value);
    }
    let cleaned = sanitize_llm_json(trimmed);
    serde_json::from_str::<Value>(&cleaned).map_err(|error| format!("解析 JSON 输出失败：{error}"))
}

fn sanitize_llm_json(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    let mut in_string = false;
    let mut prev_was_escape = false;

    while let Some(ch) = chars.next() {
        if in_string {
            if prev_was_escape {
                prev_was_escape = false;
                result.push(ch);
                continue;
            }
            if ch == '\\' {
                prev_was_escape = true;
                result.push(ch);
                continue;
            }
            if ch == '"' {
                in_string = false;
                result.push(ch);
                continue;
            }
            if ch == '\n' {
                result.push_str("\\n");
                continue;
            }
            if ch == '\r' {
                result.push_str("\\r");
                continue;
            }
            if ch == '\t' {
                result.push_str("\\t");
                continue;
            }
            result.push(ch);
        } else {
            if ch == '"' {
                in_string = true;
            }
            if ch == ',' {
                let rest: String = chars.clone().take_while(|c| c.is_whitespace()).collect();
                let after_ws = chars.clone().skip(rest.len()).next();
                if after_ws == Some('}') || after_ws == Some(']') {
                    continue;
                }
            }
            result.push(ch);
        }
    }
    result
}

pub async fn call_openai_compatible_model(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, String> {
    if model.protocol.as_deref() == Some("jev-systemone") {
        return Err("Jev 是判定模型，请为文字生成选择文本模型".into());
    }
    let params = apply_model_generation_defaults(model, params);
    match model_protocol(model) {
        ModelProtocol::AnthropicMessages => {
            anthropic::call(model, messages, params, encryption_key_path).await
        }
        ModelProtocol::GeminiNative => {
            gemini::call(model, messages, params, encryption_key_path).await
        }
        ModelProtocol::OllamaNative => {
            ollama::call(model, messages, params, encryption_key_path).await
        }
        ModelProtocol::OpenAiChat => {
            call_chat_completions(model, messages, params, encryption_key_path)
                .await
                .map_err(|failure| failure.message)
        }
    }
}

/// Opt-in response observation. Other native adapters retain their existing
/// failure semantics until they expose equivalent observations explicitly.
pub(crate) async fn call_openai_compatible_model_observed(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, ModelCallFailure> {
    if model.protocol.as_deref() == Some("jev-systemone") {
        return Err("Jev 是判定模型，请为文字生成选择文本模型".to_string().into());
    }
    let params = apply_model_generation_defaults(model, params);
    match model_protocol(model) {
        ModelProtocol::OpenAiChat => {
            call_chat_completions(model, messages, params, encryption_key_path).await
        }
        ModelProtocol::GeminiNative => {
            gemini::call_observed(model, messages, params, encryption_key_path).await
        }
        ModelProtocol::AnthropicMessages | ModelProtocol::OllamaNative => {
            call_openai_compatible_model(model, messages, params, encryption_key_path)
                .await
                .map_err(ModelCallFailure::from)
        }
    }
}

pub(crate) const GEMINI_HTTP_400_AUTH_ERROR: &str =
    "模型调用失败：400 认证失败或无模型访问权限，请检查 API Key";
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

pub(super) fn http_status_error(status: u16) -> String {
    let detail = match status {
        401 | 403 => "认证失败或无模型访问权限，请检查 API Key",
        402 => "账户余额或计费额度不足，请检查服务商账户，或切换可用模型",
        404 => "接口地址或模型 ID 不存在",
        429 => "服务限流或额度不足",
        500..=599 => "模型服务暂时不可用",
        _ => "模型服务拒绝请求，请检查协议与参数配置",
    };
    format!("模型调用失败：{status} {detail}")
}

/// Google AI Studio returns HTTP 400 (`INVALID_ARGUMENT` / `API_KEY_INVALID`)
/// for invalid API keys on both native and OpenAI-compatible endpoints.
/// Inspect only structured JSON fields and never echo the response body.
pub(super) async fn http_error_from_response(response: reqwest::Response) -> String {
    let status = response.status().as_u16();
    if status == 400 {
        if let Some(body) = read_bounded_bytes(response, MAX_ERROR_BODY_BYTES).await {
            if is_google_api_key_error(&body) {
                return GEMINI_HTTP_400_AUTH_ERROR.to_string();
            }
        }
    }
    http_status_error(status)
}

async fn read_bounded_bytes(response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.ok()?;
        let remaining = limit.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        bytes.extend_from_slice(&chunk[..take]);
        if bytes.len() >= limit {
            break;
        }
    }
    Some(bytes)
}

fn is_google_api_key_error(body: &[u8]) -> bool {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    let error_obj = match &parsed {
        Value::Object(map) => map.get("error").unwrap_or(&parsed),
        Value::Array(items) => items
            .first()
            .and_then(|item| item.get("error").or(Some(item)))
            .unwrap_or(&parsed),
        _ => return false,
    };
    if let Some(details) = error_obj.get("details").and_then(Value::as_array) {
        for detail in details {
            if let Some(reason) = detail.get("reason").and_then(Value::as_str) {
                if matches!(
                    reason,
                    "API_KEY_INVALID"
                        | "API_KEY_EXPIRED"
                        | "API_KEY_NOT_FOUND"
                        | "API_KEY_SERVICE_BLOCKED"
                        | "API_KEY_HTTP_REFERRER_BLOCKED"
                        | "API_KEY_IP_ADDRESS_BLOCKED"
                        | "API_KEY_ANDROID_APP_BLOCKED"
                        | "API_KEY_IOS_APP_BLOCKED"
                ) {
                    return true;
                }
            }
        }
    }
    if let Some(message) = error_obj.get("message").and_then(Value::as_str) {
        let lower = message.to_ascii_lowercase();
        if lower.contains("api key not valid")
            || lower.contains("api_key_invalid")
            || lower.contains("api key expired")
            || lower.contains("invalid api key")
        {
            return true;
        }
    }
    false
}

/// 允许长输出的请求（作者核验把上限提到 32768，带推理时实测要107秒）在默认120秒内会被切断；
/// 只按本次请求的 max_tokens 放宽到300秒，其余调用不变。
const LLM_LONG_OUTPUT_TIMEOUT: Duration = Duration::from_secs(300);
const LONG_OUTPUT_TOKENS: u64 = 16384;

pub(super) fn request_timeout(params: Option<&Value>) -> Duration {
    let max_tokens = params
        .and_then(|params| {
            params
                .get("max_tokens")
                .or_else(|| params.get("max_completion_tokens"))
                .or_else(|| params.get("max_output_tokens"))
                .or_else(|| params.get("maxOutputTokens"))
                .or_else(|| params.pointer("/generationConfig/maxOutputTokens"))
        })
        .and_then(Value::as_u64);
    if max_tokens.is_some_and(|tokens| tokens > LONG_OUTPUT_TOKENS) {
        LLM_LONG_OUTPUT_TIMEOUT
    } else {
        LLM_REQUEST_TIMEOUT
    }
}

/// 连接阶段失败（代理建立隧道失败、TCP/TLS 握手失败）时请求还没送到提供方，不会产生调用或计费，
/// 就地再连至多两次。2026-10-17 实测本机代理约四分之一的调用在 5 秒内断在这一步，玩家只能手动重送。
/// 已经送出请求之后的任何失败（超时、读响应中断、HTTP 错误）仍按原规则不重试。
pub(crate) async fn send_before_reaching_provider(
    request: reqwest::RequestBuilder,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut request = request;
    for attempt in 0.. {
        let spare = request.try_clone();
        match request.send().await {
            Err(error) if error.is_connect() && !error.is_timeout() && attempt < CONNECT_RETRIES => {
                let Some(next) = spare else { return Err(error) };
                log::warn!("模型连接未建立（请求尚未送出），{}毫秒后重新连接", CONNECT_RETRY_DELAY_MS * (attempt + 1));
                tokio::time::sleep(Duration::from_millis(CONNECT_RETRY_DELAY_MS * (attempt + 1))).await;
                request = next;
            }
            result => return result,
        }
    }
    unreachable!()
}

const CONNECT_RETRIES: u64 = 2;
const CONNECT_RETRY_DELAY_MS: u64 = 800;

pub(super) fn transport_error(error: &reqwest::Error) -> String {
    transport_error_after(error, LLM_REQUEST_TIMEOUT)
}

pub(super) fn transport_error_after(error: &reqwest::Error, timeout: Duration) -> String {
    if error.is_timeout() {
        format!(
            "模型请求超时（{}秒），请稍后重试或检查模型响应速度",
            timeout.as_secs()
        )
    } else if error.is_connect() {
        "无法连接到模型服务，请检查 API 地址与网络".to_string()
    } else {
        "模型 HTTP 请求或响应读取失败，请检查协议与服务状态".to_string()
    }
}

/// Reading JSON includes receiving the body. A timeout or broken body after
/// HTTP headers arrived is still a transport failure, not malformed JSON.
pub(super) async fn read_response_json(
    response: reqwest::Response,
    invalid_json_message: &'static str,
) -> Result<Value, String> {
    // reqwest may classify an incomplete HTTP body as `decode` as well. Keep
    // the body-read boundary explicit instead of guessing from that flag.
    let body = response
        .bytes()
        .await
        .map_err(|error| transport_error(&error))?;
    serde_json::from_slice(&body).map_err(|_| invalid_json_message.to_string())
}

async fn call_chat_completions(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, ModelCallFailure> {
    let api_key = decrypt_if_present(&model.api_key, encryption_key_path)?;
    let endpoint = build_chat_completions_endpoint(model.api_url.as_str())?;
    let timeout = request_timeout(params.as_ref());
    let body = build_request_body(
        model.name.as_str(),
        model.api_url.as_str(),
        messages,
        params,
        false,
    );
    let client = model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| transport_error(&error))?;

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = send_before_reaching_provider(request)
        .await
        .map_err(|error| transport_error_after(&error, timeout))?;

    if !response.status().is_success() {
        return Err(http_error_from_response(response).await.into());
    }

    let body = response
        .bytes()
        .await
        .map_err(|error| transport_error_after(&error, timeout))?;
    let parsed: Value = serde_json::from_slice(&body)
        .map_err(|_| "解析模型响应失败：服务未返回兼容的 JSON".to_string())?;
    let prompt_tokens = parsed
        .get("usage")
        .and_then(|usage| usage.get("prompt_tokens"))
        .and_then(Value::as_i64);
    let completion_tokens = parsed
        .get("usage")
        .and_then(|usage| usage.get("completion_tokens"))
        .and_then(Value::as_i64);

    let content = message_content(&parsed).map_err(|message| ModelCallFailure {
        message,
        response: Some(ModelCallResult {
            // Empty means a complete response lacked assistant text, not that
            // a valid empty answer was accepted. The failure remains fatal.
            content: parsed
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            prompt_tokens,
            completion_tokens,
        }),
    })?;
    Ok(ModelCallResult {
        content,
        prompt_tokens,
        completion_tokens,
    })
}

pub async fn stream_openai_compatible_model<F>(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &std::path::Path,
    on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(String) + Send,
{
    if model.protocol.as_deref() == Some("jev-systemone") {
        return Err("Jev 是判定模型，不提供文字流".into());
    }
    let params = apply_model_generation_defaults(model, params);
    match model_protocol(model) {
        ModelProtocol::AnthropicMessages => {
            anthropic::stream(model, messages, params, encryption_key_path, on_chunk).await
        }
        ModelProtocol::GeminiNative => {
            gemini::stream(model, messages, params, encryption_key_path, on_chunk).await
        }
        ModelProtocol::OllamaNative => {
            ollama::stream(model, messages, params, encryption_key_path, on_chunk).await
        }
        ModelProtocol::OpenAiChat => {
            stream_chat_completions(model, messages, params, encryption_key_path, on_chunk).await
        }
    }
}

async fn stream_chat_completions<F>(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
    mut on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(String) + Send,
{
    let api_key = decrypt_if_present(&model.api_key, encryption_key_path)?;
    let endpoint = build_chat_completions_endpoint(model.api_url.as_str())?;
    let timeout = request_timeout(params.as_ref());
    let body = build_request_body(
        model.name.as_str(),
        model.api_url.as_str(),
        messages,
        params,
        true,
    );
    let client = model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| transport_error_after(&error, timeout))?;

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = send_before_reaching_provider(request)
        .await
        .map_err(|error| transport_error_after(&error, timeout))?;

    if !response.status().is_success() {
        return Err(http_error_from_response(response).await);
    }

    let mut full_text = String::new();
    let mut decoder = SseTextDecoder::default();
    let mut chunk_buffer = String::new();
    let mut last_emit_at = Instant::now();
    let mut stream = response.bytes_stream();

    while let Some(item) = stream.next().await {
        let bytes = item.map_err(|error| transport_error_after(&error, timeout))?;
        for delta in decoder.push(&bytes)? {
            full_text.push_str(&delta);
            chunk_buffer.push_str(&delta);
            if chunk_buffer.chars().count() >= 24
                || last_emit_at.elapsed() >= Duration::from_millis(40)
            {
                on_chunk(std::mem::take(&mut chunk_buffer));
                last_emit_at = Instant::now();
            }
        }
        if decoder.is_done() {
            break;
        }
    }

    for delta in decoder.finish()? {
        full_text.push_str(&delta);
        chunk_buffer.push_str(&delta);
    }

    if !chunk_buffer.is_empty() {
        on_chunk(chunk_buffer);
    }

    Ok(full_text)
}

fn build_chat_completions_endpoint(api_url: &str) -> Result<String, String> {
    let mut url =
        reqwest::Url::parse(api_url.trim()).map_err(|_| "模型 API 地址无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("模型 API 地址必须为 HTTP 或 HTTPS".to_string());
    }
    let path = url.path().trim_end_matches('/');
    if path.ends_with("/responses") {
        return Err(
            "当前文字适配使用 Chat Completions，请填写 /v1 或 /chat/completions 地址".to_string(),
        );
    }
    let is_google_ai_studio = url.host_str() == Some("generativelanguage.googleapis.com");
    let path_lower = path.to_ascii_lowercase();
    let path = if is_google_ai_studio
        && matches!(
            path_lower.as_str(),
            "" | "/v1beta"
                | "/v1"
                | "/v1beta/openai"
                | "/v1beta/openai/chat/completions"
        )
    {
        "/v1beta/openai/chat/completions".to_string()
    } else if path_lower.ends_with("/chat/completions") {
        path.to_string()
    } else if path.is_empty() && url.host_str() == Some("api.openai.com") {
        "/v1/chat/completions".to_string()
    } else {
        format!("{path}/chat/completions")
    };
    url.set_path(&path);
    if is_google_ai_studio {
        // Never transmit Google AI Studio API keys in URL query parameters.
        let query: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(key, _)| {
                !key.eq_ignore_ascii_case("key")
                    && !key.eq_ignore_ascii_case("api_key")
                    && !key.eq_ignore_ascii_case("apikey")
            })
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        url.set_query(None);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
    }
    url.set_fragment(None);
    Ok(url.to_string())
}

fn build_request_body(
    model_name: &str,
    api_url: &str,
    messages: Vec<Value>,
    params: Option<Value>,
    stream: bool,
) -> Value {
    let mut body = serde_json::Map::new();
    if let Some(Value::Object(object)) = params {
        for (key, value) in object {
            // A world writer's expression preferences belong to host context,
            // not the provider's generation-parameter protocol.
            if key != "narrativeStyle" {
                body.insert(key, value);
            }
        }
    }
    let parsed_url = reqwest::Url::parse(api_url).ok();
    let official_openai = parsed_url
        .as_ref()
        .is_some_and(|url| url.host_str() == Some("api.openai.com"));
    let official_google_ai_studio = parsed_url
        .as_ref()
        .is_some_and(|url| url.host_str() == Some("generativelanguage.googleapis.com"));
    let normalized_model = if official_google_ai_studio {
        model_name
            .trim()
            .strip_prefix("models/")
            .unwrap_or(model_name.trim())
    } else {
        model_name
    };
    // Parameters may tune generation, but cannot replace the selected model,
    // scoped NPC messages, or the caller's transport mode.
    body.insert(
        "model".to_string(),
        Value::String(normalized_model.to_string()),
    );
    body.insert("messages".to_string(), Value::Array(messages));

    if !body.contains_key("temperature") && !official_openai && !official_google_ai_studio {
        body.insert("temperature".to_string(), json!(0.7));
    }

    if let Some(top_p) = body.get("topP").cloned() {
        if !body.contains_key("top_p") {
            body.insert("top_p".to_string(), top_p);
        }
        body.remove("topP");
    }

    if official_openai {
        if let Some(limit) = body.remove("max_tokens") {
            body.entry("max_completion_tokens").or_insert(limit);
        }
        // Official documented reasoning families do not accept sampling
        // controls while reasoning. Never infer this from a proxy's model name.
        let is_family =
            |prefix: &str| model_name == prefix || model_name.starts_with(&format!("{prefix}-"));
        let always_reasoning = [
            "o1",
            "o3",
            "o4-mini",
            "gpt-5",
            "gpt-5-mini",
            "gpt-5-nano",
            "gpt-5-pro",
        ]
        .iter()
        .any(|name| is_family(name));
        let optional_reasoning = [
            "gpt-5.1", "gpt-5.2", "gpt-5.4", "gpt-5.5", "gpt-5.6", "gpt-6", "gpt-6.1",
        ]
        .iter()
        .any(|name| is_family(name));
        if always_reasoning
            || (optional_reasoning
                && body.get("reasoning_effort").and_then(Value::as_str) != Some("none"))
        {
            for key in ["temperature", "top_p", "logprobs", "top_logprobs"] {
                body.remove(key);
            }
        }
    }

    let qwen_compatible = format!("{model_name} {api_url}")
        .to_lowercase()
        .contains("qwen")
        || format!("{model_name} {api_url}")
            .to_lowercase()
            .contains("dashscope")
        || format!("{model_name} {api_url}")
            .to_lowercase()
            .contains("aliyun");
    if qwen_compatible && !body.contains_key("enable_thinking") && !stream {
        body.insert("enable_thinking".to_string(), Value::Bool(false));
    }

    body.insert("stream".to_string(), Value::Bool(stream));

    Value::Object(body)
}

/// 为 Anthropic 协议的消息添加 cache_control 标记。
/// 将 system 消息的 content 转为带 cache_control 的 content block 结构。
pub fn apply_anthropic_cache_control(messages: &mut [Value]) {
    for message in messages.iter_mut() {
        let is_system = message
            .get("role")
            .and_then(Value::as_str)
            .map(|role| role == "system")
            .unwrap_or(false);

        if !is_system {
            continue;
        }

        // 将 system message 的 content 转换为带 cache_control 的 content block
        if let Some(content) = message.get("content").cloned() {
            match content {
                Value::String(text) => {
                    message.as_object_mut().unwrap().insert(
                        "content".to_string(),
                        json!([
                            {
                                "type": "text",
                                "text": text,
                                "cache_control": { "type": "ephemeral" }
                            }
                        ]),
                    );
                }
                Value::Array(blocks) => {
                    // 在最后一个 block 上添加 cache_control
                    let mut new_blocks = blocks;
                    if let Some(last) = new_blocks.last_mut() {
                        if let Some(obj) = last.as_object_mut() {
                            obj.insert("cache_control".to_string(), json!({ "type": "ephemeral" }));
                        }
                    }
                    message
                        .as_object_mut()
                        .unwrap()
                        .insert("content".to_string(), Value::Array(new_blocks));
                }
                _ => {}
            }
        }
    }
}

/// 为支持自动前缀缓存的 API（OpenAI/DeepSeek）优化消息结构。
/// 确保 system prompt 在前，动态内容在后。此函数不需要修改消息格式，
/// 但可以添加 prompt_cache_key 来提升路由命中率。
#[allow(dead_code)]
pub fn compute_prefix_cache_key(messages: &[Value]) -> Option<String> {
    // 提取 system message 的前 256 字符作为缓存路由 hint
    let system_content = messages.iter().find_map(|msg| {
        let is_system = msg.get("role").and_then(Value::as_str) == Some("system");
        if is_system {
            msg.get("content").and_then(Value::as_str)
        } else {
            None
        }
    })?;

    if system_content.len() < 100 {
        return None;
    }

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    // 只取前 512 字符参与哈希，保证稳定性
    let prefix = system_content.chars().take(512).collect::<String>();
    prefix.hash(&mut hasher);
    Some(format!("{:016x}", hasher.finish()))
}

fn value_to_template_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        _ => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::*;

    #[test]
    fn only_long_output_requests_get_the_longer_timeout() {
        assert_eq!(request_timeout(None), LLM_REQUEST_TIMEOUT);
        assert_eq!(request_timeout(Some(&json!({"max_tokens":16384}))), LLM_REQUEST_TIMEOUT);
        assert_eq!(request_timeout(Some(&json!({"max_tokens":32768}))), LLM_LONG_OUTPUT_TIMEOUT);
        assert_eq!(
            request_timeout(Some(&json!({"max_completion_tokens":32768}))),
            LLM_LONG_OUTPUT_TIMEOUT
        );
        assert_eq!(
            request_timeout(Some(&json!({"generationConfig":{"maxOutputTokens":32768}}))),
            LLM_LONG_OUTPUT_TIMEOUT
        );
        assert_eq!(request_timeout(Some(&json!({"temperature":0}))), LLM_REQUEST_TIMEOUT);
    }

    fn model(url: &str, protocol: Option<&str>) -> ResolvedModelConfig {
        ResolvedModelConfig {
            network_mode: None,
            name: "claude-via-proxy".into(),
            provider: Some("Anthropic".into()),
            api_url: url.into(),
            api_key: None,
            protocol: protocol.map(str::to_owned),
            max_tokens: None,
            thinking_mode: None,
        }
    }

    #[test]
    fn protocol_selection_preserves_custom_compatible_urls_and_respects_explicit_selection() {
        for (url, protocol, expected) in [
            ("https://api.deepseek.com", None, ModelProtocol::OpenAiChat),
            (
                "https://api.anthropic.com",
                None,
                ModelProtocol::AnthropicMessages,
            ),
            (
                "https://generativelanguage.googleapis.com",
                Some("legacy"),
                ModelProtocol::GeminiNative,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/",
                None,
                ModelProtocol::OpenAiChat,
            ),
            ("http://localhost:11434", None, ModelProtocol::OllamaNative),
            ("http://localhost:11434/v1", None, ModelProtocol::OpenAiChat),
            ("https://proxy.invalid", None, ModelProtocol::OpenAiChat),
            (
                "https://proxy.invalid",
                Some("anthropic-messages"),
                ModelProtocol::AnthropicMessages,
            ),
            (
                "https://api.anthropic.com",
                Some("openai-chat"),
                ModelProtocol::OpenAiChat,
            ),
        ] {
            assert_eq!(model_protocol(&model(url, protocol)), expected, "{url}");
        }
        assert_eq!(
            detect_prefix_cache_protocol(&model("https://proxy.invalid", Some("openai-chat"))),
            PrefixCacheProtocol::OpenAiAutomatic
        );
        assert_eq!(
            detect_prefix_cache_protocol(&model("https://proxy.invalid", Some("gemini-native"))),
            PrefixCacheProtocol::None
        );
    }

    #[test]
    fn compatible_endpoint_handles_root_base_full_path_and_query_without_duplicate_suffix() {
        for (input, expected) in [
            (
                "https://api.openai.com",
                "https://api.openai.com/v1/chat/completions",
            ),
            (
                "https://api.deepseek.com/",
                "https://api.deepseek.com/chat/completions",
            ),
            (
                "https://proxy.invalid/custom/v1/",
                "https://proxy.invalid/custom/v1/chat/completions",
            ),
            (
                "https://proxy.invalid/v1/chat/completions?region=test",
                "https://proxy.invalid/v1/chat/completions?region=test",
            ),
        ] {
            assert_eq!(build_chat_completions_endpoint(input).unwrap(), expected);
        }
        assert!(build_chat_completions_endpoint("https://api.openai.com/v1/responses").is_err());
    }

    #[test]
    fn json_output_defaults_reach_both_chat_request_bodies_without_overriding_explicit_formats() {
        for url in ["https://api.deepseek.com", "https://api.openai.com/v1"] {
            let selected = model(url, Some("openai-chat"));
            for stream in [false, true] {
                let params =
                    json_object_params(&selected, Some(json!({"max_tokens":1024}))).unwrap();
                let body = build_request_body(
                    &selected.name,
                    url,
                    vec![json!({"role":"user","content":"输出 JSON"})],
                    params,
                    stream,
                );
                assert_eq!(body["response_format"], json!({"type":"json_object"}));
                assert_eq!(body["stream"], stream);
                for format in [
                    Value::Null,
                    json!({"type":"text"}),
                    json!({"type":"json_schema","json_schema":{"name":"answer","schema":{"type":"object"}}}),
                ] {
                    let params = json_object_params(
                        &selected,
                        Some(json!({"response_format":format,"temperature":0.4})),
                    )
                    .unwrap();
                    let body = build_request_body(&selected.name, url, vec![], params, stream);
                    assert_eq!(body["response_format"], format);
                }
            }
        }
        let selected = model("https://proxy.invalid", Some("openai-chat"));
        let params = json_object_params(&selected, None).unwrap();
        let body = build_request_body(&selected.name, &selected.api_url, vec![], params, false);
        assert!(body.get("response_format").is_none());
    }

    #[test]
    fn parameters_cannot_replace_scoped_context_model_or_transport() {
        let messages = vec![json!({"role":"user","content":"scoped NPC context"})];
        let body = build_request_body(
            "selected-model",
            "https://proxy.invalid",
            messages.clone(),
            Some(
                json!({"model":"other","messages":[],"stream":true,"temperature":0.4,"topP":0.6,"narrativeStyle":{"voice":"克制"}}),
            ),
            false,
        );
        assert_eq!(body["model"], "selected-model");
        assert_eq!(body["messages"], json!(messages));
        assert_eq!(body["stream"], false);
        assert_eq!(body["temperature"], 0.4);
        assert_eq!(body["top_p"], 0.6);
        assert!(body.get("narrativeStyle").is_none());
    }

    #[test]
    fn chinese_error_and_cache_prefix_truncation_never_split_utf8() {
        let text = "中".repeat(600);
        let error = extract_json_payload(&text).unwrap_err();
        assert!(error.contains(&"中".repeat(500)));
        assert!(compute_prefix_cache_key(&[json!({"role":"system","content":text})]).is_some());
    }

    #[test]
    fn official_openai_request_builder_maps_token_budget_without_reintroducing_sampling() {
        for name in ["o3", "gpt-5-mini", "gpt-5.2", "gpt-6-astra"] {
            let body = build_request_body(
                name,
                "https://api.openai.com/v1",
                vec![],
                Some(json!({"max_tokens":2048,"temperature":0.7,"topP":0.9})),
                false,
            );
            assert_eq!(body["max_completion_tokens"], 2048);
            for key in ["temperature", "top_p", "max_tokens"] {
                assert!(body.get(key).is_none());
            }
        }
        let probe = build_request_body(
            "unknown-future-model",
            "https://api.openai.com/v1",
            vec![],
            Some(json!({"max_completion_tokens":2048})),
            false,
        );
        assert!(probe.get("temperature").is_none());
        let non_reasoning = build_request_body(
            "gpt-5.2",
            "https://api.openai.com/v1",
            vec![],
            Some(json!({"reasoning_effort":"none","temperature":0.4})),
            false,
        );
        assert_eq!(non_reasoning["temperature"], 0.4);
        let proxy = build_request_body(
            "gpt-5.2",
            "https://proxy.invalid",
            vec![],
            Some(json!({"temperature":0.7,"max_tokens":100})),
            false,
        );
        assert_eq!(proxy["temperature"], 0.7);
        assert_eq!(proxy["max_tokens"], 100);
    }

    #[test]
    fn google_ai_studio_protocol_endpoint_and_request_body_compatibility() {
        for (url, protocol, expected) in [
            (
                "https://generativelanguage.googleapis.com",
                Some("auto"),
                ModelProtocol::GeminiNative,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta",
                None,
                ModelProtocol::GeminiNative,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash",
                Some("auto"),
                ModelProtocol::GeminiNative,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai",
                Some("auto"),
                ModelProtocol::OpenAiChat,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/",
                None,
                ModelProtocol::OpenAiChat,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/OpenAI",
                Some("auto"),
                ModelProtocol::OpenAiChat,
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
                Some("auto"),
                ModelProtocol::OpenAiChat,
            ),
        ] {
            assert_eq!(model_protocol(&model(url, protocol)), expected, "{url}");
        }

        for (input, expected) in [
            (
                "https://generativelanguage.googleapis.com/v1beta/openai",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/OpenAI",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com/V1BETA/OpenAI/Chat/Completions",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
            (
                "https://generativelanguage.googleapis.com/v1beta?KEY=AIzaSECRET_MUST_STRIP&api_key=AIzaSECRET2&apiKey=AIzaSECRET3",
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
            ),
        ] {
            let resolved = build_chat_completions_endpoint(input).unwrap();
            assert_eq!(resolved, expected, "{input}");
            assert!(!resolved.contains("AIzaSECRET"));
            assert!(!resolved.contains("/openai/v1/"));
        }

        let body = build_request_body(
            "models/gemini-3.1-pro-preview",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            vec![json!({"role":"user","content":"hi"})],
            Some(json!({"max_tokens": 2048})),
            false,
        );
        assert_eq!(body["model"], "gemini-3.1-pro-preview");
        assert!(body.get("temperature").is_none());
        assert_eq!(body["max_tokens"], 2048);

        let with_temp = build_request_body(
            "gemini-2.5-flash",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            vec![],
            Some(json!({"temperature": 0.4})),
            false,
        );
        assert_eq!(with_temp["temperature"], 0.4);
    }

    #[test]
    fn google_api_key_400_detection_is_precise_and_never_leaks_secret() {
        for body in [
            json!({
                "error": {
                    "code": 400,
                    "message": "API key not valid. Please pass a valid API key. AIzaSECRET",
                    "status": "INVALID_ARGUMENT",
                    "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "API_KEY_INVALID"}]
                }
            })
            .to_string(),
            json!([{
                "error": {
                    "code": 400,
                    "message": "API key not valid. Please pass a valid API key.",
                    "status": "INVALID_ARGUMENT",
                    "details": [{"reason": "API_KEY_INVALID"}]
                }
            }])
            .to_string(),
            json!({
                "error": {
                    "code": 400,
                    "message": "API key expired. Please renew the API key.",
                    "details": [{"reason": "API_KEY_EXPIRED"}]
                }
            })
            .to_string(),
        ] {
            assert!(is_google_api_key_error(body.as_bytes()), "{body}");
        }
        for non_key in [
            json!({"error": {"code": 400, "message": "Invalid JSON payload received. Unknown name \"foo\"", "status": "INVALID_ARGUMENT"}}).to_string(),
            json!({"error": {"code": 400, "message": "User location is not supported for the API use.", "status": "FAILED_PRECONDITION"}}).to_string(),
            "not json at all API_KEY_INVALID".to_string(),
        ] {
            assert!(!is_google_api_key_error(non_key.as_bytes()), "{non_key}");
        }
    }
}

#[cfg(test)]
mod connect_retry_tests {
    use super::send_before_reaching_provider;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{atomic::{AtomicUsize, Ordering}, Arc},
        thread,
        time::Duration,
    };

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    fn serve(listener: TcpListener, status: &'static str, count: Arc<AtomicUsize>, requests: usize) {
        thread::spawn(move || {
            for _ in 0..requests {
                let Ok((mut socket, _)) = listener.accept() else { return };
                count.fetch_add(1, Ordering::SeqCst);
                let mut buffer = [0u8; 4096];
                let _ = socket.read(&mut buffer);
                let _ = write!(socket, "HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}");
            }
        });
    }

    #[test]
    fn reconnects_when_the_service_was_not_reachable_yet() {
        // 端口先空着（连接被拒，请求没送出），稍后才开始监听
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let served = count.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            serve(TcpListener::bind(("127.0.0.1", port)).unwrap(), "200 OK", served, 1);
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = runtime()
            .block_on(send_before_reaching_provider(client.post(format!("http://127.0.0.1:{port}/")).body("{}")))
            .unwrap();
        assert!(response.status().is_success());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn never_resends_a_request_the_service_already_received() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        serve(listener, "500 Internal Server Error", count.clone(), 3);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = runtime()
            .block_on(send_before_reaching_provider(client.post(format!("http://127.0.0.1:{port}/")).body("{}")))
            .unwrap();
        assert_eq!(response.status().as_u16(), 500);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn gives_up_after_two_reconnects() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let started = std::time::Instant::now();
        let error = runtime()
            .block_on(send_before_reaching_provider(client.post(format!("http://127.0.0.1:{port}/")).body("{}")))
            .unwrap_err();
        assert!(error.is_connect());
        // 两次重连分别等 0.8 秒、1.6 秒
        assert!(started.elapsed() >= Duration::from_millis(2400));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn model_generation_defaults_map_max_tokens_and_thinking_across_protocols() {
        use super::{apply_model_generation_defaults, ResolvedModelConfig};
        use serde_json::json;
        // 1. DEFAULT + None 保持原参数零改动
        let base = ResolvedModelConfig {
            name: "qwen4".into(),
            api_url: "http://127.0.0.1:8080/v1".into(),
            protocol: Some("openai-chat".into()),
            ..Default::default()
        };
        let orig = Some(json!({"max_tokens": 2048}));
        assert_eq!(apply_model_generation_defaults(&base, orig.clone()), orig);

        // 2. 自部署 llama-server (Qwen4): OFF -> enable_thinking=false + reasoning_effort=none + max_tokens
        let mut local_off = base.clone();
        local_off.max_tokens = Some(4096);
        local_off.thinking_mode = Some("OFF".into());
        let p = apply_model_generation_defaults(&local_off, None).unwrap();
        assert_eq!(p["max_tokens"], 4096);
        assert_eq!(p["reasoning_effort"], "none");
        assert_eq!(p["chat_template_kwargs"]["enable_thinking"], false);

        // 3. 自部署 llama-server: HIGH + 16384
        let mut local_high = base.clone();
        local_high.max_tokens = Some(16384);
        local_high.thinking_mode = Some("HIGH".into());
        let p = apply_model_generation_defaults(&local_high, Some(json!({"max_tokens": 480}))).unwrap();
        assert_eq!(p["max_tokens"], 16384);
        assert_eq!(p["reasoning_effort"], "high");
        assert_eq!(p["chat_template_kwargs"]["enable_thinking"], true);

        // 4. Gemini 3 原生: LOW -> thinkingLevel="low", maxOutputTokens
        let gemini3 = ResolvedModelConfig {
            name: "gemini-3.8-flash".into(),
            api_url: "https://generativelanguage.googleapis.com".into(),
            protocol: Some("gemini-native".into()),
            max_tokens: Some(8192),
            thinking_mode: Some("LOW".into()),
            ..Default::default()
        };
        let p = apply_model_generation_defaults(&gemini3, None).unwrap();
        assert_eq!(p["generationConfig"]["maxOutputTokens"], 8192);
        assert_eq!(p["generationConfig"]["thinkingConfig"], json!({"thinkingLevel": "low"}));

        // 5. DeepSeek 官方: OFF -> thinking.type=disabled 且移除 reasoning_effort
        let deepseek = ResolvedModelConfig {
            name: "deepseek-flash".into(),
            api_url: "https://api.deepseek.com".into(),
            protocol: Some("openai-chat".into()),
            max_tokens: Some(4096),
            thinking_mode: Some("OFF".into()),
            ..Default::default()
        };
        let p = apply_model_generation_defaults(&deepseek, Some(json!({"reasoning_effort": "low"}))).unwrap();
        assert_eq!(p["thinking"], json!({"type": "disabled"}));
        assert!(p.get("reasoning_effort").is_none());
        assert_eq!(p["max_tokens"], 4096);

        // 6. Ollama 原生: OFF -> think=false, MEDIUM -> think=true
        let ollama = ResolvedModelConfig {
            name: "qwen3:32b".into(),
            api_url: "http://127.0.0.1:11434".into(),
            protocol: Some("ollama-native".into()),
            max_tokens: Some(8192),
            thinking_mode: Some("MEDIUM".into()),
            ..Default::default()
        };
        let p = apply_model_generation_defaults(&ollama, None).unwrap();
        assert_eq!(p["think"], true);
        assert_eq!(p["max_tokens"], 8192);
    }
}
