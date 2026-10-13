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
