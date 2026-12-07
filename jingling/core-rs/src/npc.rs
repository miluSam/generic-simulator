//! NPC 情绪
//!
//! `spec/04-NPC状态机与动向.md` 的 Rust 实现（情绪部分）。
//! 感知装配与意图评估未移植。

/// 五维情绪 + 两个记账字段
///
/// ★ 用 f64 而不是 i32：称赞只给 0.1 点信任，
///   整数存不下这个增量，会让"非对称定价"失效。
///   状态机里的 `Relation` 仍是 i32——那是"已落库的值"，
///   这里的是"计算中的值"，两者精度需求不同。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mood {
    pub anger: f64,
    pub fear: f64,
    pub warmth: f64,
    pub trust: f64,
    pub affinity: f64,
    pub apology_count: i32,
    pub repair_budget: f64,
}

impl Default for Mood {
    fn default() -> Self {
        Self {
            anger: 0.0,
            fear: 0.0,
            warmth: 50.0,
            trust: 50.0,
            affinity: 50.0,
            apology_count: 0,
            repair_budget: 0.0,
        }
    }
}

/// 性情
#[derive(Clone, Copy, Debug)]
pub struct Traits {
    pub reactivity: f64,
    pub forgiveness: f64,
}

impl Default for Traits {
    fn default() -> Self {
        Self {
            reactivity: 0.5,
            forgiveness: 0.5,
        }
    }
}

/// 话语刺激
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StimulusKind {
    Unknown,
    Neutral,
    Apology,
    Comfort,
    Praise,
    Insult,
    Threat,
}

impl StimulusKind {
    /// 从文本推断刺激
    ///
    /// 只看关键词，不做语义判断——那留给上层。
    pub fn from_text(text: &str) -> Self {
        if text.contains("骂")
            || text.contains("滚")
            || text.contains("蠢")
            || text.contains("废物")
        {
            return Self::Insult;
        }
        if text.contains("杀")
            || text.contains("打你")
            || text.contains("威胁")
            || text.contains("弄死")
        {
            return Self::Threat;
        }
        if text.contains("对不起") || text.contains("抱歉") || text.contains("我错了") {
            return Self::Apology;
        }
        if text.contains("别怕") || text.contains("没事") || text.contains("放心") {
            return Self::Comfort;
        }
        if text.contains("厉害") || text.contains("谢谢") || text.contains("了不起") {
            return Self::Praise;
        }
        Self::Neutral
    }
}

/// 一次情绪变化
///
/// 五个维度都用 f64，与 `Mood` 保持一致。
#[derive(Clone, Copy, Debug)]
pub struct MoodDelta {
    pub anger: f64,
    pub fear: f64,
    pub warmth: f64,
    pub trust: f64,
    pub affinity: f64,
}

/// 应用一次刺激
///
/// 转移表见 `spec/04 §3.3.4`。核心是非对称定价：
/// 辱骂扣 12 点信任，称赞只给 0.1——差 120 倍，防止闲聊刷关系。
pub fn apply_stimulus(current: Mood, traits: Traits, stimulus: StimulusKind) -> (Mood, MoodDelta) {
    let reaction = 0.5 + traits.reactivity.clamp(0.0, 1.0);
    let calming = 0.5 + traits.forgiveness.clamp(0.0, 1.0);

    let mut anger = current.anger;
    let mut fear = current.fear;
    let mut warmth = current.warmth;
    let mut trust = current.trust;
    let mut affinity = current.affinity;
    let mut apology_count = current.apology_count;
    let mut repair_budget = current.repair_budget;

    match stimulus {
        StimulusKind::Unknown => {}

        StimulusKind::Neutral => {
            anger -= 3.0 * calming;
            fear -= 2.0 * calming;
        }

        StimulusKind::Insult => {
            anger += 24.0 * reaction;
            fear += 2.0 * reaction;
            warmth -= 12.0;
            trust -= 12.0;
            affinity -= 8.0;
            apology_count = 0;
            repair_budget = 2.0;
        }

        StimulusKind::Threat => {
            anger += 18.0 * reaction;
            fear += 25.0 * reaction;
            warmth -= 16.0;
            trust -= 18.0;
            affinity -= 12.0;
            apology_count = 0;
            repair_budget = 1.0;
        }

        StimulusKind::Apology => {
            // 三重衰减：18 → 9 → 3，修复 1.0 → 0.5 → 0
            let (relief, repair) = match apology_count {
                0 => (18.0, 1.0),
                1 => (9.0, 0.5),
                _ => (3.0, 0.0),
            };
            anger -= relief * calming;
            fear -= relief * 0.4 * calming;
            let restored = (repair * calming).min(repair_budget);
            trust += restored;
            affinity += restored * 0.5;
            warmth += restored * 2.0;
            repair_budget -= restored;
            apology_count += 1;
        }

        StimulusKind::Comfort => {
            anger -= 8.0 * calming;
            fear -= 12.0 * calming;
            warmth += 4.0;
            trust += 0.2;
            affinity += 0.5;
        }

        StimulusKind::Praise => {
            anger -= 4.0 * calming;
            fear -= 2.0 * calming;
            warmth += 5.0;
            trust += 0.1;
            affinity += 0.5;
        }
    }

    let after = Mood {
        anger: clamp_value(anger),
        fear: clamp_value(fear),
        warmth: clamp_value(warmth),
        trust: clamp_value(trust),
        affinity: clamp_value(affinity),
        apology_count,
        repair_budget: repair_budget.clamp(0.0, 2.0),
    };

    let delta = MoodDelta {
        anger: round2(after.anger - current.anger),
        fear: round2(after.fear - current.fear),
        warmth: round2(after.warmth - current.warmth),
        trust: round2(after.trust - current.trust),
        affinity: round2(after.affinity - current.affinity),
    };

    (after, delta)
}

/// 时间衰减：只消愤怒与恐惧，不动信任好感
///
/// 含义：时间能消气，但不能修复关系。
pub fn fade_mood(current: Mood, traits: Traits, segments: i32) -> Mood {
    if segments <= 0 {
        return current;
    }

    let calming = 0.5 + traits.forgiveness.clamp(0.0, 1.0);
    let amount = 8.0 * calming * segments as f64;

    Mood {
        anger: clamp_value(current.anger - amount),
        fear: clamp_value(current.fear - amount),
        ..current
    }
}

/// 情绪 → 给玩家看的一个词（不显示数字）
pub fn mood_word(mood: Mood) -> &'static str {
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

fn clamp_value(value: f64) -> f64 {
    round2(value.clamp(0.0, 100.0))
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mood_is_calm() {
        let mood = Mood::default();
        assert_eq!(mood.anger, 0.0);
        assert_eq!(mood.trust, 50.0);
        assert_eq!(mood_word(mood), "平静");
    }

    #[test]
    fn insult_raises_anger() {
        let (after, delta) =
            apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Insult);
        assert_eq!(after.anger, 24.0);
        assert_eq!(delta.trust, -12.0);
    }

    #[test]
    fn praise_gives_only_point_one() {
        let (_, delta) = apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Praise);
        assert_eq!(delta.trust, 0.1);
    }

    #[test]
    fn asymmetry_is_120x() {
        let (_, insult) = apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Insult);
        let (_, praise) = apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Praise);
        let ratio = insult.trust.abs() / praise.trust;
        assert!((ratio - 120.0).abs() < 0.01, "比值 {}", ratio);
    }

    #[test]
    fn neutral_does_not_give_trust() {
        let (after, delta) = apply_stimulus(
            Mood {
                anger: 30.0,
                fear: 20.0,
                ..Mood::default()
            },
            Traits::default(),
            StimulusKind::Neutral,
        );
        assert!(after.anger < 30.0);
        assert_eq!(delta.trust, 0.0);
        assert_eq!(delta.affinity, 0.0);
    }

    #[test]
    fn apology_triple_decay() {
        let (after_insult, _) =
            apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Insult);
        let (first, d1) = apply_stimulus(after_insult, Traits::default(), StimulusKind::Apology);
        assert_eq!(d1.trust, 1.0);
        assert_eq!(first.repair_budget, 1.0);

        let (second, d2) = apply_stimulus(first, Traits::default(), StimulusKind::Apology);
        assert_eq!(d2.trust, 0.5);

        let (_, d3) = apply_stimulus(second, Traits::default(), StimulusKind::Apology);
        assert_eq!(d3.trust, 0.0);
    }

    #[test]
    fn apology_spam_capped() {
        let (mut mood, _) =
            apply_stimulus(Mood::default(), Traits::default(), StimulusKind::Insult);
        let start = mood.trust;
        for _ in 0..10 {
            let (next, _) = apply_stimulus(mood, Traits::default(), StimulusKind::Apology);
            mood = next;
        }
        // trust 是 i32，与 1.5 比较前先转 f64
        let restored = mood.trust - start;
        assert!(restored <= 1.5, "修复了 {}，超过上限 1.5", restored);
    }

    #[test]
    fn fade_does_not_touch_trust() {
        let mood = Mood {
            anger: 60.0,
            fear: 40.0,
            trust: 30.0,
            ..Mood::default()
        };
        let faded = fade_mood(mood, Traits::default(), 1);
        assert!(faded.anger < 60.0);
        assert!(faded.fear < 40.0);
        assert_eq!(faded.trust, 30.0);
        assert_eq!(faded.affinity, 50.0);
    }

    #[test]
    fn mood_clamped() {
        let mood = Mood {
            anger: 100.0,
            trust: 0.0,
            ..Mood::default()
        };
        let (after, _) = apply_stimulus(mood, Traits::default(), StimulusKind::Insult);
        assert_eq!(after.anger, 100.0);
        assert_eq!(after.trust, 0.0);
    }

    #[test]
    fn stimulus_from_text() {
        assert_eq!(StimulusKind::from_text("你这个废物"), StimulusKind::Insult);
        assert_eq!(StimulusKind::from_text("对不起"), StimulusKind::Apology);
        assert_eq!(StimulusKind::from_text("你好"), StimulusKind::Neutral);
    }

    #[test]
    fn mood_words() {
        assert_eq!(
            mood_word(Mood {
                anger: 40.0,
                ..Mood::default()
            }),
            "恼火"
        );
        assert_eq!(
            mood_word(Mood {
                fear: 40.0,
                ..Mood::default()
            }),
            "害怕"
        );
        assert_eq!(
            mood_word(Mood {
                trust: 30.0,
                ..Mood::default()
            }),
            "戒备"
        );
    }
}
