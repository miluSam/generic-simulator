//! 文本生成与表达
//!
//! `spec/07-文本生成与表达.md` 的 Rust 实现。
//!
//! 核心问题：旁白不能只写"事实"，否则干瘪；也不能自由发挥，否则编造。
//!
//! 解法是**三层修辞许可**：
//! ```text
//! FACT        必须可溯源
//! PERCEPTION  允许主观（"看起来像"），但主体必须真实
//! RHETORIC    允许比喻，但不许引入新实体
//! ```
//!
//! 分类在句子级做，**只有 FACT 句过泄漏检查**。

/// 句子类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentenceKind {
    Fact,
    Perception,
    Rhetoric,
}

impl SentenceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SentenceKind::Fact => "FACT",
            SentenceKind::Perception => "PERCEPTION",
            SentenceKind::Rhetoric => "RHETORIC",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SentenceKind::Fact => "事实",
            SentenceKind::Perception => "感知",
            SentenceKind::Rhetoric => "修辞",
        }
    }
}

/// 分类结果
#[derive(Clone, Debug)]
pub struct Classification {
    pub text: String,
    pub kind: SentenceKind,
    pub reason: String,
}

/// 感知词
///
/// 不含「仿佛」：它在文学叙述里更多是比喻，归修辞层。
const PERCEPTION_MARKERS: &[&str] = &[
    "似乎",
    "好像",
    "像是",
    "看起来",
    "听上去",
    "闻起来",
    "大概",
    "也许",
    "可能",
    "感觉",
    "隐约",
    "显得",
    "透着",
    "带着几分",
];

/// 修辞词
const RHETORIC_WORDS: &[&str] = &["仿佛", "如同", "犹如", "宛如", "恍若", "宛若"];

/// 判断一个句子属于哪一层
pub fn classify_sentence(sentence: &str) -> Classification {
    let text = sentence.trim();

    if text.is_empty() {
        return Classification {
            text: text.to_string(),
            kind: SentenceKind::Fact,
            reason: "空句按 FACT 处理".to_string(),
        };
    }

    // ① 修辞词
    for word in RHETORIC_WORDS {
        if text.contains(word) {
            return Classification {
                text: text.to_string(),
                kind: SentenceKind::Rhetoric,
                reason: format!("含修辞词「{}」", word),
            };
        }
    }

    // ② 感知词（含「好像」「像是」，必须早于第 ④ 步）
    for marker in PERCEPTION_MARKERS {
        if text.contains(marker) {
            return Classification {
                text: text.to_string(),
                kind: SentenceKind::Perception,
                reason: format!("含感知词「{}」", marker),
            };
        }
    }

    // ③ 修辞结构
    if text.contains("似的") {
        return Classification {
            text: text.to_string(),
            kind: SentenceKind::Rhetoric,
            reason: "含修辞结构「似的」".to_string(),
        };
    }
    if has_xiang_structure(text) {
        return Classification {
            text: text.to_string(),
            kind: SentenceKind::Rhetoric,
            reason: "含修辞结构「像…一样/那样」".to_string(),
        };
    }

    // ④ 裸「像」（此时已排除「好像」「像是」「不像」）
    if text.contains('像') && !text.contains("不像") {
        return Classification {
            text: text.to_string(),
            kind: SentenceKind::Rhetoric,
            reason: "含裸「像」，按比喻处理".to_string(),
        };
    }

    Classification {
        text: text.to_string(),
        kind: SentenceKind::Fact,
        reason: "无修辞或感知标记".to_string(),
    }
}

/// 检查「像…一样/那样」结构
fn has_xiang_structure(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for (index, ch) in chars.iter().enumerate() {
        if *ch != '像' {
            continue;
        }
        // 往后找 20 个字符内有没有「一样」或「那样」
        let window: String = chars[index..].iter().take(22).collect();
        if window.contains("一样") || window.contains("那样") {
            return true;
        }
    }
    false
}

/// 按句号/问号/感叹号/分号切句，保留标点
pub fn split_sentences(text: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut buffer = String::new();

    for ch in text.chars() {
        buffer.push(ch);
        if ['。', '！', '？', '；', '\n'].contains(&ch) {
            let trimmed = buffer.trim();
            if !trimmed.is_empty() {
                results.push(trimmed.to_string());
            }
            buffer.clear();
        }
    }

    let tail = buffer.trim();
    if !tail.is_empty() {
        results.push(tail.to_string());
    }

    results
}

/// 把一段叙述逐句分类
pub fn classify_narration(narration: &str) -> Vec<Classification> {
    split_sentences(narration)
        .iter()
        .map(|sentence| classify_sentence(sentence))
        .collect()
}

/// 只保留 FACT 句
pub fn facts_only(classifications: &[Classification]) -> Vec<String> {
    classifications
        .iter()
        .filter(|item| item.kind == SentenceKind::Fact)
        .map(|item| item.text.clone())
        .collect()
}

/// 8 字块大小
pub const LEAK_CHUNK_SIZE: usize = 8;

/// 一次泄漏
#[derive(Clone, Debug)]
pub struct LeakHit {
    pub chunk: String,
    pub private_field: String,
    pub sentence: String,
}

/// 把私有内容切成 8 字块
///
/// 为什么用 8 字：太短会误报（"他不知道"），太长会漏（模型只改几个字）。
pub fn build_private_chunks(
    private_content: &[(String, String)],
) -> std::collections::HashMap<String, String> {
    let mut chunks = std::collections::HashMap::new();

    for (field, text) in private_content {
        let clean: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        let chars: Vec<char> = clean.chars().collect();

        if chars.len() < LEAK_CHUNK_SIZE {
            continue;
        }
        for index in 0..=(chars.len() - LEAK_CHUNK_SIZE) {
            let chunk: String = chars[index..index + LEAK_CHUNK_SIZE].iter().collect();
            chunks.entry(chunk).or_insert_with(|| field.clone());
        }
    }

    chunks
}

/// 检查 FACT 句里是否出现私有内容片段
///
/// 关键约束：**只检查 FACT 句**。
/// PERCEPTION 和 RHETORIC 允许模糊，如果也检查会大量误报
/// （"他看起来像在隐瞒什么" 会被判成泄露）。
pub fn detect_leaks(
    classifications: &[Classification],
    private_chunks: &std::collections::HashMap<String, String>,
) -> Vec<LeakHit> {
    let mut hits = Vec::new();

    for item in classifications {
        if item.kind != SentenceKind::Fact {
            continue;
        }

        let clean: String = item.text.chars().filter(|ch| !ch.is_whitespace()).collect();
        let chars: Vec<char> = clean.chars().collect();

        if chars.len() < LEAK_CHUNK_SIZE {
            continue;
        }
        for index in 0..=(chars.len() - LEAK_CHUNK_SIZE) {
            let chunk: String = chars[index..index + LEAK_CHUNK_SIZE].iter().collect();
            if let Some(field) = private_chunks.get(&chunk) {
                hits.push(LeakHit {
                    chunk,
                    private_field: field.clone(),
                    sentence: item.text.clone(),
                });
            }
        }
    }

    hits
}

/// 循环检测结果
#[derive(Clone, Debug)]
pub struct LoopReport {
    pub repeated: bool,
    pub max_overlap: f64,
    pub matched_with: Option<String>,
}

/// 检测与最近叙述的重复
///
/// 相似度 = 公共前缀 / 较长长度。
/// 除以 max 而不是 min：如果新句是旧句的扩展，不该判成重复。
pub fn detect_loop(current: &str, recent: &[String], threshold: f64) -> LoopReport {
    let normalized = normalize(current);
    let chars: Vec<char> = normalized.chars().collect();

    if chars.len() < 6 {
        return LoopReport {
            repeated: false,
            max_overlap: 0.0,
            matched_with: None,
        };
    }

    let mut max_overlap = 0.0_f64;
    let mut matched_with: Option<String> = None;

    for previous in recent {
        let target = normalize(previous);
        if target.is_empty() {
            continue;
        }
        let overlap = similarity(&normalized, &target);
        if overlap > max_overlap {
            max_overlap = overlap;
            matched_with = Some(previous.clone());
        }
    }

    let repeated = max_overlap >= threshold;
    LoopReport {
        repeated,
        max_overlap,
        matched_with: if repeated { matched_with } else { None },
    }
}

/// 风格守卫结果
#[derive(Clone, Debug)]
pub struct StyleIssue {
    pub word: String,
    pub count: usize,
    pub density: f64,
}

/// 常见口癖词
///
/// 不含「仿佛」「似乎」——它们是合法的修辞/感知词。
pub const STYLE_WATCHLIST: &[&str] = &[
    "缓缓",
    "微微",
    "不禁",
    "不由得",
    "一丝",
    "一抹",
    "一阵",
    "一股",
    "默默地",
    "不由自主",
    "忍不住",
    "轻轻地",
    "深吸一口气",
    "嘴角勾起",
    "眼神一暗",
    "不易察觉",
];

/// 检测口癖过密
///
/// 阈值：每千字出现 3 次算过密。
pub fn detect_style_issues(text: &str, per_thousand_threshold: f64) -> Vec<StyleIssue> {
    let length = text.chars().count().max(1) as f64;
    let mut issues = Vec::new();

    for word in STYLE_WATCHLIST {
        let count = text.matches(word).count();
        if count == 0 {
            continue;
        }
        let density = count as f64 / length * 1000.0;
        if density >= per_thousand_threshold {
            issues.push(StyleIssue {
                word: word.to_string(),
                count,
                density: (density * 10.0).round() / 10.0,
            });
        }
    }

    issues.sort_by(|left, right| {
        right
            .density
            .partial_cmp(&left.density)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    issues
}

/// 一次文本校验的完整结果
#[derive(Clone, Debug)]
pub struct NarrationAudit {
    pub classifications: Vec<Classification>,
    pub fact_count: usize,
    pub perception_count: usize,
    pub rhetoric_count: usize,
    pub leaks: Vec<LeakHit>,
    pub loop_report: LoopReport,
    pub style: Vec<StyleIssue>,
    pub passed: bool,
    pub problems: Vec<String>,
}

/// 校验一段叙述
pub fn audit_narration(
    narration: &str,
    private_content: &[(String, String)],
    recent: &[String],
) -> NarrationAudit {
    let classifications = classify_narration(narration);
    let chunks = build_private_chunks(private_content);

    let leaks = detect_leaks(&classifications, &chunks);
    let loop_report = detect_loop(narration, recent, 0.75);
    let style = detect_style_issues(narration, 3.0);

    let mut problems = Vec::new();
    if !leaks.is_empty() {
        problems.push(format!("有 {} 处私有内容泄漏", leaks.len()));
    }
    if loop_report.repeated {
        problems.push(format!(
            "与前文重复度 {:.0}%",
            loop_report.max_overlap * 100.0
        ));
    }
    if !style.is_empty() {
        let words: Vec<&str> = style.iter().map(|item| item.word.as_str()).collect();
        problems.push(format!("口癖过密：{}", words.join("、")));
    }

    let fact_count = classifications
        .iter()
        .filter(|item| item.kind == SentenceKind::Fact)
        .count();
    let perception_count = classifications
        .iter()
        .filter(|item| item.kind == SentenceKind::Perception)
        .count();
    let rhetoric_count = classifications
        .iter()
        .filter(|item| item.kind == SentenceKind::Rhetoric)
        .count();

    NarrationAudit {
        passed: problems.is_empty(),
        problems,
        classifications,
        fact_count,
        perception_count,
        rhetoric_count,
        leaks,
        loop_report,
        style,
    }
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .filter(|ch| !"，。！？；、：\"\"''（）".contains(*ch))
        .collect()
}

fn similarity(left: &str, right: &str) -> f64 {
    let left_chars: Vec<char> = left.chars().collect();
    let right_chars: Vec<char> = right.chars().collect();

    let limit = left_chars.len().min(right_chars.len());
    let mut common = 0;
    while common < limit && left_chars[common] == right_chars[common] {
        common += 1;
    }

    let longer = left_chars.len().max(right_chars.len());
    if longer == 0 {
        return 0.0;
    }
    common as f64 / longer as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_splitting() {
        assert_eq!(split_sentences("灯灭了。屋里暗下来。").len(), 2);
        assert_eq!(split_sentences("你听见了吗？").len(), 1);
        assert_eq!(split_sentences("灯灭了").len(), 1);
        assert!(split_sentences("   ").is_empty());
        assert!(split_sentences("灯灭了。")[0].ends_with('。'));
    }

    #[test]
    fn fact_classification() {
        assert_eq!(
            classify_sentence("石磨占了大半间屋子。").kind,
            SentenceKind::Fact
        );
    }

    #[test]
    fn perception_classification() {
        assert_eq!(
            classify_sentence("他似乎不太高兴。").kind,
            SentenceKind::Perception
        );
        assert_eq!(
            classify_sentence("门外好像有人。").kind,
            SentenceKind::Perception
        );
        assert_eq!(
            classify_sentence("他看起来很累。").kind,
            SentenceKind::Perception
        );
    }

    #[test]
    fn rhetoric_classification() {
        assert_eq!(
            classify_sentence("风像刀子一样刮过来。").kind,
            SentenceKind::Rhetoric
        );
        assert_eq!(
            classify_sentence("光如同水一样漫进来。").kind,
            SentenceKind::Rhetoric
        );
        assert_eq!(
            classify_sentence("他木头似的站着。").kind,
            SentenceKind::Rhetoric
        );
    }

    #[test]
    fn bare_xiang_is_rhetoric() {
        // 「像一座雕像」没有「一样」，也判修辞
        assert_eq!(
            classify_sentence("他站得像一座雕像。").kind,
            SentenceKind::Rhetoric
        );
    }

    #[test]
    fn haoxiang_is_perception_not_rhetoric() {
        // 关键：「好像」不能被裸「像」吃掉
        assert_eq!(
            classify_sentence("门外好像有人。").kind,
            SentenceKind::Perception
        );
    }

    #[test]
    fn narration_mixed() {
        let narration = "灯灭了。屋里一下子暗下来，仿佛有人把夜按了进来。他好像听见了什么。";
        let classified = classify_narration(narration);
        assert_eq!(classified.len(), 3);
        assert_eq!(classified[0].kind, SentenceKind::Fact);
        assert_eq!(classified[1].kind, SentenceKind::Rhetoric);
        assert_eq!(classified[2].kind, SentenceKind::Perception);
    }

    #[test]
    fn facts_only_filters() {
        let narration = "灯灭了。仿佛有人把夜按了进来。";
        let classified = classify_narration(narration);
        let facts = facts_only(&classified);
        assert_eq!(facts.len(), 1);
        assert!(facts[0].contains("灯灭了"));
    }

    #[test]
    fn private_chunks_built() {
        let chunks = build_private_chunks(&[(
            "ActorProfile.agenda".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )]);
        assert!(chunks.len() > 5);
        assert!(chunks
            .keys()
            .all(|chunk| chunk.chars().count() == LEAK_CHUNK_SIZE));
    }

    #[test]
    fn short_private_text_skipped() {
        let chunks = build_private_chunks(&[("x".to_string(), "很短".to_string())]);
        assert!(chunks.is_empty());
    }

    #[test]
    fn leak_detected_in_fact() {
        let private = vec![(
            "ActorProfile.agenda".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )];
        let chunks = build_private_chunks(&private);
        let classified = classify_narration("他打算让学徒自己去上游看清楚闸口。");

        let hits = detect_leaks(&classified, &chunks);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].private_field, "ActorProfile.agenda");
    }

    #[test]
    fn perception_does_not_leak() {
        let private = vec![(
            "ActorProfile.agenda".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )];
        let chunks = build_private_chunks(&private);
        let classified = classify_narration("他似乎打算让学徒自己去上游看看。");

        let hits = detect_leaks(&classified, &chunks);
        assert!(hits.is_empty(), "感知句不该报泄露");
    }

    #[test]
    fn rhetoric_does_not_leak() {
        let private = vec![(
            "ActorProfile.agenda".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )];
        let chunks = build_private_chunks(&private);
        let classified = classify_narration("他的话像一把钥匙，把闸口打开的念头塞进你心里。");

        let hits = detect_leaks(&classified, &chunks);
        assert!(hits.is_empty(), "修辞句不该报泄露");
    }

    #[test]
    fn clean_fact_no_leak() {
        let private = vec![(
            "x".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )];
        let chunks = build_private_chunks(&private);
        let classified = classify_narration("石磨占了大半间屋子。");

        assert!(detect_leaks(&classified, &chunks).is_empty());
    }

    #[test]
    fn loop_detection() {
        let recent = vec![
            "你感到一阵寒意从背后升起。".to_string(),
            "屋里静得能听见水轮的声音。".to_string(),
        ];

        assert!(!detect_loop("他抬起头看着你。", &recent, 0.75).repeated);
        assert!(detect_loop("你感到一阵寒意从背后升起。", &recent, 0.75).repeated);
        assert!(!detect_loop("好。", &recent, 0.75).repeated);
        assert!(!detect_loop("很长的一段叙述内容在这里。", &[], 0.75).repeated);
    }

    #[test]
    fn extension_is_not_loop() {
        // 新句是旧句的扩展，不该判重复
        let recent = vec!["你感到一阵寒意从背后升起。".to_string()];
        let report = detect_loop("你感到一阵寒意从背后升起然后又落下去了。", &recent, 0.75);
        assert!(
            !report.repeated,
            "扩展不该判重复，实际重叠 {}",
            report.max_overlap
        );
    }

    #[test]
    fn style_overuse() {
        let text = "他缓缓地站起身，缓缓地走过去，缓缓地伸出手，缓缓地说了一句话。";
        let issues = detect_style_issues(text, 3.0);
        assert!(issues.iter().any(|item| item.word == "缓缓"));
        let hit = issues.iter().find(|item| item.word == "缓缓").unwrap();
        assert_eq!(hit.count, 4);
    }

    #[test]
    fn style_occasional_ok() {
        let long_text = format!(
            "他缓缓地站起身。{}",
            "石磨占了大半间屋子，墙外就是水轮，水声很响。".repeat(20)
        );
        let issues = detect_style_issues(&long_text, 3.0);
        assert!(!issues.iter().any(|item| item.word == "缓缓"));
    }

    #[test]
    fn full_audit_passes_clean() {
        let audit = audit_narration("石磨占了大半间屋子。水轮在外墙吱呀作响。", &[], &[]);
        assert!(audit.passed, "{:?}", audit.problems);
        assert_eq!(audit.fact_count, 2);
    }

    #[test]
    fn full_audit_catches_leak() {
        let private = vec![(
            "ActorProfile.agenda".to_string(),
            "他打算让学徒自己去上游看清楚闸口".to_string(),
        )];
        let audit = audit_narration("他打算让学徒自己去上游看清楚闸口。", &private, &[]);
        assert!(!audit.passed);
        assert!(audit.problems.iter().any(|item| item.contains("泄漏")));
    }

    #[test]
    fn full_audit_catches_loop() {
        let audit = audit_narration(
            "你感到一阵寒意从背后升起。",
            &[],
            &["你感到一阵寒意从背后升起。".to_string()],
        );
        assert!(!audit.passed);
        assert!(audit.problems.iter().any(|item| item.contains("重复")));
    }

    #[test]
    fn perception_and_rhetoric_do_not_block() {
        let audit = audit_narration(
            "灯灭了。屋里暗下来，仿佛有人把夜按了进来。他似乎听见了什么。",
            &[],
            &[],
        );
        assert!(audit.passed, "{:?}", audit.problems);
        assert!(audit.fact_count >= 1);
        assert!(audit.perception_count >= 1);
        assert!(audit.rhetoric_count >= 1);
    }
}
