//! Direct Claude Messages API, text-only runtime adapter.
//! Protocol: https://platform.claude.com/docs/en/api/messages/create
//! SSE: https://platform.claude.com/docs/en/build-with-claude/streaming
use std::path::Path;

use futures_util::StreamExt;
use reqwest::RequestBuilder;
use serde_json::{json, Value};

use super::{
    decrypt_if_present, http_status_error, read_response_json, transport_error, ModelCallResult,
    ResolvedModelConfig, LLM_CONNECT_TIMEOUT, LLM_REQUEST_TIMEOUT,
};

fn endpoint(base: &str) -> Result<String, String> {
    let mut url =
        reqwest::Url::parse(base.trim()).map_err(|_| "Claude API 地址无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Claude API 地址必须为 HTTP 或 HTTPS".to_string());
    }
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/messages") {
        path.to_string()
    } else if path.ends_with("/v1") {
        format!("{path}/messages")
    } else {
        format!("{path}/v1/messages")
    };
    url.set_path(&path);
    url.set_fragment(None);
    Ok(url.to_string())
}

fn text_blocks(content: &Value) -> Result<Vec<Value>, String> {
    if let Some(text) = content.as_str() {
        return Ok(vec![json!({"type":"text","text":text})]);
    }
    let blocks = content.as_array().ok_or("Claude 文字消息内容格式无效")?;
    let mut output = Vec::new();
    for block in blocks {
        if block["type"] != "text" || !block["text"].is_string() {
            return Err("当前 Claude 适配仅支持文字消息".to_string());
        }
        let mut normalized = json!({"type":"text","text":block["text"]});
        if let Some(cache_control) = block.get("cache_control") {
            normalized["cache_control"] = cache_control.clone();
        }
        output.push(normalized);
    }
    Ok(output)
}

fn request_body(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    stream: bool,
) -> Result<Value, String> {
    let params = params.unwrap_or_else(|| json!({}));
    let mut system = Vec::new();
    let mut turns = Vec::new();
    for message in messages {
        let blocks = text_blocks(&message["content"])?;
        match message["role"].as_str() {
            Some("system" | "developer") => system.extend(blocks),
            Some("user" | "assistant") => {
                turns.push(json!({"role":message["role"],"content":blocks}))
            }
            _ => return Err("当前 Claude 文字适配不支持该消息角色".to_string()),
        }
    }
    if turns.is_empty() {
        return Err("Claude 请求缺少对话消息".to_string());
    }
    let max_tokens = params
        .get("max_tokens")
        .or_else(|| params.get("max_completion_tokens"))
        .and_then(Value::as_u64)
        .filter(|count| *count > 0)
        .unwrap_or(4096);
    let mut body =
        json!({"model":model.name,"messages":turns,"max_tokens":max_tokens,"stream":stream});
    if !system.is_empty() {
        body["system"] = Value::Array(system);
    }
    // Only native parameters are forwarded. OpenAI model/messages/stream and
    // response_format cannot override the caller's scoped dialogue context.
    for key in ["thinking", "output_config"] {
        if let Some(value) = params.get(key) {
            body[key] = value.clone();
        }
    }
    let thinking = params["thinking"]["type"].as_str();
    // Documented Claude 4.7+ families accept only default sampling values.
    // Older and unknown model IDs retain their explicitly configured settings.
    let default_sampling_only = [
        "claude-opus-4-7",
        "claude-opus-4-8",
        "claude-opus-5",
        "claude-sonnet-5",
        "claude-haiku-5",
        "claude-mythos",
    ]
    .iter()
    .any(|prefix| model.name == *prefix || model.name.starts_with(&format!("{prefix}-")));
    if !default_sampling_only && !matches!(thinking, Some("enabled" | "adaptive")) {
        if let Some(value) = params.get("top_k") {
            body["top_k"] = value.clone();
        }
        if let Some(value) = params.get("temperature") {
            body["temperature"] = value.clone();
        } else if let Some(value) = params.get("top_p").or_else(|| params.get("topP")) {
            body["top_p"] = value.clone();
        }
    }
    if let Some(stop) = params.get("stop_sequences").or_else(|| params.get("stop")) {
        body["stop_sequences"] = if stop.is_string() {
            json!([stop])
        } else {
            stop.clone()
        };
    }
    Ok(body)
}

fn request(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    key_path: &Path,
    stream: bool,
) -> Result<RequestBuilder, String> {
    let body = request_body(model, messages, params, stream)?;
    let client = super::model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(LLM_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "创建模型 HTTP 客户端失败".to_string())?;
    let mut request = client
        .post(endpoint(&model.api_url)?)
        .header("anthropic-version", "2023-06-01")
        .json(&body);
    if let Some(key) = decrypt_if_present(&model.api_key, key_path)? {
        request = request.header("x-api-key", key);
    }
    Ok(request)
}

fn validate_stop(reason: Option<&str>) -> Result<(), String> {
    match reason {
        Some("end_turn" | "stop_sequence") => Ok(()),
        Some("max_tokens") => {
            Err("Claude 输出达到长度限制，本轮结果无效，请提高输出上限".to_string())
        }
        Some("refusal") => Err("Claude 拒绝了本次请求，本轮结果无效".to_string()),
        _ => Err("Claude 未正常完成文字回答，本轮结果无效".to_string()),
    }
}

fn response_content(response: &Value) -> Result<ModelCallResult, String> {
    if response.get("error").is_some() {
        return Err("Claude 服务返回错误，本轮结果无效".to_string());
    }
    validate_stop(response["stop_reason"].as_str())?;
    let blocks = response["content"].as_array().ok_or("Claude 返回空正文")?;
    let content: String = blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    if content.trim().is_empty() {
        return Err("Claude 返回空正文".to_string());
    }
    let usage = &response["usage"];
    let prompt_tokens = usage["input_tokens"].as_i64().map(|tokens| {
        tokens
            + usage["cache_read_input_tokens"].as_i64().unwrap_or(0)
            + usage["cache_creation_input_tokens"].as_i64().unwrap_or(0)
    });
    Ok(ModelCallResult {
        content,
        prompt_tokens,
        completion_tokens: usage["output_tokens"].as_i64(),
    })
}

pub(super) async fn call(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    key_path: &Path,
) -> Result<ModelCallResult, String> {
    let response = super::send_before_reaching_provider(request(model, messages, params, key_path, false)?)
        .await
        .map_err(|error| transport_error(&error))?;
    if !response.status().is_success() {
        return Err(http_status_error(response.status().as_u16()));
    }
    let parsed = read_response_json(response, "解析模型响应失败：Claude 未返回兼容的 JSON").await?;
    response_content(&parsed)
}

#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
    stopped: bool,
    done: bool,
    has_content: bool,
}

impl Decoder {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.pending.extend_from_slice(bytes);
        let mut output = Vec::new();
        while !self.done {
            let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') else {
                break;
            };
            let line: Vec<_> = self.pending.drain(..=end).collect();
            if let Some(text) = self.line(&line)? {
                output.push(text);
            }
        }
        Ok(output)
    }

    fn line(&mut self, bytes: &[u8]) -> Result<Option<String>, String> {
        let line = std::str::from_utf8(bytes)
            .map_err(|_| "Claude 流式响应包含无效 UTF-8 字节")?
            .trim();
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(None);
        };
        if data.trim().is_empty() {
            return Ok(None);
        }
        let event: Value = serde_json::from_str(data).map_err(|_| "Claude 流式事件 JSON 无效")?;
        let text = match event["type"].as_str() {
            Some("error") => return Err("Claude 流式服务返回错误，本轮结果无效".to_string()),
            Some("message_delta") => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    validate_stop(Some(reason))?;
                    self.stopped = true;
                }
                None
            }
            Some("message_stop") => {
                self.done = true;
                None
            }
            Some("content_block_start") if event["content_block"]["type"] == "text" => {
                event["content_block"]["text"].as_str()
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                event["delta"]["text"].as_str()
            }
            _ => None, // Ping, usage, thinking and signature events are not prose.
        };
        self.has_content |= text.is_some_and(|text| !text.trim().is_empty());
        Ok(text.filter(|text| !text.is_empty()).map(str::to_owned))
    }

    fn finish(&mut self) -> Result<Vec<String>, String> {
        let mut output = Vec::new();
        if !self.done && !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            if let Some(text) = self.line(&line)? {
                output.push(text);
            }
        }
        if !self.done || !self.stopped {
            return Err("Claude 流式响应意外结束，本轮结果无效".to_string());
        }
        if !self.has_content {
            return Err("Claude 返回空正文".to_string());
        }
        Ok(output)
    }
}

pub(super) async fn stream<F>(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    key_path: &Path,
    mut on_chunk: F,
) -> Result<String, String>
where
    F: FnMut(String) + Send,
{
    let response = super::send_before_reaching_provider(request(model, messages, params, key_path, true)?)
        .await
        .map_err(|error| transport_error(&error))?;
    if !response.status().is_success() {
        return Err(http_status_error(response.status().as_u16()));
    }
    let mut stream = response.bytes_stream();
    let mut decoder = Decoder::default();
    let mut content = String::new();
    while let Some(chunk) = stream.next().await {
        for text in decoder.push(&chunk.map_err(|error| transport_error(&error))?)? {
            content.push_str(&text);
            on_chunk(text);
        }
        if decoder.done {
            break;
        }
    }
    for text in decoder.finish()? {
        content.push_str(&text);
        on_chunk(text);
    }
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };

    fn model(url: &str) -> ResolvedModelConfig {
        ResolvedModelConfig {
            network_mode: None,
            name: "claude-test".into(),
            provider: None,
            api_url: url.into(),
            api_key: None,
            protocol: Some("anthropic-messages".into()),
            max_tokens: None,
            thinking_mode: None,
        }
    }

    #[test]
    fn json_output_defaults_do_not_invent_anthropic_schema_or_replace_native_format() {
        let selected = model("https://api.anthropic.com");
        let messages = vec![json!({"role":"user","content":"输出 JSON"})];
        for stream in [false, true] {
            let params = super::super::json_object_params(&selected, None).unwrap();
            let body = request_body(&selected, messages.clone(), params, stream).unwrap();
            assert!(body.get("response_format").is_none());
            assert!(body.get("output_config").is_none());
            let output = json!({"format":{"type":"json_schema","schema":{"type":"object","properties":{"prose":{"type":"string"}},"required":["prose"],"additionalProperties":false}}});
            let params =
                super::super::json_object_params(&selected, Some(json!({"output_config":output})))
                    .unwrap();
            let body = request_body(&selected, messages.clone(), params, stream).unwrap();
            assert_eq!(body["output_config"], output);
            assert_eq!(body["stream"], stream);
        }
    }

    #[test]
    fn request_converts_system_and_preserves_scoped_messages() {
        for base in [
            "https://api.anthropic.com",
            "https://api.anthropic.com/v1/",
            "https://api.anthropic.com/v1/messages",
        ] {
            assert_eq!(
                endpoint(base).unwrap(),
                "https://api.anthropic.com/v1/messages"
            );
        }
        let body = request_body(&model("https://api.anthropic.com"), vec![
            json!({"role":"system","content":[{"type":"text","text":"NPC private context","cache_control":{"type":"ephemeral"}}]}),
            json!({"role":"user","content":"你好"})
        ], Some(json!({"model":"injected","messages":[],"system":"injected","stream":true,"max_completion_tokens":512,"temperature":0.4,"topP":0.8,"response_format":{"type":"json_object"}})), false).unwrap();
        assert_eq!(body["model"], "claude-test");
        assert_eq!(body["system"][0]["text"], "NPC private context");
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"][0]["text"], "你好");
        assert_eq!(body["max_tokens"], 512);
        assert_eq!(body["stream"], false);
        assert!(body.get("top_p").is_none());
        assert!(body.get("response_format").is_none());
    }

    #[test]
    fn normal_response_uses_visible_text_usage_and_rejects_incomplete_answers() {
        let response = json!({"content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"你好"}],"stop_reason":"end_turn","usage":{"input_tokens":10,"cache_read_input_tokens":3,"output_tokens":2}});
        let parsed = response_content(&response).unwrap();
        assert_eq!(parsed.content, "你好");
        assert_eq!(parsed.prompt_tokens, Some(13));
        assert_eq!(parsed.completion_tokens, Some(2));
        for reason in ["max_tokens", "tool_use", "refusal", "pause_turn"] {
            let mut invalid = response.clone();
            invalid["stop_reason"] = json!(reason);
            assert!(response_content(&invalid).is_err());
        }
        assert!(response_content(&json!({"content":[],"stop_reason":"end_turn"})).is_err());
    }

    #[test]
    fn documented_modern_claude_models_omit_unsupported_sampling() {
        for name in [
            "claude-opus-4-7",
            "claude-opus-4-8",
            "claude-opus-5-5",
            "claude-sonnet-5",
            "claude-mythos-preview",
        ] {
            let mut model = model("https://api.anthropic.com");
            model.name = name.into();
            let body = request_body(
                &model,
                vec![json!({"role":"user","content":"hello"})],
                Some(json!({"temperature":0.7,"top_p":0.9,"top_k":40})),
                false,
            )
            .unwrap();
            for key in ["temperature", "top_p", "top_k"] {
                assert!(body.get(key).is_none());
            }
        }
    }

    fn wire() -> String {
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"private\"}}\n\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"你好🦊\"}}\n\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n".to_string()
    }

    #[test]
    fn stream_preserves_all_utf8_boundaries_and_rejects_early_eof_or_error() {
        let wire = wire();
        for split in 0..=wire.len() {
            let mut decoder = Decoder::default();
            let mut content = decoder.push(&wire.as_bytes()[..split]).unwrap().concat();
            content.push_str(&decoder.push(&wire.as_bytes()[split..]).unwrap().concat());
            content.push_str(&decoder.finish().unwrap().concat());
            assert_eq!(content, "你好🦊");
        }
        let mut decoder = Decoder::default();
        decoder.push(b"data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n").unwrap();
        assert!(decoder.finish().is_err());
        let error = Decoder::default()
            .push(b"data: {\"type\":\"error\",\"error\":{\"message\":\"secret\"}}\n")
            .unwrap_err();
        assert!(!error.contains("secret"));
        assert!(Decoder::default()
            .push(
                b"data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n"
            )
            .is_err());
    }

    fn read_local_request_chunk(
        stream: &mut std::net::TcpStream,
        buffer: &mut [u8],
        deadline: Instant,
    ) -> usize {
        loop {
            match stream.read(buffer) {
                Ok(read) => return read,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => {
                    panic!("local mock request read failed or exceeded its deadline: {error}")
                }
            }
        }
    }

    fn server(
        status: &str,
        response_type: &str,
        body: String,
    ) -> (String, thread::JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let status = status.to_string();
        let response_type = response_type.to_string();
        let thread = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("local request missing: {error}"),
                }
            };
            // Windows can inherit nonblocking mode from the listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let read_deadline = Instant::now() + Duration::from_secs(10);
            let mut bytes = Vec::new();
            let (start, length) = loop {
                let mut chunk = [0; 2048];
                let read = read_local_request_chunk(&mut stream, &mut chunk, read_deadline);
                assert!(read > 0);
                bytes.extend_from_slice(&chunk[..read]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8(bytes[..end].to_vec())
                        .unwrap()
                        .to_lowercase();
                    assert!(headers.starts_with("post /v1/messages "));
                    assert!(headers.contains("anthropic-version: 2023-06-01"));
                    assert!(headers.contains("x-api-key: local-test-only"));
                    assert!(!headers.contains("authorization:"));
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while bytes.len() < start + length {
                let mut chunk = [0; 2048];
                let read = read_local_request_chunk(&mut stream, &mut chunk, read_deadline);
                assert!(read > 0);
                bytes.extend_from_slice(&chunk[..read]);
            }
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {response_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            for chunk in body.as_bytes().chunks(7) {
                stream.write_all(chunk).unwrap();
            }
            serde_json::from_slice(&bytes[start..start + length]).unwrap()
        });
        (url, thread)
    }

    #[test]
    fn native_http_and_sse_use_same_dispatch_and_never_expose_error_body() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let messages = vec![json!({"role":"user","content":"Hello"})];
        for (status, stream, body) in [
            ("200 OK", false, json!({"content":[{"type":"text","text":"你好🦊"}],"stop_reason":"end_turn","usage":{"input_tokens":1,"output_tokens":2}}).to_string()),
            ("200 OK", true, wire()),
            ("401 Unauthorized", false, "secret-provider-body".to_string()),
        ] {
            let (url, server) = server(status, if stream { "text/event-stream" } else { "application/json" }, body);
            let mut model = model(&url); model.api_key = Some("local-test-only".into());
            let result = if stream {
                let mut chunks = String::new();
                let result = runtime.block_on(super::super::stream_openai_compatible_model(&model, messages.clone(), None, Path::new("unused-key"), |text| chunks.push_str(&text)));
                assert_eq!(chunks, "你好🦊"); result
            } else {
                runtime.block_on(super::super::call_openai_compatible_model(&model, messages.clone(), None, Path::new("unused-key"))).map(|result| result.content)
            };
            assert_eq!(server.join().unwrap()["stream"], stream);
            if status.starts_with("200") { assert_eq!(result.unwrap(), "你好🦊"); }
            else { let error = result.unwrap_err(); assert!(error.contains("401")); assert!(!error.contains("secret-provider-body")); }
        }
    }
}
