//! Explicit authoring for legacy tasks. Nothing here earns progress or migrates a world.
use std::collections::HashSet;

use serde_json::{json, Value};

use super::{
    state_machine::RuntimeActionResolverContext,
    story_continuation::{check_completed_task, validate_task_authoring},
};
use crate::models::{InteractiveEntitySummaryDto, TaskContractDiagnostic};

fn terminal(status: &str) -> bool {
    matches!(status, "COMPLETED" | "RESOLVED" | "FAILED")
}

pub(crate) fn ensure_repairable(task: &InteractiveEntitySummaryDto) -> Result<(), String> {
    if task.entity_type != "TASK" || !task.payload.is_object() {
        return Err("任务资料格式异常，不能覆盖".into());
    }
    if task.payload.get("progression").is_some() {
        return Err("此任务已有进度合同，不能用旧任务补玩法覆盖".into());
    }
    if !matches!(
        task.status.as_str(),
        "OPEN" | "ACTIVE" | "FOCUSED" | "IN_PROGRESS"
    ) {
        return Err("只允许为未终结且未锁定的旧任务补充玩法".into());
    }
    for key in [
        "objectiveEvidence",
        "completedObjectiveIds",
        "confirmedFindings",
        "chapterResolution",
        "evidence",
        "completionEvidence",
        "authorPlan",
    ] {
        if task.payload.get(key).is_some() {
            return Err("旧任务包含既有证据或作者计划，须保留原记录，不能覆盖".into());
        }
    }
    Ok(())
}

pub(crate) fn diagnose_tasks(
    entities: &[InteractiveEntitySummaryDto],
) -> Vec<TaskContractDiagnostic> {
    entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK")
        .map(|task| {
            let repair = ensure_repairable(task);
            let mut result = TaskContractDiagnostic {
                task_key: task.entity_key.clone(),
                name: task.name.clone(),
                status: task.status.clone(),
                summary: task.summary.clone(),
                contract_state: "INVALID".into(),
                repairable: repair.is_ok(),
                reason: repair.err(),
                completed: 0,
                total: 0,
            };
            let Some(progress) = task.payload.get("progression") else {
                result.contract_state = "LEGACY_UNMANAGED".into();
                if result.repairable {
                    result.reason = Some(
                        "旧任务尚未定义可执行目标；须由作者预览并补充玩法，不能直接视为完成".into(),
                    );
                }
                return result;
            };
            let Some(objectives) = progress["objectives"]
                .as_array()
                .filter(|items| !items.is_empty())
            else {
                result.reason = Some("任务目标格式无效，保留原资料等待检查".into());
                return result;
            };
            let Some(completed) = progress["completedObjectiveIds"].as_array() else {
                result.reason = Some("任务完成记录格式无效".into());
                return result;
            };
            let ids = objectives
                .iter()
                .filter_map(|item| item["id"].as_str())
                .collect::<HashSet<_>>();
            let done = completed
                .iter()
                .filter_map(Value::as_str)
                .collect::<HashSet<_>>();
            result.total = objectives.len();
            result.completed = done.len();
            if progress["version"].as_u64() != Some(1)
                || ids.len() != objectives.len()
                || ids.contains("")
                || done.len() != completed.len()
                || !done.is_subset(&ids)
                || objectives.iter().any(|item| {
                    !matches!(item["kind"].as_str(), Some("TALK" | "TRAVEL" | "INSPECT"))
                        || item["targetKey"]
                            .as_str()
                            .is_none_or(|key| key.trim().is_empty())
                })
            {
                result.reason = Some("任务合同或完成记录不一致，不能自动修复或跳过".into());
                return result;
            }
            if check_completed_task(task).is_ok() {
                result.contract_state = "MANAGED_COMPLETE".into();
                result.reason = None;
            } else if done.len() == ids.len() || terminal(&task.status) {
                result.reason = Some("任务状态与完成目标不一致，不能补写或抹除执行证据".into());
            } else {
                result.contract_state = "MANAGED_PENDING".into();
                result.reason = Some("请继续完成已有任务；不能覆盖其进度".into());
            }
            result
        })
        .collect()
}

pub(crate) fn continuation_blockers(entities: &[InteractiveEntitySummaryDto]) -> Vec<String> {
    diagnose_tasks(entities)
        .into_iter()
        .filter_map(|task| {
            if task.contract_state == "MANAGED_COMPLETE"
                || (task.contract_state == "LEGACY_UNMANAGED"
                    && matches!(task.status.as_str(), "COMPLETED" | "RESOLVED"))
            {
                return None;
            }
            Some(format!(
                "任务「{}」：{}",
                task.name,
                task.reason.unwrap_or_else(|| "尚未完成".into())
            ))
        })
        .collect()
}

/// Focus changes exist only in the validation copy until the author explicitly applies them.
pub(crate) fn author_context(
    context: &RuntimeActionResolverContext,
    task_key: &str,
) -> Result<RuntimeActionResolverContext, String> {
    let task = context
        .entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.entity_key == task_key)
        .ok_or("当前时间线不存在这个任务")?;
    ensure_repairable(task)?;
    let mut result = context.clone();
    result.current_task = task.name.clone();
    // Keep real event/focus relations: authoring must not bypass a different active gate.
    Ok(result)
}

pub(crate) fn validate_legacy_plan(
    context: &RuntimeActionResolverContext,
    task_key: &str,
    plan: &Value,
    node_id: i64,
) -> Result<(Value, Vec<crate::models::TaskAuthorStep>), String> {
    let fields = plan.as_object().ok_or("作者计划必须是对象")?;
    if fields.len() != 2 || !fields.contains_key("objectives") || !fields.contains_key("chapter") {
        return Err("作者计划只能包含 objectives 和 chapter，不能写状态或执行证据".into());
    }
    let context = author_context(context, task_key)?;
    let task = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == task_key)
        .unwrap();
    let response = json!({"title":task.name,"prose":"作者已补充此任务的后续玩法，尚未执行任何目标。",
        "summary":"作者补充任务玩法","objectives":plan["objectives"],"chapter":plan["chapter"]});
    let validated = validate_task_authoring(&context, node_id, &response, Some(task_key))?;
    Ok((
        validated.state_proposal["entities"][0]["payload"]["progression"].clone(),
        validated.action_steps,
    ))
}
