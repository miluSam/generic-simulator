//! 记忆
//!
//! `spec/06` 与 `spec/18` 的 Rust 实现（写入策略部分）。
//! 三通道装配与存储层未移植。

/// 记忆来源
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryOrigin {
    Authored,
    Generated,
    Corrected,
}

/// 记忆来源种类
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Dialogue,
    Event,
    Quest,
    Discovery,
    Rumor,
    Combat,
}

/// 一条记忆
#[derive(Clone, Debug)]
pub struct MemoryEntry {
    pub id: i64,
    pub actor_key: String,
    pub player_said: Option<String>,
    pub npc_said: Option<String>,
    pub summary: String,
    pub origin: MemoryOrigin,
    pub importance: u8,
    pub source_kind: SourceKind,
    pub source_id: Option<String>,
    pub stimulus: Option<String>,
    pub turn_id: i64,
    pub revision: i64,
    pub location_key: Option<String>,
    pub is_pinned: bool,
    pub is_compressed: bool,
}

/// 线性同余发生器，把字符串映射到 [0, 1)
///
/// 只用于"加一点变化"，不用于需要密码学强度的地方。
fn hash01(key: &str) -> f64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in key.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (hash % 10_000) as f64 / 10_000.0
}

/// 钉住阈值
pub const PIN_THRESHOLD: u8 = 80;

/// 丢弃阈值：低于此值不写
pub const DISCARD_THRESHOLD: u8 = 30;

/// 单条摘要的字数上限
pub const MEMORY_CHARS: usize = 200;

/// 是否值得写
///
/// 关键：氛围事件不写。否则 8 条记忆槽会被"远处有鸟叫"占满。
pub fn should_write(source_kind: SourceKind, category: Option<&str>) -> bool {
    match source_kind {
        SourceKind::Dialogue => true,
        SourceKind::Event => category != Some("AMBIENT"),
        SourceKind::Quest => matches!(
            category,
            Some("COMPLETED") | Some("FAILED") | Some("ABANDONED")
        ),
        SourceKind::Discovery => true,
        SourceKind::Rumor => true,
        SourceKind::Combat => true,
    }
}

/// 计算重要度。规则计算，不调模型。
pub fn importance_of(
    source_kind: SourceKind,
    stimulus: Option<&str>,
    category: Option<&str>,
) -> u8 {
    match source_kind {
        SourceKind::Discovery => 90,
        SourceKind::Quest => 80,

        SourceKind::Event => match category {
            Some("STORY") => 75,
            Some("HAZARD") => 70,
            Some("ENCOUNTER") => 65,
            Some("RUMOR") => 50,
            Some("WORLD") => 85,
            Some("AMBIENT") => 35,
            _ => 55,
        },

        SourceKind::Dialogue => match stimulus {
            Some("THREAT") => 85,
            Some("INSULT") => 75,
            Some("APOLOGY") => 70,
            Some("COMFORT") => 60,
            Some("PRAISE") => 55,
            Some("NEUTRAL") => 40,
            Some("UNKNOWN") => 30,
            _ => 45,
        },

        SourceKind::Rumor => 45,
        SourceKind::Combat => 65,
    }
}

/// 是否该钉住
pub fn should_pin(importance: u8) -> bool {
    importance >= PIN_THRESHOLD
}

/// 摘要：按来源截断
pub fn summarize(source_kind: SourceKind, raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }

    let limit = match source_kind {
        SourceKind::Discovery => MEMORY_CHARS,
        SourceKind::Event | SourceKind::Quest => 100,
        _ => MEMORY_CHARS,
    };

    // 发现保留首句
    if source_kind == SourceKind::Discovery {
        let first = text
            .split(|ch| ['。', '！', '？'].contains(&ch))
            .next()
            .unwrap_or(text);
        return clip(
            &format!("{}。", first.trim_end_matches(['。', '！', '？'])),
            limit,
        );
    }

    clip(text, limit)
}

/// 构造一条记忆
pub fn build_memory(input: BuildMemory) -> Option<MemoryEntry> {
    if !should_write(input.source_kind, input.category) {
        return None;
    }

    let importance = importance_of(input.source_kind, input.stimulus, input.category);
    if importance < DISCARD_THRESHOLD {
        return None;
    }

    Some(MemoryEntry {
        id: input.id,
        actor_key: input.actor_key.to_string(),
        player_said: input.player_said.map(|text| clip(text, MEMORY_CHARS)),
        npc_said: input.npc_said.map(|text| clip(text, MEMORY_CHARS)),
        summary: summarize(input.source_kind, input.content),
        origin: input.origin,
        importance,
        source_kind: input.source_kind,
        source_id: input.source_id.map(|text| text.to_string()),
        stimulus: input.stimulus.map(|text| text.to_string()),
        turn_id: input.turn_id,
        revision: input.revision,
        location_key: input.location_key.map(|text| text.to_string()),
        is_pinned: should_pin(importance),
        is_compressed: false,
    })
}

/// `build_memory` 的输入
pub struct BuildMemory<'a> {
    pub id: i64,
    pub actor_key: &'a str,
    pub player_said: Option<&'a str>,
    pub npc_said: Option<&'a str>,
    pub content: &'a str,
    pub origin: MemoryOrigin,
    pub source_kind: SourceKind,
    pub source_id: Option<&'a str>,
    pub stimulus: Option<&'a str>,
    pub category: Option<&'a str>,
    pub turn_id: i64,
    pub revision: i64,
    pub location_key: Option<&'a str>,
}

/// 三层受众解析
pub enum AudienceSpec {
    PlayerOnly,
    AllPresent,
    Specific(Vec<String>),
    None,
}

/// 谁能记住
///
/// 遵守可见性：不在场的人不该知道。
pub fn resolve_audience(
    spec: &AudienceSpec,
    player_key: &str,
    present_actors: &[String],
) -> Vec<String> {
    match spec {
        AudienceSpec::PlayerOnly => vec![player_key.to_string()],
        AudienceSpec::AllPresent => {
            let mut list = vec![player_key.to_string()];
            for actor in present_actors {
                if actor != player_key && !list.contains(actor) {
                    list.push(actor.clone());
                }
            }
            list
        }
        AudienceSpec::Specific(targets) => targets.clone(),
        AudienceSpec::None => Vec::new(),
    }
}

/// 判断一条记忆里"玩家说了什么"是否像作者原文（用于标注来源）
pub fn looks_authored(npc_said: Option<&str>, authored: &[String]) -> bool {
    let Some(text) = npc_said else {
        return false;
    };
    let normalized = text.trim();
    authored
        .iter()
        .any(|statement| statement.trim() == normalized)
}

/// 把字符串映射到一个稳定的 0..1 值，供上层做"要不要记录"的概率判断
pub fn stable_roll(key: &str) -> f64 {
    hash01(key)
}

fn clip(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let mut result: String = chars.into_iter().take(limit).collect();
    result.push('…');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(patch: impl FnOnce(&mut BuildMemory)) -> Option<MemoryEntry> {
        let mut input = BuildMemory {
            id: 1,
            actor_key: "zhoubo",
            player_said: Some("你好"),
            npc_said: Some("嗯。"),
            content: "你跟他打了招呼",
            origin: MemoryOrigin::Generated,
            source_kind: SourceKind::Dialogue,
            source_id: None,
            stimulus: Some("NEUTRAL"),
            category: None,
            turn_id: 1,
            revision: 1,
            location_key: Some("millroom"),
        };
        patch(&mut input);
        build_memory(input)
    }

    #[test]
    fn ambient_event_not_written() {
        assert!(build(|input| {
            input.source_kind = SourceKind::Event;
            input.category = Some("AMBIENT");
        })
        .is_none());
    }

    #[test]
    fn story_event_written() {
        let entry = build(|input| {
            input.source_kind = SourceKind::Event;
            input.category = Some("STORY");
        })
        .expect("剧情事件应写入");
        assert_eq!(entry.importance, 75);
    }

    #[test]
    fn discovery_is_pinned() {
        let entry = build(|input| {
            input.source_kind = SourceKind::Discovery;
            input.category = None;
        })
        .expect("发现应写入");
        assert_eq!(entry.importance, 90);
        assert!(entry.is_pinned);
    }

    #[test]
    fn unknown_stimulus_kept_at_threshold() {
        // UNKNOWN 是 30 分，恰好等于丢弃阈值，应保留
        let entry = build(|input| {
            input.stimulus = Some("UNKNOWN");
        });
        assert!(entry.is_some());
        assert_eq!(entry.unwrap().importance, 30);
    }

    #[test]
    fn importance_table() {
        assert_eq!(importance_of(SourceKind::Discovery, None, None), 90);
        assert_eq!(importance_of(SourceKind::Quest, None, None), 80);
        assert_eq!(importance_of(SourceKind::Event, None, Some("WORLD")), 85);
        assert_eq!(
            importance_of(SourceKind::Dialogue, Some("THREAT"), None),
            85
        );
        assert_eq!(importance_of(SourceKind::Rumor, None, None), 45);
    }

    #[test]
    fn pin_threshold() {
        assert!(should_pin(80));
        assert!(!should_pin(79));
    }

    #[test]
    fn summarize_truncates() {
        let long = "甲".repeat(300);
        let summary = summarize(SourceKind::Dialogue, &long);
        assert!(summary.chars().count() <= MEMORY_CHARS + 1);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn discovery_keeps_first_sentence() {
        let summary = summarize(SourceKind::Discovery, "灯塔日志：今夜无风。后面还有很多。");
        assert_eq!(summary, "灯塔日志：今夜无风。");
    }

    #[test]
    fn audience_player_only() {
        let list = resolve_audience(&AudienceSpec::PlayerOnly, "xiaoman", &["zhoubo".into()]);
        assert_eq!(list, vec!["xiaoman"]);
    }

    #[test]
    fn audience_all_present_dedupes() {
        let list = resolve_audience(
            &AudienceSpec::AllPresent,
            "xiaoman",
            &["xiaoman".into(), "zhoubo".into()],
        );
        assert_eq!(list.len(), 2);
        assert_eq!(list.iter().filter(|key| *key == "xiaoman").count(), 1);
    }

    #[test]
    fn authored_detection() {
        let authored = vec!["上游常被树枝堵住。".to_string()];
        assert!(looks_authored(Some("上游常被树枝堵住。"), &authored));
        assert!(!looks_authored(Some("我记得闸口老堵"), &authored));
    }

    #[test]
    fn stable_roll_in_range() {
        for key in ["a", "b", "turn:1", "x".repeat(100).as_str()] {
            let value = stable_roll(key);
            assert!((0.0..1.0).contains(&value), "越界: {}", value);
        }
    }
}
