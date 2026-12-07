//! 任务池
//!
//! `spec/17-任务链与剧情推进.md` 的 Rust 实现。
//!
//! 负责：依赖图合法性、解锁判定、目标推进、完成/失败/时限。

use std::collections::{HashMap, HashSet};

use crate::conditions::{evaluate, ConditionContext};
use crate::state::WorldState;
use crate::worlddef::Condition;

/// 任务状态。终态不可逆。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestStatus {
    Locked,
    Active,
    Completed,
    Failed,
    Abandoned,
}

impl QuestStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            QuestStatus::Completed | QuestStatus::Failed | QuestStatus::Abandoned
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            QuestStatus::Locked => "LOCKED",
            QuestStatus::Active => "ACTIVE",
            QuestStatus::Completed => "COMPLETED",
            QuestStatus::Failed => "FAILED",
            QuestStatus::Abandoned => "ABANDONED",
        }
    }
}

/// 依赖方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequireKind {
    Completed,
    Started,
    Failed,
    NotStarted,
}

/// 任务依赖
#[derive(Clone, Debug)]
pub struct Requirement {
    pub quest_key: String,
    pub kind: RequireKind,
}

/// 任务目标
#[derive(Clone, Debug)]
pub struct Objective {
    pub objective_key: String,
    pub description: String,
    pub goal: Condition,
    /// false 表示可选目标，不影响完成
    pub required: bool,
}

/// 任务定义
#[derive(Clone, Debug)]
pub struct QuestDefinition {
    pub quest_key: String,
    pub title: String,
    pub requires: Vec<Requirement>,
    pub objectives: Vec<Objective>,
    /// 时限回合，`None` 表示无时限
    pub deadline_turn: Option<i64>,
    pub failure_conditions: Vec<Condition>,
    pub priority: i32,
}

/// 任务运行时状态
#[derive(Clone, Debug)]
pub struct QuestState {
    pub quest_key: String,
    pub status: QuestStatus,
    pub completed_objectives: HashSet<String>,
    pub started_turn: Option<i64>,
    pub finished_turn: Option<i64>,
    pub failed_reason: Option<String>,
}

impl QuestState {
    pub fn new(quest_key: &str) -> Self {
        Self {
            quest_key: quest_key.to_string(),
            status: QuestStatus::Locked,
            completed_objectives: HashSet::new(),
            started_turn: None,
            finished_turn: None,
            failed_reason: None,
        }
    }
}

/// 单分支同时可进行的任务上限
pub const MAX_ACTIVE_QUESTS: usize = 8;

/// 检测依赖图是否有环
///
/// 有环返回环上的任务 key 序列，无环返回 `None`。
pub fn detect_cycle(quests: &[QuestDefinition]) -> Option<Vec<String>> {
    let requires_of: HashMap<&str, Vec<&str>> = quests
        .iter()
        .map(|quest| {
            (
                quest.quest_key.as_str(),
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
        requires_of: &HashMap<&'a str, Vec<&'a str>>,
        visiting: &mut HashSet<&'a str>,
        visited: &mut HashSet<&'a str>,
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

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    let mut stack = Vec::new();

    for quest in quests {
        if let Some(found) = walk(
            quest.quest_key.as_str(),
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
pub fn find_dangling(quests: &[QuestDefinition]) -> Vec<(String, String)> {
    let known: HashSet<&str> = quests
        .iter()
        .map(|quest| quest.quest_key.as_str())
        .collect();
    let mut dangling = Vec::new();

    for quest in quests {
        for requirement in &quest.requires {
            if !known.contains(requirement.quest_key.as_str()) {
                dangling.push((quest.quest_key.clone(), requirement.quest_key.clone()));
            }
        }
    }

    dangling
}

/// 拓扑排序。有环时返回 `Err`。
pub fn topological_order(quests: &[QuestDefinition]) -> Result<Vec<String>, String> {
    if let Some(cycle) = detect_cycle(quests) {
        return Err(format!("任务链有环：{}", cycle.join(" → ")));
    }

    let quest_of: HashMap<&str, &QuestDefinition> = quests
        .iter()
        .map(|quest| (quest.quest_key.as_str(), quest))
        .collect();

    let mut order = Vec::new();
    let mut emitted = HashSet::new();

    fn emit(
        key: &str,
        quest_of: &HashMap<&str, &QuestDefinition>,
        order: &mut Vec<String>,
        emitted: &mut HashSet<String>,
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
        emit(
            quest.quest_key.as_str(),
            &quest_of,
            &mut order,
            &mut emitted,
        );
    }

    Ok(order)
}

/// 判断依赖是否满足
fn requirement_satisfied(requirement: &Requirement, states: &HashMap<String, QuestState>) -> bool {
    let status = states.get(&requirement.quest_key).map(|state| state.status);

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
pub fn is_unlockable(
    quest: &QuestDefinition,
    states: &HashMap<String, QuestState>,
    current_turn: i64,
) -> bool {
    if let Some(state) = states.get(&quest.quest_key) {
        if state.status != QuestStatus::Locked {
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

/// 批量求出本回合可激活的任务，按优先级降序
pub fn activate_available(
    quests: &[QuestDefinition],
    states: &HashMap<String, QuestState>,
    current_turn: i64,
    active_count: usize,
    limit: usize,
) -> Vec<String> {
    let remaining = limit.saturating_sub(active_count);
    if remaining == 0 {
        return Vec::new();
    }

    let mut unlockable: Vec<&QuestDefinition> = quests
        .iter()
        .filter(|quest| is_unlockable(quest, states, current_turn))
        .collect();

    unlockable.sort_by(|left, right| {
        if right.priority != left.priority {
            return right.priority.cmp(&left.priority);
        }
        left.quest_key.cmp(&right.quest_key)
    });

    unlockable
        .into_iter()
        .take(remaining)
        .map(|quest| quest.quest_key.clone())
        .collect()
}

/// 找出本回合新完成的目标
pub fn evaluate_objectives(
    quest: &QuestDefinition,
    state: &QuestState,
    world: &WorldState,
    context: &ConditionContext,
) -> Vec<Objective> {
    if state.status != QuestStatus::Active {
        return Vec::new();
    }

    quest
        .objectives
        .iter()
        .filter(|objective| {
            !state
                .completed_objectives
                .contains(&objective.objective_key)
        })
        .filter(|objective| evaluate(world, &objective.goal, context))
        .cloned()
        .collect()
}

/// 任务是否可完成：全部 required 目标都已完成
pub fn is_completable(quest: &QuestDefinition, state: &QuestState) -> bool {
    if state.status != QuestStatus::Active {
        return false;
    }

    quest
        .objectives
        .iter()
        .filter(|objective| objective.required)
        .all(|objective| {
            state
                .completed_objectives
                .contains(&objective.objective_key)
        })
}

/// 检查失败条件，返回第一个命中的原因
pub fn evaluate_failure(
    quest: &QuestDefinition,
    state: &QuestState,
    world: &WorldState,
    context: &ConditionContext,
) -> Option<String> {
    if state.status != QuestStatus::Active {
        return None;
    }

    for condition in &quest.failure_conditions {
        if evaluate(world, condition, context) {
            return Some(describe_failure(condition));
        }
    }

    None
}

/// 是否已过时限
pub fn is_deadline_reached(quest: &QuestDefinition, current_turn: i64) -> bool {
    match quest.deadline_turn {
        Some(deadline) => current_turn > deadline,
        None => false,
    }
}

/// 剩余回合数，无时限返回 `None`
pub fn remaining_turns(quest: &QuestDefinition, current_turn: i64) -> Option<i64> {
    quest
        .deadline_turn
        .map(|deadline| (deadline - current_turn).max(0))
}

/// 汇总一个分支的任务进度
#[derive(Clone, Copy, Debug, Default)]
pub struct QuestSummary {
    pub total: usize,
    pub active: usize,
    pub completed: usize,
    pub failed: usize,
}

/// 统计任务进度
pub fn summarize(quests: &[QuestDefinition], states: &HashMap<String, QuestState>) -> QuestSummary {
    let mut summary = QuestSummary {
        total: quests.len(),
        ..Default::default()
    };

    for quest in quests {
        let Some(state) = states.get(&quest.quest_key) else {
            continue;
        };
        match state.status {
            QuestStatus::Active => summary.active += 1,
            QuestStatus::Completed => summary.completed += 1,
            QuestStatus::Failed | QuestStatus::Abandoned => summary.failed += 1,
            _ => {}
        }
    }

    summary
}

fn describe_failure(condition: &Condition) -> String {
    match condition {
        Condition::At { .. } => "你离开了这里，来不及了。".to_string(),
        Condition::Slot { entity, .. } => format!("{} 的样子已经变了。", entity),
        Condition::Resource { resource, .. } => format!("{} 不够了。", resource),
        Condition::Revealed { .. } => "该发生的已经发生了。".to_string(),
        _ => "任务失败了。".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worlddef::Condition;

    fn quest(key: &str) -> QuestDefinition {
        quest_with_priority(key, 50)
    }

    fn quest_with_priority(key: &str, priority: i32) -> QuestDefinition {
        QuestDefinition {
            quest_key: key.to_string(),
            title: key.to_string(),
            requires: vec![],
            objectives: vec![],
            deadline_turn: None,
            failure_conditions: vec![],
            priority,
        }
    }

    fn quest_with_requires(key: &str, requires: &[&str]) -> QuestDefinition {
        QuestDefinition {
            requires: requires
                .iter()
                .map(|item| Requirement {
                    quest_key: item.to_string(),
                    kind: RequireKind::Completed,
                })
                .collect(),
            ..quest_with_priority(key, 50)
        }
    }

    #[test]
    fn detects_cycle() {
        let quests = vec![
            quest_with_requires("a", &["b"]),
            quest_with_requires("b", &["c"]),
            quest_with_requires("c", &["a"]),
        ];
        assert!(detect_cycle(&quests).is_some());
    }

    #[test]
    fn acyclic_returns_none() {
        let quests = vec![quest("x"), quest_with_requires("y", &["x"])];
        assert!(detect_cycle(&quests).is_none());
    }

    #[test]
    fn topological_order_respects_deps() {
        let quests = vec![quest("x"), quest_with_requires("y", &["x"])];
        let order = topological_order(&quests).expect("无环应成功");
        let pos_x = order.iter().position(|key| key == "x").unwrap();
        let pos_y = order.iter().position(|key| key == "y").unwrap();
        assert!(pos_x < pos_y);
    }

    #[test]
    fn topological_order_rejects_cycle() {
        let quests = vec![
            quest_with_requires("a", &["b"]),
            quest_with_requires("b", &["a"]),
        ];
        assert!(topological_order(&quests).is_err());
    }

    #[test]
    fn dangling_dependencies() {
        let quests = vec![quest_with_requires("p", &["ghost"])];
        let dangling = find_dangling(&quests);
        assert_eq!(dangling.len(), 1);
        assert_eq!(dangling[0].1, "ghost");
    }

    #[test]
    fn unlockable_when_no_requires() {
        let quests = [quest("q1")];
        let states = HashMap::new();
        assert!(is_unlockable(&quests[0], &states, 1));
    }

    #[test]
    fn locked_until_dependency_completed() {
        let quests = [quest("q1"), quest_with_requires("q2", &["q1"])];
        let mut states = HashMap::new();
        states.insert("q1".to_string(), QuestState::new("q1"));

        assert!(
            !is_unlockable(&quests[1], &states, 1),
            "前置未完成时不该解锁"
        );

        states.get_mut("q1").unwrap().status = QuestStatus::Completed;
        assert!(is_unlockable(&quests[1], &states, 1));
    }

    #[test]
    fn terminal_status_not_unlockable() {
        let quests = [quest("q1")];
        let mut states = HashMap::new();
        let mut state = QuestState::new("q1");
        state.status = QuestStatus::Completed;
        states.insert("q1".to_string(), state);

        assert!(!is_unlockable(&quests[0], &states, 1));
    }

    #[test]
    fn activate_respects_limit() {
        let quests = vec![quest_with_priority("a", 90), quest_with_priority("b", 10)];
        let states = HashMap::new();
        let unlocked = activate_available(&quests, &states, 1, 0, 1);
        assert_eq!(unlocked.len(), 1);
        assert_eq!(unlocked[0], "a", "优先级高的先激活");
    }

    #[test]
    fn activate_respects_active_cap() {
        let quests = vec![quest("a")];
        let states = HashMap::new();
        assert!(
            activate_available(&quests, &states, 1, MAX_ACTIVE_QUESTS, MAX_ACTIVE_QUESTS)
                .is_empty()
        );
    }

    #[test]
    fn completable_requires_all_required() {
        let mut definition = quest("q1");
        definition.objectives = vec![
            Objective {
                objective_key: "o1".to_string(),
                description: "第一步".to_string(),
                goal: Condition::At {
                    location: "yard".to_string(),
                },
                required: true,
            },
            Objective {
                objective_key: "o2".to_string(),
                description: "可选的".to_string(),
                goal: Condition::At {
                    location: "yard".to_string(),
                },
                required: false,
            },
        ];

        let mut state = QuestState::new("q1");
        state.status = QuestStatus::Active;
        state.completed_objectives.insert("o1".to_string());

        assert!(is_completable(&definition, &state), "可选目标未完成也能收");
    }

    #[test]
    fn not_completable_without_required() {
        let mut definition = quest("q1");
        definition.objectives = vec![Objective {
            objective_key: "o1".to_string(),
            description: "第一步".to_string(),
            goal: Condition::At {
                location: "yard".to_string(),
            },
            required: true,
        }];

        let mut state = QuestState::new("q1");
        state.status = QuestStatus::Active;

        assert!(!is_completable(&definition, &state));
    }

    #[test]
    fn deadline_detection() {
        let mut definition = quest("q1");
        definition.deadline_turn = Some(10);

        assert!(!is_deadline_reached(&definition, 10));
        assert!(is_deadline_reached(&definition, 11));
        assert_eq!(remaining_turns(&definition, 7), Some(3));
    }

    #[test]
    fn failure_condition_triggers() {
        let mut definition = quest("q1");
        definition.failure_conditions = vec![Condition::Slot {
            entity: "wheel".to_string(),
            slot: "status".to_string(),
            value: "毁坏".to_string(),
        }];

        let mut state = QuestState::new("q1");
        state.status = QuestStatus::Active;

        let mut world = WorldState::initial("xiaoman", "yard");
        world
            .slots
            .insert("wheel|status".to_string(), "毁坏".to_string());

        let context = ConditionContext::new("xiaoman", 1);
        assert!(evaluate_failure(&definition, &state, &world, &context).is_some());
    }

    #[test]
    fn summary_counts() {
        let quests = vec![quest("a"), quest("b"), quest("c")];
        let mut states = HashMap::new();

        let mut a = QuestState::new("a");
        a.status = QuestStatus::Active;
        let mut b = QuestState::new("b");
        b.status = QuestStatus::Completed;
        let mut c = QuestState::new("c");
        c.status = QuestStatus::Failed;

        states.insert("a".to_string(), a);
        states.insert("b".to_string(), b);
        states.insert("c".to_string(), c);

        let summary = summarize(&quests, &states);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.active, 1);
        assert_eq!(summary.completed, 1);
        assert_eq!(summary.failed, 1);
    }

    #[test]
    fn terminal_is_terminal() {
        assert!(QuestStatus::Completed.is_terminal());
        assert!(QuestStatus::Failed.is_terminal());
        assert!(QuestStatus::Abandoned.is_terminal());
        assert!(!QuestStatus::Active.is_terminal());
        assert!(!QuestStatus::Locked.is_terminal());
    }
}
