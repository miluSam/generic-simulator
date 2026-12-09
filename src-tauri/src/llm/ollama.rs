//! Ollama /api/chat text adapter (JSON and NDJSON).
//! Protocol: https://docs.ollama.com/api/chat
use std::path::Path;

use futures_util::StreamExt;
use reqwest::Url;
use serde_json::{json, Map, Value};

use super::{
    decrypt_if_present, http_status_error, read_response_json, transport_error, ModelCallResult,
    ResolvedModelConfig, LLM_CONNECT_TIMEOUT, LLM_REQUEST_TIMEOUT,
};

fn endpoint(model: &ResolvedModelConfig) -> Result<Url, String> {
    let mut url =
        Url::parse(model.api_url.trim()).map_err(|_| "Ollama API 地址无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Ollama API 地址必须为 HTTP 或 HTTPS".to_string());
    }
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/api/chat") {
        path.to_string()
    } else if path.ends_with("/api") {
        format!("{path}/chat")
    } else {
        format!("{path}/api/chat")
    };
    url.set_path(&path);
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
                    return Err("Ollama 文字适配器不支持此消息内容类型".to_string());
                }
                text.push_str(
                    part.get("text")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Ollama 消息缺少文字内容".to_string())?,
                );
            }
            Ok(text)
        }
        _ => Err("Ollama 消息缺少文字内容".to_string()),
    }
}

fn request_body(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    streaming: bool,
) -> Result<Value, String> {
    if model.name.trim().is_empty() {
        return Err("Ollama 模型 ID 不能为空".to_string());
    }
    let mut normalized = Vec::new();
    for message in messages {
        let role = match message.get("role").and_then(Value::as_str) {
            Some("system" | "developer") => "system",
            Some("user") => "user",
            Some("assistant") => "assistant",
            _ => return Err("Ollama 文字适配器不支持此消息角色".to_string()),
        };
        normalized.push(json!({"role":role,"content":text_content(message.get("content"))?}));
    }
    if normalized.is_empty() {
        return Err("Ollama 请求缺少对话消息".to_string());
    }
    let mut body = json!({"model":model.name,"messages":normalized,"stream":streaming});
    if let Some(params) = params.filter(|value| value.is_object()) {
        let mut options = Map::new();
        for (generic, native) in [
            ("temperature", "temperature"),
            ("top_p", "top_p"),
            ("top_k", "top_k"),
            ("max_tokens", "num_predict"),
            ("max_completion_tokens", "num_predict"),
            ("seed", "seed"),
            ("frequency_penalty", "frequency_penalty"),
            ("presence_penalty", "presence_penalty"),
        ] {
            if let Some(value) = params.get(generic) {
                options.insert(native.into(), value.clone());
            }
        }
        if let Some(value) = params.get("top_p").or_else(|| params.get("topP")) {
            options.insert("top_p".into(), value.clone());
        }
        if let Some(value) = params.get("stop") {
            options.insert(
                "stop".into(),
                if value.is_string() {
                    json!([value])
                } else {
                    value.clone()
                },
            );
        }
        // Only documented generation/runtime options are forwarded. Messages,
        // model and stream always remain under the caller's control.
        for key in [
            "num_ctx",
            "num_predict",
            "seed",
            "temperature",
            "top_k",
            "top_p",
            "min_p",
            "repeat_last_n",
            "repeat_penalty",
            "presence_penalty",
            "frequency_penalty",
            "stop",
        ] {
            if let Some(value) = params.get("options").and_then(|native| native.get(key)) {
                options.insert(key.into(), value.clone());
            }
        }
        if !options.is_empty() {
            body["options"] = Value::Object(options);
        }
        if let Some(format) = params.get("response_format") {
            match format.get("type").and_then(Value::as_str) {
                Some("json_object") => body["format"] = json!("json"),
                Some("json_schema") => {
                    body["format"] = format
                        .pointer("/json_schema/schema")
                        .filter(|value| value.is_object())
                        .ok_or_else(|| "Ollama JSON 输出缺少有效 schema".to_string())?
                        .clone();
                }
                Some("text") | None => {}
                _ => return Err("Ollama 不支持此输出格式".to_string()),
            }
        }
        if let Some(format) = params.get("format") {
            if format.as_str() != Some("json") && !format.is_object() {
                return Err("Ollama format 必须为 json 或 JSON schema".to_string());
            }
            body["format"] = format.clone();
        }
        if let Some(think) = params.get("think") {
            if !think.is_boolean() && !think.is_string() && !think.is_null() {
                return Err("Ollama think 必须为布尔值、模型支持的等级或 null".to_string());
            }
            body["think"] = think.clone();
        }
        if let Some(keep_alive) = params.get("keep_alive") {
            if !keep_alive.is_string() && !keep_alive.is_number() {
                return Err("Ollama keep_alive 必须为时长字符串或数字".to_string());
            }
            body["keep_alive"] = keep_alive.clone();
        }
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
    let url = endpoint(model)?;
    let body = request_body(model, messages, params, streaming)?;
    let key = decrypt_if_present(&model.api_key, key_path)?;
    let client = super::model_client_builder(model)?
        .connect_timeout(LLM_CONNECT_TIMEOUT)
        .timeout(LLM_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| transport_error(&error))?;
    let mut request = client.post(url).json(&body);
    if let Some(key) = key.filter(|value| !value.trim().is_empty()) {
        request = request.bearer_auth(key);
    }
    let response = super::send_before_reaching_provider(request)
        .await
        .map_err(|error| transport_error(&error))?;
    if !response.status().is_success() {
        return Err(http_status_error(response.status().as_u16()));
    }
    Ok(response)
}

fn response_text(value: &Value) -> Result<(String, bool), String> {
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err("Ollama 服务端返回错误，本轮结果无效".to_string());
    }
    if value
        .pointer("/message/tool_calls")
        .and_then(Value::as_array)
        .is_some_and(|calls| !calls.is_empty())
    {
        return Err("Ollama 返回工具调用，文字轮次无法完成".to_string());
    }
    let done = value
        .get("done")
        .and_then(Value::as_bool)
        .ok_or_else(|| "Ollama 响应缺少 done 标记".to_string())?;
    if done {
        // Older Ollama releases omit done_reason; done=true is their terminal
        // success marker. When supplied, any non-stop reason is not success.
        match value.get("done_reason").and_then(Value::as_str) {
            None | Some("stop") => {}
            Some("length") => return Err("Ollama 输出达到长度上限，本轮结果无效".to_string()),
            Some(_) => return Err("Ollama 输出未正常完成，本轮结果无效".to_string()),
        }
    }
    let content = match value.pointer("/message/content") {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        _ => return Err("Ollama 返回非文字正文".to_string()),
    };
    // message.thinking never enters player-visible text or model memory.
    Ok((content, done))
}

pub(super) async fn call(
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    params: Option<Value>,
    encryption_key_path: &Path,
) -> Result<ModelCallResult, String> {
    let response = send(model, messages, params, encryption_key_path, false).await?;
    let value = read_response_json(response, "Ollama 返回无效 JSON").await?;
    let (content, done) = response_text(&value)?;
    if !done {
        return Err("Ollama 响应未正常完成，本轮结果无效".to_string());
    }
    if content.trim().is_empty() {
        return Err("Ollama 返回空正文".to_string());
    }
    Ok(ModelCallResult {
        content,
        prompt_tokens: value.get("prompt_eval_count").and_then(Value::as_i64),
        completion_tokens: value.get("eval_count").and_then(Value::as_i64),
    })
}

#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
    done: bool,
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
            .map_err(|_| "Ollama 流包含无效 UTF-8".to_string())?
            .trim();
        if line.is_empty() {
            return Ok(None);
        }
        if self.done {
            return Err("Ollama 结束后仍返回事件，本轮结果无效".to_string());
        }
        let value: Value =
            serde_json::from_str(line).map_err(|_| "Ollama 流包含无效 JSON 事件".to_string())?;
        let (text, done) = response_text(&value)?;
        self.done = done;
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
        if !self.done {
            return Err("Ollama 流意外结束，未收到 done 标记".to_string());
        }
        if !self.has_content {
            return Err("Ollama 返回空正文".to_string());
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
        if decoder.done {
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
            name: "local:test".into(),
            provider: Some("ollama".into()),
            api_url: url,
            api_key: None,
            protocol: Some("ollama-native".into()),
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
    fn json_output_defaults_and_explicit_formats_reach_both_ollama_bodies() {
        let selected = model("http://localhost:11434".into());
        for streaming in [false, true] {
            let params = super::super::json_object_params(
                &selected,
                Some(json!({"options":{"num_predict":512}})),
            )
            .unwrap();
            let body = request_body(&selected, messages(), params, streaming).unwrap();
            assert_eq!(body["format"], "json");
            assert_eq!(body["options"]["num_predict"], 512);
            assert_eq!(body["stream"], streaming);
            for format in [
                json!("json"),
                json!({"type":"object","properties":{"prose":{"type":"string"}}}),
            ] {
                let params =
                    super::super::json_object_params(&selected, Some(json!({"format":format})))
                        .unwrap();
                let body = request_body(&selected, messages(), params, streaming).unwrap();
                assert_eq!(body["format"], format);
            }
            let params = super::super::json_object_params(
                &selected,
                Some(json!({"response_format":{"type":"text"}})),
            )
            .unwrap();
            let body = request_body(&selected, messages(), params, streaming).unwrap();
            assert!(body.get("format").is_none());
            // Invalid explicit native settings remain an error, not a silent default.
            let params =
                super::super::json_object_params(&selected, Some(json!({"format":null}))).unwrap();
            assert!(request_body(&selected, messages(), params, streaming).is_err());
        }
        let cloud = model("https://ollama.com".into());
        let params = super::super::json_object_params(&cloud, None).unwrap();
        assert!(request_body(&cloud, messages(), params, false)
            .unwrap()
            .get("format")
            .is_none());
    }

    #[test]
    fn native_endpoint_and_body_preserve_system_history_and_output_settings() {
        for base in [
            "http://localhost:11434",
            "http://localhost:11434/api",
            "http://localhost:11434/api/chat",
        ] {
            assert_eq!(
                endpoint(&model(base.into())).unwrap().as_str(),
                "http://localhost:11434/api/chat"
            );
        }
        let body = request_body(&model("http://localhost:11434".into()),messages(),Some(json!({"model":"bad","messages":[],
            "stream":false,"temperature":0.2,"max_tokens":100,"stop":"END","options":{"num_ctx":4096,"unknown":"bad"},
            "think":false,"response_format":{"type":"json_schema","json_schema":{"schema":{"type":"object"}}}})),true).unwrap();
        assert_eq!(body["model"], "local:test");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["content"], "规则");
        assert_eq!(body["messages"][2]["role"], "assistant");
        assert_eq!(body["messages"][3]["content"], "继续");
        assert_eq!(body["options"]["num_predict"], 100);
        assert_eq!(body["options"]["stop"], json!(["END"]));
        assert_eq!(body["options"]["num_ctx"], 4096);
        assert!(body["options"].get("unknown").is_none());
        assert_eq!(body["format"]["type"], "object");
        assert_eq!(body["think"], false);
        for (params, expected) in [
            (json!({"topP":0.4}), 0.4),
            (json!({"topP":0.4,"top_p":0.7}), 0.7),
        ] {
            let body = request_body(
                &model("http://localhost:11434".into()),
                messages(),
                Some(params),
                false,
            )
            .unwrap();
            assert_eq!(body["options"]["top_p"], expected);
        }
    }
    #[test]
    fn ndjson_keeps_utf8_and_hides_thinking_at_every_chunk_boundary() {
        let wire = "{\"message\":{\"thinking\":\"隐藏思考\",\"content\":\"你好🦊\"},\"done\":false}\r\n{\"message\":{\"content\":\"！\"},\"done\":true,\"done_reason\":\"stop\"}";
        for split in 0..=wire.len() {
            let mut decoder = Decoder::default();
            let mut text = decoder.push(&wire.as_bytes()[..split]).unwrap().concat();
            text.push_str(&decoder.push(&wire.as_bytes()[split..]).unwrap().concat());
            text.push_str(&decoder.finish().unwrap().concat());
            assert_eq!(text, "你好🦊！");
        }
    }
    #[test]
    fn rejects_truncation_error_and_empty_output_without_leaking_payload() {
        for value in [
            json!({"error":"secret-key"}),
            json!({"done":true,"done_reason":"length"}),
            json!({"done":true,"done_reason":"secret-key"}),
            json!({"done":true,"message":{"tool_calls":[{}]}}),
        ] {
            let error = response_text(&value).unwrap_err();
            assert!(!error.contains("secret-key"));
        }
        let mut decoder = Decoder::default();
        decoder
            .push(b"{\"message\":{\"content\":\"partial\"},\"done\":false}\n")
            .unwrap();
        assert!(decoder.finish().unwrap_err().contains("意外结束"));
        let mut decoder = Decoder::default();
        decoder
            .push(b"{\"message\":{\"thinking\":\"private\"},\"done\":true}\n")
            .unwrap();
        assert!(decoder.finish().unwrap_err().contains("空正文"));
        assert!(Decoder::default()
            .push(b"{broken}\n")
            .unwrap_err()
            .contains("JSON"));
        assert!(Decoder::default()
            .push(b"\xff\n")
            .unwrap_err()
            .contains("UTF-8"));
    }
    #[test]
    fn http_call_needs_no_key_and_reads_native_token_counts() {
        let (url, request) = mock(
            200,
            "application/json",
            json!({"message":{"role":"assistant","content":"答案","thinking":"隐藏"},
            "done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":5})
            .to_string(),
        );
        let result = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap();
        assert_eq!(result.content, "答案");
        assert_eq!(result.prompt_tokens, Some(12));
        assert_eq!(result.completion_tokens, Some(5));
        let request = request.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(request.starts_with("POST /api/chat HTTP/1.1"));
        assert!(!request.to_lowercase().contains("authorization:"));
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["stream"], false);
    }
    #[test]
    fn http_stream_and_error_paths_are_checked() {
        let (url,request) = mock(200,"application/x-ndjson","{\"message\":{\"content\":\"正文\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\"}\n".into());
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
        assert!(request
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .contains("\"stream\":true"));
        let (url, _request) = mock(503, "application/json", "secret-key".into());
        let error = run(call(&model(url), messages(), None, Path::new("unused"))).unwrap_err();
        assert!(error.contains("503"));
        assert!(!error.contains("secret-key"));
        let (url, _request) = mock(
            200,
            "application/x-ndjson",
            "{\"message\":{\"content\":\"partial\"},\"done\":false}\n".into(),
        );
        assert!(run(stream(
            &model(url),
            messages(),
            None,
            Path::new("unused"),
            |_| {}
        ))
        .unwrap_err()
        .contains("意外结束"));
    }
}
