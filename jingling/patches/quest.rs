//! 任务链 —— 补丁草案（供协作者复用）
//!
//! # 为什么需要它
//!
//! 项目现在只有 `Chapter.steps`：
//!
//! ```text
//! 1–6 个步骤 / 严格线性 / 全章共用一个 finished 判定
//! ```
//!
//! 表达不了：
//!
//! - 「修好水轮」和「找到失踪的孩子」**同时进行**
//! - 「如果你先把灯点了，周伯才会告诉你真相」**依赖**
//! - 「这个任务有时限」**压力**
//! - 「这个任务可以放弃 / 会失败」**终态**
//!
//! # 与章节步骤的分工
//!
//! **不要让两者竞争。**
//!
//! ```text
//! 章内推进  →  Chapter.steps（保持现状）
//! 跨章目标  →  Quest（本补丁）
//! 支线      →  Quest
//! 主线      →  Chapter.steps
//! ```
//!
//! 这样最省迁移成本——现有章节完全不动，任务层作为**可选能力**叠加。
//!
//! # 接入点
//!
//! ```text
//! 新增  src-tauri/src/services/world_model/quest.rs
//! 修改  src-tauri/src/services/world_model/mod.rs
//!         · 加 `pub(crate) mod quest;`
//!         · `WorldDef` 加 `quests: Vec<QuestDef>`（默认空）
//!         · `Event` 加 `QuestStatusChanged` / `QuestObjectiveDone`
//!         · `WorldState` 加 `quests: BTreeMap<String, QuestState>`
//! 修改  src-tauri/src/commands/world_modeling/model_play.rs
//!         · `commit_turn` 末尾插入 `quest::tick`
//! ```

use std::collections::{BTreeMap, BTreeSet};

use super::{Condition, WorldState};

// ════════════════════════════════════════════════════════════
// 一、状态机
// ════════════════════════════════════════════════════════════

/// 任务状态。**终态不可逆。**
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuestStatus {
    Locked,
    Active,
    Completed,
    Failed,
    Abandoned,
}

impl QuestStatus {
    pub(crate) fn is_terminal(self) -> bool {
        matches!(
            self,
            QuestStatus::Completed | QuestStatus::Failed | QuestStatus::Abandoned
        )
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            QuestStatus::Locked => "LOCKED",
            QuestStatus::Active => "ACTIVE",
            QuestStatus::Completed => "COMPLETED",
            QuestStatus::Failed => "FAILED",
            QuestStatus::Abandoned => "ABANDONED",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "LOCKED" => Some(QuestStatus::Locked),
            "ACTIVE" => Some(QuestStatus::Active),
            "COMPLETED" => Some(QuestStatus::Completed),
            "FAILED" => Some(QuestStatus::Failed),
            "ABANDONED" => Some(QuestStatus::Abandoned),
            _ => None,
        }
    }

    /// 给玩家看的状态词
    pub(crate) fn label(self) -> &'static str {
        match self {
            QuestStatus::Locked => "未开始",
            QuestStatus::Active => "进行中",
            QuestStatus::Completed => "已完成",
            QuestStatus::Failed => "已失败",
            QuestStatus::Abandoned => "已放弃",
        }
    }
}

/// 依赖方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequireKind {
    Completed,
    Started,
    Failed,
    NotStarted,
}

/// 任务依赖
#[derive(Clone, Debug)]
pub(crate) struct Requirement {
    pub quest_key: String,
    pub kind: RequireKind,
}

/// 任务目标
#[derive(Clone, Debug)]
pub(crate) struct Objective {
    pub key: String,
    /// **必须可勾选**——玩家看了知道做了什么
    ///
    /// ✅ 「把水轮修好」
    /// ❌ 「了解水轮的原理」
    pub description: String,
    /// 完成条件。复用项目现有的 `Condition` 枚举。
    pub goal: Condition,
    /// false 表示可选目标，不影响完成
    pub required: bool,
}

/// 任务定义（作者写的）
#[derive(Clone, Debug)]
pub(crate) struct QuestDef {
    pub key: String,
    pub title: String,
    pub description: String,
    pub kind: QuestKind,
    pub requires: Vec<Requirement>,
    pub objectives: Vec<Objective>,
    /// 时限回合，`None` 表示无时限
    pub deadline_turn: Option<i64>,
    pub failure_conditions: Vec<Condition>,
    pub priority: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuestKind {
    Main,
    Side,
    Hidden,
}

impl QuestKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            QuestKind::Main => "MAIN",
            QuestKind::Side => "SIDE",
            QuestKind::Hidden => "HIDDEN",
        }
    }
}

/// 任务运行时状态
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct QuestState {
    pub status: Option<QuestStatus>,
    pub done_objectives: BTreeSet<String>,
    pub started_turn: Option<i64>,
    pub finished_turn: Option<i64>,
    pub failed_reason: Option<String>,
}

impl QuestState {
    pub(crate) fn status(&self) -> QuestStatus {
        self.status.unwrap_or(QuestStatus::Locked)
    }
}

/// 单分支同时可进行的任务上限
///
/// 超过会让任务日志失去焦点——玩家打开日志看到 20 个进行中，不知道该做哪个。
pub(crate) const MAX_ACTIVE_QUESTS: usize = 8;

/// 任务链深度上限
pub(crate) const MAX_CHAIN_DEPTH: usize = 20;

// ════════════════════════════════════════════════════════════
// 二、依赖图校验（建世界时跑）
// ════════════════════════════════════════════════════════════

/// 检测依赖图是否有环
///
/// 有环返回环上的任务 key 序列。
///
/// **有环 = 死锁**：A 需要 B，B 需要 C，C 需要 A，
/// 三个任务永远 `LOCKED`，玩家看不到任何东西。
pub(crate) fn detect_cycle(quests: &[QuestDef]) -> Option<Vec<String>> {
    let requires_of: BTreeMap<&str, Vec<&str>> = quests
        .iter()
        .map(|quest| {
            (
                quest.key.as_str(),
                quest
                    .requires
                    .iter()
                    .map(|requirement| requirement.quest_key.as_str())
                    .collect(),
            )
        })
        .collect();

    fn walk<'a>(
        key: &'a str,
        requires_of: &BTreeMap<&'a str, Vec<&'a str>>,
        visiting: &mut BTreeSet<&'a str>,
        visited: &mut BTreeSet<&'a str>,
        stack: &mut Vec<&'a str>,
    ) -> Option<Vec<String>> {
        if visiting.contains(key) {
            let start = stack.iter().position(|item| *item == key).unwrap_or(0);
            let mut cycle: Vec<String> =
                stack[start..].iter().map(|item| item.to_string()).collect();
            cycle.push(key.to_string());
            return Some(cycle);
        }
        if visited.contains(key) {
            return None;
        }

        visiting.insert(key);
        stack.push(key);

        if let Some(dependencies) = requires_of.get(key) {
            for dependency in dependencies {
                if let Some(found) = walk(dependency, requires_of, visiting, visited, stack) {
                    return Some(found);
                }
            }
        }

        stack.pop();
        visiting.remove(key);
        visited.insert(key);
        None
    }

    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut stack = Vec::new();

    for quest in quests {
        if let Some(found) = walk(
            quest.key.as_str(),
            &requires_of,
            &mut visiting,
            &mut visited,
            &mut stack,
        ) {
            return Some(found);
        }
    }

    None
}

/// 找出依赖了不存在任务的任务
pub(crate) fn find_dangling(quests: &[QuestDef]) -> Vec<(String, String)> {
    let known: BTreeSet<&str> = quests.iter().map(|quest| quest.key.as_str()).collect();
    let mut dangling = Vec::new();

    for quest in quests {
        for requirement in &quest.requires {
            if !known.contains(requirement.quest_key.as_str()) {
                dangling.push((quest.key.clone(), requirement.quest_key.clone()));
            }
        }
    }

    dangling
}

/// 找出永远不会开始的任务（无前置但也没被授予）
///
/// 这是**作者配置错误**的常见形态：写了任务但忘了挂触发点。
pub(crate) fn find_orphans(quests: &[QuestDef], granted: &BTreeSet<String>) -> Vec<String> {
    quests
        .iter()
        .filter(|quest| quest.requires.is_empty())
        .filter(|quest| !granted.contains(&quest.key))
        .map(|quest| quest.key.clone())
        .collect()
}

/// 拓扑排序。有环时返回 `Err`。
pub(crate) fn topological_order(quests: &[QuestDef]) -> Result<Vec<String>, String> {
    if let Some(cycle) = detect_cycle(quests) {
        return Err(format!("任务链有环：{}", cycle.join(" → ")));
    }

    let quest_of: BTreeMap<&str, &QuestDef> = quests
        .iter()
        .map(|quest| (quest.key.as_str(), quest))
        .collect();

    let mut order = Vec::new();
    let mut emitted = BTreeSet::new();

    fn emit(
        key: &str,
        quest_of: &BTreeMap<&str, &QuestDef>,
        order: &mut Vec<String>,
        emitted: &mut BTreeSet<String>,
    ) {
        if emitted.contains(key) {
            return;
        }
        let Some(quest) = quest_of.get(key) else {
            return;
        };
        for requirement in &quest.requires {
            emit(&requirement.quest_key, quest_of, order, emitted);
        }
        emitted.insert(key.to_string());
        order.push(key.to_string());
    }

    for quest in quests {
        emit(quest.key.as_str(), &quest_of, &mut order, &mut emitted);
    }

    Ok(order)
}

// ════════════════════════════════════════════════════════════
// 三、运行时推进
// ════════════════════════════════════════════════════════════

fn requirement_satisfied(requirement: &Requirement, states: &BTreeMap<String, QuestState>) -> bool {
    let status = states.get(&requirement.quest_key).map(QuestState::status);

    match requirement.kind {
        RequireKind::Completed => status == Some(QuestStatus::Completed),
        RequireKind::Started => matches!(
            status,
            Some(QuestStatus::Active) | Some(QuestStatus::Completed) | Some(QuestStatus::Failed)
        ),
        RequireKind::Failed => status == Some(QuestStatus::Failed),
        RequireKind::NotStarted => matches!(status, None | Some(QuestStatus::Locked)),
    }
}

/// 判断一个 LOCKED 任务此刻是否可以激活
pub(crate) fn is_unlockable(
    quest: &QuestDef,
    states: &BTreeMap<String, QuestState>,
    current_turn: i64,
) -> bool {
    if let Some(state) = states.get(&quest.key) {
        if state.status() != QuestStatus::Locked {
            return false;
        }
    }

    if let Some(deadline) = quest.deadline_turn {
        if current_turn > deadline {
            return false;
        }
    }

    quest
        .requires
        .iter()
        .all(|requirement| requirement_satisfied(requirement, states))
}

/// 批量求出本回合可激活的任务
pub(crate) fn activate_available(
    quests: &[QuestDef],
    states: &BTreeMap<String, QuestState>,
    current_turn: i64,
    active_count: usize,
) -> Vec<String> {
    let remaining = MAX_ACTIVE_QUESTS.saturating_sub(active_count);
    if remaining == 0 {
        return Vec::new();
    }

    let mut unlockable: Vec<&QuestDef> = quests
        .iter()
        .filter(|quest| is_unlockable(quest, states, current_turn))
        .collect();

    unlockable.sort_by(|left, right| {
        if right.priority != left.priority {
            return right.priority.cmp(&left.priority);
        }
        left.key.cmp(&right.key)
    });

    unlockable
        .into_iter()
        .take(remaining)
        .map(|quest| quest.key.clone())
        .collect()
}

/// 找出本回合新完成的目标
pub(crate) fn evaluate_objectives(
    quest: &QuestDef,
    state: &QuestState,
    world_state: &WorldState,
    world: &super::WorldDef,
) -> Vec<Objective> {
    if state.status() != QuestStatus::Active {
        return Vec::new();
    }

    quest
        .objectives
        .iter()
        .filter(|objective| !state.done_objectives.contains(&objective.key))
        .filter(|objective| world_state.holds_condition(world, &objective.goal))
        .cloned()
        .collect()
}

/// 任务是否可完成
///
/// **可选目标不影响完成**，但完成后可给额外提示。
pub(crate) fn is_completable(quest: &QuestDef, state: &QuestState) -> bool {
    if state.status() != QuestStatus::Active {
        return false;
    }

    quest
        .objectives
        .iter()
        .filter(|objective| objective.required)
        .all(|objective| state.done_objectives.contains(&objective.key))
}

/// 检查失败条件
pub(crate) fn evaluate_failure(
    quest: &QuestDef,
    state: &QuestState,
    world_state: &WorldState,
    world: &super::WorldDef,
) -> Option<String> {
    if state.status() != QuestStatus::Active {
        return None;
    }

    for condition in &quest.failure_conditions {
        if world_state.holds_condition(world, condition) {
            return Some(describe_failure(condition));
        }
    }

    None
}

/// 把失败条件翻译成**具体**的一句话
///
/// ✅ "水轮彻底坏了，赶不上今天的麦子。"
/// ❌ "任务失败。"
fn describe_failure(condition: &Condition) -> String {
    match condition {
        Condition::At { .. } => "你离开了这里，来不及了。".to_string(),
        Condition::Slot { entity, .. } => format!("{} 的样子已经变了。", entity),
        Condition::Resource { resource, .. } => format!("{} 不够了。", resource),
        Condition::Revealed { .. } => "该发生的已经发生了。".to_string(),
        _ => "任务失败了。".to_string(),
    }
}

/// 是否已过时限
pub(crate) fn is_deadline_reached(quest: &QuestDef, current_turn: i64) -> bool {
    quest
        .deadline_turn
        .map(|deadline| current_turn > deadline)
        .unwrap_or(false)
}

/// 剩余回合数
pub(crate) fn remaining_turns(quest: &QuestDef, current_turn: i64) -> Option<i64> {
    quest
        .deadline_turn
        .map(|deadline| (deadline - current_turn).max(0))
}

// ════════════════════════════════════════════════════════════
// 四、单回合推进（写进 commit_turn）
// ════════════════════════════════════════════════════════════

/// 一次任务推进的结果
#[derive(Clone, Debug, Default)]
pub(crate) struct QuestTick {
    pub activated: Vec<String>,
    pub objectives_done: Vec<(String, String)>,
    pub completed: Vec<String>,
    pub failed: Vec<(String, String)>,
    /// 给 `result_lines` 用的提示
    pub lines: Vec<String>,
}

/// 推进所有任务
///
/// 顺序很关键：
/// ```text
/// ① 失败条件  ← 优先，失败就不推进目标
/// ② 时限
/// ③ 目标推进
/// ④ 完成判定
/// ⑤ 解锁后继
/// ```
pub(crate) fn tick(
    quests: &[QuestDef],
    states: &mut BTreeMap<String, QuestState>,
    world_state: &WorldState,
    world: &super::WorldDef,
    current_turn: i64,
) -> QuestTick {
    let mut result = QuestTick::default();

    // ① 解锁
    let active_count = states
        .values()
        .filter(|state| state.status() == QuestStatus::Active)
        .count();

    for key in activate_available(quests, states, current_turn, active_count) {
        let entry = states.entry(key.clone()).or_default();
        entry.status = Some(QuestStatus::Active);
        entry.started_turn = Some(current_turn);
        result.activated.push(key);
    }

    // ② 逐个推进
    for quest in quests {
        let state = states.entry(quest.key.clone()).or_default();
        if state.status() != QuestStatus::Active {
            continue;
        }

        // 失败优先
        if let Some(reason) = evaluate_failure(quest, state, world_state, world) {
            state.status = Some(QuestStatus::Failed);
            state.finished_turn = Some(current_turn);
            state.failed_reason = Some(reason.clone());
            result.failed.push((quest.key.clone(), reason.clone()));
            result.lines.push(format!("「{}」{}", quest.title, reason));
            continue;
        }

        if is_deadline_reached(quest, current_turn) {
            let reason = "时间到了。".to_string();
            state.status = Some(QuestStatus::Failed);
            state.finished_turn = Some(current_turn);
            state.failed_reason = Some(reason.clone());
            result.failed.push((quest.key.clone(), reason.clone()));
            result.lines.push(format!("「{}」{}", quest.title, reason));
            continue;
        }

        // 目标
        let newly_done = evaluate_objectives(quest, state, world_state, world);
        for objective in &newly_done {
            state.done_objectives.insert(objective.key.clone());
            result
                .objectives_done
                .push((quest.key.clone(), objective.key.clone()));
            result
                .lines
                .push(format!("「{}」{}", quest.title, objective.description));
        }

        if !newly_done.is_empty() && is_completable(quest, state) {
            state.status = Some(QuestStatus::Completed);
            state.finished_turn = Some(current_turn);
            result.completed.push(quest.key.clone());
            result.lines.push(format!("「{}」已经了结。", quest.title));
        }
    }

    result
}

// ════════════════════════════════════════════════════════════
// 五、任务日志（给 UI）
// ════════════════════════════════════════════════════════════

/// 任务日志条目
pub(crate) fn render_log(
    quests: &[QuestDef],
    states: &BTreeMap<String, QuestState>,
) -> Vec<serde_json::Value> {
    use serde_json::json;

    quests
        .iter()
        .filter_map(|quest| {
            let state = states.get(&quest.key)?;
            let status = state.status();
            if status == QuestStatus::Locked {
                return None;
            }

            Some(json!({
                "key": quest.key,
                "title": quest.title,
                "kind": quest.kind.as_str(),
                "status": status.as_str(),
                "statusLabel": status.label(),
                "objectives": quest.objectives.iter().map(|objective| json!({
                    "key": objective.key,
                    "description": objective.description,
                    "done": state.done_objectives.contains(&objective.key),
                    "required": objective.required,
                })).collect::<Vec<_>>(),
                "failedReason": state.failed_reason,
            }))
        })
        .collect()
}

// ════════════════════════════════════════════════════════════
// 六、六个禁止事项
// ════════════════════════════════════════════════════════════

// ❌ 1. 用章节步骤代替任务
//    想表达"两个任务并行" → 塞进一个章节的 steps
//    → steps 是线性的，塞进去会强制顺序
//
// ❌ 2. 任务状态可逆
//    quest.status = Active;  // 从 FAILED 改回
//    → 失败就是失败。要重试就建新任务。
//
// ❌ 3. 依赖图有环
//    A requires B / B requires C / C requires A
//    → 三个任务永远 LOCKED，玩家看不到任何东西
//
// ❌ 4. 无时限却说有时限
//    {"description": "三天内必须完成", "deadlineTurn": null}
//    → 描述与机制不一致
//
// ❌ 5. 任务失败后不告知
//    fail_quest(...);  // 没有 result 行
//    → 玩家不知道发生了什么
//
// ❌ 6. 无限任务生成
//    while player_wants_more { generate_new_quest()?; }
//    → 项目定位是"有限任务链"，无限生成会超出验证范围

// ════════════════════════════════════════════════════════════
// 七、测试
// ════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    fn quest(key: &str) -> QuestDef {
        QuestDef {
            key: key.to_string(),
            title: key.to_string(),
            description: String::new(),
            kind: QuestKind::Main,
            requires: Vec::new(),
            objectives: Vec::new(),
            deadline_turn: None,
            failure_conditions: Vec::new(),
            priority: 50,
        }
    }

    fn quest_with(key: &str, requires: &[&str]) -> QuestDef {
        QuestDef {
            requires: requires
                .iter()
                .map(|item| Requirement {
                    quest_key: item.to_string(),
                    kind: RequireKind::Completed,
                })
                .collect(),
            ..quest(key)
        }
    }

    #[test]
    fn detects_cycle() {
        let quests = [
            quest_with("a", &["b"]),
            quest_with("b", &["c"]),
            quest_with("c", &["a"]),
        ];
        let cycle = detect_cycle(&quests).expect("应检出环");
        assert!(cycle.len() >= 3);
    }

    #[test]
    fn acyclic_returns_none() {
        let quests = [quest("x"), quest_with("y", &["x"])];
        assert!(detect_cycle(&quests).is_none());
    }

    #[test]
    fn topological_order_respects_deps() {
        let quests = [quest("x"), quest_with("y", &["x"])];
        let order = topological_order(&quests).expect("无环");
        let pos_x = order.iter().position(|key| key == "x").unwrap();
        let pos_y = order.iter().position(|key| key == "y").unwrap();
        assert!(pos_x < pos_y);
    }

    #[test]
    fn topological_order_rejects_cycle() {
        let quests = [quest_with("a", &["b"]), quest_with("b", &["a"])];
        assert!(topological_order(&quests).is_err());
    }

    #[test]
    fn dangling_dependencies() {
        let quests = [quest_with("p", &["ghost"])];
        let dangling = find_dangling(&quests);
        assert_eq!(dangling.len(), 1);
        assert_eq!(dangling[0].1, "ghost");
    }

    #[test]
    fn orphans_detected() {
        let quests = [quest("orphan"), quest_with("child", &["orphan"])];
        let granted = BTreeSet::new();
        let orphans = find_orphans(&quests, &granted);
        assert_eq!(orphans, vec!["orphan"]);
    }

    #[test]
    fn terminal_is_terminal() {
        assert!(QuestStatus::Completed.is_terminal());
        assert!(QuestStatus::Failed.is_terminal());
        assert!(QuestStatus::Abandoned.is_terminal());
        assert!(!QuestStatus::Active.is_terminal());
        assert!(!QuestStatus::Locked.is_terminal());
    }

    #[test]
    fn status_roundtrip() {
        for status in [
            QuestStatus::Locked,
            QuestStatus::Active,
            QuestStatus::Completed,
            QuestStatus::Failed,
            QuestStatus::Abandoned,
        ] {
            assert_eq!(QuestStatus::parse(status.as_str()), Some(status));
            assert!(!status.label().is_empty());
        }
    }

    #[test]
    fn locked_until_dependency_completed() {
        let quests = [quest("q1"), quest_with("q2", &["q1"])];
        let mut states = BTreeMap::new();
        states.insert("q1".to_string(), QuestState::default());

        assert!(!is_unlockable(&quests[1], &states, 1));

        states.get_mut("q1").unwrap().status = Some(QuestStatus::Completed);
        assert!(is_unlockable(&quests[1], &states, 1));
    }

    #[test]
    fn activate_respects_priority() {
        let mut high = quest("high");
        high.priority = 90;
        let mut low = quest("low");
        low.priority = 10;

        let quests = [high, low];
        let states = BTreeMap::new();
        let activated = activate_available(&quests, &states, 1, MAX_ACTIVE_QUESTS - 1);
        assert_eq!(activated.len(), 1);
        assert_eq!(activated[0], "high");
    }

    #[test]
    fn activate_respects_cap() {
        let quests = [quest("q")];
        let states = BTreeMap::new();
        assert!(activate_available(&quests, &states, 1, MAX_ACTIVE_QUESTS).is_empty());
    }

    #[test]
    fn completable_ignores_optional() {
        let mut definition = quest("q");
        definition.objectives = vec![
            Objective {
                key: "o1".to_string(),
                description: "必做".to_string(),
                goal: Condition::At {
                    location: "yard".to_string(),
                },
                required: true,
            },
            Objective {
                key: "o2".to_string(),
                description: "可选".to_string(),
                goal: Condition::At {
                    location: "yard".to_string(),
                },
                required: false,
            },
        ];

        let state = QuestState {
            status: Some(QuestStatus::Active),
            done_objectives: ["o1".to_string()].into_iter().collect(),
            ..Default::default()
        };

        assert!(is_completable(&definition, &state));
    }

    #[test]
    fn not_completable_without_required() {
        let mut definition = quest("q");
        definition.objectives = vec![Objective {
            key: "o1".to_string(),
            description: "必做".to_string(),
            goal: Condition::At {
                location: "yard".to_string(),
            },
            required: true,
        }];

        let state = QuestState {
            status: Some(QuestStatus::Active),
            ..Default::default()
        };

        assert!(!is_completable(&definition, &state));
    }

    #[test]
    fn deadline_boundary() {
        let mut definition = quest("q");
        definition.deadline_turn = Some(10);

        assert!(!is_deadline_reached(&definition, 10), "第 10 回合还没超");
        assert!(is_deadline_reached(&definition, 11));
        assert_eq!(remaining_turns(&definition, 7), Some(3));
    }

    #[test]
    fn failure_message_is_concrete() {
        let message = describe_failure(&Condition::Resource {
            resource: "oil".to_string(),
            at_least: 1,
        });
        assert!(message.contains("oil"));
        assert!(!message.contains("任务失败"), "不该是空泛的失败提示");
    }
}
