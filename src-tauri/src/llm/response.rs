use serde_json::Value;

pub(super) fn message_content(response: &Value) -> Result<String, String> {
    if let Some(reason) = response
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
    {
        if reason != "stop" {
            let reason = safe_finish_reason(reason);
            return Err(format!(
                "模型正文未正常完成（finish_reason={reason}），本轮结果无效"
            ));
        }
    }
    response
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_str)
        .filter(|content| !content.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "模型返回空正文，未收到有效的 message.content".to_string())
}

fn safe_finish_reason(reason: &str) -> &'static str {
    match reason {
        "length" => "length",
        "content_filter" => "content_filter",
        "tool_calls" | "function_call" => "tool_calls",
        _ => "unknown",
    }
}

/// OpenAI-compatible SSE uses one JSON object per data line. Keep network
/// chunks as bytes until a complete line is available: UTF-8 characters may
/// span any number of HTTP chunks, including while reasoning is streaming.
#[derive(Default)]
pub(super) struct SseTextDecoder {
    pending: Vec<u8>,
    done: bool,
    stopped: bool,
    has_content: bool,
}

impl SseTextDecoder {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        let mut deltas = Vec::new();
        if self.done {
            return Ok(deltas);
        }
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            if let Some(delta) = self.read_line(&line)? {
                deltas.push(delta);
            }
            if self.done {
                self.pending.clear();
                break;
            }
        }
        Ok(deltas)
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn finish(&mut self) -> Result<Vec<String>, String> {
        let mut deltas = Vec::new();
        if !self.done && !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            if let Some(delta) = self.read_line(&line)? {
                deltas.push(delta);
            }
        }
        // Some compatible providers close after finish_reason=stop without
        // sending [DONE]. Both are explicit success signals; bare EOF is not.
        if !self.done && !self.stopped {
            return Err("模型流式响应意外结束，未收到结束标记，本轮结果无效".to_string());
        }
        if !self.has_content {
            return Err("模型返回空正文，未收到有效的 delta.content".to_string());
        }
        Ok(deltas)
    }

    fn read_line(&mut self, bytes: &[u8]) -> Result<Option<String>, String> {
        let line = std::str::from_utf8(bytes)
            .map_err(|_| "模型流式响应包含无效 UTF-8 字节".to_string())?
            .trim();
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(None);
        };
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return Ok(None);
        }
        if data.is_empty() {
            return Ok(None);
        }
        let response: Value = serde_json::from_str(data)
            .map_err(|_| "解析模型流式事件失败：服务返回无效 JSON".to_string())?;
        if response.get("error").is_some_and(|value| !value.is_null()) {
            return Err("模型流式调用失败：服务端返回错误事件，本轮结果无效".to_string());
        }
        let Some(choice) = response
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            // Usage-only events and keepalive metadata have no choices.
            return Ok(None);
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            if reason == "stop" {
                self.stopped = true;
            } else {
                let reason = safe_finish_reason(reason);
                return Err(format!(
                    "模型流式响应未正常完成（finish_reason={}），本轮结果无效",
                    reason
                ));
            }
        }
        let content = choice
            .get("delta")
            .and_then(|delta| delta.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if content.is_empty() {
            return Ok(None);
        }
        self.has_content |= !content.trim().is_empty();
        Ok(Some(content.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sync_finish_diagnostics_are_precise_and_never_echo_unknown_provider_text() {
        for (reason, safe) in [
            ("length", "length"),
            ("content_filter", "content_filter"),
            ("tool_calls", "tool_calls"),
            ("function_call", "tool_calls"),
            ("https://private.invalid/?key=PRIVATE_REASON", "unknown"),
        ] {
            let response =
                json!({"choices":[{"message":{"content":"partial"},"finish_reason":reason}]});
            assert_eq!(
                message_content(&response).unwrap_err(),
                format!("模型正文未正常完成（finish_reason={safe}），本轮结果无效")
            );
        }
    }

    #[test]
    fn normal_response_rejects_missing_null_empty_and_reasoning_only_content() {
        for response in [
            json!({}),
            json!({"choices": []}),
            json!({"choices": [{"message": {}}]}),
            json!({"choices": [{"message": {"content": null, "reasoning_content": "思考中"}}]}),
            json!({"choices": [{"message": {"content": ""}}]}),
            json!({"choices": [{"message": {"content": " \n\t"}}]}),
        ] {
            assert!(message_content(&response).unwrap_err().contains("空正文"));
        }
        let valid = json!({"choices": [{"message": {"content": " 你好🦊 "}}]});
        assert_eq!(message_content(&valid).unwrap(), " 你好🦊 ");
        for reason in ["length", "content_filter", "tool_calls"] {
            assert!(message_content(
                &json!({"choices":[{"message":{"content":"partial"},"finish_reason":reason}]})
            )
            .is_err());
        }
    }

    #[test]
    fn sse_preserves_chinese_and_emoji_at_every_network_chunk_boundary() {
        let wire = "data: {\"choices\":[{\"delta\":{\"content\":\"你好，世界🦊\"}}]}\r\n\r\ndata: [DONE]\n\n";
        for split in 0..=wire.len() {
            let mut decoder = SseTextDecoder::default();
            let mut text = decoder.push(&wire.as_bytes()[..split]).unwrap().concat();
            text.push_str(&decoder.push(&wire.as_bytes()[split..]).unwrap().concat());
            text.push_str(&decoder.finish().unwrap().concat());
            assert_eq!(text, "你好，世界🦊", "split at byte {split}");
        }
        let mut decoder = SseTextDecoder::default();
        let mut text = String::new();
        for byte in wire.as_bytes() {
            text.push_str(&decoder.push(&[*byte]).unwrap().concat());
        }
        text.push_str(&decoder.finish().unwrap().concat());
        assert_eq!(text, "你好，世界🦊");
    }

    #[test]
    fn sse_ignores_reasoning_but_requires_a_nonempty_final_answer() {
        let reasoning = b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking\",\"content\":null}}]}\n\n";
        let mut decoder = SseTextDecoder::default();
        assert!(decoder.push(reasoning).unwrap().is_empty());
        decoder.push(b"data: [DONE]\n\n").unwrap();
        assert!(decoder.finish().unwrap_err().contains("空正文"));

        let mut decoder = SseTextDecoder::default();
        decoder.push(reasoning).unwrap();
        assert_eq!(
            decoder
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"answer\"}}]}\n\n")
                .unwrap(),
            ["answer"]
        );
        decoder.push(b"data: [DONE]\n\n").unwrap();
        assert!(decoder.finish().is_ok());
    }

    #[test]
    fn sse_accepts_an_explicit_stop_or_done_even_without_a_final_newline() {
        for ending in [
            "data: [DONE]",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}",
        ] {
            let mut decoder = SseTextDecoder::default();
            decoder
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n")
                .unwrap();
            decoder.push(ending.as_bytes()).unwrap();
            assert!(decoder.finish().is_ok());
        }
    }

    #[test]
    fn sse_rejects_a_closed_connection_without_a_success_signal() {
        let mut decoder = SseTextDecoder::default();
        decoder
            .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial answer\"}}]}\n\n")
            .unwrap();
        assert!(decoder.finish().unwrap_err().contains("意外结束"));
    }

    #[test]
    fn sse_rejects_truncation_and_server_error_events() {
        let mut decoder = SseTextDecoder::default();
        let error = decoder.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"},\"finish_reason\":\"length\"}]}\n\n").unwrap_err();
        assert!(error.contains("finish_reason=length"));
        let mut decoder = SseTextDecoder::default();
        let error = decoder
            .push(b"data: {\"error\":{\"message\":\"quota exceeded\"}}\n\n")
            .unwrap_err();
        assert!(error.contains("服务端返回错误事件"));
        assert!(!error.contains("quota exceeded"));
    }

    #[test]
    fn sse_rejects_malformed_json_and_invalid_utf8_instead_of_dropping_data() {
        let mut decoder = SseTextDecoder::default();
        assert!(decoder
            .push(b"data: {broken}\n\n")
            .unwrap_err()
            .contains("流式事件"));
        let mut decoder = SseTextDecoder::default();
        assert!(decoder
            .push(b"data: \xff\n\n")
            .unwrap_err()
            .contains("UTF-8"));
    }
}
