//! Initial discoveries are authored by a saved world version, not by a
//! narrative node. Keep that author distinct from the later observation node.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::services::{
    state_machine::{RuntimeActionResolverContext, RuntimeResolvedAction},
    story_progression::{
        authored_chapter, authored_finding, authored_tool_action, pending_story_finding,
    },
};

#[derive(Clone, Debug)]
pub(super) struct InitialStoryAuthor {
    worldbook_id: i64,
    version_id: i64,
    raw_definition: String,
    task_key: String,
    objective_id: String,
    receipt: Value,
}

impl InitialStoryAuthor {
    pub(super) fn receipt_for(&self, task_key: &str, objective_id: &str) -> Result<Value, String> {
        if self.task_key != task_key || self.objective_id != objective_id {
            return Err("初始调查作者来源与本轮目标不一致，本轮未保存".into());
        }
        Ok(self.receipt.clone())
    }

    pub(super) fn validate_baseline(&self, connection: &Connection) -> Result<(), String> {
        if read_definition(connection, self.worldbook_id, self.version_id)? != self.raw_definition {
            return Err("初始调查作者资料已变化，请重新选择行动".into());
        }
        Ok(())
    }
}

fn read_definition(
    connection: &Connection,
    worldbook_id: i64,
    version_id: i64,
) -> Result<String, String> {
    connection
        .query_row(
            "SELECT rawDefinition FROM WorldbookVersion WHERE id = ?1 AND worldbookId = ?2",
            params![version_id, worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取初始调查作者版本失败：{error}"))?
        .ok_or_else(|| "初始调查缺少本世界的有效作者版本，本轮未保存".into())
}

pub(super) fn load_initial_story_author(
    connection: &Connection,
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    current_version_id: Option<i64>,
) -> Result<Option<InitialStoryAuthor>, String> {
    let Some(finding) = pending_story_finding(context, selected_action) else {
        return Ok(None);
    };
    let task = context
        .entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.entity_key == finding.task_key)
        .ok_or("初始调查缺少任务")?;
    if task.payload["source"] != "WORLD_TEMPLATE" {
        return Ok(None);
    }
    let version_id = task.payload["worldbookVersionId"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or("初始调查缺少作者版本")?;
    if current_version_id != Some(version_id) || task.payload.get("sourceNodeId").is_some() {
        return Err("初始调查作者版本与当前世界状态不一致，本轮未保存".into());
    }
    let raw_definition = read_definition(connection, task.worldbook_id, version_id)?;
    let definition: Value =
        serde_json::from_str(&raw_definition).map_err(|_| "初始调查作者资料无效")?;
    let mut next = definition.get("initialQuest");
    let mut matched = None;
    let mut count = 0;
    let mut ordered_quests = Vec::new();
    while let Some(quest) = next.filter(|quest| !quest.is_null()) {
        count += 1;
        if count > 12 {
            return Err("初始任务作者链超出范围".into());
        }
        if quest["name"].as_str().map(str::trim) == Some(task.name.trim()) {
            if matched.is_some() {
                return Err("初始任务作者名称有歧义".into());
            }
            matched = Some(quest);
        }
        ordered_quests.push(quest);
        next = quest.get("nextQuest");
    }
    let quest = matched.ok_or("初始调查任务不属于所记录的作者版本")?;
    let candidates = quest["objectives"]
        .as_array()
        .ok_or("初始调查作者目标无效")?
        .iter()
        .filter(|objective| {
            objective["id"].as_str().map(str::trim) == Some(finding.objective_id.as_str())
        })
        .collect::<Vec<_>>();
    if candidates.len() != 1 {
        return Err("初始调查缺少唯一作者目标".into());
    }
    let objective = candidates[0];
    let location = context
        .entities
        .iter()
        .find(|entity| {
            entity.entity_type == "LOCATION" && entity.entity_key == finding.location_key
        })
        .ok_or("初始调查缺少作者地点")?;
    let stored = task.payload["progression"]["objectives"]
        .as_array()
        .ok_or("初始调查目标无效")?
        .iter()
        .find(|objective| objective["id"] == finding.objective_id)
        .ok_or("初始调查目标不存在")?;
    if objective["kind"]
        .as_str()
        .map(|kind| kind.trim().to_uppercase())
        .as_deref()
        != Some("INSPECT")
        || objective["targetName"].as_str().map(str::trim) != Some(location.name.trim())
        || authored_chapter(&quest["chapter"])?
            != authored_chapter(&task.payload["progression"]["chapter"])?
        || authored_finding(&objective["authoredFinding"])?
            != authored_finding(&stored["authoredFinding"])?
        || objective
            .get("toolAction")
            .map(authored_tool_action)
            .transpose()?
            != stored
                .get("toolAction")
                .map(authored_tool_action)
                .transpose()?
    {
        return Err("初始调查结果与已保存的世界作者资料不一致，本轮未保存".into());
    }
    validate_prior_initial_author(context, task, &ordered_quests, version_id)?;
    Ok(Some(InitialStoryAuthor {
        worldbook_id: task.worldbook_id,
        version_id,
        raw_definition,
        task_key: finding.task_key.clone(),
        objective_id: finding.objective_id.clone(),
        receipt: json!({"source":"WORLD_TEMPLATE","worldbookId":task.worldbook_id,
            "worldbookVersionId":version_id,"taskKey":finding.task_key,
            "objectiveId":finding.objective_id,"locationKey":finding.location_key,"findingId":finding.id}),
    }))
}

/// A derived proof is not part of the author's chapter. Check it separately
/// against the pinned original chain and the actual completed branch records;
/// keep the existing full chapter equality and WORLD_TEMPLATE receipt intact.
fn validate_prior_initial_author(
    context: &RuntimeActionResolverContext,
    task: &crate::models::InteractiveEntitySummaryDto,
    quests: &[&Value],
    version_id: i64,
) -> Result<(), String> {
    let payload = crate::services::story_answers::prepare_initial_answer_payload(context, task)?;
    let Some(proof) = payload["progression"].get("answerPriorEvidence") else {
        return Ok(());
    };
    if proof["scope"]["worldbookId"] != task.worldbook_id {
        return Err("初始累计材料来自其它世界".into());
    }
    let current = quests
        .iter()
        .position(|quest| quest["name"].as_str().map(str::trim) == Some(task.name.trim()))
        .ok_or("初始累计解答缺少当前作者任务")?;
    let mut predecessors = Vec::new();
    for quest in quests.iter().take(current) {
        let matches = context
            .entities
            .iter()
            .filter(|entity| {
                entity.entity_type == "TASK"
                    && entity.worldbook_id == task.worldbook_id
                    && entity.branch_id == task.branch_id
                    && Some(entity.name.trim()) == quest["name"].as_str().map(str::trim)
            })
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err("初始累计解答缺少唯一的前序作者任务".into());
        }
        let previous = matches[0];
        if previous.status != "COMPLETED"
            || previous.payload["source"] != "WORLD_TEMPLATE"
            || previous.payload["worldbookVersionId"] != version_id
        {
            return Err("初始累计材料的前序作者任务尚未完成或版本不一致".into());
        }
        predecessors.push((previous, *quest));
    }
    for (index, (previous, _)) in predecessors.iter().enumerate() {
        let next = predecessors
            .get(index + 1)
            .map(|(entity, _)| *entity)
            .unwrap_or(task);
        if previous.payload["progression"]["nextTaskKey"] != next.entity_key {
            return Err("初始累计解答的任务先后与固定作者链不一致".into());
        }
    }
    for frozen in proof["tasks"].as_array().ok_or("初始累计材料证明无效")? {
        let (previous, quest) = predecessors
            .iter()
            .find(|(entity, _)| frozen["entityKey"] == entity.entity_key)
            .ok_or("初始累计材料不属于当前章节之前的作者任务")?;
        if authored_chapter(&quest["chapter"])?
            != authored_chapter(&previous.payload["progression"]["chapter"])?
        {
            return Err("初始累计材料的前章定义已改变".into());
        }
        for stored in frozen["payload"]["progression"]["objectives"]
            .as_array()
            .ok_or("初始累计材料缺少原目标")?
        {
            let authored = quest["objectives"]
                .as_array()
                .ok_or("初始累计材料缺少作者目标")?
                .iter()
                .filter(|objective| {
                    objective["id"].as_str().map(str::trim) == stored["id"].as_str()
                })
                .collect::<Vec<_>>();
            let location = context
                .entities
                .iter()
                .find(|entity| {
                    entity.entity_type == "LOCATION"
                        && entity.worldbook_id == task.worldbook_id
                        && entity.branch_id == task.branch_id
                        && stored["targetKey"] == entity.entity_key
                })
                .ok_or("初始累计材料地点不存在")?;
            if authored.len() != 1
                || authored[0]["kind"]
                    .as_str()
                    .map(|kind| kind.trim().to_uppercase())
                    .as_deref()
                    != Some("INSPECT")
                || authored[0]["targetName"].as_str().map(str::trim) != Some(location.name.trim())
                || authored_finding(&authored[0]["authoredFinding"])?
                    != authored_finding(&stored["authoredFinding"])?
                || authored[0]
                    .get("toolAction")
                    .map(authored_tool_action)
                    .transpose()?
                    != stored
                        .get("toolAction")
                        .map(authored_tool_action)
                        .transpose()?
            {
                return Err("初始累计调查材料与固定作者原稿不一致".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "initial_story_source_tests.rs"]
mod tests;
