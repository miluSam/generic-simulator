//! 章节与回合
//!
//! `spec/03-章节与回合.md` 的 Rust 实现。
//!
//! 本模块修的是审计里确认的一个真 bug：
//! TS 版 `play.rs:145` 在遍历事件之前就调 `advance()`，
//! 导致"章节可能一开始就被判定为完成"，玩家卡在步骤零。
//!
//! 修法：
//!   1. 冻结 `start_slots`（章节开始时的状态）
//!   2. 步骤归属 = `!start_holds(goal) && current_holds(goal)`
//!   3. 一开始就满足的步骤标 `auto_passed`，提示但不阻塞

use std::collections::{HashMap, HashSet};

use crate::worlddef::Condition;

/// 一个步骤
#[derive(Clone, Debug)]
pub struct Step {
    pub step_key: String,
    pub title: String,
    pub goal: Condition,
    pub optional: bool,
}

/// 章节定义
#[derive(Clone, Debug)]
pub struct ChapterDef {
    pub chapter_seq: i64,
    pub title: String,
    pub opening: String,
    pub steps: Vec<Step>,
}

/// 章节运行状态
#[derive(Clone, Debug)]
pub struct ChapterState {
    pub chapter_seq: i64,
    /// 冻结的初始状态快照
    pub start_slots: HashMap<String, String>,
    pub start_revision: i64,
    pub done_steps: HashSet<String>,
    /// 一开始就满足的步骤
    pub auto_passed: HashSet<String>,
    pub started_turn: i64,
}

/// 单次推进的结果
#[derive(Clone, Debug)]
pub struct StepAdvance {
    pub newly_done: Vec<String>,
    pub still_pending: Vec<String>,
    pub auto_passed: Vec<String>,
    pub finished: bool,
}

/// 步骤上限
pub const MAX_STEPS: usize = 6;

/// 开始一个章节
///
/// 关键：立刻把当前状态冻结成 `start_slots`。
pub fn start_chapter<F>(
    def: &ChapterDef,
    current_slots: &HashMap<String, String>,
    current_revision: i64,
    current_turn: i64,
    holds: F,
) -> ChapterState
where
    F: Fn(&Condition) -> bool,
{
    let mut auto_passed = HashSet::new();
    for step in &def.steps {
        if holds(&step.goal) {
            auto_passed.insert(step.step_key.clone());
        }
    }

    ChapterState {
        chapter_seq: def.chapter_seq,
        start_slots: current_slots.clone(),
        start_revision: current_revision,
        done_steps: HashSet::new(),
        auto_passed,
        started_turn: current_turn,
    }
}

/// 推进步骤
///
/// 步骤归属规则：`!start_holds(goal) && current_holds(goal)`
/// —— 开始时就已经成立的，不算"玩家做到的"。
pub fn advance_chapter<F, G>(
    def: &ChapterDef,
    state: &ChapterState,
    current_holds: F,
    start_holds: G,
) -> (ChapterState, StepAdvance)
where
    F: Fn(&Condition) -> bool,
    G: Fn(&Condition) -> bool,
{
    let mut newly_done = Vec::new();
    let mut still_pending = Vec::new();

    let mut done = state.done_steps.clone();

    for step in &def.steps {
        if done.contains(&step.step_key) {
            continue;
        }

        // 开始时就已经满足 → 这一步不是玩家做的，不标记完成
        if start_holds(&step.goal) {
            continue;
        }

        if current_holds(&step.goal) {
            done.insert(step.step_key.clone());
            newly_done.push(step.step_key.clone());
        } else {
            still_pending.push(step.step_key.clone());
        }
    }

    let next_state = ChapterState {
        done_steps: done,
        ..state.clone()
    };

    let finished = is_finished(def, &next_state);

    let advance = StepAdvance {
        newly_done,
        still_pending,
        auto_passed: state.auto_passed.iter().cloned().collect(),
        finished,
    };

    (next_state, advance)
}

/// 章节是否完成
///
/// 只有必需步骤全部完成才算；`auto_passed` 的也算完成，但不阻塞。
pub fn is_finished(def: &ChapterDef, state: &ChapterState) -> bool {
    def.steps.iter().filter(|step| !step.optional).all(|step| {
        state.done_steps.contains(&step.step_key) || state.auto_passed.contains(&step.step_key)
    })
}

/// 当前还有哪些步骤需要玩家做
pub fn pending_steps<'a>(def: &'a ChapterDef, state: &ChapterState) -> Vec<&'a Step> {
    def.steps
        .iter()
        .filter(|step| !state.done_steps.contains(&step.step_key))
        .filter(|step| !state.auto_passed.contains(&step.step_key))
        .collect()
}

/// 进度描述
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub percent: u32,
}

/// 计算进度
pub fn progress_of(def: &ChapterDef, state: &ChapterState) -> Progress {
    let required: Vec<&Step> = def.steps.iter().filter(|step| !step.optional).collect();
    let done = required
        .iter()
        .filter(|step| {
            state.done_steps.contains(&step.step_key) || state.auto_passed.contains(&step.step_key)
        })
        .count();

    let total = required.len();
    let percent = if total == 0 {
        100
    } else {
        (done as f64 / total as f64 * 100.0).round() as u32
    };

    Progress {
        done,
        total,
        percent,
    }
}

/// 校验章节定义
pub fn validate_chapter(def: &ChapterDef) -> Vec<String> {
    let mut problems = Vec::new();

    if def.steps.is_empty() {
        problems.push("章节至少要有一个步骤".to_string());
    }
    if def.steps.len() > MAX_STEPS {
        problems.push(format!(
            "章节步骤最多 {} 个，当前 {}",
            MAX_STEPS,
            def.steps.len()
        ));
    }

    let mut keys = HashSet::new();
    for step in &def.steps {
        if !keys.insert(&step.step_key) {
            problems.push(format!("步骤标识「{}」重复", step.step_key));
        }
        if step.title.trim().is_empty() {
            problems.push(format!("步骤「{}」缺少标题", step.step_key));
        }
    }

    if def.steps.iter().filter(|step| !step.optional).count() == 0 {
        problems.push("至少要有一个必需步骤，否则章节一开始就算完成".to_string());
    }
    if def.title.trim().is_empty() {
        problems.push("章节标题不能为空".to_string());
    }

    problems
}

/// 检测"历史材料型步骤"：目标是 `Revealed`，但材料在本章拿不到
pub fn detect_cross_chapter_materials(
    def: &ChapterDef,
    produced: &HashSet<String>,
    available: &HashSet<String>,
) -> Vec<String> {
    let mut problems = Vec::new();

    for step in &def.steps {
        if let Condition::Revealed { material } = &step.goal {
            if produced.contains(material) || available.contains(material) {
                continue;
            }
            problems.push(format!(
                "步骤「{}」需要材料「{}」，但本章既不产出也不可得",
                step.title, material
            ));
        }
    }

    problems
}

/// 步骤状态
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Done,
    Auto,
    Pending,
}

/// 查询步骤状态
pub fn step_status(step: &Step, state: &ChapterState) -> StepStatus {
    if state.done_steps.contains(&step.step_key) {
        StepStatus::Done
    } else if state.auto_passed.contains(&step.step_key) {
        StepStatus::Auto
    } else {
        StepStatus::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(key: &str, slot: &str, value: &str, optional: bool) -> Step {
        Step {
            step_key: key.to_string(),
            title: key.to_string(),
            goal: Condition::Slot {
                entity: "gate".to_string(),
                slot: slot.to_string(),
                value: value.to_string(),
            },
            optional,
        }
    }

    fn chapter() -> ChapterDef {
        ChapterDef {
            chapter_seq: 1,
            title: "第一章".to_string(),
            opening: "雨下了三天。".to_string(),
            steps: vec![
                step("clear", "channel", "通了", false),
                step("raise", "position", "拉起", false),
                step("watch", "watched", "是", true),
            ],
        }
    }

    fn slots(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn holds_from(slots: &HashMap<String, String>) -> impl Fn(&Condition) -> bool + '_ {
        move |condition: &Condition| match condition {
            Condition::Slot {
                entity,
                slot,
                value,
            } => slots
                .get(&format!("{}|{}", entity, slot))
                .map(|actual| actual == value)
                .unwrap_or(false),
            _ => false,
        }
    }

    #[test]
    fn valid_chapter() {
        assert!(validate_chapter(&chapter()).is_empty());
    }

    #[test]
    fn validate_rejects_empty() {
        let bad = ChapterDef {
            steps: vec![],
            ..chapter()
        };
        assert!(!validate_chapter(&bad).is_empty());
    }

    #[test]
    fn validate_rejects_too_many() {
        let bad = ChapterDef {
            steps: (0..=MAX_STEPS)
                .map(|index| step(&format!("s{}", index), "a", "b", false))
                .collect(),
            ..chapter()
        };
        assert!(!validate_chapter(&bad).is_empty());
    }

    #[test]
    fn validate_requires_required_step() {
        let bad = ChapterDef {
            steps: vec![step("only", "a", "b", true)],
            ..chapter()
        };
        assert!(!validate_chapter(&bad).is_empty());
    }

    #[test]
    fn initial_state_not_finished() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "堵着"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        assert!(state.done_steps.is_empty());
        assert!(state.auto_passed.is_empty());
        assert!(!is_finished(&def, &state));
    }

    #[test]
    fn pre_satisfied_marks_auto_passed() {
        let def = chapter();
        // 章节开始时 channel 已经通了
        let initial = slots(&[("gate|channel", "通了"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        assert!(state.auto_passed.contains("clear"));
        assert!(!state.done_steps.contains("clear"), "auto_passed 不算 done");
    }

    #[test]
    fn chapter_not_fast_forwarded() {
        // 核心回归：一章开始时某步已满足，不该整章直接完成
        let def = chapter();
        let initial = slots(&[("gate|channel", "通了"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        assert!(!is_finished(&def, &state), "章首快进必须被拦住");
    }

    #[test]
    fn pending_excludes_auto_passed() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "通了"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        let pending = pending_steps(&def, &state);
        assert!(!pending.iter().any(|step| step.step_key == "clear"));
        assert!(pending.iter().any(|step| step.step_key == "raise"));
    }

    #[test]
    fn advance_completes_step() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "堵着"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        let current = slots(&[("gate|channel", "通了"), ("gate|position", "放下")]);
        let (next, advance) =
            advance_chapter(&def, &state, holds_from(&current), holds_from(&initial));

        assert!(advance.newly_done.contains(&"clear".to_string()));
        assert!(!advance.finished);
        assert_eq!(progress_of(&def, &next).percent, 50);
    }

    #[test]
    fn advance_finishes_chapter() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "堵着"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        let current = slots(&[
            ("gate|channel", "通了"),
            ("gate|position", "拉起"),
            ("gate|watched", "是"),
        ]);
        let (next, advance) =
            advance_chapter(&def, &state, holds_from(&current), holds_from(&initial));

        assert_eq!(advance.newly_done.len(), 3);
        assert!(advance.finished);
        assert_eq!(progress_of(&def, &next).percent, 100);
    }

    #[test]
    fn optional_step_not_required() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "堵着"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        // 必需步骤完成，可选步骤没做
        let current = slots(&[("gate|channel", "通了"), ("gate|position", "拉起")]);
        let (next, advance) =
            advance_chapter(&def, &state, holds_from(&current), holds_from(&initial));

        assert!(advance.finished, "可选步骤未完成也能收章");
        assert!(pending_steps(&def, &next)
            .iter()
            .any(|step| step.step_key == "watch"));
    }

    #[test]
    fn all_auto_passed_finishes() {
        let def = chapter();
        let initial = slots(&[
            ("gate|channel", "通了"),
            ("gate|position", "拉起"),
            ("gate|watched", "是"),
        ]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        assert!(state.auto_passed.len() >= 2);
        assert!(is_finished(&def, &state));
        assert!(state.done_steps.is_empty(), "完成但不算玩家做的");
    }

    #[test]
    fn step_status_query() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "通了"), ("gate|position", "放下")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        assert_eq!(step_status(&def.steps[0], &state), StepStatus::Auto);
        assert_eq!(step_status(&def.steps[1], &state), StepStatus::Pending);
    }

    #[test]
    fn cross_chapter_material_detected() {
        let def = ChapterDef {
            chapter_seq: 2,
            title: "第二章".to_string(),
            opening: String::new(),
            steps: vec![Step {
                step_key: "read".to_string(),
                title: "读账本".to_string(),
                goal: Condition::Revealed {
                    material: "ledger".to_string(),
                },
                optional: false,
            }],
        };

        let empty = HashSet::new();
        let problems = detect_cross_chapter_materials(&def, &empty, &empty);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("读账本"));

        let mut available = HashSet::new();
        available.insert("ledger".to_string());
        assert!(detect_cross_chapter_materials(&def, &empty, &available).is_empty());
    }

    #[test]
    fn start_slots_frozen() {
        let def = chapter();
        let initial = slots(&[("gate|channel", "通了")]);
        let state = start_chapter(&def, &initial, 1, 1, holds_from(&initial));

        // 后续修改原 map 不该影响冻结的快照
        let mut changed = initial.clone();
        changed.insert("gate|channel".to_string(), "堵着".to_string());

        assert_eq!(
            state.start_slots.get("gate|channel").map(String::as_str),
            Some("通了")
        );
    }
}
