use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};

const LLM_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

mod security;

pub(crate) use self::security::{
    decrypt_if_present, encrypt_if_present, has_secret, normalize_optional_string,
};

#[derive(Clone, Debug)]
pub struct ResolvedModelConfig {
    pub name: String,
    pub provider: Option<String>,
    pub api_url: String,
    pub api_key: Option<String>,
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
    let signature = format!(
        "{} {} {}",
        model.name.to_lowercase(),
        model.api_url.to_lowercase(),
        model.provider.as_deref().unwrap_or("").to_lowercase()
    );

    if signature.contains("anthropic") || signature.contains("claude") {
        return PrefixCacheProtocol::Anthropic;
    }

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

pub fn extract_json_payload(content: &str) -> Result<Value, String> {
    let trimmed = content.trim();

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
        &trimmed[..trimmed.len().min(500)]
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
    let api_key = decrypt_if_present(&model.api_key, encryption_key_path)?;
    let endpoint = build_chat_completions_endpoint(model.api_url.as_str());
    let body = build_request_body(
        model.name.as_str(),
        model.api_url.as_str(),
        messages,
        params,
        false,
    );
    let client = Client::builder()
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(LLM_REQUEST_TIMEOUT)
        .build()
        .map_err(|error| format!("创建 HTTP 客户端失败：{error}"))?;

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            format!(
                "模型请求超时（{}秒），请检查网络连接或尝试更换模型",
                LLM_REQUEST_TIMEOUT.as_secs()
            )
        } else if error.is_connect() {
            format!("无法连接到模型服务，请检查 API 地址是否正确：{error}")
        } else {
            format!("发送模型请求失败：{error}")
        }
    })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "模型调用失败：{} {}",
            status.as_u16(),
            body.chars().take(300).collect::<String>()
        ));
    }

    let parsed: Value = response
        .json()
        .await
        .map_err(|error| format!("解析模型响应失败：{error}"))?;
    let content = parsed
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("{}")
        .to_string();
    let prompt_tokens = parsed
        .get("usage")
        .and_then(|usage| usage.get("prompt_tokens"))
        .and_then(Value::as_i64);
    let completion_tokens = parsed
        .get("usage")
        .and_then(|usage| usage.get("completion_tokens"))
        .and_then(Value::as_i64);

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
    mut on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(String) + Send,
{
    let api_key = decrypt_if_present(&model.api_key, encryption_key_path)?;
    let endpoint = build_chat_completions_endpoint(model.api_url.as_str());
    let body = build_request_body(
        model.name.as_str(),
        model.api_url.as_str(),
        messages,
        params,
        true,
    );
    let client = Client::builder()
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(LLM_REQUEST_TIMEOUT)
        .build()
        .map_err(|error| format!("创建 HTTP 客户端失败：{error}"))?;

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            format!(
                "模型连接超时（{}秒），请检查网络连接或尝试更换模型",
                LLM_CONNECT_TIMEOUT.as_secs()
            )
        } else if error.is_connect() {
            format!("无法连接到模型服务，请检查 API 地址是否正确：{error}")
        } else {
            format!("发送模型流式请求失败：{error}")
        }
    })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "模型流式调用失败：{} {}",
            status.as_u16(),
            body.chars().take(300).collect::<String>()
        ));
    }

    let mut full_text = String::new();
    let mut buffer = String::new();
    let mut chunk_buffer = String::new();
    let mut last_emit_at = Instant::now();
    let mut stream = response.bytes_stream();

    while let Some(item) = stream.next().await {
        let bytes = item.map_err(|error| {
            if error.is_timeout() {
                format!(
                    "模型流式响应超时（{}秒），请检查网络连接或尝试更换模型",
                    LLM_REQUEST_TIMEOUT.as_secs()
                )
            } else {
                format!("读取模型流式响应失败：{error}")
            }
        })?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer = buffer[pos + 1..].to_string();

            if !line.starts_with("data:") {
                continue;
            }

            let data = line.trim_start_matches("data:").trim();
            if data == "[DONE]" {
                if !chunk_buffer.is_empty() {
                    on_chunk(std::mem::take(&mut chunk_buffer));
                }
                return Ok(full_text);
            }

            let parsed: Value = match serde_json::from_str(data) {
                Ok(value) => value,
                Err(_) => continue,
            };
            let delta = parsed
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|choices| choices.first())
                .and_then(|choice| choice.get("delta"))
                .and_then(|delta| delta.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("");

            if !delta.is_empty() {
                full_text.push_str(delta);
                chunk_buffer.push_str(delta);
                if chunk_buffer.chars().count() >= 24
                    || last_emit_at.elapsed() >= Duration::from_millis(40)
                {
                    on_chunk(std::mem::take(&mut chunk_buffer));
                    last_emit_at = Instant::now();
                }
            }
        }
    }

    if !chunk_buffer.is_empty() {
        on_chunk(chunk_buffer);
    }

    Ok(full_text)
}

fn build_chat_completions_endpoint(api_url: &str) -> String {
    let normalized = api_url.trim().trim_end_matches('/');
    if normalized.ends_with("/chat/completions") {
        normalized.to_string()
    } else {
        format!("{normalized}/chat/completions")
    }
}

fn build_request_body(
    model_name: &str,
    api_url: &str,
    messages: Vec<Value>,
    params: Option<Value>,
    stream: bool,
) -> Value {
    let mut body = serde_json::Map::new();
    body.insert("model".to_string(), Value::String(model_name.to_string()));
    body.insert("messages".to_string(), Value::Array(messages));

    if let Some(Value::Object(object)) = params {
        for (key, value) in object {
            body.insert(key, value);
        }
    }

    if !body.contains_key("temperature") {
        body.insert("temperature".to_string(), json!(0.7));
    }

    if let Some(top_p) = body.get("topP").cloned() {
        if !body.contains_key("top_p") {
            body.insert("top_p".to_string(), top_p);
        }
        body.remove("topP");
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

    if stream {
        body.insert("stream".to_string(), Value::Bool(true));
    }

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
    let prefix = &system_content[..system_content.len().min(512)];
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
