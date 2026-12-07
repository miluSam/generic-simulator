//! 审计与观测
//!
//! `spec/09-审计与观测.md` 的 Rust 实现。
//!
//! 修的是审计里确认的一个真 bug：
//! TS 侧 `LlmCallLog` 没有 prompt 列，`save_calls()` 把 14 个字段映射到 14 个参数，
//! 结果 `?6 = call.prompt` 落进了 skill 列。
//!
//! 修法：把一个大 prompt 拆成结构化列，让"这段提示是作者写的、
//! 世界书召回的还是记忆"可以分开问责。

/// 错误分类
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Timeout,
    RateLimit,
    Auth,
    Quota,
    ProviderError,
    ParseError,
    Cancelled,
    Unknown,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Timeout => "TIMEOUT",
            ErrorKind::RateLimit => "RATE_LIMIT",
            ErrorKind::Auth => "AUTH",
            ErrorKind::Quota => "QUOTA",
            ErrorKind::ProviderError => "PROVIDER_ERROR",
            ErrorKind::ParseError => "PARSE_ERROR",
            ErrorKind::Cancelled => "CANCELLED",
            ErrorKind::Unknown => "UNKNOWN",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ErrorKind::Timeout => "超时",
            ErrorKind::RateLimit => "被限流",
            ErrorKind::Auth => "密钥无效",
            ErrorKind::Quota => "额度不足",
            ErrorKind::ProviderError => "服务端错误",
            ErrorKind::ParseError => "返回解析失败",
            ErrorKind::Cancelled => "已取消",
            ErrorKind::Unknown => "未知错误",
        }
    }
}

/// 从错误信息推断分类
///
/// 目的是让失败可归因，而不是只有一坨中文堆在 errorMessage 里。
pub fn classify_error(message: Option<&str>) -> ErrorKind {
    let Some(text) = message else {
        return ErrorKind::Unknown;
    };
    let lower = text.to_lowercase();

    if lower.contains("timeout") || lower.contains("超时") || lower.contains("etimedout") {
        return ErrorKind::Timeout;
    }
    if lower.contains("rate") || lower.contains("429") || lower.contains("限流") {
        return ErrorKind::RateLimit;
    }
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("key")
        || lower.contains("auth")
    {
        return ErrorKind::Auth;
    }
    if lower.contains("quota") || lower.contains("余额") || lower.contains("insufficient") {
        return ErrorKind::Quota;
    }
    if lower.contains("500") || lower.contains("502") || lower.contains("503") {
        return ErrorKind::ProviderError;
    }
    if lower.contains("parse") || lower.contains("json") || lower.contains("解析") {
        return ErrorKind::ParseError;
    }
    if lower.contains("cancel") || lower.contains("取消") {
        return ErrorKind::Cancelled;
    }

    ErrorKind::Unknown
}

/// 敏感字段模式
const SECRET_PREFIXES: &[&str] = &["sk-", "sk_", "ghp_", "gho_", "ghs_", "ghu_", "Bearer "];

/// 脱敏结果
#[derive(Clone, Debug)]
pub struct RedactResult {
    pub text: String,
    pub hits: Vec<String>,
}

/// 脱敏
///
/// 三条硬约束：
///   1. API key 绝不进日志
///   2. privateNote / agenda 不进非作者视角
///   3. 脱敏不可逆（不保留前后几位）
pub fn redact(text: &str) -> RedactResult {
    let mut result = text.to_string();
    let mut hits = Vec::new();

    for prefix in SECRET_PREFIXES {
        let (updated, count) = mask_after_prefix(&result, prefix);
        if count > 0 {
            hits.push(format!("{}×{}", prefix.trim(), count));
            result = updated;
        }
    }

    for keyword in ["password=", "passwd=", "pwd=", "token=", "secret="] {
        let (updated, count) = mask_after_prefix(&result, keyword);
        if count > 0 {
            hits.push(format!("{}×{}", keyword.trim_end_matches('='), count));
            result = updated;
        }
    }

    RedactResult { text: result, hits }
}

/// 把 `prefix` 之后直到空白/逗号/引号的内容替换成标记
///
/// 返回（新文本，替换次数）。用切片迭代避免在循环里持有可变借用。
fn mask_after_prefix(text: &str, prefix: &str) -> (String, usize) {
    let marker = format!("[已脱敏:{}]", prefix.trim_end_matches(['=', ' ']));

    let mut output = String::new();
    let mut rest = text;
    let mut count = 0;

    while let Some(index) = rest.find(prefix) {
        output.push_str(&rest[..index]);
        output.push_str(&marker);

        let after = &rest[index + prefix.len()..];
        let end = after
            .find(|ch: char| ch.is_whitespace() || ch == ',' || ch == '"')
            .unwrap_or(after.len());

        rest = &after[end..];
        count += 1;
    }

    output.push_str(rest);

    if count == 0 {
        (text.to_string(), 0)
    } else {
        (output, count)
    }
}

/// 检查一段文本是否含敏感内容
pub fn contains_secret(text: &str) -> Vec<String> {
    let mut found = Vec::new();

    for prefix in SECRET_PREFIXES {
        if text.contains(prefix) {
            found.push(prefix.trim().to_string());
        }
    }
    for keyword in ["password=", "passwd=", "pwd="] {
        if text.contains(keyword) {
            found.push(keyword.trim_end_matches('=').to_string());
        }
    }

    found
}

/// 提示词的八层
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptLayer {
    System,
    Author,
    WorldKnowledge,
    Memory,
    Scene,
    Npc,
    History,
    Input,
}

impl PromptLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            PromptLayer::System => "SYSTEM",
            PromptLayer::Author => "AUTHOR",
            PromptLayer::WorldKnowledge => "WORLD_KNOWLEDGE",
            PromptLayer::Memory => "MEMORY",
            PromptLayer::Scene => "SCENE",
            PromptLayer::Npc => "NPC",
            PromptLayer::History => "HISTORY",
            PromptLayer::Input => "INPUT",
        }
    }
}

/// 一次调用的完整记录
#[derive(Clone, Debug)]
pub struct LlmCallRecord {
    pub call_id: String,
    /// 按层拆分后的提示词
    pub prompts: std::collections::HashMap<PromptLayer, String>,
    pub response_text: String,
    pub skill: String,
    pub model_name: String,
    pub temperature: f64,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub latency_ms: i64,
    pub status: CallStatus,
    pub error_kind: Option<ErrorKind>,
    pub error_message: Option<String>,
    pub revision: i64,
}

/// 调用状态
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallStatus {
    Ok,
    Failed,
    Cancelled,
}

/// 成本汇总
#[derive(Clone, Debug, Default)]
pub struct CostSummary {
    pub calls: usize,
    pub failed: usize,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub avg_latency_ms: i64,
}

/// 汇总成本
pub fn summarize_cost(records: &[LlmCallRecord]) -> CostSummary {
    let mut summary = CostSummary {
        calls: records.len(),
        ..Default::default()
    };

    let mut latency_sum = 0i64;
    let mut latency_count = 0i64;

    for record in records {
        if record.status == CallStatus::Failed {
            summary.failed += 1;
        }

        let prompt = record.prompt_tokens.unwrap_or(0);
        let completion = record.completion_tokens.unwrap_or(0);
        summary.prompt_tokens += prompt;
        summary.completion_tokens += completion;

        if record.latency_ms > 0 {
            latency_sum += record.latency_ms;
            latency_count += 1;
        }
    }

    summary.total_tokens = summary.prompt_tokens + summary.completion_tokens;
    summary.avg_latency_ms = if latency_count == 0 {
        0
    } else {
        latency_sum / latency_count
    };

    summary
}

/// 各层字数占比
pub fn layer_breakdown(
    records: &[LlmCallRecord],
) -> (std::collections::HashMap<PromptLayer, usize>, usize) {
    let mut by_layer: std::collections::HashMap<PromptLayer, usize> =
        std::collections::HashMap::new();
    let mut total = 0;

    for record in records {
        for (layer, text) in &record.prompts {
            let chars = text.chars().count();
            *by_layer.entry(*layer).or_insert(0) += chars;
            total += chars;
        }
    }

    (by_layer, total)
}

/// 拆列核对：把各层拼起来应该接近原始 prompt
#[derive(Clone, Debug)]
pub struct SplitVerification {
    pub matches: bool,
    pub missing_chars: i64,
    pub detail: String,
}

/// 校验拆列是否完整
///
/// 用中文按字数比较，容忍分隔符差异（±2 字）。
pub fn verify_split(record: &LlmCallRecord, original_prompt: &str) -> SplitVerification {
    // 忽略空白：各层拼接时没有分隔符，原文有换行
    let joined: usize = record
        .prompts
        .values()
        .map(|text| text.chars().filter(|ch| !ch.is_whitespace()).count())
        .sum();
    let original = original_prompt
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .count();

    let missing = original as i64 - joined as i64;
    let matches = missing.abs() <= 2;

    SplitVerification {
        matches,
        missing_chars: missing,
        detail: if missing == 0 {
            "拆列完整".to_string()
        } else if missing > 0 {
            format!("少了 {} 字，可能有内容没搬过来", missing)
        } else {
            format!("多了 {} 字，可能有重复", -missing)
        },
    }
}

/// 审计红线问题
#[derive(Clone, Debug)]
pub struct RedlineIssue {
    pub kind: &'static str,
    pub call_id: String,
    pub detail: String,
}

/// 审计红线检查
pub fn audit_redlines(records: &[LlmCallRecord]) -> Vec<RedlineIssue> {
    let mut issues = Vec::new();

    for record in records {
        let all_text: String = record
            .prompts
            .values()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");

        // ① 提示词里有密钥
        let secrets = contains_secret(&all_text);
        if !secrets.is_empty() {
            issues.push(RedlineIssue {
                kind: "SECRET_IN_PROMPT",
                call_id: record.call_id.clone(),
                detail: format!("提示词含 {}，必须脱敏后才能落库", secrets.join("/")),
            });
        }

        // ② 失败但没有分类
        if record.status == CallStatus::Failed && record.error_kind.is_none() {
            issues.push(RedlineIssue {
                kind: "UNCLASSIFIED_FAILURE",
                call_id: record.call_id.clone(),
                detail: "失败记录缺少 errorKind，无法归因".to_string(),
            });
        }

        // ③ 成功但缺 token 计数
        if record.status == CallStatus::Ok && record.prompt_tokens.is_none() {
            issues.push(RedlineIssue {
                kind: "MISSING_TOKENS",
                call_id: record.call_id.clone(),
                detail: "成功调用缺少 promptTokens，成本无法统计".to_string(),
            });
        }

        // ④ 提示词全空
        if all_text.trim().is_empty() {
            issues.push(RedlineIssue {
                kind: "EMPTY_PROMPT",
                call_id: record.call_id.clone(),
                detail: "提示词为空，记录无意义".to_string(),
            });
        }
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn record() -> LlmCallRecord {
        let mut prompts = HashMap::new();
        prompts.insert(PromptLayer::System, "你是旁白。".to_string());
        prompts.insert(PromptLayer::Author, "河湾磨坊。".to_string());
        prompts.insert(PromptLayer::Scene, "磨房，石磨。".to_string());
        prompts.insert(PromptLayer::Input, "拿起柴刀".to_string());

        LlmCallRecord {
            call_id: "call-1".to_string(),
            prompts,
            response_text: "你拿起了柴刀。".to_string(),
            skill: "narrator".to_string(),
            model_name: "gpt-4".to_string(),
            temperature: 0.8,
            prompt_tokens: Some(120),
            completion_tokens: Some(40),
            latency_ms: 800,
            status: CallStatus::Ok,
            error_kind: None,
            error_message: None,
            revision: 1,
        }
    }

    #[test]
    fn error_classification() {
        assert_eq!(
            classify_error(Some("request timeout after 60s")),
            ErrorKind::Timeout
        );
        assert_eq!(classify_error(Some("请求超时")), ErrorKind::Timeout);
        assert_eq!(
            classify_error(Some("HTTP 429 Too Many Requests")),
            ErrorKind::RateLimit
        );
        assert_eq!(classify_error(Some("401 Unauthorized")), ErrorKind::Auth);
        assert_eq!(classify_error(Some("insufficient_quota")), ErrorKind::Quota);
        assert_eq!(
            classify_error(Some("502 Bad Gateway")),
            ErrorKind::ProviderError
        );
        assert_eq!(
            classify_error(Some("JSON parse error")),
            ErrorKind::ParseError
        );
        assert_eq!(
            classify_error(Some("request cancelled")),
            ErrorKind::Cancelled
        );
        assert_eq!(classify_error(Some("something weird")), ErrorKind::Unknown);
        assert_eq!(classify_error(None), ErrorKind::Unknown);
    }

    #[test]
    fn error_labels() {
        assert_eq!(ErrorKind::Timeout.label(), "超时");
        assert_eq!(ErrorKind::Auth.label(), "密钥无效");
    }

    #[test]
    fn redact_github_token() {
        let result = redact("Authorization: Bearer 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");
        assert!(!result.text.contains("ghp_ExQZvYd6"));
        assert!(result.text.contains("[已脱敏"));
        assert!(!result.hits.is_empty());
    }

    #[test]
    fn redact_openai_key() {
        let result = redact("key=sk-abcdefghijklmnopqrstuvwxyz123456");
        assert!(!result.text.contains("abcdefghij"));
    }

    #[test]
    fn contains_secret_detects() {
        assert!(!contains_secret("这是一段普通的中文")
            .iter()
            .any(|item| item.contains("ghp")));
        assert!(contains_secret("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")
            .iter()
            .any(|item| item.contains("ghp")));
    }

    #[test]
    fn cost_summary() {
        let records = vec![record()];
        let summary = summarize_cost(&records);

        assert_eq!(summary.calls, 1);
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.prompt_tokens, 120);
        assert_eq!(summary.completion_tokens, 40);
        assert_eq!(summary.total_tokens, 160);
        assert_eq!(summary.avg_latency_ms, 800);
    }

    #[test]
    fn cost_counts_failures() {
        let mut failed = record();
        failed.status = CallStatus::Failed;
        failed.error_kind = Some(ErrorKind::Timeout);

        let summary = summarize_cost(&[record(), failed]);
        assert_eq!(summary.calls, 2);
        assert_eq!(summary.failed, 1);
    }

    #[test]
    fn layer_breakdown_counts() {
        let (by_layer, total) = layer_breakdown(&[record()]);
        assert_eq!(by_layer.get(&PromptLayer::System), Some(&5));
        assert!(total > 0);
    }

    #[test]
    fn verify_split_complete() {
        let record = record();
        let original = "你是旁白。\n\n河湾磨坊。\n\n磨房，石磨。\n\n拿起柴刀";
        let verification = verify_split(&record, original);
        assert!(verification.matches, "{}", verification.detail);
    }

    #[test]
    fn verify_split_detects_loss() {
        let record = record();
        let padded = format!(
            "{}\n\n被丢掉的历史内容",
            "你是旁白。\n\n河湾磨坊。\n\n磨房，石磨。\n\n拿起柴刀"
        );
        let verification = verify_split(&record, &padded);
        assert!(!verification.matches);
        assert!(verification.missing_chars > 0);
    }

    #[test]
    fn redlines_clean() {
        let issues = audit_redlines(&[record()]);
        assert!(issues.is_empty(), "{:?}", issues);
    }

    #[test]
    fn redlines_detect_secret() {
        let mut leaky = record();
        leaky.prompts.insert(
            PromptLayer::Input,
            "我的 key 是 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".to_string(),
        );
        let issues = audit_redlines(&[leaky]);
        assert!(issues.iter().any(|issue| issue.kind == "SECRET_IN_PROMPT"));
    }

    #[test]
    fn redlines_detect_unclassified_failure() {
        let mut failed = record();
        failed.status = CallStatus::Failed;
        failed.error_kind = None;
        let issues = audit_redlines(&[failed]);
        assert!(issues
            .iter()
            .any(|issue| issue.kind == "UNCLASSIFIED_FAILURE"));
    }

    #[test]
    fn redlines_detect_missing_tokens() {
        let mut record = record();
        record.prompt_tokens = None;
        let issues = audit_redlines(&[record]);
        assert!(issues.iter().any(|issue| issue.kind == "MISSING_TOKENS"));
    }

    #[test]
    fn redlines_detect_empty_prompt() {
        let mut record = record();
        record.prompts.clear();
        record.prompts.insert(PromptLayer::Input, "  ".to_string());
        let issues = audit_redlines(&[record]);
        assert!(issues.iter().any(|issue| issue.kind == "EMPTY_PROMPT"));
    }
}
