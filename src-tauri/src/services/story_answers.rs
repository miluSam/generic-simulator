//! Authored answers are scoped to observed material, not declarations of world
//! truth. Binding and earning are local checks; exact quotations do not prove an
//! author's interpretation, which remains subject to the authoring review.
use std::collections::HashSet;

use serde_json::{json, Map, Value};

use super::state_machine::RuntimeActionResolverContext;
use crate::models::InteractiveEntitySummaryDto;

fn bounded<'a>(value: &'a Value, key: &str, limit: usize) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.chars().count() <= limit)
        .ok_or_else(|| format!("章节解答 {key} 为空或超出长度限制"))
}

/// Presence with null or unknown fields is an error, never legacy absence.
pub(crate) fn parse_answer(value: &Value) -> Result<Value, String> {
    let object = value.as_object().ok_or("章节 answer 必须是对象")?;
    if object.keys().any(|key| {
        ![
            "version",
            "questionId",
            "status",
            "values",
            "remainingUnknowns",
        ]
        .contains(&key.as_str())
    }) || value["version"].as_u64() != Some(1)
    {
        let unsupported = object.keys().filter(|key| !["version", "questionId", "status", "values", "remainingUnknowns"].contains(&key.as_str()))
            .map(String::as_str).collect::<Vec<_>>().join("、");
        return Err(if unsupported.is_empty() {
            "章节解答须写 version:1".to_string()
        } else {
            format!("章节解答版本或字段不受支持：只能有 version、questionId、status、values、remainingUnknowns，多了 {unsupported}")
        });
    }
    if object.contains_key("questionId") {
        bounded(value, "questionId", 100)?;
    }
    let status = bounded(value, "status", 20)?;
    if !matches!(status, "ANSWERED" | "PARTIAL") {
        return Err("章节解答状态必须为 ANSWERED 或 PARTIAL".into());
    }
    let values = value["values"]
        .as_array()
        .ok_or("章节解答 values 必须为数组")?;
    if values.is_empty() || values.len() > 8 {
        // 只说「必须包含具体值」时作者连改五轮都还是空数组（风脊站：第一章问的是记录本空白，本章
        // 只调查观测场，材料答不了）。说清值从哪来，答不了时该改问题。
        return Err("章节解答必须包含 1 至 8 项具体值：从本章调查材料（authoredFinding 原文）里摘取能回答 chapter.question 的内容；本章材料回答不了这个问题时，把 question 改成本章材料能回答的问题".into());
    }
    let mut keys = HashSet::new();
    for entry in values {
        let fields = entry.as_object().ok_or("章节解答值必须是对象")?;
        if fields.len() != 5
            || fields
                .keys()
                .any(|key| !["key", "label", "value", "findingId", "quote"].contains(&key.as_str()))
        {
            return Err("章节解答值只能包含 key、label、value、findingId 和 quote".into());
        }
        if !keys.insert(bounded(entry, "key", 80)?) {
            return Err("章节解答 key 不能重复".into());
        }
        bounded(entry, "label", 100)?;
        let concrete = bounded(entry, "value", 500)?;
        bounded(entry, "findingId", 80)?;
        if !bounded(entry, "quote", 2000)?.contains(concrete) {
            // 只点出内部 key，便于修订时定位；不回显具体值或材料原文，避免在界面上剧透
            return Err(format!(
                "章节解答具体值必须逐字出现在引用的材料原文中（{}：value 需直接摘自 quote）",
                entry["key"].as_str().unwrap_or_default()
            ));
        }
    }
    let unknowns = value["remainingUnknowns"]
        .as_array()
        .ok_or("章节解答 remainingUnknowns 必须为数组")?;
    if unknowns.len() > 8
        || unknowns.iter().any(|value| {
            value
                .as_str()
                .is_none_or(|text| text.trim().is_empty() || text.chars().count() > 500)
        })
        || (status == "ANSWERED" && !unknowns.is_empty())
        || (status == "PARTIAL" && unknowns.is_empty())
    {
        return Err("部分解答必须保留未解问题，完整解答不能同时声明尚未解答".into());
    }
    Ok(value.clone())
}

/// Bind only to this chapter's authored INSPECT materials. TALK evidence cannot
/// supply an answer, even if an NPC happens to repeat the same words.
#[cfg(test)]
pub(crate) fn validate_answer_bindings(
    chapter: &Value,
    objectives: &[Value],
) -> Result<(), String> {
    validate_answer_bindings_with_prior(chapter, objectives, &[])
}

pub(crate) fn validate_answer_bindings_with_prior(
    chapter: &Value,
    objectives: &[Value],
    prior_findings: &[Value],
) -> Result<(), String> {
    let Some(answer) = chapter.get("answer") else {
        return Ok(());
    };
    let answer = parse_answer(answer)?;
    for value in answer["values"].as_array().expect("validated answer") {
        let matches = objectives
            .iter()
            .filter(|objective| objective["authoredFinding"]["id"] == value["findingId"])
            .collect::<Vec<_>>();
        let prior = prior_findings
            .iter()
            .filter(|finding| finding["id"] == value["findingId"])
            .collect::<Vec<_>>();
        if matches.len() + prior.len() != 1 {
            let here = objectives.iter().filter_map(|objective| objective["authoredFinding"]["id"].as_str())
                .collect::<Vec<_>>().join("、");
            return Err(format!("章节解答必须唯一引用本章调查材料或已取得的历史调查材料：「{}」引用的 {} {}（本章调查材料：{}）",
                value["key"].as_str().unwrap_or_default(), value["findingId"].as_str().unwrap_or("（空）"),
                if matches.len() + prior.len() == 0 { "不在其中" } else { "对应了不止一份材料" },
                if here.is_empty() { "无".to_string() } else { here }));
        }
        let finding = if let Some(objective) = matches.first() {
            if objective["kind"] != "INSPECT" {
                return Err("章节解答不能以人物说法替代调查材料".into());
            }
            super::story_progression::authored_finding(&objective["authoredFinding"])?
        } else {
            let finding = prior[0];
            if !valid_earned_source(finding) {
                return Err("历史解答材料缺少有效调查来源".into());
            }
            super::story_progression::authored_finding(&json!({"id":finding["id"],
                "title":finding["title"],"content":finding["content"]}))?
        };
        if !finding["content"]
            .as_str()
            .expect("validated finding")
            .contains(value["quote"].as_str().expect("validated quote"))
        {
            return Err("章节解答引用必须逐字来自指定调查材料".into());
        }
    }
    Ok(())
}

fn valid_earned_source(finding: &Value) -> bool {
    finding["claimScope"] == "OBSERVED_ARTIFACT"
        && finding["sourceNodeId"].as_i64().is_some_and(|id| id > 0)
        && bounded(finding, "taskKey", 500).is_ok()
        && bounded(finding, "objectiveId", 500).is_ok()
        && bounded(finding, "locationKey", 500).is_ok()
}

/// Freeze only referenced, earned INSPECT records and their completion proof.
/// No future objectives, NPC memories, or live ancestor reads. The host calls
/// this after response-field validation; its caller commits under the graph CAS.
pub(crate) fn freeze_prior_evidence(
    context: &RuntimeActionResolverContext,
    chapter: &Value,
    author_node_id: i64,
) -> Result<Option<Value>, String> {
    let Some(answer) = chapter.get("answer") else {
        return Ok(None);
    };
    let answer = parse_answer(answer)?;
    let ids: HashSet<_> = answer["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value["findingId"].as_str().unwrap())
        .collect();
    let players = context
        .entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "ACTOR" && entity.entity_key == context.player_entity_key
        })
        .collect::<Vec<_>>();
    if players.len() != 1 || author_node_id <= 0 {
        return Err("累计解答缺少当前分支与作者来源".into());
    }
    let player = players[0];
    let mut tasks = Vec::new();
    for task in context.entities.iter().filter(|entity| {
        entity.entity_type == "TASK"
            && entity.worldbook_id == player.worldbook_id
            && entity.branch_id == player.branch_id
    }) {
        let findings = super::story_progression::confirmed_story_findings(&task.payload)
            .into_iter()
            .filter(|finding| {
                ids.contains(finding["id"].as_str().unwrap_or(""))
                    && finding["taskKey"] == task.entity_key
            })
            .collect::<Vec<_>>();
        if findings.is_empty() {
            continue;
        }
        let progression = &task.payload["progression"];
        let objective_ids: HashSet<_> = findings
            .iter()
            .filter_map(|finding| finding["objectiveId"].as_str())
            .collect();
        let objectives = progression["objectives"]
            .as_array()
            .ok_or("历史解答材料缺少目标")?
            .iter()
            .filter(|objective| objective_ids.contains(objective["id"].as_str().unwrap_or("")))
            .cloned()
            .collect::<Vec<_>>();
        let evidence: Map<String, Value> = objective_ids
            .iter()
            .map(|id| {
                (
                    id.to_string(),
                    progression["objectiveEvidence"][*id].clone(),
                )
            })
            .collect();
        tasks.push(json!({"entityKey":task.entity_key,"worldbookId":task.worldbook_id,"branchId":task.branch_id,
            "payload":{"progression":{"version":1,"objectives":objectives,
                "completedObjectiveIds":objectives.iter().map(|o|o["id"].clone()).collect::<Vec<_>>(),
                "objectiveEvidence":evidence,"confirmedFindings":findings}}}));
    }
    if tasks.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({"version":1,"authorNodeId":author_node_id,
        "scope":{"worldbookId":player.worldbook_id,"branchId":player.branch_id},"tasks":tasks})))
}

/// Initial nextQuest entries are authored together, but prior observations are
/// earned only in play. Freeze a proof on the first successful turn of the later
/// task, using completed predecessors from this branch's actual task chain.
pub(crate) fn prepare_initial_answer_payload(
    context: &RuntimeActionResolverContext,
    task: &InteractiveEntitySummaryDto,
) -> Result<Value, String> {
    let mut payload = task.payload.clone();
    if payload["source"] != "WORLD_TEMPLATE"
        || payload["progression"]["chapter"].get("answer").is_none()
    {
        return Ok(payload);
    }
    let version = payload["worldbookVersionId"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or("初始累计解答缺少作者版本")?;
    if payload.get("sourceNodeId").is_some() {
        return Err("初始累计解答不能冒充叙事作者节点".into());
    }
    let existing_proof = payload["progression"].get("answerPriorEvidence").cloned();
    if existing_proof.is_some() {
        frozen_prior_findings(&payload)?;
        if payload["progression"]["answerPriorEvidence"]["ownerTaskKey"] != task.entity_key {
            return Err("初始累计解答的冻结证明不属于当前任务".into());
        }
    }
    let chapter = &payload["progression"]["chapter"];
    let answer = parse_answer(&chapter["answer"])?;
    let objectives = payload["progression"]["objectives"]
        .as_array()
        .ok_or("初始累计解答缺少目标")?;
    let needs_prior = answer["values"].as_array().unwrap().iter().any(|value| {
        !objectives
            .iter()
            .any(|objective| objective["authoredFinding"]["id"] == value["findingId"])
    });
    if !needs_prior {
        if existing_proof.is_some() {
            return Err("初始累计解答包含不需要的历史证明".into());
        }
        return Ok(payload);
    }
    if !context.entities.iter().any(|entity| {
        entity.entity_type == "ACTOR"
            && entity.entity_key == context.player_entity_key
            && entity.worldbook_id == task.worldbook_id
            && entity.branch_id == task.branch_id
    }) {
        return Err("初始累计解答不属于当前玩家分支".into());
    }
    let mut prior_keys = HashSet::new();
    let mut next_key = task.entity_key.as_str();
    for _ in 0..12 {
        let predecessors = context
            .entities
            .iter()
            .filter(|entity| {
                entity.entity_type == "TASK"
                    && entity.worldbook_id == task.worldbook_id
                    && entity.branch_id == task.branch_id
                    && entity.payload["progression"]["nextTaskKey"] == next_key
            })
            .collect::<Vec<_>>();
        if predecessors.is_empty() {
            break;
        }
        if predecessors.len() != 1 {
            return Err("初始累计解答的前序任务链有歧义".into());
        }
        let previous = predecessors[0];
        if previous.entity_key == task.entity_key
            || !prior_keys.insert(previous.entity_key.clone())
            || previous.status != "COMPLETED"
            || previous.payload["source"] != "WORLD_TEMPLATE"
            || previous.payload["worldbookVersionId"].as_i64() != Some(version)
            || super::story_continuation::check_completed_task(previous).is_err()
        {
            return Err("初始累计解答必须等待同一作者版本的前序任务实际完成".into());
        }
        next_key = &previous.entity_key;
    }
    if prior_keys.len() >= 12 {
        return Err("初始累计解答前序链超出范围".into());
    }
    let mut scoped = context.clone();
    scoped
        .entities
        .retain(|entity| entity.entity_type != "TASK" || prior_keys.contains(&entity.entity_key));
    let fresh_proof = freeze_prior_evidence(&scoped, chapter, version)?;
    payload["progression"]
        .as_object_mut()
        .unwrap()
        .remove("answerPriorEvidence");
    if let Some(mut proof) = fresh_proof {
        proof.as_object_mut().unwrap().remove("authorNodeId");
        proof["worldbookVersionId"] = json!(version);
        proof["ownerTaskKey"] = json!(task.entity_key);
        payload["progression"]["answerPriorEvidence"] = proof;
    }
    let prior = frozen_prior_findings(&payload)?;
    if let Some(existing) = existing_proof {
        let original = frozen_prior_findings(&task.payload)?;
        if original != prior {
            return Err("初始累计解答的已存证明与当前前序调查记录不一致".into());
        }
        // Snapshot restores have a new current branch but retain the original
        // observation scope in the proof. Never replace that historical scope.
        payload["progression"]["answerPriorEvidence"] = existing;
    }
    validate_answer_bindings_with_prior(
        &payload["progression"]["chapter"],
        payload["progression"]["objectives"].as_array().unwrap(),
        &prior,
    )?;
    Ok(payload)
}

/// Recheck the frozen task proof, original scope and author-node binding.
/// A snapshot restore keeps this original scope; no ancestor is queried live.
pub(crate) fn frozen_prior_findings(payload: &Value) -> Result<Vec<Value>, String> {
    let Some(proof) = payload["progression"].get("answerPriorEvidence") else {
        return Ok(vec![]);
    };
    let world = proof["scope"]["worldbookId"].as_i64().filter(|id| *id > 0);
    let branch = proof["scope"]["branchId"].as_i64().filter(|id| *id > 0);
    let author_matches = match payload["source"].as_str() {
        Some("WORLD_TEMPLATE") => {
            payload.get("sourceNodeId").is_none()
                && proof.get("authorNodeId").is_none()
                && proof["worldbookVersionId"]
                    .as_i64()
                    .is_some_and(|id| id > 0)
                && proof["worldbookVersionId"] == payload["worldbookVersionId"]
                && bounded(proof, "ownerTaskKey", 500).is_ok()
                && payload["progression"]
                    .get("chapterResolution")
                    .is_none_or(|resolution| resolution["taskKey"] == proof["ownerTaskKey"])
        }
        Some("STORY_CONTINUATION" | "AUTHOR_PLAN") => {
            proof["authorNodeId"].as_i64().is_some_and(|id| id > 0)
                && proof["authorNodeId"] == payload["sourceNodeId"]
        }
        _ => false,
    };
    if proof["version"] != 1 || world.is_none() || branch.is_none() || !author_matches {
        return Err("累计解答的冻结作者来源无效".into());
    }
    let tasks = proof["tasks"]
        .as_array()
        .filter(|tasks| !tasks.is_empty() && tasks.len() <= 8)
        .ok_or("累计解答的历史任务证明无效")?;
    let mut keys = HashSet::new();
    let mut ids = HashSet::new();
    let mut findings = Vec::new();
    for task in tasks {
        let key = bounded(task, "entityKey", 500)?;
        if !keys.insert(key)
            || task["worldbookId"].as_i64() != world
            || task["branchId"].as_i64() != branch
        {
            return Err("累计解答的历史任务作用域不一致".into());
        }
        let confirmed = super::story_progression::confirmed_story_findings(&task["payload"]);
        let stored = task["payload"]["progression"]["confirmedFindings"]
            .as_array()
            .ok_or("累计解答缺少已取得的调查材料")?;
        if confirmed.is_empty()
            || &confirmed != stored
            || confirmed.iter().any(|finding| {
                finding["taskKey"] != key
                    || !valid_earned_source(finding)
                    || !ids.insert(finding["id"].clone().to_string())
            })
        {
            return Err("累计解答的调查证据不完整、重复或来源不符".into());
        }
        findings.extend(confirmed);
    }
    Ok(findings)
}

pub(crate) fn plan_answer_prior_findings(state_proposal: &Value) -> Result<Vec<Value>, String> {
    let tasks = state_proposal["entities"]
        .as_array()
        .ok_or("作者计划缺少任务")?;
    if tasks.len() != 1 || tasks[0]["entityType"] != "TASK" {
        return Err("作者计划的任务范围无效".into());
    }
    frozen_prior_findings(&tasks[0]["payload"])
}

/// Call with confirmed_story_findings, never raw authored or model records.
/// The public reader rederives and compares this value to the persisted result.
pub(crate) fn earned_answer(chapter: &Value, confirmed: &[Value]) -> Result<Option<Value>, String> {
    let Some(answer) = chapter.get("answer") else {
        return Ok(None);
    };
    let mut answer = parse_answer(answer)?;
    for value in answer["values"].as_array_mut().expect("validated answer") {
        let matches = confirmed
            .iter()
            .filter(|finding| finding["id"] == value["findingId"])
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err("章节解答的材料尚未实际取得或来源不唯一".into());
        }
        let finding = matches[0];
        if !valid_earned_source(finding)
            || !finding["content"].as_str().is_some_and(|content| {
                content.contains(value["quote"].as_str().expect("validated quote"))
            })
        {
            return Err("章节解答缺少已取得调查材料的有效执行来源".into());
        }
        value["evidence"] = json!({
            "taskKey":finding["taskKey"], "objectiveId":finding["objectiveId"],
            "sourceNodeId":finding["sourceNodeId"], "claimScope":"OBSERVED_ARTIFACT"
        });
    }
    answer["claimScope"] = json!("OBSERVED_MATERIAL_ANSWER");
    Ok(Some(answer))
}

/// Display only after the local chapter completion checks have succeeded.
pub(crate) fn answer_text(chapter: &Value) -> Result<Option<String>, String> {
    let Some(answer) = chapter.get("answer") else {
        return Ok(None);
    };
    let answer = parse_answer(answer)?;
    let mut lines = vec![if answer["status"] == "PARTIAL" {
        "材料中的部分解答：".to_string()
    } else {
        "材料中的具体解答：".to_string()
    }];
    for value in answer["values"].as_array().expect("validated answer") {
        lines.push(format!(
            "{}：{}",
            value["label"].as_str().unwrap(),
            value["value"].as_str().unwrap()
        ));
    }
    for unknown in answer["remainingUnknowns"]
        .as_array()
        .expect("validated answer")
    {
        lines.push(format!("仍待确认：{}", unknown.as_str().unwrap()));
    }
    Ok(Some(lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter() -> Value {
        json!({"answer":{"version":1,"questionId":"record-number","status":"ANSWERED",
            "values":[{"key":"number","label":"材料编号","value":"七号",
                "findingId":"page","quote":"索引写着七号；不证明作者身份。"}],"remainingUnknowns":[]}})
    }
    fn objectives() -> Vec<Value> {
        vec![json!({"id":"inspect","kind":"INSPECT","authoredFinding":{
            "id":"page","title":"索引","content":"索引写着七号；不证明作者身份。"}})]
    }

    #[test]
    fn answer_shape_is_bounded_strict_and_preserves_unicode_and_unknowns() {
        let original = chapter()["answer"].clone();
        assert_eq!(parse_answer(&original).unwrap(), original);
        let mut partial = original.clone();
        partial["status"] = json!("PARTIAL");
        assert!(parse_answer(&partial).is_err());
        partial["remainingUnknowns"] = json!(["作者身份仍不明。"]);
        assert_eq!(parse_answer(&partial).unwrap(), partial);
        for bad in [
            Value::Null,
            json!({}),
            {
                let mut v = original.clone();
                v["questionId"] = Value::Null;
                v
            },
            {
                let mut v = original.clone();
                v["questionId"] = json!("字".repeat(101));
                v
            },
            {
                let mut v = original.clone();
                v["version"] = json!(2);
                v
            },
            {
                let mut v = original.clone();
                v["values"][0]["value"] = json!("八号");
                v
            },
            {
                let mut v = original.clone();
                v["values"]
                    .as_array_mut()
                    .unwrap()
                    .push(original["values"][0].clone());
                v
            },
            {
                let mut v = original.clone();
                v["remainingUnknowns"] = json!(["未知"]);
                v
            },
            {
                let mut v = original.clone();
                v["worldTruth"] = json!(true);
                v
            },
        ] {
            assert!(parse_answer(&bad).is_err(), "{bad}");
        }
        let mut boundary = original;
        boundary["questionId"] = json!("字".repeat(100));
        assert!(
            parse_answer(&boundary).is_ok(),
            "limits are Unicode characters"
        );
    }

    #[test]
    fn binding_rejects_talk_future_duplicate_and_wrong_material_quotations() {
        let chapter = chapter();
        let original = objectives();
        validate_answer_bindings(&chapter, &original).unwrap();
        let mut talk = original.clone();
        talk[0]["kind"] = json!("TALK");
        let mut wrong = original.clone();
        wrong[0]["authoredFinding"]["content"] = json!("并不是七号。");
        for bad in [
            vec![],
            talk,
            wrong,
            vec![original[0].clone(), original[0].clone()],
        ] {
            assert!(validate_answer_bindings(&chapter, &bad).is_err());
        }
        assert!(validate_answer_bindings(&json!({}), &original).is_ok());
        assert!(validate_answer_bindings(&json!({"answer":null}), &original).is_err());
        // 说明是哪个字段、引用了什么、本章能引用什么（风脊站作者来回改了四轮）
        let mut elsewhere = chapter.clone();
        elsewhere["answer"]["values"][0]["findingId"] = json!("logbook");
        let error = validate_answer_bindings(&elsewhere, &original).unwrap_err();
        assert!(error.contains("「number」引用的 logbook 不在其中（本章调查材料：page）"), "{error}");
    }

    #[test]
    fn earned_answer_needs_real_observation_source_not_npc_or_authored_plan() {
        let chapter = chapter();
        let record = json!({"id":"page","content":"索引写着七号；不证明作者身份。",
            "taskKey":"task","objectiveId":"inspect","locationKey":"room","sourceNodeId":42,"claimScope":"OBSERVED_ARTIFACT"});
        let answer = earned_answer(&chapter, &[record.clone()]).unwrap().unwrap();
        assert_eq!(answer["values"][0]["evidence"]["sourceNodeId"], 42);
        assert_eq!(answer["questionId"], "record-number");
        for field in [
            "sourceNodeId",
            "claimScope",
            "taskKey",
            "objectiveId",
            "content",
        ] {
            let mut bad = record.clone();
            bad[field] = Value::Null;
            assert!(earned_answer(&chapter, &[bad]).is_err());
        }
        let mut npc = record.clone();
        npc["claimScope"] = json!("NPC_SAID");
        assert!(earned_answer(&chapter, &[npc]).is_err());
        assert!(earned_answer(&chapter, &[]).is_err());
        assert!(earned_answer(&chapter, &[record.clone(), record]).is_err());
        assert_eq!(earned_answer(&json!({}), &[]).unwrap(), None);
    }
}
