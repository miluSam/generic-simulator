use std::collections::HashMap;
use std::path::Path;

use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};

pub mod cache;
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

#[derive(Clone, Debug)]
pub struct ModelCallResult {
    pub content: String,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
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
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return serde_json::from_str(trimmed)
            .map_err(|error| format!("解析 JSON 输出失败：{error}"));
    }

    if let Some(start) = trimmed.find("```json") {
        let remain = &trimmed[start + 7..];
        if let Some(end) = remain.find("```") {
            return serde_json::from_str(remain[..end].trim())
                .map_err(|error| format!("解析 JSON 代码块失败：{error}"));
        }
    }
    if let Some(start) = trimmed.find("```") {
        let remain = &trimmed[start + 3..];
        if let Some(end) = remain.find("```") {
            return serde_json::from_str(remain[..end].trim())
                .map_err(|error| format!("解析代码块 JSON 失败：{error}"));
        }
    }
    if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            if end > start {
                return serde_json::from_str(&trimmed[start..=end])
                    .map_err(|error| format!("解析截取 JSON 失败：{error}"));
            }
        }
    }

    Err("模型输出中没有可解析的 JSON".to_string())
}

/// 带缓存的模型调用。先查本地缓存，命中则直接返回；未命中则调用 API 并写入缓存。
pub async fn call_openai_compatible_model_cached(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
    database_path: &Path,
    skill_key: Option<&str>,
) -> Result<ModelCallResult, String> {
    let cache_key = cache::compute_cache_key(&model.name, &messages, &params);

    // 查缓存
    if let Ok(Some(cached)) = cache::lookup_cache(database_path, &cache_key) {
        return Ok(cached);
    }

    // 调用 API
    let result =
        call_openai_compatible_model(model, messages, params, encryption_key_path).await?;

    // 写入缓存（忽略写入错误，不影响主流程）
    let _ = cache::store_cache(database_path, &cache_key, &model.name, skill_key, &result);

    Ok(result)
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
    let client = Client::new();

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = request
        .send()
        .await
        .map_err(|error| format!("发送模型请求失败：{error}"))?;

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
    let client = Client::new();

    let mut request = client.post(endpoint).json(&body);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }

    let response = request
        .send()
        .await
        .map_err(|error| format!("发送模型流式请求失败：{error}"))?;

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
    let mut stream = response.bytes_stream();

    while let Some(item) = stream.next().await {
        let bytes = item.map_err(|error| format!("读取模型流式响应失败：{error}"))?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer = buffer[pos + 1..].to_string();

            if !line.starts_with("data:") {
                continue;
            }

            let data = line.trim_start_matches("data:").trim();
            if data == "[DONE]" {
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
                on_chunk(delta.to_string());
            }
        }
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

fn value_to_template_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        _ => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}
