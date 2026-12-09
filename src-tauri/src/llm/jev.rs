//! TypeSafe System One typed decisions; never a text-generation transport.
//! Contract: https://docs.typesafe.ai/api (checked 2026-10-11).
use super::{decrypt_if_present, transport_error, ResolvedModelConfig};
use crate::app_state::AppPaths;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const JEV_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct JevEvaluation {
    pub model: String,
    pub answers: Value,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub latency_ms: i64,
}

pub(crate) fn endpoint(base: &str) -> Result<String, String> {
    let mut url = reqwest::Url::parse(base.trim()).map_err(|_| "Jev API 地址无效")?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
    {
        return Err("Jev API 地址必须是无内嵌凭据、无查询参数的 HTTP 或 HTTPS 地址".into());
    }
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/systemone") {
        path.to_string()
    } else if path.ends_with("/v1") {
        format!("{path}/systemone")
    } else {
        format!("{path}/v1/systemone")
    };
    url.set_path(&path);
    url.set_fragment(None);
    Ok(url.to_string())
}

fn jev_transport_error(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!(
            "Jev 判定请求超时（最长等待 {} 秒），请稍后重试或检查网络。",
            JEV_REQUEST_TIMEOUT.as_secs()
        )
    } else {
        transport_error(error)
    }
}

fn unit(value: &Value) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
        .ok_or_else(|| "Jev 返回无效概率或置信度".into())
}

fn validate_questions(questions: &Value) -> Result<(), String> {
    let questions = questions
        .as_object()
        .filter(|q| !q.is_empty() && q.len() <= 32)
        .ok_or("Jev 问题集合为空或过大")?;
    for question in questions.values() {
        if question.get("instructions").is_none_or(|v| v.is_null()) {
            return Err("Jev 问题缺少判定说明".into());
        }
        match question["type"].as_str() {
            Some("noul") => {}
            Some("choice")
                if question["criteria"]
                    .as_object()
                    .is_some_and(|c| (2..=255).contains(&c.len())) => {}
            Some("score")
                if question["criteria"]
                    .as_array()
                    .is_some_and(|c| (2..=10).contains(&c.len())) => {}
            _ => return Err("Jev 问题类型或选项格式无效".into()),
        }
    }
    Ok(())
}

fn validate_response(
    value: Value,
    questions: &Value,
    latency_ms: i64,
) -> Result<JevEvaluation, String> {
    let model = value["model"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or("Jev 响应缺少实际模型版本")?
        .to_string();
    let answers = value["answers"].as_object().ok_or("Jev 响应缺少 answers")?;
    let questions = questions.as_object().ok_or("Jev 问题格式无效")?;
    if answers.len() != questions.len() {
        return Err("Jev 响应问题数量不匹配".into());
    }
    for (id, question) in questions {
        let answer = answers.get(id).ok_or("Jev 响应缺少请求的问题")?;
        if answer["type"] != question["type"] {
            return Err("Jev 响应类型不匹配".into());
        }
        if question["type"] == "noul" {
            unit(&answer["noul"])?;
            continue;
        }
        unit(&answer["confidence"])?;
        let probabilities = answer["probabilities"]
            .as_object()
            .ok_or("Jev 响应缺少概率分布")?;
        let expected: Vec<String> = if question["type"] == "choice" {
            question["criteria"]
                .as_object()
                .ok_or("Jev Choice 格式无效")?
                .keys()
                .cloned()
                .collect()
        } else {
            (0..question["criteria"]
                .as_array()
                .ok_or("Jev Score 格式无效")?
                .len())
                .map(|i| i.to_string())
                .collect()
        };
        if probabilities.len() != expected.len()
            || expected.iter().any(|key| !probabilities.contains_key(key))
        {
            return Err("Jev 响应选项与请求不匹配".into());
        }
        let values = probabilities
            .values()
            .map(unit)
            .collect::<Result<Vec<_>, _>>()?;
        if (values.iter().sum::<f64>() - 1.0).abs() > 0.02 {
            return Err("Jev 概率分布未归一化".into());
        }
        if question["type"] == "choice" {
            let choice = answer["choice"].as_str().ok_or("Jev Choice 缺少选项")?;
            let probability = probabilities.get(choice).ok_or("Jev 返回未声明的选项")?;
            if unit(probability)? + 0.0001 < values.iter().copied().fold(0.0, f64::max) {
                return Err("Jev 选项与概率分布矛盾".into());
            }
        } else {
            let score = answer["score"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0 && *v <= (expected.len() - 1) as f64)
                .ok_or("Jev Score 超出声明等级")?;
            let weighted: f64 = expected
                .iter()
                .enumerate()
                .map(|(i, k)| i as f64 * probabilities[k].as_f64().unwrap_or(0.0))
                .sum();
            if (score - weighted).abs() > 0.03 {
                return Err("Jev Score 与概率分布矛盾".into());
            }
            let legend = answer["legend"]
                .as_object()
                .ok_or("Jev Score 缺少等级说明")?;
            if legend.len() != expected.len() || expected.iter().any(|k| !legend.contains_key(k)) {
                return Err("Jev Score 等级说明不匹配".into());
            }
        }
    }
    let usage = |key: &str| value["usage"][key].as_i64().filter(|v| *v >= 0);
    Ok(JevEvaluation {
        model,
        answers: value["answers"].clone(),
        input_tokens: usage("input_tokens"),
        output_tokens: usage("output_tokens"),
        latency_ms,
    })
}

pub async fn evaluate_jev(
    paths: &AppPaths,
    model: &ResolvedModelConfig,
    state: Value,
    questions: Value,
) -> Result<JevEvaluation, String> {
    evaluate(model, state, questions, &paths.encryption_key_path).await
}

async fn evaluate(
    model: &ResolvedModelConfig,
    state: Value,
    questions: Value,
    key_path: &Path,
) -> Result<JevEvaluation, String> {
    validate_questions(&questions)?;
    if state.is_null() || state.to_string().len() + questions.to_string().len() > 120_000 {
        return Err("Jev 判定上下文为空或超过本地预算".into());
    }
    let started = Instant::now();
    let client = super::model_client_builder(model)?
        .connect_timeout(Duration::from_secs(10))
        .timeout(JEV_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建 Jev 客户端")?;
    let mut request = client
        .post(endpoint(&model.api_url)?)
        .json(&json!({"model":model.name,"state":state,"questions":questions}));
    if let Some(key) = decrypt_if_present(&model.api_key, key_path)? {
        request = request.bearer_auth(key);
    }
    let response = super::send_before_reaching_provider(request)
        .await
        .map_err(|error| jev_transport_error(&error))?;
    if !response.status().is_success() {
        return Err(format!(
            "Jev 判定服务返回 HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| jev_transport_error(&error))?;
        if bytes.len() + chunk.len() > 1_048_576 {
            return Err("Jev 响应超过本地大小限制".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&bytes).map_err(|_| "Jev 响应不是有效 JSON")?;
    validate_response(value, &questions, started.elapsed().as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn questions() -> Value {
        json!({
            "kind":{"type":"choice","instructions":"kind","criteria":{"yes":"yes","no":"no"}},
            "direct":{"type":"noul","instructions":"direct?"},
            "intensity":{"type":"score","instructions":"intensity","criteria":["low","high"]}
        })
    }
    fn response() -> Value {
        json!({"model":"jev-1.13.0","answers":{
        "kind":{"type":"choice","choice":"yes","confidence":0.9,"probabilities":{"yes":0.95,"no":0.05}},
        "direct":{"type":"noul","noul":0.9},
        "intensity":{"type":"score","score":0.8,"confidence":0.6,"legend":{"0":"low","1":"high"},"probabilities":{"0":0.2,"1":0.8}}
    },"usage":{"input_tokens":20,"output_tokens":10}})
    }
    #[test]
    fn validates_all_three_typed_decisions() {
        let actual = validate_response(response(), &questions(), 12).unwrap();
        assert_eq!(actual.model, "jev-1.13.0");
        assert_eq!(actual.input_tokens, Some(20));
    }
    #[test]
    fn rejects_missing_unknown_and_contradictory_results() {
        for (pointer, value) in [
            ("/answers/kind/choice", json!("unknown")),
            ("/answers/kind/confidence", json!(1.2)),
            ("/answers/kind/probabilities/yes", json!(0.05)),
            ("/answers/direct/noul", json!(-0.1)),
            ("/answers/intensity/score", json!(0.2)),
            ("/answers/intensity/legend", json!({})),
            ("/answers/kind/type", json!("noul")),
        ] {
            let mut value_response = response();
            *value_response.pointer_mut(pointer).unwrap() = value;
            assert!(
                validate_response(value_response, &questions(), 0).is_err(),
                "{pointer}"
            );
        }
        let mut value = response();
        value["answers"].as_object_mut().unwrap().remove("direct");
        assert!(validate_response(value, &questions(), 0).is_err());
    }
    #[test]
    fn endpoint_accepts_base_version_and_complete_path_only_without_credentials() {
        for input in [
            "https://api.typesafe.ai",
            "https://api.typesafe.ai/v1/",
            "https://api.typesafe.ai/v1/systemone",
        ] {
            assert_eq!(
                endpoint(input).unwrap(),
                "https://api.typesafe.ai/v1/systemone"
            );
        }
        assert!(endpoint("https://key@api.typesafe.ai").is_err());
        assert!(endpoint("https://api.typesafe.ai?key=secret").is_err());
    }
    #[test]
    fn real_local_http_request_uses_systemone_and_typed_questions() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut data = Vec::new();
            let mut buf = [0; 4096];
            loop {
                let n = socket.read(&mut buf).unwrap();
                assert!(n > 0);
                data.extend_from_slice(&buf[..n]);
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&data[..end]);
                    let len: usize = headers
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap();
                    if data.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let request = String::from_utf8(data).unwrap();
            assert!(request.starts_with("POST /v1/systemone "));
            let body: Value =
                serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body["questions"], questions());
            assert_eq!(body["state"]["utterance"], "你好");
            let response = response().to_string();
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
        });
        let model = ResolvedModelConfig {
            network_mode: None,
            name: "jev-1.13.0".into(),
            provider: Some("typesafe".into()),
            api_url: format!("http://{address}"),
            api_key: None,
            protocol: Some("jev-systemone".into()),
            max_tokens: None,
            thinking_mode: None,
        };
        let actual = tauri::async_runtime::block_on(evaluate(
            &model,
            json!({"utterance":"你好"}),
            questions(),
            Path::new("unused"),
        ))
        .unwrap();
        assert_eq!(actual.answers["kind"]["choice"], "yes");
        server.join().unwrap();
    }
}
