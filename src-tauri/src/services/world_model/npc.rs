//! 人物的情绪、对玩家的关系与私有记忆（架构重设计第 8 阶段，设计 4.18）。
//!
//! 情绪与关系是状态，只由事件改变：玩家对他说的话（刺激分类）、作者声明的动作效果（ADJUST_RELATION）、
//! 时间推进时慢慢淡去。数值规则沿用 `services/npc_state.rs`：模型只判断玩家的话是什么，不给数值。
//! 私有记忆是事件，只进这个人以后的对话，旁白与别的人物看不到。
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::engine::WorldState;
use super::{Event, WorldDef};
use crate::services::npc_state::{prepare_transition, NpcStimulus, NpcStimulusKind};

/// 作者声明的效果一次最多改变这么多
pub(crate) const MAX_ADJUST: i64 = 20;
/// 进对话的私有记忆条数（压缩以后再做）
pub(crate) const MEMORY_LIMIT: usize = 8;
/// 记忆里每段话最多保留的字数
const MEMORY_CHARS: usize = 200;

/// 关系条件与效果能写的量
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Measure {
    #[serde(alias = "TRUST")]
    Trust,
    #[serde(alias = "AFFINITY")]
    Affinity,
    #[serde(alias = "WARMTH")]
    Warmth,
    #[serde(alias = "ANGER")]
    Anger,
    #[serde(alias = "FEAR")]
    Fear,
}

impl Measure {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Measure::Trust => "信任",
            Measure::Affinity => "好感",
            Measure::Warmth => "亲近",
            Measure::Anger => "怒气",
            Measure::Fear => "害怕",
        }
    }
}

/// 人物性情：反应多大、多容易消气（0–1，不写按 0.5）
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Traits {
    #[serde(default = "half")]
    pub reactivity: f64,
    #[serde(default = "half")]
    pub forgiveness: f64,
}

fn half() -> f64 {
    0.5
}

impl Default for Traits {
    fn default() -> Self {
        Traits { reactivity: 0.5, forgiveness: 0.5 }
    }
}

impl PartialEq for Traits {
    fn eq(&self, other: &Self) -> bool {
        self.reactivity.to_bits() == other.reactivity.to_bits() && self.forgiveness.to_bits() == other.forgiveness.to_bits()
    }
}

impl Eq for Traits {}

/// 一个人此刻的情绪与对玩家的关系（0–100）。apology_count / repair_budget 是规则内部的记账。
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mood {
    pub anger: f64,
    pub fear: f64,
    pub warmth: f64,
    pub trust: f64,
    pub affinity: f64,
    #[serde(default)]
    pub apology_count: u64,
    #[serde(default)]
    pub repair_budget: f64,
}

impl Default for Mood {
    fn default() -> Self {
        Mood { anger: 0.0, fear: 0.0, warmth: 50.0, trust: 50.0, affinity: 50.0, apology_count: 0, repair_budget: 0.0 }
    }
}

impl Mood {
    fn bits(&self) -> [u64; 7] {
        [self.anger.to_bits(), self.fear.to_bits(), self.warmth.to_bits(), self.trust.to_bits(), self.affinity.to_bits(),
            self.apology_count, self.repair_budget.to_bits()]
    }

    pub(crate) fn get(&self, measure: Measure) -> f64 {
        match measure {
            Measure::Trust => self.trust,
            Measure::Affinity => self.affinity,
            Measure::Warmth => self.warmth,
            Measure::Anger => self.anger,
            Measure::Fear => self.fear,
        }
    }

    fn slot(&mut self, measure: Measure) -> &mut f64 {
        match measure {
            Measure::Trust => &mut self.trust,
            Measure::Affinity => &mut self.affinity,
            Measure::Warmth => &mut self.warmth,
            Measure::Anger => &mut self.anger,
            Measure::Fear => &mut self.fear,
        }
    }

    /// 两位小数，重放时不累积浮点误差
    fn rounded(mut self) -> Self {
        for measure in [Measure::Trust, Measure::Affinity, Measure::Warmth, Measure::Anger, Measure::Fear] {
            let value = self.slot(measure);
            *value = ((*value * 100.0).round() / 100.0).clamp(0.0, 100.0);
        }
        self.repair_budget = ((self.repair_budget * 100.0).round() / 100.0).clamp(0.0, 2.0);
        self
    }

    /// 作者声明的效果：直接加减，限制在 0–100
    pub(crate) fn adjusted(&self, measure: Measure, amount: i64) -> Mood {
        let mut next = *self;
        *next.slot(measure) += amount as f64;
        next.rounded()
    }

    /// 再加减也不会变（已经到 0 或 100）
    pub(crate) fn saturated(&self, measure: Measure, amount: i64) -> bool {
        let value = self.get(measure);
        (amount > 0 && value >= 100.0) || (amount < 0 && value <= 0.0)
    }
}

impl PartialEq for Mood {
    fn eq(&self, other: &Self) -> bool {
        self.bits() == other.bits()
    }
}

impl Eq for Mood {}

impl Hash for Mood {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.bits().hash(state);
    }
}

pub(crate) fn traits_of(world: &WorldDef, actor: &str) -> Traits {
    world.entity(actor).and_then(|entity| entity.profile.as_ref()).and_then(|profile| profile.traits).unwrap_or_default()
}

pub(crate) fn stimulus_name(kind: NpcStimulusKind) -> String {
    serde_json::to_value(kind).ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_else(|| "UNKNOWN".into())
}

/// 点按钮交谈：按平常交谈算
pub(crate) fn neutral() -> NpcStimulus {
    crate::services::npc_state::parse_npc_stimulus(Some(&json!({"kind": "NEUTRAL", "confidence": 1.0, "evidence": ""})), "")
}

/// 玩家对他说了一句话（已分类）：按沿用的规则改情绪与关系。判定不可靠（被拒、UNKNOWN）不改，数值没变也不记。
pub(crate) fn react(world: &WorldDef, state: &WorldState, actor: &str, stimulus: &NpcStimulus) -> Option<Event> {
    if stimulus.kind() == NpcStimulusKind::Unknown || stimulus.rejection_reason().is_some() {
        return None;
    }
    let before = state.mood(actor);
    let traits = traits_of(world, actor);
    let transition = prepare_transition(
        &json!({"npcTraits": {"reactivity": traits.reactivity, "forgiveness": traits.forgiveness}}),
        &json!({"npcState": {"anger": before.anger, "fear": before.fear, "warmth": before.warmth}}),
        &json!({"npcRelationship": {"trust": before.trust, "affinity": before.affinity,
            "apologyCount": before.apology_count, "repairBudget": before.repair_budget}}),
        stimulus,
    );
    let after = Mood {
        anger: transition.state.anger, fear: transition.state.fear, warmth: transition.state.warmth,
        trust: transition.relationship.trust, affinity: transition.relationship.affinity,
        apology_count: transition.relationship.apology_count, repair_budget: transition.relationship.repair_budget,
    }.rounded();
    (after != before).then(|| Event::NpcMoodChanged { actor: actor.to_string(), stimulus: stimulus_name(stimulus.kind()), before, after })
}

/// 辱骂与威胁的词（与 `npc_state` 的证据词一致）：本地防线按它找到证据在句子里的位置
const HOSTILE_CUES: [&str; 15] = ["蠢货", "笨蛋", "废物", "垃圾", "白痴", "混蛋", "没用", "滚开",
    "杀了你", "弄死你", "揍你", "打死你", "毁了你", "你等着", "让你付出代价"];

/// 辱骂、威胁会伤关系，误判的代价比漏判大得多。证据所在的话是否定、转述、引述、假设、玩笑、说自己或反问时，
/// 不算辱骂威胁（宁可当作判定不可靠，不改数值）。返回不采信的原因。
pub(crate) fn hostile_doubt(text: &str, evidence: &str) -> Option<&'static str> {
    let start = text.find(evidence).unwrap_or(0);
    let cue = HOSTILE_CUES.iter().filter_map(|cue| evidence.find(cue).map(|at| (at, *cue))).min();
    let (at, cue) = cue.map_or((start, ""), |(at, cue)| (start + at, cue));
    let sentence_start = text[..at].rfind(['。', '！', '？', '!', '?', '\n']).map_or(0, |index| index + text[index..].chars().next().map_or(1, char::len_utf8));
    let sentence_end = text[at..].find(['。', '！', '？', '!', '?', '\n']).map_or(text.len(), |index| at + index);
    let sentence = &text[sentence_start..sentence_end];
    let before = &text[sentence_start..at];
    let clause = before.rfind(['，', ',', '；', ';', '：', ':', '—']).map_or(before, |index| &before[index..]);
    let has = |haystack: &str, words: &[&str]| words.iter().any(|word| haystack.contains(word));
    let opened = before.chars().filter(|c| "「“\"‘『".contains(*c)).count();
    let closed = before.chars().filter(|c| "」”’』".contains(*c)).count();
    if opened > closed || before.matches('"').count() % 2 == 1 {
        return Some("引述");
    }
    if has(text, &["开玩笑", "开个玩笑", "逗你", "哈哈", "嘿嘿", "闹着玩", "说着玩"]) {
        return Some("玩笑");
    }
    if has(sentence, &["如果", "要是", "假如", "万一", "假设", "倘若", "要不是"]) {
        return Some("假设");
    }
    if has(clause, &["不是", "不会", "不要", "没说", "没有", "没", "并不", "哪是", "才不", "哪舍得", "舍不得", "不想", "不打算"]) {
        return Some("否定");
    }
    if has(before, &["他说", "她说", "他们", "她们", "别人", "人家", "都说", "都骂", "骂你", "说你是", "说要", "喊", "写着", "写的", "叫你"]) {
        return Some("转述");
    }
    if has(clause, &["我是", "我就是", "我真是", "我太", "自己"]) {
        return Some("说自己");
    }
    if has(clause, &["谁说", "谁是", "谁"]) {
        return Some("反问");
    }
    if !cue.starts_with('滚') && !sentence.contains('你') && !sentence.contains('您') {
        return Some("不是对他说的");
    }
    None
}

/// 亲近陪伴、拉近距离、善意调侃或体贴关怀的口语词：在模型已给出高置信度 COMFORT/PRAISE 且原话逐字匹配时允许采信
const RAPPORT_CUES: [&str; 26] = [
    "一起看", "一起坐", "挤点", "挤一挤", "凑近", "挨着", "并排", "一块儿",
    "增进感情", "陪你", "陪着", "坐下歇", "歇歇", "歇会儿", "有你在", "跟你一起",
    "和你一起", "咱们一起", "我们一起", "多谢", "多亏", "幸亏", "辛苦你", "麻烦你",
    "太好了", "好主意",
];

fn rapport_doubt(text: &str, evidence: &str) -> Option<&'static str> {
    let start = text.find(evidence).unwrap_or(0);
    let cue_pos = RAPPORT_CUES
        .iter()
        .filter_map(|cue| evidence.find(cue))
        .min()
        .map_or(start, |offset| start + offset);
    let sentence_start = text[..cue_pos]
        .rfind(['。', '！', '？', '!', '?', '\n'])
        .map_or(0, |index| index + text[index..].chars().next().map_or(1, char::len_utf8));
    let sentence_end = text[cue_pos..]
        .find(['。', '！', '？', '!', '?', '\n'])
        .map_or(text.len(), |index| cue_pos + index);
    let sentence = &text[sentence_start..sentence_end];
    let before = &text[sentence_start..cue_pos];
    let clause = before
        .rfind(['，', ',', '；', ';', '：', ':', '—'])
        .map_or(before, |index| &before[index..]);
    let has = |haystack: &str, words: &[&str]| words.iter().any(|word| haystack.contains(word));
    let opened = before.chars().filter(|c| "「“\"‘『".contains(*c)).count();
    let closed = before.chars().filter(|c| "」”’』".contains(*c)).count();
    if opened > closed || before.matches('"').count() % 2 == 1 {
        return Some("引述");
    }
    if has(sentence, &["如果", "要是", "假如", "万一", "假设", "倘若"]) {
        return Some("假设");
    }
    if has(clause, &["不想", "不要", "不愿", "别跟", "别和", "才不", "谁要", "并不是", "不是"]) {
        return Some("否定");
    }
    if has(before, &["他说", "她说", "他们说", "别人说", "人家说", "听说"]) {
        return Some("转述");
    }
    if has(text, &["帮倒忙", "拉坏", "弄丢", "真是个天才"]) || HOSTILE_CUES.iter().any(|cue| text.contains(cue)) {
        return Some("反讽或敌意");
    }
    None
}

/// 玩家原话是否包含值得交给对话模型细判的亲近/善意互动表达（当 Jev 窄词表判为 NEUTRAL 时，合并进同一次人物台词调用复判）
pub(crate) fn has_rapport_candidate(text: &str) -> bool {
    RAPPORT_CUES
        .iter()
        .any(|cue| text.contains(cue) && rapport_doubt(text, cue).is_none())
}

/// 本地校验过的一句话的分类：证据须是玩家原话、有对应的词（`npc_state` 或新模型亲近互动词表），辱骂威胁另过 `hostile_doubt`。
/// 不可靠时为 None（不改数值，对话照常）。
pub(crate) fn accept(raw: Option<&Value>, text: &str) -> Option<NpcStimulus> {
    let stimulus = crate::services::npc_state::parse_npc_stimulus(raw, text);
    if stimulus.rejection_reason().is_none() {
        if matches!(stimulus.kind(), NpcStimulusKind::Insult | NpcStimulusKind::Threat)
            && hostile_doubt(text, stimulus.evidence()).is_some()
        {
            return None;
        }
        return Some(stimulus);
    }
    if stimulus.rejection_reason() == Some("unsupported_evidence") {
        let record = raw?.as_object()?;
        let kind_str = record.get("kind")?.as_str()?;
        let confidence = record.get("confidence")?.as_f64()?;
        let evidence = record.get("evidence")?.as_str()?.trim();
        let canonical = match kind_str {
            "COMFORT" => "我陪着你",
            "PRAISE" => "谢谢",
            _ => return None,
        };
        if RAPPORT_CUES.iter().any(|cue| evidence.contains(cue)) && rapport_doubt(text, evidence).is_none() {
            let mapped = crate::services::npc_state::parse_npc_stimulus(
                Some(&json!({"kind": kind_str, "confidence": confidence, "evidence": canonical})),
                canonical,
            );
            if mapped.rejection_reason().is_none() {
                return Some(mapped);
            }
        }
    }
    None
}

/// 时间推进了几段：怒气与害怕按性情淡去（每段 8 × (0.5 + forgiveness)）
pub(crate) fn fade(world: &WorldDef, state: &WorldState, segments: i64) -> Vec<Event> {
    state.npcs.iter().filter_map(|(actor, before)| {
        let calming = 0.5 + traits_of(world, actor).forgiveness.clamp(0.0, 1.0);
        let mut after = *before;
        after.anger -= 8.0 * calming * segments as f64;
        after.fear -= 8.0 * calming * segments as f64;
        let after = after.rounded();
        (after != *before).then(|| Event::NpcMoodChanged { actor: actor.clone(), stimulus: "TIME".into(), before: *before, after })
    }).collect()
}

/// 给玩家看的一个词（不显示数字）
pub(crate) fn mood_word(mood: &Mood) -> &'static str {
    if mood.anger >= 40.0 {
        "恼火"
    } else if mood.fear >= 40.0 {
        "害怕"
    } else if mood.anger >= 15.0 {
        "有点恼火"
    } else if mood.fear >= 15.0 {
        "有点不安"
    } else if mood.trust < 40.0 {
        "戒备"
    } else if mood.warmth >= 65.0 || mood.trust >= 65.0 {
        "亲近"
    } else {
        "平静"
    }
}

/// 结果卡上的变化，合成一行（「周伯的信任下降了，更恼火了」）；变化不到半点不写
pub(crate) fn change_lines(name: &str, before: &Mood, after: &Mood) -> Vec<String> {
    let delta = |measure: Measure| after.get(measure) - before.get(measure);
    let parts = [
        (Measure::Trust, "信任上升了", "信任下降了"),
        (Measure::Affinity, "好感上升了", "好感下降了"),
        (Measure::Anger, "更恼火了", "气消了些"),
        (Measure::Fear, "更害怕了", "没那么害怕了"),
    ].into_iter().filter_map(|(measure, up, down)| {
        let change = delta(measure);
        (change.abs() >= 0.5).then(|| (measure, if change > 0.0 { up } else { down }))
    }).collect::<Vec<_>>();
    let Some((first, _)) = parts.first() else { return Vec::new() };
    // 信任、好感前面带「的」：周伯的信任下降了；情绪直接接：周伯更恼火了
    let joint = if matches!(first, Measure::Trust | Measure::Affinity) { "的" } else { "" };
    vec![format!("{name}{joint}{}", parts.iter().map(|(_, text)| *text).collect::<Vec<_>>().join("，"))]
}

/// 给人物自己看的此刻心情与关系（词，不给数字）
pub(crate) fn mood_for_dialogue(mood: &Mood) -> Value {
    let level = |value: f64| if value >= 65.0 { "高" } else if value >= 35.0 { "一般" } else { "低" };
    json!({"mood": mood_word(mood), "trustInPlayer": level(mood.trust), "likesPlayer": level(mood.affinity),
        "anger": level(mood.anger), "fear": level(mood.fear)})
}

fn clip(text: &str) -> String {
    text.trim().chars().take(MEMORY_CHARS).collect()
}

/// 一条私有记忆（各截到 200 字）
pub(crate) fn remembered(actor: &str, player_said: &str, npc_said: &str, stimulus: &str) -> Event {
    Event::NpcRemembered { actor: actor.to_string(), player_said: clip(player_said), npc_said: clip(npc_said), stimulus: stimulus.to_string() }
}

/// 这个人最近的私有记忆（最多 MEMORY_LIMIT 条，旧的在前）
pub(crate) fn memories(events: &[Event], actor: &str) -> Vec<Value> {
    let mine = events.iter().filter_map(|event| match event {
        Event::NpcRemembered { actor: who, player_said, npc_said, stimulus } if who == actor => {
            Some(json!({"playerSaid": player_said, "youSaid": npc_said, "playerTone": stimulus}))
        }
        _ => None,
    }).collect::<Vec<_>>();
    let skip = mine.len().saturating_sub(MEMORY_LIMIT);
    mine.into_iter().skip(skip).collect()
}

/// 人物开口时他看得到的东西（设计 4.18）：自己的资料与私下的打算、以前对玩家说过的话、这一轮必须说出的话、
/// 对玩家的私有记忆、此刻的心情、眼前的场景。别人的陈述、玩家取得的材料、作者秘密都不在里面。
/// `history` 是到这一轮为止的全部事件（含这一轮）；`said_now` 是这一轮他说出的陈述 id。
pub(crate) fn speaker_context(world: &WorldDef, after: &WorldState, history: &[Event], actor: &str, said_now: &[String], withheld: bool) -> Value {
    let name = |key: &str| world.entity(key).map_or(key.to_string(), |entity| entity.name.clone());
    let me = world.entity(actor);
    let profile = me.and_then(|entity| entity.profile.as_ref());
    let mine = |id: &String| world.statements.iter().find(|s| &s.id == id && s.actor == actor).map(|s| s.text.clone());
    let said_before = world.statements.iter()
        .filter(|s| s.actor == actor && after.heard.contains(&s.id) && !said_now.contains(&s.id))
        .map(|s| s.text.clone()).collect::<Vec<_>>();
    let here = after.location_of(world, actor).unwrap_or_else(|| after.location.clone());
    let others = world.entities.iter()
        .filter(|entity| entity.kind == super::EntityKind::Actor && entity.key != actor && entity.key != world.player
            && after.location_of(world, &entity.key).as_deref() == Some(here.as_str()))
        .map(|entity| entity.name.clone()).collect::<Vec<_>>();
    let player = world.entity(&world.player);
    json!({
        "you": {"name": me.map(|e| &e.name), "description": me.map(|e| &e.description),
            "role": profile.map(|p| &p.role), "biography": profile.map(|p| &p.biography), "privateAgenda": profile.map(|p| &p.agenda)},
        "player": {"name": player.map(|p| &p.name), "role": player.and_then(|p| p.profile.as_ref()).map(|p| &p.role)},
        "scene": {"place": name(&here), "description": world.entity(&here).map(|e| &e.description), "othersPresent": others,
            "time": after.slot(super::TIME_ENTITY, super::TIME_SLOT)},
        "saidBefore": said_before,
        "mustSayNow": said_now.iter().filter_map(mine).collect::<Vec<_>>(),
        "replyMode": if said_now.is_empty() { "GENTLE_FOLLOWUP" } else { "NEW_STATEMENTS_FIRST" },
        "hasMoreButNotNow": withheld,
        "memories": memories(history, actor),
        "feeling": mood_for_dialogue(&after.mood(actor)),
    })
}

#[cfg(test)]
#[path = "npc_tests.rs"]
mod tests;
