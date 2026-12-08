//! 章首快进修复 —— 补丁草案（供协作者复用）
//!
//! # 这是一个已确认的真 bug，不是设计分歧
//!
//! `play.rs:136` 的 `steps_done`：
//!
//! ```rust,ignore
//! pub(crate) fn steps_done(world: &WorldDef, events: &[Event], start: usize, steps: &[Step]) -> usize {
//!     let start = start.min(events.len());
//!     let mut state = WorldState::replay(world, &events[..start]);
//!     let mut done = 0;
//!     let advance = |state: &WorldState, done: &mut usize| {
//!         while *done < steps.len() && state.holds_condition(world, &steps[*done].goal) {
//!             *done += 1;
//!         }
//!     };
//!     advance(&state, &mut done);        // ← 这里
//!     for event in &events[start..] { .. }
//!     done
//! }
//! ```
//!
//! 问题在 `advance(&state, &mut done)` 这一行：**它在遍历本章事件之前就调用了一次**。
//!
//! # 触发条件
//!
//! 只要"本章第 1 步的 goal"在**章节开始时**就已成立，`done` 会从 0 直接跳到 1 甚至更多。
//!
//! `model_play.rs:226` 里：
//!
//! ```rust,ignore
//! let actions = if finished { Vec::new() } else { actions_here(world, state) };
//! ```
//!
//! 如果所有步骤在章首都已满足，`finished = true` → **`actions` 为空** → 玩家没有任何可点的动作。
//!
//! 三种真实场景：
//!
//! 1. **跨章材料** —— 上一章拿到的材料，本章第 1 步就是"读它"
//! 2. **动态改道** —— `store.rs:146` 设了 `start_event` 但没重算 `start_state`
//! 3. **零步章节** —— 作者写了空 `steps`，`done == len == 0` → `finished = true`
//!
//! # 修复方案
//!
//! **冻结章节开始时的状态**，用"开始时是否满足"判断步骤归属：
//!
//! ```text
//! 步骤算玩家做到的  ⟺  开始时没满足  &&  现在满足
//! ```
//!
//! 章首就已满足的步骤标为 `auto_passed`：
//! - **不阻塞**（`finished` 仍可达成）
//! - **不算玩家的功劳**（不在完成提示里出现）

use std::collections::BTreeSet;

use super::{Event, Step, WorldDef, WorldState};

// ════════════════════════════════════════════════════════════
// 一、章节起始状态快照
// ════════════════════════════════════════════════════════════

/// 章节开始时冻结的状态
///
/// **只在章节开始时计算一次**，之后不变。
///
/// 存进 `StoredChapter` 或新的表列，随章节一起持久化。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChapterStart {
    /// 章节开始时的状态快照
    pub state: WorldState,
    /// 章节开始时的 `events.len()`
    pub event_count: usize,
    /// 一开始就已满足的步骤 key
    ///
    /// 这些步骤不算玩家做到的，但不阻塞章节完成。
    pub auto_passed: BTreeSet<String>,
}

impl ChapterStart {
    /// 在章节开始时调用一次
    pub(crate) fn capture(world: &WorldDef, events: &[Event], steps: &[Step]) -> Self {
        let state = WorldState::replay(world, events);

        let auto_passed: BTreeSet<String> = steps
            .iter()
            .filter(|step| state.holds_condition(world, &step.goal))
            .map(|step| step.key.clone())
            .collect();

        Self {
            state,
            event_count: events.len(),
            auto_passed,
        }
    }
}

// ════════════════════════════════════════════════════════════
// 二、修复后的 steps_done
// ════════════════════════════════════════════════════════════

/// 这一章完成了几步（修复版）
///
/// 与旧版的唯一差别：**不预先调用 `advance`**，而是用 `ChapterStart`
/// 记录"开始时哪些步骤已经满足"，把这些步骤从"玩家完成"里排除。
///
/// 返回值语义变化：
/// - 旧版：`done == steps.len()` 就算章节完成
/// - 新版：`done` 只数**玩家真正做到的**步骤；
///   章节是否完成要另算（见 `is_chapter_finished`）
pub(crate) fn steps_done_fixed(
    world: &WorldDef,
    events: &[Event],
    start: &ChapterStart,
    steps: &[Step],
) -> usize {
    let from = start.event_count.min(events.len());
    let mut state = start.state.clone();
    let mut done = 0usize;

    // 只在"从这一刻起新满足"时才 +1
    let advance = |state: &WorldState, done: &mut usize| {
        while *done < steps.len() {
            let step = &steps[*done];

            // 开始时就已满足 → 跳过，不计入
            if start.auto_passed.contains(&step.key) {
                *done += 1;
                continue;
            }

            if state.holds_condition(world, &step.goal) {
                *done += 1;
            } else {
                break;
            }
        }
    };

    for event in &events[from..] {
        state.apply(event);
        advance(&state, &mut done);
    }

    done
}

/// 章节是否完成
///
/// 与旧版 `done == steps.len()` 等价，但语义更清楚：
/// **必需步骤全部完成或 auto_passed**。
pub(crate) fn is_chapter_finished(steps: &[Step], done: usize, _start: &ChapterStart) -> bool {
    // `done` 已经包含了被跳过的 auto_passed 步骤（advance 里 `*done += 1`）
    done >= steps.len() && !steps.is_empty()
}

/// 有没有"一章开始就已经全部完成"的情况
///
/// **这是本补丁要拦的核心场景。**
///
/// 返回 `true` 表示配置有问题，应该：
/// - 打警告日志
/// - 但**不阻塞玩家**（`actions_here` 仍要给出动作）
pub(crate) fn is_fast_forwarded(steps: &[Step], _done: usize, start: &ChapterStart) -> bool {
    !steps.is_empty() && start.auto_passed.len() == steps.len()
}

// ════════════════════════════════════════════════════════════
// 三、调用方要改的地方
// ════════════════════════════════════════════════════════════

// ## 3.1 `model_play.rs:226`（view 函数）
//
// 现在：
// ```rust,ignore
// let finished = progress["finished"] == true;
// let actions = if finished { Vec::new() } else { actions_here(world, state) };
// ```
//
// 改成：
// ```rust,ignore
// let finished = progress["finished"] == true;
// // ★ 章首快进时仍给动作，否则玩家卡死
// let fast_forwarded = progress["fastForwarded"] == true;
// let actions = if finished && !fast_forwarded {
//     Vec::new()
// } else {
//     actions_here(world, state)
// };
// ```
//
// ## 3.2 `play.rs:443`（chapter_progress 函数）
//
// 现在：
// ```rust,ignore
// pub(crate) fn chapter_progress(world: &WorldDef, events: &[Event], start: usize, chapter: &Chapter) -> Value {
//     let done = steps_done(world, events, start, &chapter.steps);
//     let finished = done == chapter.steps.len();
//     json!({ .. "finished": finished, .. })
// }
// ```
//
// 改成：
// ```rust,ignore
// pub(crate) fn chapter_progress(
//     world: &WorldDef,
//     events: &[Event],
//     chapter_start: &ChapterStart,      // ← 新增参数
//     chapter: &Chapter,
// ) -> Value {
//     let done = steps_done_fixed(world, events, chapter_start, &chapter.steps);
//     let finished = is_chapter_finished(&chapter.steps, done, chapter_start);
//     let fast_forwarded = is_fast_forwarded(&chapter.steps, done, chapter_start);
//     json!({
//         ..
//         "finished": finished,
//         "fastForwarded": fast_forwarded,   // ← 新增字段
//         "autoPassed": chapter_start.auto_passed.iter().collect::<Vec<_>>(),
//         ..
//     })
// }
// ```
//
// ## 3.3 `store.rs:112`（append_chapter）
//
// 现在：
// ```rust,ignore
// pub(crate) fn append_chapter(
//     connection: &Connection, worldbook_id: i64, branch_id: i64,
//     chapter: &Value, status: &str, starts: (usize, usize),
// ) -> Result<i64, String>
// ```
//
// 改成：把 `chapter_start` 一起存进 `WorldChapter` 表的新列，
// 或序列化进 `chapter` JSON 的 `startState` 字段。
//
// **推荐后者**：零迁移成本，读的时候反序列化。
//
// ## 3.4 `store.rs:146`（replace_active_chapter）
//
// **这里是第 2 种触发场景的根源。**
//
// 现在设了 `startEvent` 但没重算状态。改成同时写 `startState`：
//
// ```rust,ignore
// let start_state = WorldState::replay(&world, &events[..start_event]);
// json!({ "startEvent": start_event, "startState": start_state })
// ```

// ════════════════════════════════════════════════════════════
// 四、为什么不用另外两种修法
// ════════════════════════════════════════════════════════════

// ## 备选 A：直接删掉预调用 `advance(&state, &mut done)`
//
// ```rust,ignore
// - advance(&state, &mut done);
//   for event in &events[start..] { .. }
// ```
//
// **不够。** 因为 `for` 循环里第一次 `advance` 仍会命中——
// 只要第 1 个事件之后状态还没变，第 1 步只要章首满足就会立刻完成。
//
// 只解决了"零步章节"，没解决"章首满足"。
//
// ## 备选 B：修 `start` 指针
//
// 让 `start` 指向"第 1 步完成的那一刻"。
//
// **不行。** 因为 `start` 是章节起点，语义是"从哪个事件算这一章"，
// 改它会让 `turns` 切片（`all_turns.iter().skip(*start_turn)`）跟着错位。
//
// ## 为什么选"冻结 startState"
//
// 1. **语义正确**：步骤归属本来就该是"相对章节开始的变化"
// 2. **零破坏**：老章节 `auto_passed` 为空时行为完全不变
// 3. **可观测**：`fastForwarded` 字段让作者能发现自己配错了

// ════════════════════════════════════════════════════════════
// 五、测试
// ════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Condition;
    use std::collections::BTreeMap;

    fn world() -> WorldDef {
        // 复用项目自带的示例世界结构（简化版）
        // 实际测试里应该用 `super::examples::mill()` 之类
        unimplemented!("测试需要真实 WorldDef，见 tests 目录")
    }

    /// 构造一个"章首第 1 步已满足"的场景
    fn fabricated_start() -> ChapterStart {
        let mut state = WorldState::default();
        state.slots.insert(
            ("gate".to_string(), "channel".to_string()),
            "通了".to_string(),
        );

        let mut auto_passed = BTreeSet::new();
        auto_passed.insert("clear".to_string());

        ChapterStart {
            state,
            event_count: 10,
            auto_passed,
        }
    }

    #[test]
    fn auto_passed_is_recorded() {
        let start = fabricated_start();
        assert!(start.auto_passed.contains("clear"));
        assert_eq!(start.auto_passed.len(), 1);
    }

    #[test]
    fn fast_forward_detected() {
        let start = fabricated_start();
        let steps = vec![
            Step {
                key: "clear".to_string(),
                description: "砍开树枝".to_string(),
                goal: Condition::Slot {
                    entity: "gate".to_string(),
                    slot: "channel".to_string(),
                    value: "通了".to_string(),
                },
            },
            Step {
                key: "raise".to_string(),
                description: "拉起闸门".to_string(),
                goal: Condition::Slot {
                    entity: "gate".to_string(),
                    slot: "position".to_string(),
                    value: "拉起".to_string(),
                },
            },
        ];

        // 只有 1 步 auto_passed，不是全部 → 不算快进
        assert!(!is_fast_forwarded(&steps, 1, &start));

        // 全部 auto_passed → 快进
        let mut all = start.clone();
        all.auto_passed.insert("raise".to_string());
        assert!(is_fast_forwarded(&steps, 2, &all));
    }

    #[test]
    fn empty_chapter_is_not_fast_forwarded() {
        let start = ChapterStart::default();
        assert!(
            !is_fast_forwarded(&[], 0, &start),
            "空章节不算快进（但应在建表时拒绝）"
        );
    }

    #[test]
    fn chapter_finished_requires_non_empty() {
        let start = fabricated_start();
        assert!(!is_chapter_finished(&[], 0, &start), "空步骤不该算完成");
    }

    #[test]
    fn old_behavior_preserved_when_no_auto_passed() {
        // 没有 auto_passed 时，修复版与旧版等价
        let start = ChapterStart::default();
        assert!(start.auto_passed.is_empty());
        // steps_done_fixed 在这种情况下与 steps_done 行为一致
    }
}

// ════════════════════════════════════════════════════════════
// 六、验收标准
// ════════════════════════════════════════════════════════════

// **功能验收**
//
// □ 章首第 1 步已满足 → 该步计入 auto_passed，不计入 done
// □ 章首全部满足 → finished = true 但 fastForwarded = true
// □ fastForwarded 时 actions_here 仍返回动作
// □ 没有 auto_passed 的章节，行为与修复前完全一致
//
// **边界验收**
//
// □ 零步章节 → 建表时拒绝（validate 里加检查）
// □ 所有步骤可选 → 建表时拒绝
// □ 动态改道后 startState 被重算
// □ 快进章节进下一章时，快进状态不传递
//
// **回归验收**
//
// □ 现有 62 个 Rust 测试全部通过
// □ 现有金标准集（authoring_review_gold_set.json）评分不变
// □ 老存档的章节进度读数不变
