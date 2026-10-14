//! Read-only navigation from committed public task evidence to its source.
//! Never query an ancestor branch's live prose or expose an NPC memory package.
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use tauri::State;

use crate::{
    app_state::AppState,
    models::{TaskObjectiveSourceDto, TaskObjectiveSourceKind},
    services::story_progression::{
        authored_tool_action, npc_reply_matches_evidence, npc_reply_text_is_complete,
    },
};

#[tauri::command]
pub fn get_task_objective_source(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
    task_key: String,
    objective_id: String,
) -> Result<TaskObjectiveSourceDto, String> {
    let paths = state.current_paths()?;
    let mut connection =
        Connection::open_with_flags(paths.database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "只读打开剧情来源失败")?;
    let transaction = connection
        .transaction()
        .map_err(|_| "读取剧情来源快照失败")?;
    // The read transaction keeps the task, source and frozen evidence coherent.
    load_task_objective_source(
        &transaction,
        worldbook_id,
        branch_id,
        &task_key,
        &objective_id,
    )
}

struct Evidence {
    kind: String,
    target_key: String,
    source_node_id: i64,
    text: String,
    objective: Value,
    record: Value,
}

fn public_payload(status: &str, payload: &Value) -> bool {
    !matches!(
        status.trim().to_ascii_uppercase().as_str(),
        "HIDDEN" | "SECRET"
    ) && payload["isVisible"] != false
        && !payload["visibility"].as_str().is_some_and(|value| {
            matches!(
                value.trim().to_ascii_uppercase().as_str(),
                "HIDDEN" | "SECRET"
            )
        })
}

fn validate_evidence(payload: &Value, objective_id: &str) -> Result<Evidence, String> {
    let progression = &payload["progression"];
    if progression["version"].as_u64() != Some(1)
        || !progression["completedObjectiveIds"]
            .as_array()
            .is_some_and(|ids| {
                ids.iter()
                    .filter(|id| id.as_str() == Some(objective_id))
                    .count()
                    == 1
            })
    {
        return Err("该目标尚未完成或没有可核对的完成记录".into());
    }
    let objectives = progression["objectives"]
        .as_array()
        .ok_or("任务目标记录无效")?;
    let mut matching = objectives
        .iter()
        .filter(|item| item["id"].as_str() == Some(objective_id));
    let objective = matching.next().ok_or("该目标不属于当前任务")?;
    if matching.next().is_some() {
        return Err("任务目标标识不唯一".into());
    }
    let record = &progression["objectiveEvidence"][objective_id];
    let kind = objective["kind"].as_str().ok_or("任务目标类型无效")?;
    let target = objective["targetKey"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("任务目标缺少对象")?;
    if !matches!(kind, "TALK" | "INSPECT")
        || record["objectiveId"].as_str() != Some(objective_id)
        || record["kind"].as_str() != Some(kind)
        || record["targetKey"].as_str() != Some(target)
    {
        return Err("目标与已保存的来源证据不匹配".into());
    }
    let source = &record["evidence"];
    if (kind == "TALK" && (source["source"] != "NPC_REPLY" || source["claimScope"] != "NPC_SAID"))
        || (kind == "INSPECT"
            && (source["source"] != "ACTION"
                || !source["actionId"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())))
    {
        return Err("目标来源不属于已完成的交谈或调查".into());
    }
    if let Some(required_tool) = objective.get("toolAction") {
        let binding = authored_tool_action(required_tool)?;
        let recorded_binding = authored_tool_action(&source["toolAction"])?;
        if kind != "INSPECT"
            || recorded_binding != binding
            || source["actionId"] != binding["actionId"]
        {
            return Err("工具调查来源与目标要求的工具行动不匹配".into());
        }
    }
    let source_node_id = record["sourceNodeId"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or("旧目标未保存有效来源节点")?;
    let text = match source.get("text") {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        _ => return Err("目标证据摘录格式无效".into()),
    };
    Ok(Evidence {
        kind: kind.into(),
        target_key: target.into(),
        source_node_id,
        text,
        objective: objective.clone(),
        record: record.clone(),
    })
}

fn parse_json(raw: Option<String>) -> Value {
    raw.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn is_fallback(planning: &Value) -> bool {
    planning["mechanicalFallback"]["source"] == "LOCAL_MECHANICAL_REVIEW_FALLBACK"
        || planning["mechanicalReview"]["fallback"] == true
}

fn node_matches(planning: &Value, prose: &str, task_key: &str, evidence: &Evidence) -> bool {
    // A bare model field cannot establish ownership of a source. This is the
    // host's transaction-written objective change, also copied by snapshots.
    !is_fallback(planning)
        && !evidence.text.trim().is_empty()
        && prose.trim_start().starts_with(&evidence.text)
        && planning["objectiveEvidence"]
            .as_array()
            .is_some_and(|changes| {
                changes.iter().any(|change| {
                    change["kind"] == "OBJECTIVE_COMPLETED"
                        && change["entityKey"].as_str() == Some(task_key)
                        && change["evidence"] == evidence.record
                })
            })
}

fn rechecked_node_matches(
    db: &Connection,
    world: i64,
    branch: i64,
    original_planning: &Value,
    prose: &str,
    task_key: &str,
    objective_id: &str,
    evidence: &Evidence,
) -> Result<bool, String> {
    let proof = &evidence.record["recheck"];
    let Some(verification) = proof["verificationNodeId"]
        .as_i64()
        .filter(|id| *id > evidence.source_node_id)
    else {
        return Ok(false);
    };
    let Some(call) = proof["reviewCallId"].as_i64().filter(|id| *id > 0) else {
        return Ok(false);
    };
    if proof["version"] != 1 || proof["originalDialogueNodeId"] != evidence.source_node_id {
        return Ok(false);
    }
    let row: Option<String> = db.query_row(
        "SELECT n.planningData FROM NarrativeNode n JOIN LlmCallLog l ON l.id=?4 AND l.worldbookId=n.worldbookId AND l.branchId=n.branchId AND l.worldSkillModuleKey='NPC_CLUE_RECHECK' AND l.errorType IS NULL WHERE n.id=?1 AND n.worldbookId=?2 AND n.branchId=?3 AND n.nodeType='NPC_CLUE_RECHECK' AND n.mode='NPC_CLUE_RECHECK' AND n.status='COMPLETED'",
        params![verification,world,branch,call], |r|r.get(0)).optional().map_err(|_| "读取原话复核来源失败")?;
    let Some(raw) = row else {
        return Ok(false);
    };
    let planning = parse_json(Some(raw));
    let binding = &planning["npcClueRecheck"];
    let request = &evidence.record["evidence"]["anchorMatch"]["request"];
    Ok(binding["version"] == 1
        && binding["originalDialogueNodeId"] == evidence.source_node_id
        && binding["reviewCallId"] == call
        && binding["request"] == *request
        && binding["action"]["id"] == original_planning["selectedActionId"]
        && binding["action"]["targetActorKey"].as_str() == Some(evidence.target_key.as_str())
        && semantic_reply(task_key, objective_id, evidence)
            .is_some_and(|reply| prose.trim_start().starts_with(&reply))
        && node_matches(&planning, prose, task_key, evidence))
}

fn matches_saved_reply(reply: &str, evidence: &Evidence) -> bool {
    npc_reply_matches_evidence(reply, &evidence.record["evidence"])
}

fn semantic_reply(task_key: &str, objective_id: &str, evidence: &Evidence) -> Option<String> {
    let receipt = &evidence.record["evidence"]["anchorMatch"];
    let request = &receipt["request"];
    let reply = request["npcReply"].as_str()?;
    (receipt["mode"] == "SEMANTIC_RECEIPT"
        && receipt["probability"]
            .as_f64()
            .is_some_and(|p| p.is_finite() && (0.90..=1.0).contains(&p))
        && receipt["model"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && request["taskKey"].as_str() == Some(task_key)
        && request["objectiveId"].as_str() == Some(objective_id)
        && request["targetKey"].as_str() == Some(evidence.target_key.as_str())
        && request["requiredReplyText"].as_str()
            == evidence.objective["requiredReplyText"].as_str()
        && matches_saved_reply(reply, evidence))
    .then(|| reply.to_string())
}

fn saved_npc_reply(
    db: &Connection,
    world: i64,
    branch: i64,
    evidence: &Evidence,
) -> Result<Option<String>, String> {
    // Select only the already-spoken text. Never return the private memory,
    // player claim, stimulus, transition, known facts or profile to this API.
    let mut statement = db.prepare(
        "SELECT json_extract(content,'$.npcReply.text') FROM MemoryEntry
         WHERE worldbookId=?1 AND branchId=?2 AND nodeId=?3 AND type='NPC_EPISODE' AND json_valid(content)
           AND json_extract(content,'$.version')=1
           AND json_extract(content,'$.worldbookId')=?1 AND json_extract(content,'$.branchId')=?2
           AND json_extract(content,'$.sourceNodeId')=?3 AND json_extract(content,'$.ownerEntityKey')=?4
           AND json_extract(content,'$.npcReply.kind')='NPC_UTTERANCE'
           AND json_extract(content,'$.npcReply.isWorldFact')=0
           AND json_type(content,'$.npcReply.text')='text' LIMIT 2",
    ).map_err(|_| "读取人物原话来源失败")?;
    let candidates = statement
        .query_map(
            params![world, branch, evidence.source_node_id, evidence.target_key],
            |row| row.get::<_, String>(0),
        )
        .map_err(|_| "读取人物原话来源失败")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "读取人物原话来源失败")?;
    Ok((candidates.len() == 1)
        .then(|| &candidates[0])
        .filter(|reply| matches_saved_reply(reply, evidence))
        .cloned())
}

struct FullSource {
    text: String,
    created_at: Option<String>,
    kind: TaskObjectiveSourceKind,
}

fn frozen_source(
    db: &Connection,
    world: i64,
    branch: i64,
    task_key: &str,
    objective_id: &str,
    evidence: &Evidence,
) -> Result<Option<FullSource>, String> {
    // Only the snapshot explicitly used to create THIS branch is eligible. A
    // snapshot captures its head, not an entire history: older evidence stays
    // an honest excerpt. We do not chase ancestors' live nodes or newer saves.
    let row = db.query_row(
        "SELECT s.branchId,s.sourceNodeId,s.narrativeSnapshot,s.graphSnapshot
         FROM NarrativeBranch b JOIN WorldbookSnapshot s ON s.id=b.sourceSnapshotId AND s.worldbookId=b.worldbookId
         WHERE b.id=?1 AND b.worldbookId=?2
           AND length(s.narrativeSnapshot)<=1048576 AND length(s.graphSnapshot)<=16777216",
        params![branch,world], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<String>>(2)?, row.get::<_, Option<String>>(3)?)),
    ).optional().map_err(|_| "读取已冻结的剧情来源失败")?;
    let Some((source_branch, Some(source_node), narrative, graph)) = row else {
        return Ok(None);
    };
    if source_branch == branch || source_branch <= 0 || source_node != evidence.source_node_id {
        return Ok(None);
    }
    let belongs: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM NarrativeNode WHERE id=?1 AND worldbookId=?2 AND branchId=?3)",
        params![source_node,world,source_branch], |row| row.get(0),
    ).map_err(|_| "核对冻结来源归属失败")?;
    if !belongs {
        return Ok(None);
    }
    let narrative = parse_json(narrative);
    let graph = parse_json(graph);
    if narrative["node"]["id"].as_i64() != Some(source_node)
        || narrative["node"]["worldbookId"].as_i64() != Some(world)
    {
        return Ok(None);
    }
    let tasks: Vec<_> = graph["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entity| {
            entity["entityType"] == "TASK" && entity["entityKey"].as_str() == Some(task_key)
        })
        .collect();
    if tasks.len() != 1 {
        return Ok(None);
    }
    let Ok(frozen_evidence) = validate_evidence(&tasks[0]["payload"], objective_id) else {
        return Ok(None);
    };
    if frozen_evidence.record != evidence.record || frozen_evidence.objective != evidence.objective
    {
        return Ok(None);
    }
    if is_fallback(&narrative["node"]["planningData"]) {
        return Err("该冻结来源是未执行回合，不能作为目标完成证据".into());
    }
    let Some(prose) = narrative["segment"]["prose"].as_str() else {
        return Ok(None);
    };
    if !node_matches(
        &narrative["node"]["planningData"],
        prose,
        task_key,
        evidence,
    ) {
        return Ok(None);
    }
    Ok(Some(FullSource {
        text: prose.into(),
        kind: TaskObjectiveSourceKind::FrozenSnapshot,
        created_at: narrative["node"]["createdAt"].as_str().map(str::to_owned),
    }))
}

pub(super) fn load_task_objective_source(
    db: &Connection,
    world: i64,
    branch: i64,
    task_key: &str,
    objective_id: &str,
) -> Result<TaskObjectiveSourceDto, String> {
    if world <= 0 || branch <= 0 || task_key.trim().is_empty() || objective_id.trim().is_empty() {
        return Err("任务来源查询缺少有效的世界、时间线或目标".into());
    }
    let valid: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM NarrativeBranch b JOIN Worldbook w ON w.id=b.worldbookId WHERE b.id=?1 AND b.worldbookId=?2)",
        params![branch,world], |row| row.get(0)).map_err(|_| "读取任务来源范围失败")?;
    if !valid {
        return Err("时间线不存在或不属于当前世界".into());
    }
    let (status, payload) = db.query_row(
        "SELECT status,payload FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='TASK' AND entityKey=?3",
        params![world,branch,task_key], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    ).optional().map_err(|_| "读取任务证据失败")?.ok_or("当前时间线不存在该任务")?;
    let payload = serde_json::from_str::<Value>(&payload).map_err(|_| "已保存任务证据格式无效")?;
    if !public_payload(&status, &payload) {
        return Err("该任务不属于公开剧情记录".into());
    }
    let evidence = validate_evidence(&payload, objective_id)?;
    let valid_target: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityKey=?3
          AND ((?4='TALK' AND entityType='ACTOR') OR (?4='INSPECT' AND (entityType='LOCATION' OR (entityType='TASK' AND entityKey=?5)))))",
        params![world,branch,evidence.target_key,evidence.kind,task_key], |row| row.get(0),
    ).map_err(|_| "核对任务来源对象失败")?;
    if !valid_target {
        return Err("来源目标不属于当前任务的交谈或调查对象".into());
    }

    let source = db.query_row(
        "SELECT n.planningData,s.prose,n.createdAt FROM NarrativeNode n LEFT JOIN NarrativeSegment s ON s.nodeId=n.id
         WHERE n.id=?1 AND n.worldbookId=?2 AND n.branchId=?3",
        params![evidence.source_node_id,world,branch], |row| Ok((row.get::<_, Option<String>>(0)?,row.get::<_, Option<String>>(1)?,row.get::<_, Option<String>>(2)?)),
    ).optional().map_err(|_| "读取本时间线的剧情原文失败")?;
    let full = if let Some((planning, prose, created_at)) = source {
        let planning = parse_json(planning);
        if is_fallback(&planning) {
            return Err("该来源是未执行回合，不能作为目标完成证据".into());
        }
        match prose {
            Some(prose)
                if node_matches(&planning, &prose, task_key, &evidence)
                    || rechecked_node_matches(
                        db,
                        world,
                        branch,
                        &planning,
                        &prose,
                        task_key,
                        objective_id,
                        &evidence,
                    )? =>
            {
                Some(FullSource {
                    text: prose,
                    created_at,
                    kind: TaskObjectiveSourceKind::BranchNode,
                })
            }
            // Missing or older unlinked source text is not relabelled as full.
            _ => None,
        }
    } else {
        let source_world = db
            .query_row(
                "SELECT worldbookId FROM NarrativeNode WHERE id=?1",
                [evidence.source_node_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|_| "核对剧情来源归属失败")?;
        if source_world.is_some_and(|id| id != world) {
            return Err("来源节点不属于当前世界".into());
        }
        frozen_source(db, world, branch, task_key, objective_id, &evidence)?
    };
    let npc_reply = if evidence.kind == "TALK" {
        let receipt_reply = semantic_reply(task_key, objective_id, &evidence);
        let saved_reply = saved_npc_reply(db, world, branch, &evidence)?;
        match (receipt_reply, saved_reply) {
            (Some(left), Some(right)) if left.trim() != right.trim() => None,
            (Some(reply), _) | (_, Some(reply)) => Some(reply),
            _ => None,
        }
    } else {
        None
    };
    let npc_reply = npc_reply.filter(|reply| {
        // A matching excerpt alone cannot justify a different tail when the
        // complete, independently linked narrative source is also available.
        full.as_ref().map_or(true, |source| {
            source.text.trim_start().starts_with(reply.trim())
        })
    });
    let evidence_claim_scope = if evidence.kind == "TALK" {
        "NPC_SAID"
    } else {
        "ACTION_EVIDENCE"
    };
    let (source_kind, text, claim_scope, created_at, mut message) = match full {
        Some(source) => (source.kind, Some(source.text), "GENERATED_NARRATIVE_CLAIM", source.created_at,
            (evidence.kind == "TALK" && npc_reply.is_none()).then(|| "已找到完整剧情记录；单独的人物原话仅保留摘录，不能把附带旁白或章节结局当作人物说过。".into())),
        None if !evidence.text.trim().is_empty() => (TaskObjectiveSourceKind::SavedExcerpt, Some(evidence.text.clone()), evidence_claim_scope, None,
            Some("完整来源正文未随本时间线保存或无法核对；这里只显示任务已保存的摘录，不读取其他时间线的实时正文。".into())),
        None => (TaskObjectiveSourceKind::Unavailable, None, evidence_claim_scope, None,
            Some("该目标保留了完成来源标识，但没有可回看的正文或摘录。".into())),
    };
    if evidence.kind == "TALK" && !npc_reply_text_is_complete(&evidence.record["evidence"]) {
        let boundary = if npc_reply.is_some() {
            "任务证据是完整性未确认的旧片段；人物原话另由匹配的完整保存来源提供。"
        } else {
            "人物原话仅存旧片段，可能缺少尾部否定或条件，不能据此认定完整发言含义。"
        };
        message = Some(match message {
            Some(message) => format!("{message} {boundary}"),
            None => boundary.into(),
        });
    }
    Ok(TaskObjectiveSourceDto {
        worldbook_id: world,
        branch_id: branch,
        task_key: task_key.into(),
        objective_id: objective_id.into(),
        kind: evidence.kind,
        target_key: evidence.target_key,
        source_node_id: evidence.source_node_id,
        source_kind,
        text,
        claim_scope: claim_scope.into(),
        evidence_text: evidence.text,
        evidence_claim_scope: evidence_claim_scope.into(),
        npc_reply,
        created_at,
        message,
    })
}

#[cfg(test)]
mod tests {
    include!("journal_source_tests.rs");

    fn tool_investigation_payload(node: i64, text: &str) -> Value {
        let mut payload = payload("INSPECT", node, text);
        let binding = json!({"actionId":"scan_probe","itemKey":"probe"});
        payload["progression"]["objectives"][0]["toolAction"] = binding.clone();
        let evidence = &mut payload["progression"]["objectiveEvidence"]["goal"]["evidence"];
        evidence["actionId"] = json!("scan_probe");
        evidence["toolAction"] = binding;
        payload
    }

    #[test]
    fn tool_investigation_source_requires_matching_binding_and_actual_action() {
        let db = database();
        let text = "你用检测仪完成了这次调查。\n记录保留原有条件。";
        let payload = tool_investigation_payload(150, text);
        assert!(validate_evidence(&payload, "goal").is_ok());
        save_task(&db, 1, 10, &payload);
        save_node(&db, 1, 10, 150, text, &planning(&payload));
        let before = db.total_changes();
        let result = read(&db, 10).unwrap();
        assert_eq!(result.source_kind, TaskObjectiveSourceKind::BranchNode);
        assert_eq!(result.text.as_deref(), Some(text));
        assert_eq!(result.evidence_claim_scope, "ACTION_EVIDENCE");
        assert_eq!(db.total_changes(), before);
    }

    #[test]
    fn tool_investigation_source_rejects_binding_or_action_mismatch_even_with_matching_node() {
        for (binding, action_id) in [
            (
                json!({"actionId":"scan_probe","itemKey":"other"}),
                "scan_probe",
            ),
            (
                json!({"actionId":"other_action","itemKey":"probe"}),
                "other_action",
            ),
            (
                json!({"actionId":"scan_probe","itemKey":"probe"}),
                "inspect",
            ),
            (Value::Null, "scan_probe"),
            (
                json!({"actionId":"scan_probe","itemKey":"probe","extra":true}),
                "scan_probe",
            ),
        ] {
            let db = database();
            let text = "保存的调查记录。";
            let mut payload = tool_investigation_payload(151, text);
            let evidence = &mut payload["progression"]["objectiveEvidence"]["goal"]["evidence"];
            evidence["toolAction"] = binding;
            evidence["actionId"] = json!(action_id);
            assert!(validate_evidence(&payload, "goal").is_err());
            save_task(&db, 1, 10, &payload);
            // A matching host/node copy cannot make a mismatched tool authorized.
            save_node(&db, 1, 10, 151, text, &planning(&payload));
            let before = db.total_changes();
            assert!(read(&db, 10).is_err());
            assert_eq!(db.total_changes(), before);
        }
    }

    #[test]
    fn tool_investigation_source_strictly_parses_authored_binding_without_affecting_legacy() {
        for invalid in [
            Value::Null,
            json!({"actionId":"scan_{itemKey}","itemKey":"probe"}),
            json!({"actionId":"scan_probe","itemKey":"probe","extra":true}),
        ] {
            let mut payload = tool_investigation_payload(152, "调查记录。");
            payload["progression"]["objectives"][0]["toolAction"] = invalid;
            assert!(validate_evidence(&payload, "goal").is_err());
        }
        assert!(validate_evidence(&payload("INSPECT", 153, "旧调查记录。"), "goal").is_ok());
    }
}
