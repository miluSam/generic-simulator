//! Gemini generateContent / streamGenerateContent text adapter.
//! Protocol: https://ai.google.dev/api/generate-content
use std::{path::Path, time::Duration};

use futures_util::StreamExt;
use reqwest::Url;
use serde_json::{json, Map, Value};

use super::{
    decrypt_if_present, http_error_from_response, request_timeout, transport_error_after,
    ModelCallFailure, ModelCallResult, ResolvedModelConfig, LLM_CONNECT_TIMEOUT,
};

fn endpoint(model: &ResolvedModelConfig, streaming: bool) -> Result<Url, String> {
    let mut url =
        Url::parse(model.api_url.trim()).map_err(|_| "Gemini API 地址无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Gemini API 地址必须为 HTTP 或 HTTPS".to_string());
    }
    let name = model
        .name
        .trim()
        .strip_prefix("models/")
        .unwrap_or(model.name.trim());
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains("..")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err("Gemini 模型 ID 无效".to_string());
    }
    let path = url.path().trim_end_matches('/');
    let path_lower = path.to_ascii_lowercase();
    if path_lower.ends_with("/chat/completions")
        || path_lower.split('/').any(|part| part == "openai")
    {
        return Err(
            "Gemini 原生协议不支持 /openai 或 /chat/completions 地址，请改用自动识别或 OpenAI 兼容协议"
                .to_string(),
        );
    }
    let base = if let Some((prefix, _)) = path.split_once("/models/") {
        if prefix.is_empty() {
            "/v1beta".to_string()
        } else {
            prefix.to_string()
        }
    } else if let Some(prefix) = path.strip_suffix("/models") {
        if prefix.is_empty() {
            "/v1beta".to_string()
        } else {
            prefix.to_string()
        }
    } else if path.ends_with("/v1beta") || path.ends_with("/v1") || path.ends_with("/v1alpha") {
        path.to_string()
    } else {
        format!("{path}/v1beta")
    };
    let operation = if streaming {
        "streamGenerateContent"
    } else {
        "generateContent"
    };
    url.set_path(&format!("{base}/models/{name}:{operation}"));
    // Authentication is only sent in a header, never added to a logged URL.
    let query: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| {
            !key.eq_ignore_ascii_case("alt")
                && !key.eq_ignore_ascii_case("key")
                && !key.eq_ignore_ascii_case("api_key")
                && !key.eq_ignore_ascii_case("apikey")
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    if !query.is_empty() || streaming {
        let mut pairs = url.query_pairs_mut();
        pairs.extend_pairs(query);
        if streaming {
            pairs.append_pair("alt", "sse");
        }
    }
    url.set_fragment(None);
    Ok(url)
}

fn text_content(value: Option<&Value>) -> Result<String, String> {
    match value {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            for part in parts {
                if part.get("type").and_then(Value::as_str) != Some("text") {
                    return Err("Gemini 文字适配器不支持此消息内容类型".to_string());
                }
                text.push_str(
                    part.get("text")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Gemini 消息缺少文字内容".to_string())?,
                );
            }
            Ok(text)
        }
        _ => Err("Gemini 消息缺少文字内容".to_string()),
    }
}

fn request_body(messages: Vec<Value>, params: Option<Value>) -> Result<Value, String> {
    let mut system = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    for message in messages {
        let text = text_content(message.get("content"))?;
        let gemini_role = match message.get("role").and_then(Value::as_str) {
            Some("system" | "developer") => {
                system.push(json!({"text": text}));
                continue;
            }
            Some("user") => "user",
            Some("assistant") => "model",
            _ => return Err("Gemini 文字适配器不支持此消息角色".to_string()),
        };
        // Gemini requires alternating user/model turns; merge consecutive same-role messages.
        if let Some(last) = contents.last_mut() {
            if last.get("role").and_then(Value::as_str) == Some(gemini_role) {
                if let Some(parts) = last.get_mut("parts").and_then(Value::as_array_mut) {
                    parts.push(json!({"text": text}));
                    continue;
                }
            }
        }
        contents.push(json!({"role": gemini_role, "parts": [{"text": text}]}));
    }
    if contents.is_empty() {
        return Err("Gemini 请求缺少对话消息".to_string());
    }
    let mut config = Map::new();
    if let Some(params) = params.filter(|value| value.is_object()) {
        for (generic, native) in [
            ("temperature", "temperature"),
            ("top_p", "topP"),
            ("top_k", "topK"),
            ("max_tokens", "maxOutputTokens"),
            ("max_completion_tokens", "maxOutputTokens"),
            ("max_output_tokens", "maxOutputTokens"),
            ("seed", "seed"),
            ("presence_penalty", "presencePenalty"),
            ("frequency_penalty", "frequencyPenalty"),
        ] {
            if let Some(value) = params.get(generic) {
                config.insert(native.into(), value.clone());
            }
        }
        if let Some(stop) = params.get("stop") {
            config.insert(
                "stopSequences".into(),
                if stop.is_string() {
                    json!([stop])
                } else {
                    stop.clone()
                },
            );
        }
        let mut schema_from_response_format = false;
        if let Some(format) = params.get("response_format") {
            match format.get("type").and_then(Value::as_str) {
                Some("json_object") => {
                    config.insert("responseMimeType".into(), json!("application/json"));
                }
                Some("json_schema") => {
                    let schema = format
                        .pointer("/json_schema/schema")
                        .filter(|value| value.is_object())
                        .ok_or_else(|| "Gemini JSON 输出缺少有效 schema".to_string())?;
                    config.insert("responseMimeType".into(), json!("application/json"));
                    config.insert("responseJsonSchema".into(), schema.clone());
                    schema_from_response_format = true;
                }
                Some("text") | None => {}
                _ => return Err("Gemini 不支持此输出格式".to_string()),
            }
        }
        let mut explicit_native_json_schema = false;
        // Allow native generation settings, never message/model/tool overrides.
        for key in [
            "temperature",
            "topP",
            "topK",
            "maxOutputTokens",
            "seed",
            "stopSequences",
            "presencePenalty",
            "frequencyPenalty",
            "responseMimeType",
            "responseSchema",
            "responseJsonSchema",
            "responseFormat",
            "thinkingConfig",
        ] {
            if let Some(value) = params
                .get("generationConfig")
                .and_then(|native| native.get(key))
                .or_else(|| params.get(key))
            {
                if key == "responseJsonSchema" {
                    explicit_native_json_schema = true;
                }
                config.insert(key.into(), value.clone());
            }
        }
        // Avoid sending both responseSchema and auto-converted responseJsonSchema.
        if schema_from_response_format
            && !explicit_native_json_schema
            && config
                .get("responseSchema")
                .is_some_and(|value| !value.is_null())
        {
            config.remove("responseJsonSchema");
        }
    }
    config.insert("candidateCount".into(), json!(1));
    let mut body = json!({"contents": contents, "generationConfig": config});
    if !system.is_empty() {
        body["systemInstruction"] = json!({"parts":system});
    }
    Ok(body)
}

async fn send(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    key_path: &Path,
    streaming: bool,
) -> Result<(reqwest::Response, Duration), String> {
    let url = endpoint(model, streaming)?;
    let timeout = request_timeout(params.as_ref());
    let body = request_body(messages, params)?;
    let key = decrypt_if_present(&model.api_key, key_path)?;
    let client = super::model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| transport_error_after(&error, timeout))?;
    let mut request = client.post(url).json(&body);
    if let Some(key) = key.filter(|value| !value.trim().is_empty()) {
        request = request.header("x-goog-api-key", key);
    }
    let response = super::send_before_reaching_provider(request)
        .await
        .map_err(|error| transport_error_after(&error, timeout))?;
    if !response.status().is_success() {
        return Err(http_error_from_response(response).await);
    }
    Ok((response, timeout))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CandidateFinish {
    None,
    Stop,
    MaxTokens,
    Other,
}

struct CandidateChunk {
    text: String,
    finish: CandidateFinish,
    saw_thought: bool,
}

fn usage_tokens(value: &Value) -> (Option<i64>, Option<i64>, Option<i64>) {
    let prompt_tokens = value
        .pointer("/usageMetadata/promptTokenCount")
        .and_then(Value::as_i64);
    let candidates_tokens = value
        .pointer("/usageMetadata/candidatesTokenCount")
        .and_then(Value::as_i64);
    let thoughts_tokens = value
        .pointer("/usageMetadata/thoughtsTokenCount")
        .and_then(Value::as_i64);
    // Gemini reports thoughtsTokenCount separately from candidatesTokenCount,
    // even though thoughts are billed as output tokens.
    let completion_tokens = match (candidates_tokens, thoughts_tokens) {
        (Some(candidates), Some(thoughts)) => Some(candidates.saturating_add(thoughts)),
        (Some(candidates), None) => Some(candidates),
        (None, Some(thoughts)) => Some(thoughts),
        (None, None) => None,
    };
    (prompt_tokens, completion_tokens, thoughts_tokens)
}

fn is_empty_or_thought_metadata_part(part: &Value) -> bool {
    part.as_object().is_some_and(|map| {
        map.keys()
            .all(|key| matches!(key.as_str(), "thought" | "thoughtSignature"))
    })
}

fn parse_candidate(response: &Value) -> Result<CandidateChunk, String> {
    if response.get("error").is_some_and(|value| !value.is_null()) {
        return Err("Gemini 服务端返回错误，本轮结果无效".to_string());
    }
    if response
        .pointer("/promptFeedback/blockReason")
        .and_then(Value::as_str)
        .is_some_and(|reason| !reason.is_empty() && reason != "BLOCK_REASON_UNSPECIFIED")
    {
        return Err("Gemini 拒绝生成此请求，本轮结果无效".to_string());
    }
    let Some(candidate) = response
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
    else {
        return Ok(CandidateChunk {
            text: String::new(),
            finish: CandidateFinish::None,
            saw_thought: false,
        });
    };
    let finish = match candidate.get("finishReason").and_then(Value::as_str) {
        Some("STOP") => CandidateFinish::Stop,
        Some("MAX_TOKENS") => CandidateFinish::MaxTokens,
        None | Some("FINISH_REASON_UNSPECIFIED") => CandidateFinish::None,
        Some(_) => CandidateFinish::Other,
    };
    let mut text = String::new();
    let mut saw_thought = false;
    if let Some(parts) = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
    {
        for part in parts {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                saw_thought = true;
                continue;
            }
            if let Some(value) = part.get("text").and_then(Value::as_str) {
                text.push_str(value);
            } else if is_empty_or_thought_metadata_part(part) {
                continue;
            } else {
                return Err("Gemini 返回非文字内容，本轮结果无效".to_string());
            }
        }
    }
    Ok(CandidateChunk {
        text,
        finish,
        saw_thought,
    })
}

fn max_tokens_error(has_visible_text: bool, saw_thought: bool) -> String {
    if !has_visible_text && saw_thought {
        "Gemini 思考耗尽输出上限，返回空正文".to_string()
    } else {
        "Gemini 输出达到长度上限，本轮结果无效".to_string()
    }
}

fn empty_content_error(saw_thought: bool) -> String {
    if saw_thought {
        "Gemini 仅返回思考内容，返回空正文".to_string()
    } else {
        "Gemini 返回空正文".to_string()
    }
}

/// Returns visible text and whether candidate zero ended successfully.
#[cfg(test)]
fn response_text(response: &Value) -> Result<(String, bool), String> {
    let chunk = parse_candidate(response)?;
    let (_, _, thoughts_tokens) = usage_tokens(response);
    let saw_thought = chunk.saw_thought || thoughts_tokens.unwrap_or(0) > 0;
    match chunk.finish {
        CandidateFinish::Stop => Ok((chunk.text, true)),
        CandidateFinish::None => Ok((chunk.text, false)),
        CandidateFinish::MaxTokens => {
            Err(max_tokens_error(!chunk.text.trim().is_empty(), saw_thought))
        }
        CandidateFinish::Other => Err("Gemini 输出未正常完成，本轮结果无效".to_string()),
    }
}

pub(super) async fn call_observed(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, ModelCallFailure> {
    let (response, timeout) = send(model, messages, params, encryption_key_path, false).await?;
    let body = response
        .bytes()
        .await
        .map_err(|error| transport_error_after(&error, timeout))?;
    let value: Value =
        serde_json::from_slice(&body).map_err(|_| "Gemini 返回无效 JSON".to_string())?;
    let (prompt_tokens, completion_tokens, thoughts_tokens) = usage_tokens(&value);
    let chunk = parse_candidate(&value)?;
    let saw_thought = chunk.saw_thought || thoughts_tokens.unwrap_or(0) > 0;
    let observed_failure = |message: String, content: String| ModelCallFailure {
        message,
        response: Some(ModelCallResult {
            content,
            prompt_tokens,
            completion_tokens,
        }),
    };
    match chunk.finish {
        CandidateFinish::Stop => {
            if chunk.text.trim().is_empty() {
                return Err(observed_failure(
                    empty_content_error(saw_thought),
                    chunk.text,
                ));
            }
            Ok(ModelCallResult {
                content: chunk.text,
                prompt_tokens,
                completion_tokens,
            })
        }
        CandidateFinish::MaxTokens => Err(observed_failure(
            max_tokens_error(!chunk.text.trim().is_empty(), saw_thought),
            chunk.text,
        )),
        CandidateFinish::None => Err(observed_failure(
            "Gemini 响应缺少正常结束标记，本轮结果无效".to_string(),
            chunk.text,
        )),
        CandidateFinish::Other => Err(observed_failure(
            "Gemini 输出未正常完成，本轮结果无效".to_string(),
            chunk.text,
        )),
    }
}

pub(super) async fn call(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, String> {
    call_observed(model, messages, params, encryption_key_path)
        .await
        .map_err(|failure| failure.message)
}

#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
    data: Vec<String>,
    error_event: bool,
    stopped: bool,
    has_content: bool,
    saw_thought: bool,
}
impl Decoder {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.pending.extend_from_slice(bytes);
        let mut output = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            if let Some(text) = self.line(&line)? {
                output.push(text);
            }
        }
        Ok(output)
    }
    fn line(&mut self, bytes: &[u8]) -> Result<Option<String>, String> {
        let line = std::str::from_utf8(bytes)
            .map_err(|_| "Gemini 流包含无效 UTF-8".to_string())?
            .trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            return self.event();
        }
        if let Some(data) = line.strip_prefix("data:") {
            self.data
                .push(data.strip_prefix(' ').unwrap_or(data).into());
        }
        if line
            .strip_prefix("event:")
            .is_some_and(|event| event.trim() == "error")
        {
            self.error_event = true;
        }
        Ok(None)
    }
    fn event(&mut self) -> Result<Option<String>, String> {
        if self.error_event {
            return Err("Gemini 流返回错误事件，本轮结果无效".to_string());
        }
        if self.data.is_empty() {
            return Ok(None);
        }
        let data = std::mem::take(&mut self.data).join("\n");
        let value: Value =
            serde_json::from_str(&data).map_err(|_| "Gemini 流包含无效 JSON 事件".to_string())?;
        let (_, _, thoughts_tokens) = usage_tokens(&value);
        let chunk = parse_candidate(&value)?;
        self.saw_thought |= chunk.saw_thought || thoughts_tokens.unwrap_or(0) > 0;
        let stopped = match chunk.finish {
            CandidateFinish::Stop => true,
            CandidateFinish::None => false,
            CandidateFinish::MaxTokens => {
                let has_visible = self.has_content || !chunk.text.trim().is_empty();
                return Err(max_tokens_error(has_visible, self.saw_thought));
            }
            CandidateFinish::Other => {
                return Err("Gemini 输出未正常完成，本轮结果无效".to_string())
            }
        };
        if self.stopped && !chunk.text.is_empty() {
            return Err("Gemini 结束后仍返回正文，本轮结果无效".to_string());
        }
        self.stopped |= stopped;
        self.has_content |= !chunk.text.trim().is_empty();
        Ok((!chunk.text.is_empty()).then_some(chunk.text))
    }
    fn finish(&mut self) -> Result<Vec<String>, String> {
        let mut output = Vec::new();
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            if let Some(text) = self.line(&line)? {
                output.push(text);
            }
        }
        if let Some(text) = self.event()? {
            output.push(text);
        }
        if !self.stopped {
            return Err("Gemini 流意外结束，未收到正常结束标记".to_string());
        }
        if !self.has_content {
            return Err(empty_content_error(self.saw_thought));
        }
        Ok(output)
    }
}

pub(super) async fn stream<F>(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
    mut on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(String) + Send,
{
    let (response, timeout) = send(model, messages, params, encryption_key_path, true).await?;
    let mut bytes = response.bytes_stream();
    let mut decoder = Decoder::default();
    let mut result = String::new();
    while let Some(chunk) = bytes.next().await {
        for text in decoder.push(&chunk.map_err(|error| transport_error_after(&error, timeout))?)? {
            result.push_str(&text);
            on_chunk(text);
        }
        if decoder.stopped {
            break;
        }
    }
    for text in decoder.finish()? {
        result.push_str(&text);
        on_chunk(text);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    fn model(url: String) -> ResolvedModelConfig {
        ResolvedModelConfig {
            network_mode: None,
            name: "gemini-test".into(),
            provider: Some("gemini".into()),
            api_url: url,
            api_key: Some("test-key".into()),
            protocol: Some("gemini-native".into()),
            max_tokens: None,
            thinking_mode: None,
        }
    }
    fn messages() -> Vec<Value> {
        vec![
            json!({"role":"system","content":"规则"}),
            json!({"role":"user","content":"你好"}),
            json!({"role":"assistant","content":"您好"}),
            json!({"role":"user","content":[{"type":"text","text":"继续"}]}),
        ]
    }
    fn mock(status: u16, mime: &str, body: String) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (sender, receiver) = mpsc::channel();
        let mime = mime.to_string();
        thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let size = socket.read(&mut buffer).unwrap();
                if size == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..size]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                    let length: usize = header
                        .lines()
                        .find_map(|line| {
                            line.strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse().ok())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            sender.send(String::from_utf8(bytes).unwrap()).unwrap();
            let header = format!("HTTP/1.1 {status} Test\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
            socket.write_all(header.as_bytes()).unwrap();
            socket.write_all(body.as_bytes()).unwrap();
        });
        (url, receiver)
    }
    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }
    #[test]
    fn json_output_defaults_and_explicit_native_formats_reach_gemini_body() {
        let selected = model("https://generativelanguage.googleapis.com".into());
        // Both generateContent and streamGenerateContent share this body builder.
        for streaming in [false, true] {
            assert!(endpoint(&selected, streaming).is_ok());
            let params = super::super::json_object_params(
                &selected,
                Some(json!({"temperature":0.2,"generationConfig":{"maxOutputTokens":512}})),
            )
            .unwrap();
            let body = request_body(messages(), params).unwrap();
            assert_eq!(
                body["generationConfig"]["responseMimeType"],
                "application/json"
            );
            assert_eq!(body["generationConfig"]["maxOutputTokens"], 512);
            assert_eq!(body["generationConfig"]["temperature"], 0.2);
            assert!(body.get("response_format").is_none());
            for native in [
                json!({"responseMimeType":"text/plain"}),
                json!({"responseMimeType":null}),
                json!({"responseMimeType":"application/json","responseJsonSchema":{"type":"object"}}),
                json!({"responseFormat":{"text":{"mimeType":"application/json","schema":{"type":"object"}}}}),
            ] {
                let params = super::super::json_object_params(
                    &selected,
                    Some(json!({"generationConfig":native})),
                )
                .unwrap();
                let body = request_body(messages(), params).unwrap();
                for (key, value) in native.as_object().unwrap() {
                    assert_eq!(&body["generationConfig"][key], value);
                }
                if native.get("responseMimeType").is_none() {
                    assert!(body["generationConfig"].get("responseMimeType").is_none());
                }
            }
        }
    }

    #[test]
    fn native_endpoints_and_request_preserve_history_and_json_contract() {
        for base in [
            "https://example.com",
            "https://example.com/v1beta",
            "https://example.com/v1beta/models/old:generateContent",
        ] {
            let model = model(base.into());
            assert_eq!(
                endpoint(&model, true).unwrap().as_str(),
                "https://example.com/v1beta/models/gemini-test:streamGenerateContent?alt=sse"
            );
        }
        let body = request_body(messages(),Some(json!({"model":"bad","contents":[],"systemInstruction":"bad",
            "temperature":0.2,"max_tokens":100,"response_format":{"type":"json_schema","json_schema":{"schema":{"type":"object"}}}}))).unwrap();
        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "规则");
        assert_eq!(body["contents"][1]["role"], "model");
        assert_eq!(body["contents"][2]["parts"][0]["text"], "继续");
        assert_eq!(body["generationConfig"]["maxOutputTokens"], 100);
        assert_eq!(
            body["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert_eq!(
            body["generationConfig"]["responseJsonSchema"]["type"],
            "object"
        );
        assert!(body.get("model").is_none());
    }
    #[test]
    fn sse_keeps_utf8_and_ignores_thoughts_at_all_chunk_boundaries() {
        let wire = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"秘密思考\",\"thought\":true},{\"text\":\"你好🦊\"}]}}]}\r\n\r\ndata: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n";
        for split in 0..=wire.len() {
            let mut decoder = Decoder::default();
            let mut text = decoder.push(&wire.as_bytes()[..split]).unwrap().concat();
            text.push_str(&decoder.push(&wire.as_bytes()[split..]).unwrap().concat());
            text.push_str(&decoder.finish().unwrap().concat());
            assert_eq!(text, "你好🦊");
        }
    }
    #[test]
    fn rejects_truncated_blocked_empty_and_error_responses_without_echo() {
        for value in [
            json!({"error":{"message":"secret-key"}}),
            json!({"promptFeedback":{"blockReason":"SAFETY"}}),
            json!({"candidates":[{"finishReason":"MAX_TOKENS"}]}),
            json!({"candidates":[{"finishReason":"secret-key"}]}),
        ] {
            let error = response_text(&value).unwrap_err();
            assert!(!error.contains("secret-key"));
        }
        let mut decoder = Decoder::default();
        decoder
            .push(
                b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"partial\"}]}}]}\n\n",
            )
            .unwrap();
        assert!(decoder.finish().unwrap_err().contains("意外结束"));
        let mut decoder = Decoder::default();
        decoder
            .push(b"data: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n")
            .unwrap();
        assert!(decoder.finish().unwrap_err().contains("空正文"));
        assert!(Decoder::default()
            .push(b"event: error\ndata: secret-key\n\n")
            .unwrap_err()
            .contains("错误事件"));
        assert!(Decoder::default()
            .push(b"data: \xff\n\n")
            .unwrap_err()
            .contains("UTF-8"));
    }
    #[test]
    fn http_call_uses_header_auth_and_native_token_usage() {
        let (url, request) = mock(
            200,
            "application/json",
            json!({"candidates":[{"content":{"parts":[{"text":"答案"}]},"finishReason":"STOP"}],
            "usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":5}})
            .to_string(),
        );
        let result = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap();
        assert_eq!(result.content, "答案");
        assert_eq!(result.prompt_tokens, Some(12));
        assert_eq!(result.completion_tokens, Some(5));
        let request = request.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(request.starts_with("POST /v1beta/models/gemini-test:generateContent HTTP/1.1"));
        assert!(request.to_lowercase().contains("x-goog-api-key: test-key"));
        assert!(!request.lines().next().unwrap().contains("test-key"));
    }
    #[test]
    fn http_stream_and_failures_are_not_retried_or_exposed() {
        let (url,_request) = mock(200,"text/event-stream","data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"正文\"}]},\"finishReason\":\"STOP\"}]}\n\n".into());
        let mut chunks = Vec::new();
        assert_eq!(
            run(stream(
                &model(url),
                messages(),
                None,
                Path::new("unused"),
                |text| chunks.push(text)
            ))
            .unwrap(),
            "正文"
        );
        assert_eq!(chunks.concat(), "正文");
        let (url, _request) = mock(429, "application/json", "secret-key".into());
        let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
        assert!(error.contains("429"));
        assert!(!error.contains("secret-key"));
    }

    #[test]
    fn ai_studio_model_ids_and_url_shapes_resolve_cleanly() {
        for (raw_name, expected_name) in [
            ("gemini-3.8-flash", "gemini-3.8-flash"),
            ("models/gemini-3.8-flash", "gemini-3.8-flash"),
            ("gemini-2.5-flash", "gemini-2.5-flash"),
            ("gemini-2.5-pro", "gemini-2.5-pro"),
            ("gemini-3-flash-preview", "gemini-3-flash-preview"),
            ("gemini-3.1-pro-preview", "gemini-3.1-pro-preview"),
            ("models/gemini-2.5-pro", "gemini-2.5-pro"),
        ] {
            for base in [
                "https://generativelanguage.googleapis.com",
                "https://generativelanguage.googleapis.com/",
                "https://generativelanguage.googleapis.com/v1beta",
                "https://generativelanguage.googleapis.com/v1beta/",
                "https://generativelanguage.googleapis.com/v1beta/models",
                "https://generativelanguage.googleapis.com/v1beta/models/",
                "https://generativelanguage.googleapis.com/models/old-model",
                "https://generativelanguage.googleapis.com/v1beta/models/old:generateContent?key=AIzaSECRET",
                "https://generativelanguage.googleapis.com/v1beta?KEY=AIzaSECRET&API_KEY=AIzaSECRET2&apiKey=AIzaSECRET3",
            ] {
                let mut selected = model(base.into());
                selected.name = raw_name.into();
                let sync_url = endpoint(&selected, false).unwrap();
                assert_eq!(
                    sync_url.as_str(),
                    format!("https://generativelanguage.googleapis.com/v1beta/models/{expected_name}:generateContent"),
                    "{raw_name} @ {base}"
                );
                assert!(!sync_url.as_str().contains("AIzaSECRET"));
            }
        }
        for invalid_name in ["", "models/", "..", "gemini..bad", "gemini-2.5-flash:generateContent"] {
            let mut selected = model("https://generativelanguage.googleapis.com".into());
            selected.name = invalid_name.into();
            assert!(endpoint(&selected, false).is_err(), "{invalid_name}");
        }
        for wrong_path in [
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://generativelanguage.googleapis.com/v1beta/openai/",
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        ] {
            assert!(endpoint(&model(wrong_path.into()), false).is_err(), "{wrong_path}");
        }
    }

    #[test]
    fn merges_consecutive_same_role_messages_and_isolates_non_gemini_params() {
        let body = request_body(
            vec![
                json!({"role":"system","content":"系统一"}),
                json!({"role":"developer","content":"系统二"}),
                json!({"role":"user","content":"用户输入一"}),
                json!({"role":"user","content":"用户输入二"}),
                json!({"role":"assistant","content":"助手回复一"}),
                json!({"role":"assistant","content":"助手回复二"}),
                json!({"role":"user","content":"用户输入三"}),
            ],
            Some(json!({
                "max_output_tokens": 4096,
                "thinking": {"type": "disabled"},
                "reasoning_effort": "low",
                "enable_thinking": false,
                "narrativeStyle": {"voice": "克制"},
                "response_format": {"type": "json_schema", "json_schema": {"schema": {"type": "object"}}},
                "generationConfig": {
                    "responseSchema": {"type": "OBJECT"},
                    "thinkingConfig": {"thinkingBudget": 1024}
                }
            })),
        )
        .unwrap();
        assert_eq!(
            body["systemInstruction"]["parts"],
            json!([{"text":"系统一"}, {"text":"系统二"}])
        );
        let contents = body["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 3);
        assert_eq!(contents[0]["role"], "user");
        assert_eq!(
            contents[0]["parts"],
            json!([{"text":"用户输入一"}, {"text":"用户输入二"}])
        );
        assert_eq!(contents[1]["role"], "model");
        assert_eq!(
            contents[1]["parts"],
            json!([{"text":"助手回复一"}, {"text":"助手回复二"}])
        );
        assert_eq!(contents[2]["role"], "user");
        assert_eq!(contents[2]["parts"], json!([{"text":"用户输入三"}]));

        let config = &body["generationConfig"];
        assert_eq!(config["maxOutputTokens"], 4096);
        assert_eq!(config["thinkingConfig"], json!({"thinkingBudget": 1024}));
        assert_eq!(config["responseSchema"], json!({"type": "OBJECT"}));
        assert!(
            config.get("responseJsonSchema").is_none(),
            "explicit native responseSchema must not conflict with auto-converted responseJsonSchema"
        );
        for forbidden in ["thinking", "reasoning_effort", "enable_thinking", "narrativeStyle"] {
            assert!(config.get(forbidden).is_none(), "{forbidden}");
        }
    }

    #[test]
    fn thinking_parts_and_usage_metadata_are_filtered_and_accounted_in_sync_and_stream() {
        let sync_body = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        {"text": "秘密内部思考不应泄露", "thought": true},
                        {"thoughtSignature": "CiQBSIG"},
                        {"text": "{\"ok\":true}", "thoughtSignature": "CiQBSIG2"}
                    ]
                },
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 100,
                "candidatesTokenCount": 20,
                "thoughtsTokenCount": 300
            }
        });
        let (url, _req) = mock(200, "application/json", sync_body.to_string());
        let result = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap();
        assert_eq!(result.content, "{\"ok\":true}");
        assert!(!result.content.contains("秘密内部思考"));
        assert_eq!(result.prompt_tokens, Some(100));
        assert_eq!(result.completion_tokens, Some(320));

        // Thinking exhausted MAX_TOKENS with no visible text: observed failure keeps usage, never leaks thought.
        let exhausted_body = json!({
            "candidates": [{
                "content": {
                    "parts": [{"text": "PRIVATE_THOUGHT_EXHAUSTED", "thought": true}]
                },
                "finishReason": "MAX_TOKENS"
            }],
            "usageMetadata": {
                "promptTokenCount": 55,
                "thoughtsTokenCount": 128
            }
        });
        let (url, _req) = mock(200, "application/json", exhausted_body.to_string());
        let failure = run(call_observed(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
        ))
        .unwrap_err();
        assert_eq!(failure.message, "Gemini 思考耗尽输出上限，返回空正文");
        assert!(!failure.message.contains("PRIVATE_THOUGHT"));
        let observed = failure.response.unwrap();
        assert_eq!(observed.content, "");
        assert_eq!(observed.prompt_tokens, Some(55));
        assert_eq!(observed.completion_tokens, Some(128));

        // Thought-only STOP with no visible text.
        let thought_only_stop = json!({
            "candidates": [{
                "content": {
                    "parts": [{"text": "PRIVATE_THOUGHT_STOP", "thought": true}]
                },
                "finishReason": "STOP"
            }],
            "usageMetadata": {"promptTokenCount": 20, "thoughtsTokenCount": 40}
        });
        let (url, _req) = mock(200, "application/json", thought_only_stop.to_string());
        let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
        assert_eq!(error, "Gemini 仅返回思考内容，返回空正文");
        assert!(!error.contains("PRIVATE_THOUGHT"));

        // Streaming SSE with multi-chunk thoughts, thoughtSignature-only part, and JSON payload.
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"流式思考1\",\"thought\":true}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thoughtSignature\":\"CiQB\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"{\\\"reply\\\":\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"\\\"正文\\\"}\",\"thoughtSignature\":\"CiQC\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":5,\"thoughtsTokenCount\":25}}\n\n"
        );
        let (url, _req) = mock(200, "text/event-stream", sse.into());
        let mut chunks = Vec::new();
        let streamed = run(stream(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
            |chunk| chunks.push(chunk),
        ))
        .unwrap();
        assert_eq!(streamed, "{\"reply\":\"正文\"}");
        assert_eq!(chunks.concat(), "{\"reply\":\"正文\"}");
        assert!(!streamed.contains("流式思考"));

        // Streaming SSE ending with thought-only MAX_TOKENS / STOP.
        let sse_exhausted = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"SECRET_STREAM_THOUGHT\",\"thought\":true}]}}]}\n\n",
            "data: {\"candidates\":[{\"finishReason\":\"MAX_TOKENS\"}],\"usageMetadata\":{\"thoughtsTokenCount\":64}}\n\n"
        );
        let (url, _req) = mock(200, "text/event-stream", sse_exhausted.into());
        let error = run(stream(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
            |_| {},
        ))
        .unwrap_err();
        assert_eq!(error, "Gemini 思考耗尽输出上限，返回空正文");
        assert!(!error.contains("SECRET_STREAM_THOUGHT"));

        let sse_thought_only_stop = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"SECRET_STOP_THOUGHT\",\"thought\":true}]}}]}\n\n",
            "data: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n"
        );
        let (url, _req) = mock(200, "text/event-stream", sse_thought_only_stop.into());
        let error = run(stream(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
            |_| {},
        ))
        .unwrap_err();
        assert_eq!(error, "Gemini 仅返回思考内容，返回空正文");
        assert!(!error.contains("SECRET_STOP_THOUGHT"));

        // Protobuf-omitted empty parts ({} / {"thought": false}) must not break sync or SSE streams.
        let sse_with_empty_parts = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":false}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"正文\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{}]},\"finishReason\":\"STOP\"}]}\n\n"
        );
        let (url, _req) = mock(200, "text/event-stream", sse_with_empty_parts.into());
        let mut chunks = Vec::new();
        let streamed = run(stream(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
            |chunk| chunks.push(chunk),
        ))
        .unwrap();
        assert_eq!(streamed, "正文");
        assert_eq!(chunks.concat(), "正文");

        // Empty/metadata-only parts with no visible text still fail as empty content.
        for empty_parts in [json!([{}]), json!([{"thought": false}])] {
            let body = json!({
                "candidates": [{
                    "content": {"parts": empty_parts},
                    "finishReason": "STOP"
                }]
            });
            let (url, _req) = mock(200, "application/json", body.to_string());
            let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
            assert_eq!(error, "Gemini 返回空正文");
        }

        // Actual non-text parts and unknown non-text fields remain rejected.
        for non_text_part in [
            json!({"inlineData": {"mimeType": "image/png", "data": "AA=="}}),
            json!({"functionCall": {"name": "noop"}, "thoughtSignature": "CiQB"}),
            json!({"unknownField": 123}),
        ] {
            let value = json!({
                "candidates": [{
                    "content": {"parts": [non_text_part]},
                    "finishReason": "STOP"
                }]
            });
            assert_eq!(
                response_text(&value).unwrap_err(),
                "Gemini 返回非文字内容，本轮结果无效"
            );
        }
    }

    #[test]
    fn http_400_api_key_invalid_and_status_codes_map_precisely_without_leaking_key() {
        let invalid_key_body = json!({
            "error": {
                "code": 400,
                "message": "API key not valid. Please pass a valid API key. AIzaFAKE_LEAK_KEY",
                "status": "INVALID_ARGUMENT",
                "details": [{
                    "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                    "reason": "API_KEY_INVALID",
                    "domain": "googleapis.com"
                }]
            }
        });
        let (url, _req) = mock(400, "application/json", invalid_key_body.to_string());
        let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
        assert_eq!(error, super::super::GEMINI_HTTP_400_AUTH_ERROR);
        assert!(!error.contains("AIzaFAKE_LEAK_KEY"));

        let non_key_400 = json!({
            "error": {
                "code": 400,
                "message": "Invalid JSON payload received. AIzaFAKE_LEAK_KEY",
                "status": "INVALID_ARGUMENT"
            }
        });
        let (url, _req) = mock(400, "application/json", non_key_400.to_string());
        let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
        assert_eq!(error, "模型调用失败：400 模型服务拒绝请求，请检查协议与参数配置");
        assert!(!error.contains("AIzaFAKE_LEAK_KEY"));

        for (status, expected_fragment) in [(403, "403 认证失败"), (404, "404 接口地址或模型 ID 不存在"), (429, "429 服务限流或额度不足")] {
            let (url, _req) = mock(status, "application/json", "AIzaFAKE_LEAK_KEY".into());
            let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
            assert!(error.contains(expected_fragment), "{status}: {error}");
            assert!(!error.contains("AIzaFAKE_LEAK_KEY"));
        }
    }

    #[test]
    fn gemini_3_8_flash_preserves_valid_thinking_level_without_injecting_minimal_or_conflicts() {
        let mut selected = model("https://generativelanguage.googleapis.com".into());
        selected.name = "gemini-3.8-flash".into();

        // Default JSON request with high output ceiling (32768 / 65536) never injects thinkingConfig or "minimal".
        for budget in [32768u64, 65536u64] {
            let params = super::super::json_object_params(
                &selected,
                Some(json!({"max_tokens": budget})),
            )
            .unwrap();
            assert_eq!(
                super::super::request_timeout(params.as_ref()),
                Duration::from_secs(300)
            );
            let body = request_body(messages(), params).unwrap();
            assert_eq!(body["generationConfig"]["maxOutputTokens"], budget);
            assert_eq!(
                body["generationConfig"]["responseMimeType"],
                "application/json"
            );
            assert!(body["generationConfig"].get("thinkingConfig").is_none());
            assert!(!body.to_string().contains("minimal"));
        }

        // Explicit valid thinkingLevel ("low" | "medium" | "high") passes through cleanly via top-level or generationConfig.
        for level in ["low", "medium", "high"] {
            for raw_params in [
                json!({"thinkingConfig": {"thinkingLevel": level}, "max_tokens": 8192}),
                json!({"generationConfig": {"thinkingConfig": {"thinkingLevel": level, "includeThoughts": true}}, "max_tokens": 32768}),
            ] {
                let params =
                    super::super::json_object_params(&selected, Some(raw_params)).unwrap();
                let body = request_body(messages(), params).unwrap();
                assert_eq!(
                    body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
                    level
                );
                assert!(body["generationConfig"]["thinkingConfig"]
                    .get("thinkingBudget")
                    .is_none());
                assert_eq!(
                    body["generationConfig"]["responseMimeType"],
                    "application/json"
                );
            }
        }
    }

    #[test]
    #[ignore = "explicit paid live probe of Google AI Studio gemini-3.8-flash on an isolated DB copy"]
    fn live_probe_gemini_3_8_flash_protocol_20261202() -> Result<(), String> {
        if std::env::var("YIDIAN_GEMINI_LIVE_PROBE").as_deref()
            != Ok("RUN_GEMINI_38_PROBE_20261202")
        {
            return Err("需要设置 YIDIAN_GEMINI_LIVE_PROBE=RUN_GEMINI_38_PROBE_20261202".into());
        }
        let iso_dir = std::path::PathBuf::from(
            std::env::var("YIDIAN_GEMINI_LIVE_DIR")
                .map_err(|_| "缺少 YIDIAN_GEMINI_LIVE_DIR")?,
        );
        let allowed_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.codex-tmp/gemini-38-live-20261202")
            .canonicalize()
            .map_err(|_| "隔离根目录不存在")?;
        let canonical_dir = iso_dir.canonicalize().map_err(|_| "隔离目录不存在")?;
        if !canonical_dir.starts_with(&allowed_root) {
            return Err("隔离目录必须位于 .codex-tmp/gemini-38-live-20261202 之下".into());
        }
        let db_path = canonical_dir.join("generic-simulator.db");
        let key_path = canonical_dir.join("encryption.key");
        let conn = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|error| format!("只读打开隔离库失败：{error}"))?;
        let model = conn
            .query_row(
                "SELECT name, provider, apiUrl, apiKey, callMethod, networkMode FROM ModelConfig WHERE id = 13 AND modelType = 'CHAT' AND isActive = 1",
                [],
                |row| {
                    Ok(ResolvedModelConfig {
                        name: row.get(0)?,
                        provider: row.get(1)?,
                        api_url: row.get(2)?,
                        api_key: row.get(3)?,
                        protocol: row.get(4)?,
                        network_mode: row.get(5)?,
                        max_tokens: None,
                        thinking_mode: None,
                    })
                },
            )
            .map_err(|error| format!("读取模型 13 失败：{error}"))?;
        assert_eq!(model.name, "gemini-3.8-flash");

        // Use a realistic continuity-check prompt to measure thinking tokens, latency, and accuracy.
        let probe_messages = vec![
            json!({
                "role": "system",
                "content": "你是严格的文字冒险连续性核验助手。只能输出合法 JSON 对象，字段为 approved (boolean), issueCode (string), reason (string)。"
            }),
            json!({
                "role": "user",
                "content": "已知世界事实：此刻玩家在「磨坊后院」，屋内的「马灯」当前状态为「熄灭」，玩家背包里只有「火柴」，没有「钥匙」。\n待核验开场草稿：「你推开磨坊木门，昏黄的马灯光立刻照亮了整间屋子，你顺手从口袋里摸出铁钥匙准备开锁。」\n请判断草稿是否与事实一致，并在 JSON 中指出所有冲突（最多两句话）。"
            }),
        ];

        let mut sync_results = Vec::new();
        for (label, thinking_cfg) in [
            ("default", None),
            ("low", Some(json!({"thinkingLevel": "low"}))),
            ("medium", Some(json!({"thinkingLevel": "medium"}))),
            ("high", Some(json!({"thinkingLevel": "high"}))),
        ] {
            let mut raw_params = json!({"max_tokens": 4096});
            if let Some(cfg) = thinking_cfg {
                raw_params["thinkingConfig"] = cfg;
            }
            let params = super::super::json_object_params(&model, Some(raw_params))?;
            let started = std::time::Instant::now();
            let (raw_value, status) = run(async {
                let (resp, timeout) = send(&model, probe_messages.clone(), params, &key_path, false).await?;
                let status = resp.status().as_u16();
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|error| transport_error_after(&error, timeout))?;
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "Gemini 返回无效 JSON".to_string())?;
                Ok::<(Value, u16), String>((value, status))
            })?;
            let elapsed_ms = started.elapsed().as_millis() as i64;
            let part_shapes: Vec<Value> = raw_value
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .map(|part| {
                            let keys: Vec<&str> = part
                                .as_object()
                                .map(|m| m.keys().map(String::as_str).collect())
                                .unwrap_or_default();
                            json!({
                                "keys": keys,
                                "thought": part.get("thought").and_then(Value::as_bool),
                                "textLen": part.get("text").and_then(Value::as_str).map(|s| s.chars().count()),
                                "hasThoughtSignature": part.get("thoughtSignature").is_some(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let parsed = parse_candidate(&raw_value)?;
            let (prompt_tokens, completion_tokens, thoughts_tokens) = usage_tokens(&raw_value);
            let extracted_json = super::super::extract_json_payload(&parsed.text);
            let approved = extracted_json
                .as_ref()
                .ok()
                .and_then(|v| v.get("approved"))
                .and_then(Value::as_bool);
            sync_results.push(json!({
                "mode": label,
                "httpStatus": status,
                "latencyMs": elapsed_ms,
                "finishReason": raw_value.pointer("/candidates/0/finishReason"),
                "modelVersion": raw_value.get("modelVersion"),
                "usageMetadata": raw_value.get("usageMetadata"),
                "parsedTokens": {
                    "prompt": prompt_tokens,
                    "completion": completion_tokens,
                    "thoughts": thoughts_tokens,
                },
                "partShapes": part_shapes,
                "sawThought": parsed.saw_thought,
                "visibleTextChars": parsed.text.chars().count(),
                "jsonParsed": extracted_json.is_ok(),
                "approvedVerdict": approved,
                "expectedApproved": false,
                "accurate": approved == Some(false),
                "visibleJson": extracted_json.ok(),
            }));
        }

        // SSE streaming probe (default thinking + JSON output).
        let stream_messages = vec![
            json!({
                "role": "system",
                "content": "你是克制的文字冒险旁白作者。只能输出合法 JSON 对象：{\"prose\": \"两句描写\"}。"
            }),
            json!({
                "role": "user",
                "content": "玩家此刻站在雨后的旧码头，木板潮湿，远处雾气未散。请写两句平实克制的开场旁白。"
            }),
        ];
        let stream_params =
            super::super::json_object_params(&model, Some(json!({"max_tokens": 4096})))?;
        let started = std::time::Instant::now();
        let (raw_sse_bytes, sse_status) = run(async {
            let (resp, timeout) =
                send(&model, stream_messages, stream_params, &key_path, true).await?;
            let status = resp.status().as_u16();
            let bytes = resp
                .bytes()
                .await
                .map_err(|error| transport_error_after(&error, timeout))?;
            Ok::<(Vec<u8>, u16), String>((bytes.to_vec(), status))
        })?;
        let sse_elapsed_ms = started.elapsed().as_millis() as i64;

        // Inspect every raw SSE data frame and also decode with production Decoder.
        let mut decoder = Decoder::default();
        let mut decoded_chunks = decoder.push(&raw_sse_bytes)?;
        decoded_chunks.extend(decoder.finish()?);
        let decoded_text = decoded_chunks.concat();
        let decoded_json = super::super::extract_json_payload(&decoded_text);

        let sse_str = String::from_utf8_lossy(&raw_sse_bytes);
        let mut frame_count = 0usize;
        let mut thought_part_frames = 0usize;
        let mut signature_only_frames = 0usize;
        let mut empty_part_frames = 0usize;
        let mut visible_text_frames = 0usize;
        let mut unexpected_part_keys: Vec<String> = Vec::new();
        let mut final_usage: Value = Value::Null;
        let mut final_finish_reason: Value = Value::Null;
        let mut sample_frame_shapes: Vec<Value> = Vec::new();
        for line in sse_str.lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            frame_count += 1;
            let frame: Value = serde_json::from_str(data)
                .map_err(|error| format!("SSE frame {frame_count} JSON parse failed: {error}"))?;
            if let Some(usage) = frame.get("usageMetadata") {
                final_usage = usage.clone();
            }
            if let Some(reason) = frame.pointer("/candidates/0/finishReason") {
                if !reason.is_null() {
                    final_finish_reason = reason.clone();
                }
            }
            let mut frame_parts_summary = Vec::new();
            if let Some(parts) = frame
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                for part in parts {
                    let keys: Vec<String> = part
                        .as_object()
                        .map(|m| m.keys().cloned().collect())
                        .unwrap_or_default();
                    for k in &keys {
                        if !matches!(k.as_str(), "text" | "thought" | "thoughtSignature")
                            && !unexpected_part_keys.contains(k)
                        {
                            unexpected_part_keys.push(k.clone());
                        }
                    }
                    if part.get("thought").and_then(Value::as_bool) == Some(true) {
                        thought_part_frames += 1;
                    } else if part.get("text").and_then(Value::as_str).is_some() {
                        visible_text_frames += 1;
                    } else if part.get("thoughtSignature").is_some() {
                        signature_only_frames += 1;
                    } else {
                        empty_part_frames += 1;
                    }
                    frame_parts_summary.push(json!({
                        "keys": keys,
                        "thought": part.get("thought").and_then(Value::as_bool),
                        "textLen": part.get("text").and_then(Value::as_str).map(|s| s.chars().count()),
                    }));
                }
            }
            if sample_frame_shapes.len() < 8
                || !frame_parts_summary.is_empty() && frame.pointer("/candidates/0/finishReason").is_some()
            {
                sample_frame_shapes.push(json!({
                    "frameIndex": frame_count,
                    "finishReason": frame.pointer("/candidates/0/finishReason"),
                    "parts": frame_parts_summary,
                }));
            }
        }

        let report = json!({
            "modelName": model.name,
            "apiUrl": model.api_url,
            "protocol": model.protocol,
            "networkMode": model.network_mode,
            "syncThinkingSweep": sync_results,
            "sseStreamProbe": {
                "httpStatus": sse_status,
                "latencyMs": sse_elapsed_ms,
                "frameCount": frame_count,
                "thoughtPartFrames": thought_part_frames,
                "signatureOnlyFrames": signature_only_frames,
                "emptyPartFrames": empty_part_frames,
                "visibleTextFrames": visible_text_frames,
                "unexpectedPartKeys": unexpected_part_keys,
                "finalFinishReason": final_finish_reason,
                "finalUsageMetadata": final_usage,
                "decoderChunkCount": decoded_chunks.len(),
                "decodedTextChars": decoded_text.chars().count(),
                "jsonParsed": decoded_json.is_ok(),
                "decodedJson": decoded_json.ok(),
                "sampleFrameShapes": sample_frame_shapes,
            }
        });
        let report_path = canonical_dir.join("protocol-probe-report.json");
        std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap(),
        )
        .map_err(|error| format!("写入探测报告失败：{error}"))?;
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        Ok(())
    }
}
