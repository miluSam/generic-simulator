//! Gemini generateContent / streamGenerateContent text adapter.
//! Protocol: https://ai.google.dev/api/generate-content
use std::path::Path;

use futures_util::StreamExt;
use reqwest::Url;
use serde_json::{json, Map, Value};

use super::{
    decrypt_if_present, http_status_error, read_response_json, transport_error, ModelCallResult,
    ResolvedModelConfig, LLM_CONNECT_TIMEOUT, LLM_REQUEST_TIMEOUT,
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
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err("Gemini 模型 ID 无效".to_string());
    }
    let path = url.path().trim_end_matches('/');
    let base = if let Some((prefix, _)) = path.split_once("/models/") {
        prefix.to_string()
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
        .filter(|(key, _)| key != "alt" && key != "key")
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
    let mut contents = Vec::new();
    for message in messages {
        let text = text_content(message.get("content"))?;
        match message.get("role").and_then(Value::as_str) {
            Some("system" | "developer") => system.push(json!({"text": text})),
            Some("user") => contents.push(json!({"role":"user","parts":[{"text":text}]})),
            Some("assistant") => contents.push(json!({"role":"model","parts":[{"text":text}]})),
            _ => return Err("Gemini 文字适配器不支持此消息角色".to_string()),
        }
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
                }
                Some("text") | None => {}
                _ => return Err("Gemini 不支持此输出格式".to_string()),
            }
        }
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
                config.insert(key.into(), value.clone());
            }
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
) -> Result<reqwest::Response, String> {
    let url = endpoint(model, streaming)?;
    let body = request_body(messages, params)?;
    let key = decrypt_if_present(&model.api_key, key_path)?;
    let client = super::model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(LLM_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| transport_error(&error))?;
    let mut request = client.post(url).json(&body);
    if let Some(key) = key.filter(|value| !value.trim().is_empty()) {
        request = request.header("x-goog-api-key", key);
    }
    let response = super::send_before_reaching_provider(request)
        .await
        .map_err(|error| transport_error(&error))?;
    if !response.status().is_success() {
        return Err(http_status_error(response.status().as_u16()));
    }
    Ok(response)
}

/// Returns visible text and whether candidate zero ended successfully.
fn response_text(response: &Value) -> Result<(String, bool), String> {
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
        return Ok((String::new(), false));
    };
    let stopped = match candidate.get("finishReason").and_then(Value::as_str) {
        Some("STOP") => true,
        Some("MAX_TOKENS") => return Err("Gemini 输出达到长度上限，本轮结果无效".to_string()),
        None | Some("FINISH_REASON_UNSPECIFIED") => false,
        Some(_) => return Err("Gemini 输出未正常完成，本轮结果无效".to_string()),
    };
    let mut text = String::new();
    if let Some(parts) = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
    {
        for part in parts {
            if part.get("thought").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if let Some(value) = part.get("text").and_then(Value::as_str) {
                text.push_str(value);
            } else {
                return Err("Gemini 返回非文字内容，本轮结果无效".to_string());
            }
        }
    }
    Ok((text, stopped))
}

pub(super) async fn call(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, String> {
    let response = send(model, messages, params, encryption_key_path, false).await?;
    let value = read_response_json(response, "Gemini 返回无效 JSON").await?;
    let (content, stopped) = response_text(&value)?;
    if !stopped {
        return Err("Gemini 响应缺少正常结束标记，本轮结果无效".to_string());
    }
    if content.trim().is_empty() {
        return Err("Gemini 返回空正文".to_string());
    }
    Ok(ModelCallResult {
        content,
        prompt_tokens: value
            .pointer("/usageMetadata/promptTokenCount")
            .and_then(Value::as_i64),
        completion_tokens: value
            .pointer("/usageMetadata/candidatesTokenCount")
            .and_then(Value::as_i64),
    })
}

#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
    data: Vec<String>,
    error_event: bool,
    stopped: bool,
    has_content: bool,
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
        let (text, stopped) = response_text(&value)?;
        if self.stopped && !text.is_empty() {
            return Err("Gemini 结束后仍返回正文，本轮结果无效".to_string());
        }
        self.stopped |= stopped;
        self.has_content |= !text.trim().is_empty();
        Ok((!text.is_empty()).then_some(text))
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
            return Err("Gemini 返回空正文".to_string());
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
    let response = send(model, messages, params, encryption_key_path, true).await?;
    let mut bytes = response.bytes_stream();
    let mut decoder = Decoder::default();
    let mut result = String::new();
    while let Some(chunk) = bytes.next().await {
        for text in decoder.push(&chunk.map_err(|error| transport_error(&error))?)? {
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
}
