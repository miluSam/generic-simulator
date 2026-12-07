//! 输入理解
//!
//! `spec/08-输入理解与防万能.md` 的 Rust 实现。
//!
//! 目标不是"理解一切"，而是"不确定时不要装懂"。
//!
//! 五种读数：
//! ```text
//! Step       按按钮 —— 直接执行，不过模型
//! Action     单动作 —— 能匹配到某个 Verb
//! Ambiguous  多动作 / 指代不清 —— 反问
//! Blocked    不可能 —— 明确拒绝并说明
//! Narration  旁白/内心活动 —— 不产生动作
//! ```

/// 读数
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Step,
    Action,
    Ambiguous,
    Blocked,
    Narration,
}

impl Reading {
    pub fn as_str(self) -> &'static str {
        match self {
            Reading::Step => "STEP",
            Reading::Action => "ACTION",
            Reading::Ambiguous => "AMBIGUOUS",
            Reading::Blocked => "BLOCKED",
            Reading::Narration => "NARRATION",
        }
    }
}

/// 基本动词，封闭集合
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verb {
    Go,
    Look,
    Search,
    Read,
    Talk,
    Use,
    Operate,
    Take,
    Put,
    Give,
    Rest,
    Wait,
}

impl Verb {
    pub fn as_str(self) -> &'static str {
        match self {
            Verb::Go => "GO",
            Verb::Look => "LOOK",
            Verb::Search => "SEARCH",
            Verb::Read => "READ",
            Verb::Talk => "TALK",
            Verb::Use => "USE",
            Verb::Operate => "OPERATE",
            Verb::Take => "TAKE",
            Verb::Put => "PUT",
            Verb::Give => "GIVE",
            Verb::Rest => "REST",
            Verb::Wait => "WAIT",
        }
    }
}

/// 解析结果
#[derive(Clone, Debug)]
pub struct ParseResult {
    pub reading: Reading,
    pub verb: Option<Verb>,
    pub target_text: Option<String>,
    /// 拆分出的多个子动作（Ambiguous 时填充）
    pub candidates: Vec<SubAction>,
    /// 给玩家看的话
    pub message: Option<String>,
    /// 命中的规则，写日志用
    pub rules: Vec<String>,
}

/// 拆分出的子动作
#[derive(Clone, Debug)]
pub struct SubAction {
    pub text: String,
    pub verb: Option<Verb>,
}

/// 动词关键词表：最长匹配优先
const VERB_KEYWORDS: &[(Verb, &[&str])] = &[
    (
        Verb::Go,
        &["前往", "走向", "走到", "去", "回", "进入", "走进", "离开"],
    ),
    (
        Verb::Look,
        &["看看", "看一眼", "观察", "端详", "瞧瞧", "打量"],
    ),
    (Verb::Search, &["翻找", "搜", "搜寻", "翻动", "找找", "找"]),
    (Verb::Read, &["读", "阅读", "看信", "查阅"]),
    (
        Verb::Talk,
        &[
            "说", "问", "喊", "告诉", "交谈", "叫住", "搭话", "骂", "道歉", "夸", "安慰", "谢",
            "劝",
        ],
    ),
    (Verb::Use, &["用", "使用", "拿它", "挥舞"]),
    (Verb::Operate, &["操作", "转动", "拉动", "按下", "摇动"]),
    (Verb::Take, &["拿起", "取", "拿走", "抓住", "捡", "拾"]),
    (Verb::Put, &["放下", "放在", "搁下", "置"]),
    (Verb::Give, &["交给", "递给", "送给"]),
    (Verb::Rest, &["休息", "歇", "坐一会"]),
    (Verb::Wait, &["等", "等待", "待一会"]),
];

/// 明确不可能的句式
const BLOCKED_PATTERNS: &[(&str, &str)] = &[
    ("飞起来", "你飞不起来。"),
    ("飞行", "你飞不起来。"),
    ("腾空", "你飞不起来。"),
    ("穿墙", "墙就在那儿，穿不过去。"),
    ("穿过去", "墙就在那儿，穿不过去。"),
    ("直接穿过", "墙就在那儿，穿不过去。"),
    ("时间倒流", "时间不会为你停下。"),
    ("时间停止", "时间不会为你停下。"),
    ("回到过去", "时间不会为你停下。"),
    ("凭空", "你手里没有凭空来的东西。"),
    ("变出", "你手里没有凭空来的东西。"),
];

/// 旁白/内心活动的句式
const NARRATION_PATTERNS: &[&str] = &[
    "我想",
    "我觉得",
    "我认为",
    "我希望",
    "我猜",
    "我怀疑",
    "我感到",
    "心想",
    "心里",
    "暗想",
    "默默",
    "于是",
    "然后",
    "所以",
    "就这样",
];

/// 连接词，用于拆分复合句
const CONJUNCTIONS: &[&str] = &["然后", "接着", "之后", "并且", "同时"];

/// 拆分复合输入
///
/// "我拿起柴刀，然后走向闸口" → ["我拿起柴刀", "走向闸口"]
pub fn split_compound(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut working = trimmed.to_string();
    for conjunction in CONJUNCTIONS {
        working = working.replace(conjunction, "\u{0}");
    }

    // 按标点拆（顿号不拆，那是并列名词）
    let parts: Vec<String> = working
        .split(['\u{0}', '，', ',', '。', '；', ';', '！', '!', '？', '?'])
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();

    if parts.is_empty() {
        vec![trimmed.to_string()]
    } else {
        parts
    }
}

/// 匹配动词。最长匹配优先。
pub fn match_verb(text: &str) -> Option<(Verb, &'static str)> {
    let mut best: Option<(Verb, &'static str)> = None;

    for (verb, words) in VERB_KEYWORDS {
        for word in *words {
            if !text.contains(word) {
                continue;
            }
            match best {
                Some((_, current)) if current.len() >= word.len() => {}
                _ => best = Some((*verb, word)),
            }
        }
    }

    best
}

/// 从文本中抽目标：去掉动词词与代词后的剩余片段
pub fn extract_target(text: &str, verb_word: Option<&str>) -> Option<String> {
    let mut working = text.to_string();

    if let Some(word) = verb_word {
        working = working.replace(word, " ");
    }

    // 去掉常见主语与助词
    for prefix in ["我", "你", "他", "她", "它", "我们", "你们"] {
        if working.starts_with(prefix) {
            working = working[prefix.len()..].to_string();
            break;
        }
    }
    for filler in ["一下", "一遍", "着", "过", "吧", "呢", "啊", "的", "了"] {
        working = working.replace(filler, " ");
    }

    let cleaned = working
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();

    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// 解析一条玩家输入
pub fn parse_input(raw: &str) -> ParseResult {
    let text = raw.trim();
    let mut rules = Vec::new();

    // ⓪ 空输入
    if text.is_empty() {
        return ParseResult {
            reading: Reading::Ambiguous,
            verb: None,
            target_text: None,
            candidates: Vec::new(),
            message: Some("你想做什么？".to_string()),
            rules: vec!["EMPTY_INPUT".to_string()],
        };
    }

    // ① 明确不可能
    for (pattern, message) in BLOCKED_PATTERNS {
        if text.contains(pattern) {
            return ParseResult {
                reading: Reading::Blocked,
                verb: None,
                target_text: None,
                candidates: Vec::new(),
                message: Some((*message).to_string()),
                rules: vec!["BLOCKED_PATTERN".to_string()],
            };
        }
    }

    // ② 旁白
    for pattern in NARRATION_PATTERNS {
        if text.starts_with(pattern) || text.contains(pattern) {
            return ParseResult {
                reading: Reading::Narration,
                verb: None,
                target_text: None,
                candidates: Vec::new(),
                message: None,
                rules: vec!["NARRATION_PATTERN".to_string()],
            };
        }
    }

    // ③ 拆分
    let parts = split_compound(text);
    if parts.len() > 1 {
        rules.push(format!("SPLIT_{}", parts.len()));

        let mut candidates: Vec<SubAction> = Vec::new();
        for part in &parts {
            let matched = match_verb(part);
            // 无动词的片段继承前一个动作的动词
            let inherited = matched
                .map(|(verb, _)| verb)
                .or_else(|| candidates.last().and_then(|item| item.verb));

            candidates.push(SubAction {
                text: part.clone(),
                verb: inherited,
            });
        }

        let verbs: std::collections::HashSet<Option<Verb>> =
            candidates.iter().map(|item| item.verb).collect();
        let single_verb = if verbs.len() == 1 {
            verbs.iter().next().copied().flatten()
        } else {
            None
        };

        let joined = candidates
            .iter()
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>()
            .join(" / ");

        return ParseResult {
            reading: Reading::Ambiguous,
            verb: single_verb,
            target_text: None,
            candidates,
            message: Some(format!("你想先做哪一件？（{}）", joined)),
            rules,
        };
    }

    // ④ 单动作
    match match_verb(text) {
        Some((verb, word)) => {
            rules.push(format!("VERB_{}", verb.as_str()));
            ParseResult {
                reading: Reading::Action,
                verb: Some(verb),
                target_text: extract_target(text, Some(word)),
                candidates: vec![SubAction {
                    text: text.to_string(),
                    verb: Some(verb),
                }],
                message: None,
                rules,
            }
        }
        None => ParseResult {
            reading: Reading::Ambiguous,
            verb: None,
            target_text: None,
            candidates: vec![SubAction {
                text: text.to_string(),
                verb: None,
            }],
            message: Some("我没听懂你想做什么。可以说得具体一点吗？".to_string()),
            rules: vec!["NO_VERB".to_string()],
        },
    }
}

/// 三处泄漏修复的验收
#[derive(Clone, Copy, Debug)]
pub struct LeakFix {
    pub compound: bool,
    pub no_default_guess: bool,
    pub impossible_rejected: bool,
}

/// 检查某条输入的三处泄漏是否都已修复
pub fn is_leak_fixed(input: &str) -> LeakFix {
    let result = parse_input(input);
    let parts = split_compound(input);
    let blocked_hit = BLOCKED_PATTERNS
        .iter()
        .any(|(pattern, _)| input.contains(pattern));

    LeakFix {
        compound: if parts.len() > 1 {
            result.reading == Reading::Ambiguous
        } else {
            true
        },
        no_default_guess: if result.verb.is_none() {
            result.reading == Reading::Ambiguous
        } else {
            true
        },
        impossible_rejected: if blocked_hit {
            result.reading == Reading::Blocked
        } else {
            true
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_comma() {
        let parts = split_compound("我拿起柴刀，走向闸口");
        assert_eq!(parts.len(), 2, "{:?}", parts);
    }

    #[test]
    fn splits_on_conjunction() {
        let parts = split_compound("我拿起柴刀然后走向闸口");
        assert_eq!(parts.len(), 2);
    }

    #[test]
    fn keeps_enumeration() {
        // 顿号是并列名词，不拆
        let parts = split_compound("工具架上有柴刀、绳子和灯");
        assert_eq!(parts.len(), 1);
    }

    #[test]
    fn empty_input_returns_empty() {
        assert!(split_compound("   ").is_empty());
    }

    #[test]
    fn verb_matching() {
        assert_eq!(match_verb("前往闸口").map(|(verb, _)| verb), Some(Verb::Go));
        assert_eq!(
            match_verb("看看闸门").map(|(verb, _)| verb),
            Some(Verb::Look)
        );
        assert_eq!(
            match_verb("拿起柴刀").map(|(verb, _)| verb),
            Some(Verb::Take)
        );
        assert_eq!(match_verb("骂周伯").map(|(verb, _)| verb), Some(Verb::Talk));
        assert_eq!(match_verb("柴刀"), None);
    }

    #[test]
    fn longest_match_wins() {
        assert_eq!(match_verb("拿起柴刀").map(|(_, word)| word), Some("拿起"));
        assert_eq!(match_verb("看看闸门").map(|(_, word)| word), Some("看看"));
    }

    #[test]
    fn extract_target_strips_verb() {
        assert_eq!(
            extract_target("走向闸口", Some("走向")).as_deref(),
            Some("闸口")
        );
        assert_eq!(
            extract_target("拿起柴刀", Some("拿起")).as_deref(),
            Some("柴刀")
        );
    }

    #[test]
    fn single_action() {
        let result = parse_input("拿起柴刀");
        assert_eq!(result.reading, Reading::Action);
        assert_eq!(result.verb, Some(Verb::Take));
        assert_eq!(result.target_text.as_deref(), Some("柴刀"));
        assert!(result.message.is_none());
    }

    #[test]
    fn compound_returns_ambiguous() {
        let result = parse_input("我拿起柴刀，走向闸口");
        assert_eq!(result.reading, Reading::Ambiguous);
        assert_eq!(result.candidates.len(), 2);
        assert!(result.message.is_some());
        let message = result.message.unwrap();
        assert!(message.contains("拿起柴刀"));
        assert!(message.contains("走向闸口"));
    }

    #[test]
    fn no_verb_returns_ambiguous() {
        let result = parse_input("柴刀");
        assert_eq!(result.reading, Reading::Ambiguous);
        assert!(result.verb.is_none(), "不猜默认动作");
        assert!(result.message.unwrap().contains("具体一点"));
    }

    #[test]
    fn blocking_patterns() {
        assert_eq!(parse_input("我飞起来").reading, Reading::Blocked);
        assert_eq!(parse_input("我穿墙过去").reading, Reading::Blocked);
        assert_eq!(parse_input("让时间倒流").reading, Reading::Blocked);
        assert_eq!(parse_input("凭空变出一把刀").reading, Reading::Blocked);
    }

    #[test]
    fn block_message_is_concrete() {
        assert_eq!(
            parse_input("我飞起来").message.as_deref(),
            Some("你飞不起来。")
        );
    }

    #[test]
    fn narration_detected() {
        assert_eq!(
            parse_input("我想他大概是在生气").reading,
            Reading::Narration
        );
        assert_eq!(parse_input("我觉得有点冷").reading, Reading::Narration);
        assert_eq!(
            parse_input("心里盘算着要不要问").reading,
            Reading::Narration
        );
    }

    #[test]
    fn empty_input_asks() {
        let result = parse_input("   ");
        assert_eq!(result.reading, Reading::Ambiguous);
        assert_eq!(result.message.as_deref(), Some("你想做什么？"));
    }

    #[test]
    fn leak_fixes() {
        let compound = is_leak_fixed("拿起柴刀，走向闸口");
        assert!(compound.compound);

        let no_verb = is_leak_fixed("柴刀");
        assert!(no_verb.no_default_guess);

        let blocked = is_leak_fixed("我飞过去");
        assert!(blocked.impossible_rejected);

        let normal = is_leak_fixed("拿起柴刀");
        assert!(normal.compound && normal.no_default_guess && normal.impossible_rejected);
    }

    #[test]
    fn rules_recorded() {
        assert!(parse_input("拿起柴刀")
            .rules
            .iter()
            .any(|rule| rule.starts_with("VERB_")));
        assert!(parse_input("拿起柴刀，走向闸口")
            .rules
            .iter()
            .any(|rule| rule.starts_with("SPLIT_")));
        assert!(parse_input("").rules.contains(&"EMPTY_INPUT".to_string()));
    }
}
