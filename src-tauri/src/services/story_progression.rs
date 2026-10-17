//! Authored task objectives are local rules. Model prose is evidence that a
//! conversation/action occurred, never authority to change goals or world facts.
use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::state_machine::{
    is_item_record_action_id, local_event_payload_blocks_turn, owned_record_items,
    resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
};
use crate::models::InteractiveEntitySummaryDto;

pub struct StoryTurnEvidence<'a> {
    pub selected_action: Option<&'a RuntimeResolvedAction>,
    pub npc_reply: Option<&'a str>,
    pub npc_clue_decision: Option<&'a NpcClueDecision>,
    pub narrative_prose: &'a str,
    /// Set only after the caller has checked the resulting scene against the
    /// selected travel target. Selecting a destination alone is not arrival.
    pub destination_location_key: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcClueRequest {
    pub task_key: String,
    pub objective_id: String,
    pub target_key: String,
    pub required_reply_text: String,
    pub required_information: Option<String>,
    pub npc_reply: String,
    /// 玩家本轮对这位 NPC 说的话，只用来理解回答里的省略与指代（「是您换的吗？」「是我换的」），
    /// 本身不是证据。没有时不出现在序列化结果里，旧存档的待复核绑定保持不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_line: Option<String>,
}

impl NpcClueRequest {
    pub fn with_player_line(mut self, line: Option<&str>) -> Self {
        self.player_line = line
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| line.chars().take(500).collect());
        self
    }

    /// 交谈目标的语义判定门槛。NPC 原话逐字包含锚点时用 0.85，其余仍是 0.90。
    /// 2026-10-17 校准（24 条都逐字含锚点，`npc_clue_calibration_live_tests.rs`）：
    /// 该算的 0.89–0.96，否认/反问/转述/假设/只说一半最高 0.33；同一段真实台词
    /// 两次请求分别判 0.89、0.91，贴着 0.90 会来回跳。不含锚点时没有校准数据，门槛不变。
    pub fn acceptance_threshold(&self) -> f64 {
        let anchor = self.required_reply_text.trim();
        if !anchor.is_empty() && self.npc_reply.contains(anchor) { 0.85 } else { 0.90 }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcClueDecision {
    pub request: NpcClueRequest,
    pub probability: f64,
    pub model: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryProgressionChange {
    pub kind: String,
    pub entity_key: String,
    pub description: String,
    pub evidence: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct StoryProgressionOutcome {
    /// Trusted local patch; apply separately from untrusted model proposals.
    pub state_proposal: Value,
    pub next_task_name: Option<String>,
    pub changes: Vec<StoryProgressionChange>,
    pub current_objective: Option<String>,
    /// Authored discoveries and the earned chapter conclusion are displayed by
    /// the caller, independently of whether a prose model repeats them.
    pub narrative_addendum: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryFinding {
    pub task_key: String,
    pub objective_id: String,
    pub location_key: String,
    pub id: String,
    pub title: String,
    pub content: String,
}

fn bounded_story_text(value: &Value, key: &str, limit: usize) -> Result<String, String> {
    let content = text(value, key);
    if content.is_empty() || content.chars().count() > limit {
        return Err(format!("章节 {key} 为空或超出长度限制"));
    }
    Ok(content)
}

pub(crate) fn authored_finding(value: &Value) -> Result<Value, String> {
    let object = value.as_object().ok_or("调查发现必须是对象")?;
    if object
        .keys()
        .any(|key| !["id", "title", "content"].contains(&key.as_str()))
    {
        return Err("调查发现只能包含 id、title 和 content，不能修改世界状态".into());
    }
    Ok(json!({"id":bounded_story_text(value,"id",100)?,
        "title":bounded_story_text(value,"title",120)?,
        "content":bounded_story_text(value,"content",1200)?}))
}

/// The author binds one concrete resolver action, never a template expansion or
/// a host record-view capability. Presence with null/malformed data is an error.
pub(crate) fn authored_tool_action(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or("工具调查的 toolAction 必须是对象")?;
    if object.len() != 2
        || object
            .keys()
            .any(|key| !["actionId", "itemKey"].contains(&key.as_str()))
    {
        return Err("工具调查只能指定 actionId 和 itemKey".into());
    }
    let action_id = bounded_story_text(value, "actionId", 240)?;
    let item_key = bounded_story_text(value, "itemKey", 160)?;
    if action_id.contains(['{', '}'])
        || item_key.contains(['{', '}'])
        || is_item_record_action_id(&action_id)
    {
        return Err("工具调查必须绑定实际工具行动，不能使用模板占位符或资料查看".into());
    }
    Ok(json!({"actionId":action_id,"itemKey":item_key}))
}

/// Shared by task execution and authoring preflight. The caller separately
/// verifies INSPECT + authoredFinding + chapter; this checks only live authority.
pub(crate) fn matches_authored_tool_action(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
    location_key: &str,
    tool_action: &Value,
) -> bool {
    let Ok(binding) = authored_tool_action(tool_action) else {
        return false;
    };
    if action.id != text(&binding, "actionId")
        || action.kind != "ITEM"
        || action.intent != "use_item"
        || action.is_dialogue_action
        || action.target_item_key.as_deref() != binding["itemKey"].as_str()
        || action.target_actor_key.is_some()
        || action.target_actor_name.is_some()
        || action.target_location_key.is_some()
        || action.target_location_name.is_some()
        || action.target_task_key.is_some()
        || action.target_task_name.is_some()
        || !action.availability.available
        || !matches!(
            action.difficulty.trim().to_ascii_lowercase().as_str(),
            "低" | "中" | "low" | "easy" | "normal" | "medium"
        )
    {
        return false;
    }
    let Ok(items) = owned_record_items(context) else {
        return false;
    };
    if !items.iter().any(|item| {
        item.entity_key == text(&binding, "itemKey")
            && item.payload["quantity"]
                .as_i64()
                .is_some_and(|quantity| quantity > 0)
    }) {
        return false;
    }
    // owned_record_items already proved unique keys/ids and world/branch scope.
    let Some(player) = context.entities.iter().find(|entity| {
        entity.entity_type == "ACTOR" && entity.entity_key == context.player_entity_key
    }) else {
        return false;
    };
    let Some(location) = context
        .entities
        .iter()
        .find(|entity| entity.entity_type == "LOCATION" && entity.entity_key == location_key)
    else {
        return false;
    };
    let positions = context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        })
        .collect::<Vec<_>>();
    if positions.len() != 1
        || positions[0].to_entity_id != location.id
        || location.name.trim() != context.current_scene.trim()
        || location.status != "ACTIVE"
        || location.payload["unlocked"] == false
        || location.payload["isUnlocked"] == false
        || location.payload["isVisible"] == false
        || location.payload["isHidden"] == true
        || location.payload["visibility"]
            .as_str()
            .is_some_and(|value| {
                matches!(
                    value.trim().to_ascii_uppercase().as_str(),
                    "HIDDEN" | "SECRET" | "LOCAL_HIDDEN"
                )
            })
    {
        return false;
    }
    // Include both explicit current-task identity and relevant graph links.
    // An unrelated task elsewhere cannot block this location, while an author
    // omitting PLAYER_FREE cannot bypass a colocated independent event.
    if context.entities.iter().any(|event| {
        event.entity_type == "TASK"
            && (event.name.trim() == context.current_task.trim()
                || context.relations.iter().any(|relation| {
                    relation.status == "ACTIVE"
                        && relation.to_entity_id == event.id
                        && ((relation.relation_type == "ACTOR_FOCUS_ON"
                            && relation.from_entity_id == player.id)
                            || (relation.relation_type == "LOCATION_HOSTS_TASK"
                                && relation.from_entity_id == location.id))
                }))
            && local_event_payload_blocks_turn(&event.entity_type, &event.status, &event.payload)
    }) {
        return false;
    }
    resolve_dynamic_actions(context).iter().any(|fresh| {
        fresh.availability.available && fresh.to_prompt_value() == action.to_prompt_value()
    })
}

pub(crate) fn authored_chapter(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or("续章缺少阶段问题、结局和后续线索")?;
    if object
        .keys()
        .any(|key| !["question", "resolution", "nextHook", "answer"].contains(&key.as_str()))
    {
        return Err("章节结果只能包含 question、resolution、nextHook 和可选 answer".into());
    }
    let mut chapter = json!({"question":bounded_story_text(value,"question",300)?,
        "resolution":bounded_story_text(value,"resolution",1200)?,
        "nextHook":bounded_story_text(value,"nextHook",500)?});
    if let Some(answer) = value.get("answer") {
        chapter["answer"] = super::story_answers::parse_answer(answer)?;
    }
    Ok(chapter)
}

/// Only committed observations enter public contexts. In particular, the
/// authored answer is not a finding merely because it exists in a task payload.
pub(crate) fn confirmed_story_findings(payload: &Value) -> Vec<Value> {
    let progression = &payload["progression"];
    let Some(objectives) = progression["objectives"].as_array() else {
        return Vec::new();
    };
    progression["confirmedFindings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| {
            let objective_id = text(finding, "objectiveId");
            let completed = progression["completedObjectiveIds"]
                .as_array()
                .is_some_and(|ids| {
                    ids.iter()
                        .any(|id| id.as_str() == Some(objective_id.as_str()))
                });
            let matches_authored = objectives
                .iter()
                .find(|objective| text(objective, "id") == objective_id)
                .is_some_and(|objective| {
                    text(objective, "kind") == "INSPECT"
                        && text(objective, "targetKey") == text(finding, "locationKey")
                        && authored_finding(&objective["authoredFinding"]).is_ok()
                        && ["id", "title", "content"]
                            .iter()
                            .all(|key| objective["authoredFinding"].get(*key) == finding.get(*key))
                        && progression["objectiveEvidence"][&objective_id]["kind"] == "INSPECT"
                        && progression["objectiveEvidence"][&objective_id]["targetKey"]
                            == finding["locationKey"]
                        && progression["objectiveEvidence"][&objective_id]["evidence"]["source"]
                            == "ACTION"
                        && !text(
                            &progression["objectiveEvidence"][&objective_id]["evidence"],
                            "actionId",
                        )
                        .is_empty()
                        && objective.get("toolAction").is_none_or(|tool| {
                            authored_tool_action(tool).ok().is_some_and(|binding| {
                                let evidence =
                                    &progression["objectiveEvidence"][&objective_id]["evidence"];
                                evidence["toolAction"] == binding
                                    && evidence["actionId"] == binding["actionId"]
                            })
                        })
                        && progression["objectiveEvidence"][&objective_id]["sourceNodeId"]
                            == finding["sourceNodeId"]
                });
            completed
                && matches_authored
                && finding["sourceNodeId"].as_i64().is_some_and(|id| id > 0)
                && finding["claimScope"] == "OBSERVED_ARTIFACT"
        })
        .cloned()
        .collect()
}

pub(crate) fn completed_story_resolution(payload: &Value) -> Option<Value> {
    let progression = &payload["progression"];
    let resolution = progression.get("chapterResolution")?;
    let chapter = authored_chapter(&progression["chapter"]).ok()?;
    let objectives = progression["objectives"].as_array()?;
    let prior = super::story_answers::frozen_prior_findings(payload).ok()?;
    super::story_answers::validate_answer_bindings_with_prior(&chapter, objectives, &prior).ok()?;
    let completed = progression["completedObjectiveIds"].as_array()?;
    let findings = confirmed_story_findings(payload);
    let finding_ids = findings
        .iter()
        .map(|finding| finding["id"].clone())
        .collect::<Vec<_>>();
    let final_objective = objectives.last()?;
    let final_evidence = &progression["objectiveEvidence"][text(final_objective, "id")];
    let recheck = &final_evidence["recheck"];
    let rechecked_completion = final_objective["kind"] == "TALK"
        && final_evidence["kind"] == "TALK"
        && final_evidence["objectiveId"] == final_objective["id"]
        && final_evidence["targetKey"] == final_objective["targetKey"]
        && final_evidence["evidence"]["source"] == "NPC_REPLY"
        && final_evidence["evidence"]["claimScope"] == "NPC_SAID"
        && !text(&final_evidence["evidence"], "text").is_empty()
        && final_evidence["sourceNodeId"]
            .as_i64()
            .is_some_and(|id| id > 0)
        && recheck["version"] == 1
        && recheck["originalDialogueNodeId"] == final_evidence["sourceNodeId"]
        && recheck["verificationNodeId"] == resolution["sourceNodeId"]
        && recheck["verificationNodeId"]
            .as_i64()
            .zip(final_evidence["sourceNodeId"].as_i64())
            .is_some_and(|(check, original)| check > original)
        && recheck["reviewCallId"].as_i64().is_some_and(|id| id > 0);
    if objectives.is_empty()
        || objectives
            .iter()
            .any(|objective| !completed.iter().any(|id| objective.get("id") == Some(id)))
        || !resolution["sourceNodeId"].as_i64().is_some_and(|id| id > 0)
        || (resolution["sourceNodeId"] != final_evidence["sourceNodeId"] && !rechecked_completion)
        || !matches!(
            resolution["claimScope"].as_str(),
            Some("EVIDENCE_SUMMARY" | "AUTHORED_RESOLUTION")
        )
        || resolution["question"] != chapter["question"]
        || resolution["summary"] != chapter["resolution"]
        || resolution["nextHook"]["text"] != chapter["nextHook"]
        || resolution["nextHook"]["status"] != "UNVERIFIED_LEAD"
        || resolution["findingIds"] != json!(finding_ids)
        || findings.is_empty()
        || findings
            .iter()
            .any(|finding| finding["taskKey"] != resolution["taskKey"])
    {
        return None;
    }
    let all_findings = findings
        .iter()
        .chain(prior.iter())
        .cloned()
        .collect::<Vec<_>>();
    let answer = super::story_answers::earned_answer(&chapter, &all_findings).ok()?;
    if resolution.get("answer") != answer.as_ref() {
        // Neither an unearned reference nor an unexpected answer on a legacy
        // chapter is made public by a self-declared completion marker.
        return None;
    }
    // The checks above establish that this is the committed author's conclusion,
    // not that its interpretation is true. Preserve old storage and completion
    // evidence while giving every reader the same non-evidentiary meaning.
    let mut attributed = resolution.clone();
    attributed["claimScope"] = json!("AUTHORED_RESOLUTION");
    attributed["interpretationBoundary"] = json!("作者对已完成章节材料的归纳，不证明材料记载、人物说法或归纳中的身份、因果与数量判断为真；不能独立作为新证据。");
    Some(attributed)
}

/// New task evidence keeps the whole already-public reply. Legacy evidence has
/// no completeness claim, even when its text is shorter than the former limit.
pub(crate) fn npc_reply_text_is_complete(source: &Value) -> bool {
    let Some(reply) = source["text"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
    else {
        return false;
    };
    let coverage = &source["textCoverage"];
    source["source"] == "NPC_REPLY"
        && source["claimScope"] == "NPC_SAID"
        && coverage["version"] == 1
        && coverage["completeness"] == "COMPLETE"
        && coverage["storedChars"].as_u64() == Some(reply.chars().count() as u64)
        && source["anchorMatch"].get("request").map_or(
            source["anchorMatch"]["mode"] != "SEMANTIC_RECEIPT",
            |request| {
                request["npcReply"]
                    .as_str()
                    .is_some_and(|original| original.trim() == reply)
            },
        )
}

/// This only matches an independently scoped original (semantic receipt,
/// episode or frozen source); it never fetches an ancestor's current text.
pub(crate) fn npc_reply_matches_evidence(reply: &str, source: &Value) -> bool {
    let reply = reply.trim();
    let Some(stored) = source["text"].as_str().filter(|text| !text.is_empty()) else {
        return false;
    };
    if source.get("textCoverage").is_some() {
        npc_reply_text_is_complete(source) && reply == stored
    } else {
        !reply.is_empty() && reply.chars().take(4000).collect::<String>() == stored
    }
}

pub(crate) fn public_npc_reply_coverage(source: &Value) -> Value {
    let complete = npc_reply_text_is_complete(source);
    json!({"version":1,"completeness":if complete {"COMPLETE"} else {"LEGACY_UNKNOWN"},
        "storedChars":source["text"].as_str().map(|s|s.chars().count()).unwrap_or(0),
        "boundary":if complete {"完整已保存原话；仅代表该人物说过，不证明世界事实。"}
        else {"旧记录仅为已保存片段，完整性未确认，可能缺少尾部否定、条件或归属；不能据片段判定完整原话含义或未说过什么。"}})
}

/// Safe for generic narrator contexts, including old payloads. NPC context
/// builders must still keep their independent knowledge/ownership boundary.
/// Public excerpts of completed objectives, shared by ordinary narration and
/// authoring. Never expose completion anchors, semantic requests or private
/// memories. A positive source id is retained as a stored reference, not a
/// promise that a live/ancestor narrative node has been read.
pub(crate) fn public_objective_evidence(payload: &Value) -> Map<String, Value> {
    let progression = &payload["progression"];
    let mut public_records = Map::new();
    let (Some(objectives), Some(completed), Some(records)) = (
        progression["objectives"].as_array(),
        progression["completedObjectiveIds"].as_array(),
        progression["objectiveEvidence"].as_object(),
    ) else {
        return public_records;
    };
    for (id, record) in records {
        let matching = objectives
            .iter()
            .filter(|objective| objective["id"].as_str() == Some(id.as_str()))
            .collect::<Vec<_>>();
        if matching.len() != 1 {
            continue;
        }
        let objective = matching[0];
        if !completed.iter().any(|value| value.as_str() == Some(id))
            || record["objectiveId"] != *id
            || record["kind"] != objective["kind"]
            || record["targetKey"] != objective["targetKey"]
            || text(record, "targetKey").is_empty()
            || !record["sourceNodeId"].as_i64().is_some_and(|id| id > 0)
        {
            continue;
        }
        let source = &record["evidence"];
        let public = match (record["kind"].as_str(), source["source"].as_str()) {
            (Some("TALK"), Some("NPC_REPLY"))
                if source["claimScope"] == "NPC_SAID"
                    && source["text"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty()) =>
            {
                json!({"source":"NPC_REPLY","claimScope":"NPC_SAID","text":source["text"],
                    "textCoverage":public_npc_reply_coverage(source)})
            }
            (Some("INSPECT"), Some("ACTION"))
                if source["actionId"].as_str().is_some_and(|s| !s.is_empty()) =>
            {
                json!({"source":"ACTION","claimScope":"ACTION_COMPLETED","actionId":source["actionId"]})
            }
            (Some("TRAVEL"), Some("ARRIVAL")) if source["locationKey"] == record["targetKey"] => {
                json!({"source":"ARRIVAL","locationKey":source["locationKey"]})
            }
            _ => continue,
        };
        let mut projected = json!({"objectiveId":id,"kind":record["kind"],
            "targetKey":record["targetKey"],"sourceNodeId":record["sourceNodeId"],"evidence":public});
        if let Some(recheck) = record.get("recheck") {
            if record["kind"] != "TALK"
                || recheck["version"] != 1
                || recheck["originalDialogueNodeId"] != record["sourceNodeId"]
                || !recheck["verificationNodeId"]
                    .as_i64()
                    .zip(record["sourceNodeId"].as_i64())
                    .is_some_and(|(verification, original)| verification > original)
                || !recheck["reviewCallId"].as_i64().is_some_and(|id| id > 0)
            {
                continue;
            }
            projected["recheck"] = json!({"version":1,
                "originalDialogueNodeId":recheck["originalDialogueNodeId"],
                "verificationNodeId":recheck["verificationNodeId"],"reviewCallId":recheck["reviewCallId"]});
        }
        public_records.insert(id.clone(), projected);
    }
    public_records
}

pub fn sanitize_story_payload(payload: &Value) -> Value {
    let mut safe = payload.clone();
    let Some(progression) = safe.get_mut("progression").and_then(Value::as_object_mut) else {
        return safe;
    };
    progression.remove("chapter");
    progression.remove("answerPriorEvidence");
    if let Some(objectives) = progression
        .get_mut("objectives")
        .and_then(Value::as_array_mut)
    {
        for objective in objectives {
            if let Some(objective) = objective.as_object_mut() {
                objective.remove("authoredFinding");
                // Completion anchors are private rules, not narrator knowledge.
                // The selected NPC receives its own fact through a separate grant.
                objective.remove("requiredReplyText");
            }
        }
    }
    if progression.contains_key("confirmedFindings") {
        progression.insert(
            "confirmedFindings".into(),
            json!(confirmed_story_findings(payload)),
        );
    }
    progression.remove("chapterResolution");
    if let Some(resolution) = completed_story_resolution(payload) {
        progression.insert("chapterResolution".into(), resolution);
    }
    safe
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn terminal(status: &str) -> bool {
    matches!(
        status.to_ascii_uppercase().as_str(),
        "COMPLETED" | "RESOLVED" | "FAILED" | "CANCELLED"
    )
}

fn normalized_anchor(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn non_assertive_clue(text: &str) -> bool {
    if text.contains(['?', '？']) {
        return true;
    }
    let text = normalized_anchor(text);
    [
        "不知道",
        "不清楚",
        "不确定",
        "不记得",
        "不了解",
        "没听说",
        "没见过",
        "不是",
        "并非",
        "不在",
        "没在",
        "没有",
        "不存在",
        "未放",
        "没放",
        "不可能",
        "如果",
        "假如",
        "假设",
        "倘若",
        "要是",
        "也许",
        "或许",
        "可能",
        "大概",
        "难道",
        "是否",
        "是不是",
        "有没有",
        "怎么会",
        "哪里",
        "哪儿",
        "在哪",
        "无可奉告",
        "不告诉",
        "不能说",
        "不便透露",
        "别处",
        "其他地方",
        "dontknow",
        "donotknow",
        "notat",
        "notin",
        "doesnotexist",
        "maybe",
        "perhaps",
    ]
    .iter()
    .any(|cue| text.contains(cue))
}

fn relative_container_has_object(clause: &str, object: &str) -> bool {
    let Some((before, _)) = clause.split_once(object) else {
        return false;
    };
    let Some(container_phrase) = ["靠门的", "靠门", "门边的", "门边"]
        .iter()
        .find_map(|prefix| before.strip_prefix(prefix))
    else {
        return false;
    };
    let Some((container, qualifier)) = ["里有", "内有", "中有"]
        .iter()
        .find_map(|marker| container_phrase.split_once(marker))
    else {
        return false;
    };
    // Only a relative local container, not an arbitrary new destination or an
    // embedded owner/place phrase such as "我家". This is deliberately finite.
    (1..=8).contains(&container.chars().count())
        && !container.contains(['我', '你', '他', '她', '家', '的', '另'])
        && ["柜", "柜子", "抽屉", "箱", "箱子", "盒", "盒子"]
            .iter()
            .any(|noun| container.ends_with(noun))
        && matches!(qualifier, "" | "他的" | "她的" | "一份" | "那份")
}

/// A small compatibility rule for authored location/object clues, not semantic
/// entailment. Preserve literal anchors; allow only short "X的Y" clues whose X
/// is a known location or an explicit spatial noun phrase. Never join paragraphs.
fn reply_anchor_evidence(
    context: &RuntimeActionResolverContext,
    reply: &str,
    anchor: &str,
) -> Option<Value> {
    let normalized = normalized_anchor(anchor);
    if normalized.is_empty() {
        return None;
    }
    let parts = normalized.split_once('的').filter(|(place, object)| {
        [*place, *object]
            .iter()
            .all(|part| (2..=24).contains(&part.chars().count()))
            && !object.contains('的')
            && (context.entities.iter().any(|entity| {
                entity.entity_type == "LOCATION" && normalized_anchor(&entity.name) == *place
            }) || ["旁", "边", "里", "内", "附近", "门口"]
                .iter()
                .any(|suffix| place.ends_with(suffix)))
    });
    for paragraph in reply.lines().map(str::trim).filter(|text| !text.is_empty()) {
        let clauses = paragraph
            .split_inclusive(['。', '.', '！', '!', '？', '?', '；', ';', '，', ','])
            .map(|raw| (raw, normalized_anchor(raw)))
            .filter(|(_, text)| !text.is_empty())
            .collect::<Vec<_>>();
        // Unknown facts or advice elsewhere in the paragraph must not cancel
        // an explicit clue. Apply conservative rejection to clue-bearing clauses.
        if clauses.iter().any(|(raw, clause)| {
            (clause.contains(&normalized)
                || parts.is_some_and(|(place, object)| {
                    clause.contains(place) || clause.contains(object)
                }))
                && non_assertive_clue(raw)
        }) {
            continue;
        }
        let relation_cues = ["在", "留有", "存有", "放着", "藏着", "留下", "来自", "传来"];
        for (index, (_, clause)) in clauses.iter().enumerate() {
            if !clause.contains(&normalized) {
                continue;
            }
            // A bare noun followed immediately by "I don't know" is not a clue.
            if !relation_cues.iter().any(|cue| clause.contains(cue))
                && clauses
                    .get(index + 1)
                    .is_some_and(|(next, _)| non_assertive_clue(next))
            {
                continue;
            }
            return Some(json!({"mode":"CONTIGUOUS","anchors":[anchor],"text":paragraph}));
        }
        let text = normalized_anchor(paragraph);
        let Some((place, object)) = parts else {
            continue;
        };
        let (Some(place_start), Some(object_start)) = (text.find(place), text.find(object)) else {
            continue;
        };
        let start = place_start.min(object_start);
        let end = (place_start + place.len()).max(object_start + object.len());
        if text[start..end].chars().count() > 120 || paragraph.chars().count() > 400 {
            continue;
        }
        let joined = clauses.iter().any(|(_, clause)| {
            let (Some(location), Some(item)) = (clause.find(place), clause.find(object)) else {
                return false;
            };
            let between = if location < item {
                clause.get(location + place.len()..item)
            } else {
                clause.get(item + object.len()..location)
            };
            between.is_some_and(|between| relation_cues.iter().any(|cue| between.contains(cue)))
        });
        // Across clauses, require a location statement and an object-placement
        // statement; mere co-occurrence ("仓库很旧，记录有三页") is insufficient.
        let located = clauses.iter().any(|(_, clause)| {
            clause
                .find(place)
                .is_some_and(|index| clause[..index].ends_with('在'))
        });
        let placed = clauses.iter().any(|(_, clause)| {
            clause.find(object).is_some_and(|index| {
                let after = &clause[index + object.len()..];
                // A different destination (even one absent from the graph, e.g.
                // "我家") is not evidence for this location. Accept only explicit
                // local references or relative containers, like the real reply's
                // "放在靠门的铁皮柜里".
                after.split_once('在').is_some_and(|(_, destination)| {
                    [
                        "里面", "那里", "那儿", "这里", "这儿", "其中", "靠门", "门边", "进门",
                    ]
                    .iter()
                    .any(|prefix| destination.starts_with(prefix))
                }) && !context
                    .entities
                    .iter()
                    .filter(|entity| entity.entity_type == "LOCATION")
                    .map(|entity| normalized_anchor(&entity.name))
                    .any(|name| name != place && clause.contains(&name))
            })
        });
        // The inverse local-container form: "X晚上不上锁，靠门的柜里有Y".
        // Require adjacent clauses and an explicit location topic; do not stitch
        // a later, unrelated container mention onto an earlier place name.
        let adjacent_container = clauses.windows(2).any(|pair| {
            pair[0].1.starts_with(place) && relative_container_has_object(&pair[1].1, object)
        });
        if joined || (located && placed) || adjacent_container {
            let mode = if adjacent_container {
                "ADJACENT_LOCAL_CONTAINER"
            } else {
                "LOCAL_LOCATION_OBJECT"
            };
            return Some(json!({"mode":mode,"anchors":[place,object],"text":paragraph}));
        }
    }
    None
}

fn entity_patch(entity: &InteractiveEntitySummaryDto, status: &str, payload: Value) -> Value {
    json!({"entityType":entity.entity_type,"entityKey":entity.entity_key,
        "name":entity.name,"summary":entity.summary,"status":status,"payload":payload})
}

fn current_location_key(context: &RuntimeActionResolverContext) -> Option<&str> {
    let player = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == context.player_entity_key)?;
    context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        })
        .find_map(|relation| {
            context.entities.iter().find(|entity| {
                entity.id == relation.to_entity_id && entity.entity_type == "LOCATION"
            })
        })
        .map(|entity| entity.entity_key.as_str())
        .or_else(|| {
            context
                .entities
                .iter()
                .find(|entity| {
                    entity.entity_type == "LOCATION" && entity.name == context.current_scene
                })
                .map(|entity| entity.entity_key.as_str())
        })
}

fn action_still_allowed(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
) -> bool {
    // Re-resolve against the supplied branch graph so stale/locked UI actions
    // and authored free choices cannot impersonate a targeted task action.
    action.availability.available
        && resolve_dynamic_actions(context).iter().any(|current| {
            current.availability.available
                && current.id == action.id
                && current.intent == action.intent
                && current.target_actor_key == action.target_actor_key
                && current.target_task_key == action.target_task_key
                && current.target_location_key == action.target_location_key
        })
}

fn talk_target_is_present(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
    target: &InteractiveEntitySummaryDto,
) -> bool {
    if target.entity_type != "ACTOR"
        || action.target_actor_key.as_deref() != Some(target.entity_key.as_str())
        || !matches!(
            action.intent.to_ascii_lowercase().as_str(),
            "talk" | "dialogue" | "ask" | "speak" | "chat"
        )
    {
        return false;
    }
    let Some(location_key) = current_location_key(context) else {
        return false;
    };
    let Some(location) = context
        .entities
        .iter()
        .find(|entity| entity.entity_type == "LOCATION" && entity.entity_key == location_key)
    else {
        return false;
    };
    context.relations.iter().any(|relation| {
        relation.relation_type == "ACTOR_AT"
            && relation.status == "ACTIVE"
            && relation.from_entity_id == target.id
            && relation.to_entity_id == location.id
    })
}

struct EligibleNpcClue<'a> {
    task: &'a InteractiveEntitySummaryDto,
    objective: &'a Value,
    npc: &'a InteractiveEntitySummaryDto,
    anchor: &'a str,
}

fn eligible_npc_clue<'a>(
    context: &'a RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> Option<EligibleNpcClue<'a>> {
    let action = selected_action?;
    if !action_still_allowed(context, action) {
        return None;
    }
    let task = context.entities.iter().find(|entity| {
        entity.entity_type == "TASK" && entity.name.trim() == context.current_task.trim()
    })?;
    if !matches!(task.status.as_str(), "ACTIVE" | "IN_PROGRESS") {
        return None;
    }
    let progression = task.payload.get("progression")?;
    let objectives = objectives(progression).ok()?;
    let completed = match progression.get("completedObjectiveIds") {
        Some(value) => value.as_array()?.as_slice(),
        None => &[],
    };
    if completed.iter().any(|id| {
        !id.is_string()
            || !objectives
                .iter()
                .any(|objective| objective.get("id") == Some(id))
    }) {
        return None;
    }
    let objective = objectives
        .iter()
        .find(|objective| !completed.iter().any(|id| objective.get("id") == Some(id)))?;
    if text(objective, "kind").to_ascii_uppercase() != "TALK" {
        return None;
    }
    let target_key = text(objective, "targetKey");
    let target = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == target_key)?;
    if !talk_target_is_present(context, action, target) {
        return None;
    }
    let anchor = objective.get("requiredReplyText")?.as_str()?;
    if anchor.trim().is_empty() {
        return None;
    }
    Some(EligibleNpcClue {
        task,
        objective,
        npc: target,
        anchor,
    })
}

/// Prepare a semantic question only for this turn's next eligible NPC clue.
/// The result carries exact source text so a later decision cannot be reused for
/// another objective, NPC or reply. Calling this function never changes state.
pub fn pending_npc_clue_request(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    reply: &str,
) -> Option<NpcClueRequest> {
    let reply = reply.trim();
    if reply.is_empty() {
        return None;
    }
    let clue = eligible_npc_clue(context, selected_action)?;
    Some(NpcClueRequest {
        task_key: clue.task.entity_key.clone(),
        objective_id: text(clue.objective, "id"),
        target_key: clue.npc.entity_key.clone(),
        required_reply_text: clue.anchor.to_string(),
        required_information: owned_disclosable_fact(&clue),
        npc_reply: reply.to_string(),
        player_line: None,
    })
}

/// The current authored TALK goal permits telling this one owned fact. Other
/// knowledge, future goals and arbitrary object fields are not disclosure grants.
pub fn pending_npc_disclosure(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> Option<String> {
    let clue = eligible_npc_clue(context, selected_action)?;
    owned_disclosable_fact(&clue)
}

fn owned_disclosable_fact(clue: &EligibleNpcClue<'_>) -> Option<String> {
    owned_npc_facts(&clue.npc.payload)
        .into_iter()
        .find(|fact| fact.contains(clue.anchor.trim()))
}

/// Flat, bounded facts only; object metadata is never a disclosure grant.
pub(crate) fn owned_npc_facts(payload: &Value) -> Vec<String> {
    let Some(known) = payload
        .get("knownFacts")
        .or_else(|| payload.pointer("/profile/knownFacts"))
    else {
        return Vec::new();
    };
    let plain_fact = |fact: &str| {
        let fact = fact.trim();
        // Do not promote a document or mixed multiline notes as a single fact.
        (!fact.is_empty() && fact.chars().count() <= 512 && !fact.contains(['\r', '\n']))
            .then(|| fact.to_string())
    };
    match known {
        Value::String(fact) => plain_fact(fact).into_iter().collect(),
        Value::Array(facts) if facts.iter().all(Value::is_string) => facts
            .iter()
            .filter_map(Value::as_str)
            .filter_map(plain_fact)
            .collect(),
        _ => Vec::new(),
    }
}

/// A generic SELF observation has no location target and cannot establish that
/// the player investigated a task's site (for example, reading a personal file).
pub(crate) fn targets_location_inspection(
    action: &RuntimeResolvedAction,
    location_key: &str,
) -> bool {
    action.target_location_key.as_deref() == Some(location_key)
        && matches!(
            action.intent.to_ascii_lowercase().as_str(),
            "inspect" | "observe" | "investigate" | "inspect_location"
        )
}

fn inspect_target_matches(
    context: &RuntimeActionResolverContext,
    task: &InteractiveEntitySummaryDto,
    action: &RuntimeResolvedAction,
    target: &InteractiveEntitySummaryDto,
) -> bool {
    let intent = action.intent.to_ascii_lowercase();
    (target.entity_type == "TASK"
        && target.entity_key == task.entity_key
        && action.target_task_key.as_deref() == Some(target.entity_key.as_str())
        && intent == "inspect_task")
        || (target.entity_type == "LOCATION"
            && current_location_key(context) == Some(target.entity_key.as_str())
            && targets_location_inspection(action, &target.entity_key))
}

fn inspect_objective_matches(
    context: &RuntimeActionResolverContext,
    task: &InteractiveEntitySummaryDto,
    objective: &Value,
    action: &RuntimeResolvedAction,
    target: &InteractiveEntitySummaryDto,
) -> bool {
    if let Some(tool) = objective.get("toolAction") {
        target.entity_type == "LOCATION"
            && authored_chapter(&task.payload["progression"]["chapter"]).is_ok()
            && authored_finding(&objective["authoredFinding"]).is_ok()
            && matches_authored_tool_action(context, action, &target.entity_key, tool)
    } else {
        inspect_target_matches(context, task, action, target)
    }
}

/// A legacy INSPECT objective records an admitted inspection action, not a new
/// model-discovered fact. The command additionally checks the scene/event gate,
/// absence of effects, and a public description before using a local result.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingLocalInspection {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub task_key: String,
    pub objective_id: String,
    pub location_key: String,
}

pub(crate) fn pending_local_inspection(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> Option<PendingLocalInspection> {
    let action = selected_action?;
    if !matches!(action.kind.as_str(), "LOCATION" | "INTERACT")
        || action.is_dialogue_action
        || action.target_actor_key.is_some()
        || action.target_actor_name.is_some()
        || action.target_item_key.is_some()
        || action.target_item_name.is_some()
        || action.target_task_key.is_some()
        || action.target_task_name.is_some()
        || !action_still_allowed(context, action)
    {
        return None;
    }
    let player = context.entities.iter().find(|entity| {
        entity.entity_type == "ACTOR" && entity.entity_key == context.player_entity_key
    })?;
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    if player.worldbook_id <= 0
        || player.branch_id <= 0
        || context.entities.iter().any(|entity| {
            entity.worldbook_id != player.worldbook_id
                || entity.branch_id != player.branch_id
                || !ids.insert(entity.id)
                || !keys.insert(entity.entity_key.as_str())
        })
    {
        return None;
    }
    let mut tasks = context.entities.iter().filter(|entity| {
        entity.entity_type == "TASK" && entity.name.trim() == context.current_task.trim()
    });
    let task = tasks.next()?;
    if tasks.next().is_some() || !matches!(task.status.as_str(), "ACTIVE" | "IN_PROGRESS") {
        return None;
    }
    let progression = &task.payload["progression"];
    // New chapters and malformed authoring records stay on their existing
    // dedicated path. Never turn a missing authored discovery into a success.
    if progression.get("chapter").is_some() {
        return None;
    }
    let objectives = objectives(progression).ok()?;
    if objectives.iter().any(|objective| {
        objective.get("authoredFinding").is_some() || objective.get("toolAction").is_some()
    }) {
        return None;
    }
    let completed = progression["completedObjectiveIds"].as_array()?;
    let mut completed_ids = HashSet::new();
    if completed.iter().any(|id| {
        !id.is_string()
            || !completed_ids.insert(id.as_str().unwrap_or_default())
            || !objectives
                .iter()
                .any(|objective| objective.get("id") == Some(id))
    }) {
        return None;
    }
    let objective = objectives
        .iter()
        .find(|objective| !completed.iter().any(|id| objective.get("id") == Some(id)))?;
    if text(objective, "kind") != "INSPECT" {
        return None;
    }
    let target = context.entities.iter().find(|entity| {
        entity.entity_type == "LOCATION" && entity.entity_key == text(objective, "targetKey")
    })?;
    // This local shortcut needs positive location evidence. Do not use the
    // legacy scene-name fallback when ACTOR_AT is absent or contradictory.
    let positions = context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        })
        .collect::<Vec<_>>();
    if positions.len() != 1
        || positions[0].to_entity_id != target.id
        || target.name != context.current_scene
        || !inspect_target_matches(context, task, action, target)
    {
        return None;
    }
    Some(PendingLocalInspection {
        worldbook_id: player.worldbook_id,
        branch_id: player.branch_id,
        task_key: task.entity_key.clone(),
        objective_id: text(objective, "id"),
        location_key: target.entity_key.clone(),
    })
}

/// Only this turn's next, allowed, local inspection may reveal an authored
/// artifact. Merely travelling to it or asking an NPC does not grant knowledge.
pub fn pending_story_finding(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> Option<StoryFinding> {
    let action = selected_action?;
    if !action_still_allowed(context, action) {
        return None;
    }
    let task = context.entities.iter().find(|entity| {
        entity.entity_type == "TASK" && entity.name.trim() == context.current_task.trim()
    })?;
    if !matches!(task.status.as_str(), "ACTIVE" | "IN_PROGRESS") {
        return None;
    }
    let progression = &task.payload["progression"];
    authored_chapter(&progression["chapter"]).ok()?;
    let objectives = objectives(progression).ok()?;
    let completed = progression["completedObjectiveIds"].as_array()?;
    if completed.iter().any(|id| {
        !id.is_string()
            || !objectives
                .iter()
                .any(|objective| objective.get("id") == Some(id))
    }) {
        return None;
    }
    let objective = objectives
        .iter()
        .find(|objective| !completed.iter().any(|id| objective.get("id") == Some(id)))?;
    if text(objective, "kind") != "INSPECT" {
        return None;
    }
    let target = context.entities.iter().find(|entity| {
        entity.entity_key == text(objective, "targetKey") && entity.entity_type == "LOCATION"
    })?;
    if !inspect_objective_matches(context, task, objective, action, target) {
        return None;
    }
    let finding = authored_finding(&objective["authoredFinding"]).ok()?;
    Some(StoryFinding {
        task_key: task.entity_key.clone(),
        objective_id: text(objective, "id"),
        location_key: target.entity_key.clone(),
        id: text(&finding, "id"),
        title: text(&finding, "title"),
        content: text(&finding, "content"),
    })
}

/// Attach the real inserted node id inside the caller's transaction, before
/// applying the trusted patch. Only records created by this outcome are stamped.
pub fn finalize_story_progression_source(
    outcome: &mut StoryProgressionOutcome,
    node_id: i64,
) -> Result<(), String> {
    if node_id <= 0 {
        return Err("章节结果缺少有效来源节点".into());
    }
    for change in &mut outcome.changes {
        if !matches!(
            change.kind.as_str(),
            "OBJECTIVE_COMPLETED" | "DISCOVERY_CONFIRMED" | "CHAPTER_RESOLVED"
        ) {
            continue;
        }
        let evidence = change.evidence.as_mut().ok_or("章节结果缺少来源审计")?;
        if evidence["sourceNodeId"]
            .as_i64()
            .is_some_and(|existing| existing != node_id)
        {
            return Err("章节结果已绑定其他来源节点".into());
        }
        evidence["sourceNodeId"] = json!(node_id);
        let patch = outcome.state_proposal["entities"]
            .as_array_mut()
            .and_then(|patches| {
                patches
                    .iter_mut()
                    .find(|patch| patch["entityKey"] == change.entity_key)
            })
            .ok_or("章节结果缺少任务状态提交")?;
        if change.kind == "OBJECTIVE_COMPLETED" {
            let objective_id = text(evidence, "objectiveId");
            if objective_id.is_empty() {
                return Err("任务证据缺少目标来源".into());
            }
            patch["payload"]["progression"]["objectiveEvidence"][&objective_id]["sourceNodeId"] =
                json!(node_id);
        } else if change.kind == "DISCOVERY_CONFIRMED" {
            let id = text(evidence, "id");
            let finding = patch["payload"]["progression"]["confirmedFindings"]
                .as_array_mut()
                .and_then(|findings| {
                    findings
                        .iter_mut()
                        .find(|finding| text(finding, "id") == id)
                })
                .ok_or("章节结果缺少发现记录")?;
            finding["sourceNodeId"] = json!(node_id);
            let objective_id = text(evidence, "objectiveId");
            patch["payload"]["progression"]["objectiveEvidence"][&objective_id]["sourceNodeId"] =
                json!(node_id);
        } else {
            patch["payload"]["progression"]["chapterResolution"]["sourceNodeId"] = json!(node_id);
        }
    }
    // This must follow all source stamps: the final objective may itself be the
    // investigation that earns the last material. Re-derive from the same strict
    // public observation reader used after storage, never from authored text alone.
    for change in outcome
        .changes
        .iter_mut()
        .filter(|change| change.kind == "CHAPTER_RESOLVED")
    {
        let patch = outcome.state_proposal["entities"]
            .as_array_mut()
            .and_then(|patches| {
                patches
                    .iter_mut()
                    .find(|patch| patch["entityKey"] == change.entity_key)
            })
            .ok_or("章节结果缺少任务状态提交")?;
        let payload = &mut patch["payload"];
        let chapter = authored_chapter(&payload["progression"]["chapter"])?;
        if chapter.get("answer").is_none() {
            continue;
        }
        let objectives = payload["progression"]["objectives"]
            .as_array()
            .ok_or("章节缺少目标")?;
        let prior = super::story_answers::frozen_prior_findings(payload)?;
        super::story_answers::validate_answer_bindings_with_prior(&chapter, objectives, &prior)?;
        let findings = confirmed_story_findings(payload);
        if findings
            .iter()
            .any(|finding| finding["taskKey"] != change.entity_key)
        {
            return Err("章节解答材料不属于当前任务".into());
        }
        let all_findings = findings.into_iter().chain(prior).collect::<Vec<_>>();
        if let Some(answer) = super::story_answers::earned_answer(&chapter, &all_findings)? {
            payload["progression"]["chapterResolution"]["answer"] = answer.clone();
            change.evidence.as_mut().ok_or("章节结果缺少来源审计")?["answer"] = answer;
        }
    }
    Ok(())
}

/// Recheck an already saved utterance, without replaying the underlying action.
/// The caller proves the original node/owner/request and holds a fresh CAS.
/// Local progression still performs the identical objective/target/.90 checks.
pub(crate) fn prepare_npc_clue_recheck_progression(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
    decision: &NpcClueDecision,
    original_node_id: i64,
    verification_node_id: i64,
    review_call_id: i64,
) -> Result<StoryProgressionOutcome, String> {
    if original_node_id <= 0 || verification_node_id <= original_node_id || review_call_id <= 0 {
        return Err("原话复核缺少有效的独立来源节点或核验收据".into());
    }
    let mut outcome = prepare_story_progression(
        context,
        &StoryTurnEvidence {
            selected_action: Some(action),
            npc_reply: Some(&decision.request.npc_reply),
            npc_clue_decision: Some(decision),
            narrative_prose: &decision.request.npc_reply,
            destination_location_key: None,
        },
    )?;
    let completed: Vec<_> = outcome
        .changes
        .iter()
        .filter(|c| c.kind == "OBJECTIVE_COMPLETED")
        .collect();
    if completed.len() != 1
        || completed[0].entity_key != decision.request.task_key
        || completed[0].evidence.as_ref().is_none_or(|e| {
            e["kind"] != "TALK"
                || e["objectiveId"] != decision.request.objective_id
                || e["targetKey"] != decision.request.target_key
        })
    {
        return Err("原话尚未通过当前交谈目标的本地核验".into());
    }
    finalize_story_progression_source(&mut outcome, verification_node_id)?;
    let change = outcome
        .changes
        .iter_mut()
        .find(|c| c.kind == "OBJECTIVE_COMPLETED")
        .unwrap();
    let evidence = change.evidence.as_mut().unwrap();
    evidence["sourceNodeId"] = json!(original_node_id);
    evidence["recheck"] = json!({"version":1,"originalDialogueNodeId":original_node_id,
        "verificationNodeId":verification_node_id,"reviewCallId":review_call_id});
    let patch = outcome.state_proposal["entities"]
        .as_array_mut()
        .and_then(|entities| {
            entities
                .iter_mut()
                .find(|e| e["entityKey"] == decision.request.task_key)
        })
        .ok_or("原话复核缺少任务提交")?;
    patch["payload"]["progression"]["objectiveEvidence"][&decision.request.objective_id] =
        evidence.clone();
    Ok(outcome)
}

fn objective_evidence(
    context: &RuntimeActionResolverContext,
    task: &InteractiveEntitySummaryDto,
    objective: &Value,
    turn: &StoryTurnEvidence,
) -> Option<Value> {
    let action = turn.selected_action?;
    if turn.narrative_prose.trim().is_empty() || !action_still_allowed(context, action) {
        return None;
    }
    let target_key = text(objective, "targetKey");
    let target = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == target_key)?;
    let kind = text(objective, "kind").to_ascii_uppercase();
    let source = match kind.as_str() {
        "TALK" if talk_target_is_present(context, action, target) => {
            // Objective evidence must establish an in-person conversation even
            // when a custom action template omitted SAME_LOCATION.
            let raw_reply = turn.npc_reply?;
            let full_reply = raw_reply.trim();
            if full_reply.is_empty() {
                return None;
            }
            // This records what the NPC said, not whether the claim is true.
            let reply = full_reply;
            let anchor = text(objective, "requiredReplyText");
            let anchor_match = if let Some(decision) = turn.npc_clue_decision {
                // 玩家那句话只是判定时的上下文，随判定一起带回；其余字段仍须与本轮逐一对上
                let expected = pending_npc_clue_request(context, Some(action), full_reply)?
                    .with_player_line(decision.request.player_line.as_deref());
                if decision.request != expected
                    || expected.task_key != task.entity_key
                    || expected.objective_id != text(objective, "id")
                    || !decision.probability.is_finite()
                    || !(decision.request.acceptance_threshold()..=1.0).contains(&decision.probability)
                    || decision.model.trim().is_empty()
                {
                    return None;
                }
                Some(json!({"mode":"SEMANTIC_RECEIPT","model":decision.model,
                    "probability":decision.probability,"request":decision.request}))
            } else if anchor.is_empty() {
                None
            } else {
                Some(reply_anchor_evidence(context, reply, &anchor)?)
            };
            json!({"source":"NPC_REPLY","text":reply,"claimScope":"NPC_SAID","anchorMatch":anchor_match,
                "textCoverage":{"version":1,"completeness":"COMPLETE","storedChars":reply.chars().count()}})
        }
        "INSPECT" => {
            if !inspect_objective_matches(context, task, objective, action, target)
                || turn.npc_reply.is_some()
            {
                return None;
            }
            let mut evidence = json!({"source":"ACTION","actionId":action.id,"text":turn.narrative_prose.chars().take(4000).collect::<String>()});
            if let Some(tool) = objective.get("toolAction") {
                evidence["toolAction"] = authored_tool_action(tool).ok()?;
            }
            evidence
        }
        "TRAVEL"
            if target.entity_type == "LOCATION"
                && matches!(action.intent.as_str(), "travel" | "force_travel" | "risk")
                && action.target_location_key.as_deref() == Some(target_key.as_str())
                && turn.destination_location_key == Some(target_key.as_str())
                && turn.npc_reply.is_none() =>
        {
            json!({"source":"ARRIVAL","actionId":action.id,"locationKey":target_key})
        }
        _ => return None,
    };
    Some(
        json!({"kind":kind,"targetKey":target_key,"objectiveId":text(objective,"id"),"evidence":source}),
    )
}

fn objectives(progression: &Value) -> Result<&Vec<Value>, String> {
    if progression.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("任务 progression 版本无效，请修正已发布的任务目标".into());
    }
    let objectives = progression
        .get("objectives")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .ok_or("任务 progression 缺少可验证目标")?;
    let mut ids = HashSet::new();
    for objective in objectives {
        let id = text(objective, "id");
        if id.is_empty()
            || !ids.insert(id)
            || text(objective, "targetKey").is_empty()
            || !matches!(
                text(objective, "kind").to_ascii_uppercase().as_str(),
                "TALK" | "INSPECT" | "TRAVEL"
            )
        {
            return Err("任务 progression 含无效、重复或不支持的目标".into());
        }
        if let Some(tool) = objective.get("toolAction") {
            authored_tool_action(tool)?;
            if text(objective, "kind") != "INSPECT"
                || authored_finding(&objective["authoredFinding"]).is_err()
                || authored_chapter(&progression["chapter"]).is_err()
            {
                return Err("工具调查必须是带调查发现和所属章节的地点 INSPECT 目标".into());
            }
        }
    }
    Ok(objectives)
}

fn pending_objective(progression: &Value) -> Option<String> {
    let completed = progression
        .get("completedObjectiveIds")
        .and_then(Value::as_array);
    progression
        .get("objectives")
        .and_then(Value::as_array)?
        .iter()
        .find(|objective| {
            !completed.is_some_and(|items| {
                items
                    .iter()
                    .any(|id| id.as_str() == Some(text(objective, "id").as_str()))
            })
        })
        .map(|objective| {
            let description = text(objective, "description");
            if description.is_empty() {
                text(objective, "id")
            } else {
                description
            }
        })
}

pub fn prepare_story_progression(
    context: &RuntimeActionResolverContext,
    turn: &StoryTurnEvidence,
) -> Result<StoryProgressionOutcome, String> {
    let mut outcome = StoryProgressionOutcome {
        state_proposal: json!({"entities":[],"relations":[]}),
        next_task_name: None,
        changes: Vec::new(),
        current_objective: None,
        narrative_addendum: None,
    };
    let Some(task) = context.entities.iter().find(|entity| {
        entity.entity_type == "TASK" && entity.name.trim() == context.current_task.trim()
    }) else {
        return Ok(outcome);
    };
    if terminal(&task.status) {
        return Ok(outcome);
    }
    let Some(progression) = task.payload.get("progression") else {
        return Ok(outcome);
    };
    let chapter = progression
        .get("chapter")
        .map(authored_chapter)
        .transpose()?;
    if chapter.is_some() && !matches!(task.status.as_str(), "ACTIVE" | "IN_PROGRESS") {
        return Ok(outcome);
    }
    let objectives = objectives(progression)?;
    if task.payload["source"] != "WORLD_TEMPLATE" {
        if let Some(chapter) = &chapter {
            let prior = super::story_answers::frozen_prior_findings(&task.payload)?;
            super::story_answers::validate_answer_bindings_with_prior(chapter, objectives, &prior)?;
        }
    }
    if progression
        .get("completedObjectiveIds")
        .is_some_and(|value| !value.is_array())
        || progression
            .get("unlockLocationKeys")
            .is_some_and(|value| !value.is_array())
    {
        return Err("任务进度或解锁地点记录必须为数组".into());
    }
    let mut completed = progression
        .get("completedObjectiveIds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if completed.iter().any(|id| {
        !id.is_string()
            || !objectives
                .iter()
                .any(|objective| objective.get("id") == Some(id))
    }) {
        return Err("任务已完成目标记录不属于当前任务定义".into());
    }
    outcome.current_objective = pending_objective(progression);
    let Some(objective) = objectives
        .iter()
        .find(|objective| !completed.iter().any(|id| objective.get("id") == Some(id)))
    else {
        return Ok(outcome);
    };
    let Some(evidence) = objective_evidence(context, task, objective, turn) else {
        return Ok(outcome);
    };
    let objective_id = text(objective, "id");
    completed.push(json!(objective_id));
    // An unrelated/free-input turn neither requires nor earns a dependency.
    // Once a real objective matches, freeze actual earlier observations in the
    // same trusted task patch; this is never part of world creation.
    let mut payload = super::story_answers::prepare_initial_answer_payload(context, task)?;
    if task.payload["source"] == "WORLD_TEMPLATE" {
        if let Some(chapter) = &chapter {
            let prior = super::story_answers::frozen_prior_findings(&payload)?;
            super::story_answers::validate_answer_bindings_with_prior(chapter, objectives, &prior)?;
        }
    }
    payload["progression"]["completedObjectiveIds"] = json!(completed);
    if !payload["progression"]["objectiveEvidence"].is_object() {
        payload["progression"]["objectiveEvidence"] = json!({});
    }
    payload["progression"]["objectiveEvidence"][&objective_id] = evidence.clone();
    let mut narrative_addenda = Vec::new();
    if objective
        .get("authoredFinding")
        .is_some_and(|value| !value.is_null())
    {
        let finding = pending_story_finding(context, turn.selected_action)
            .ok_or("当前行动不能取得该章节的调查发现")?;
        if finding.task_key != task.entity_key || finding.objective_id != objective_id {
            return Err("调查发现与当前任务目标不匹配".into());
        }
        let mut confirmed = match progression.get("confirmedFindings") {
            Some(value) => value
                .as_array()
                .cloned()
                .ok_or("已确认发现记录必须为数组")?,
            None => Vec::new(),
        };
        if confirmed.iter().any(|old| {
            text(old, "id") == finding.id
                || normalized_anchor(&text(old, "content")) == normalized_anchor(&finding.content)
        }) {
            return Err("调查发现已取得，不能重复归档".into());
        }
        let mut record = serde_json::to_value(&finding).map_err(|_| "记录调查发现失败")?;
        record["claimScope"] = json!("OBSERVED_ARTIFACT");
        record["sourceNodeId"] = Value::Null;
        confirmed.push(record.clone());
        payload["progression"]["confirmedFindings"] = json!(confirmed);
        narrative_addenda.push(format!("调查发现：{}\n{}", finding.title, finding.content));
        outcome.changes.push(StoryProgressionChange {
            kind: "DISCOVERY_CONFIRMED".into(),
            entity_key: task.entity_key.clone(),
            description: format!("取得线索：{}", finding.title),
            evidence: Some(record),
        });
    }
    outcome.changes.push(StoryProgressionChange {
        kind: "OBJECTIVE_COMPLETED".into(),
        entity_key: task.entity_key.clone(),
        description: format!(
            "完成目标：{}",
            outcome
                .current_objective
                .as_deref()
                .unwrap_or(&objective_id)
        ),
        evidence: Some(evidence),
    });
    outcome.current_objective = pending_objective(&payload["progression"]);
    let finished = outcome.current_objective.is_none();
    let mut patches = Vec::new();
    if finished {
        if let Some(chapter) = chapter {
            let findings = payload["progression"]["confirmedFindings"]
                .as_array()
                .ok_or("章节完成前缺少已确认发现")?;
            let expected = objectives
                .iter()
                .filter(|objective| {
                    objective
                        .get("authoredFinding")
                        .is_some_and(|value| !value.is_null())
                })
                .collect::<Vec<_>>();
            if expected.is_empty()
                || expected.iter().any(|objective| {
                    !findings.iter().any(|finding| {
                        text(finding, "objectiveId") == text(objective, "id")
                            && ["id", "title", "content"].iter().all(|key| {
                                objective["authoredFinding"].get(*key) == finding.get(*key)
                            })
                    })
                })
            {
                return Err("章节完成前必须实际取得全部计划线索".into());
            }
            let resolution = json!({"taskKey":task.entity_key,"question":chapter["question"],"summary":chapter["resolution"],
                "claimScope":"AUTHORED_RESOLUTION","findingIds":findings.iter().map(|finding| finding["id"].clone()).collect::<Vec<_>>(),
                "nextHook":{"text":chapter["nextHook"],"status":"UNVERIFIED_LEAD"},"sourceNodeId":null});
            payload["progression"]["chapterResolution"] = resolution.clone();
            narrative_addenda.push(format!(
                "阶段结局：{}\n后续线索（待验证）：{}",
                text(&chapter, "resolution"),
                text(&chapter, "nextHook")
            ));
            if let Some(answer) = super::story_answers::answer_text(&chapter)? {
                narrative_addenda.push(answer);
            }
            outcome.changes.push(StoryProgressionChange {
                kind: "CHAPTER_RESOLVED".into(),
                entity_key: task.entity_key.clone(),
                description: format!("阶段结局：{}", text(&chapter, "resolution")),
                evidence: Some(resolution),
            });
        }
        payload["eventStatus"] = json!("RESOLVED");
        payload["lockedActionIds"] = json!([]);
        if !payload["eventLifecycle"].is_object() {
            payload["eventLifecycle"] = json!({});
        }
        for (key, value) in [
            ("status", json!("RESOLVED")),
            ("phase", json!("COMPLETED")),
            ("activeEventKey", Value::Null),
            ("lockedActionIds", json!([])),
            ("cooldownUntil", Value::Null),
        ] {
            payload["eventLifecycle"][key] = value;
        }
        outcome.changes.push(StoryProgressionChange {
            kind: "TASK_COMPLETED".into(),
            entity_key: task.entity_key.clone(),
            description: format!("任务完成：{}", task.name),
            evidence: None,
        });
        if let Some(keys) = progression
            .get("unlockLocationKeys")
            .and_then(Value::as_array)
        {
            for key in keys {
                let key = key.as_str().ok_or("任务解锁地点标识无效")?;
                let location = context
                    .entities
                    .iter()
                    .find(|entity| entity.entity_type == "LOCATION" && entity.entity_key == key)
                    .ok_or("任务引用了不存在的解锁地点")?;
                let has_route = context.relations.iter().any(|relation| {
                    relation.relation_type == "LOCATION_CONNECTS"
                        && relation.status == "ACTIVE"
                        && ((relation.to_entity_id == location.id
                            && context.entities.iter().any(|entity| {
                                entity.id == relation.from_entity_id
                                    && entity.entity_type == "LOCATION"
                                    && entity.id != location.id
                            }))
                            || (relation.from_entity_id == location.id
                                && context.entities.iter().any(|entity| {
                                    entity.id == relation.to_entity_id
                                        && entity.entity_type == "LOCATION"
                                        && entity.id != location.id
                                })))
                });
                if !has_route || matches!(location.status.as_str(), "DESTROYED" | "HIDDEN") {
                    return Err("任务不能解锁无已知连接或不可用的地点".into());
                }
                let mut location_payload = location.payload.clone();
                location_payload["unlocked"] = json!(true);
                location_payload["isUnlocked"] = json!(true);
                patches.push(entity_patch(location, "ACTIVE", location_payload));
                outcome.changes.push(StoryProgressionChange {
                    kind: "LOCATION_UNLOCKED".into(),
                    entity_key: location.entity_key.clone(),
                    description: format!("地点已解锁：{}", location.name),
                    evidence: None,
                });
            }
        }
        let next_key = text(progression, "nextTaskKey");
        if !next_key.is_empty() {
            let next = context
                .entities
                .iter()
                .find(|entity| entity.entity_type == "TASK" && entity.entity_key == next_key)
                .ok_or("任务引用了不存在的后续任务")?;
            if next.id == task.id || terminal(&next.status) {
                return Err("任务不能循环激活自身或已结束的后续任务".into());
            }
            let mut next_payload = next.payload.clone();
            if !next_payload["eventLifecycle"].is_object() {
                next_payload["eventLifecycle"] = json!({});
            }
            next_payload["eventLifecycle"]["status"] = json!("ACTIVE");
            next_payload["eventStatus"] = json!("ACTIVE");
            outcome.current_objective = next_payload.get("progression").and_then(pending_objective);
            patches.push(entity_patch(next, "ACTIVE", next_payload));
            outcome.next_task_name = Some(next.name.clone());
            outcome.changes.push(StoryProgressionChange {
                kind: "TASK_ACTIVATED".into(),
                entity_key: next.entity_key.clone(),
                description: format!("新任务：{}", next.name),
                evidence: None,
            });
        }
    }
    patches.insert(
        0,
        entity_patch(
            task,
            if finished { "COMPLETED" } else { "IN_PROGRESS" },
            payload,
        ),
    );
    outcome.state_proposal["entities"] = json!(patches);
    if !narrative_addenda.is_empty() {
        outcome.narrative_addendum = Some(narrative_addenda.join("\n\n"));
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InteractiveRelationDto;
    use crate::services::state_machine::{
        derive_event_lifecycle, validate_narrative_state_patch, NarrativePatchValidationContext,
    };

    fn entity(
        id: i64,
        kind: &str,
        key: &str,
        name: &str,
        status: &str,
        payload: Value,
    ) -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id,
            worldbook_id: 1,
            branch_id: 1,
            entity_type: kind.into(),
            entity_key: key.into(),
            name: name.into(),
            status: status.into(),
            payload,
            summary: None,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }
    fn relation(id: i64, kind: &str, from: i64, to: i64) -> InteractiveRelationDto {
        InteractiveRelationDto {
            id,
            relation_type: kind.into(),
            from_entity_id: from,
            to_entity_id: to,
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        }
    }
    fn context() -> RuntimeActionResolverContext {
        RuntimeActionResolverContext {
            property_schemas: Default::default(),
            entities: vec![
                entity(1, "ACTOR", "player", "玩家", "ACTIVE", json!({})),
                entity(2, "ACTOR", "witness", "证人", "ACTIVE", json!({})),
                entity(3, "LOCATION", "square", "广场", "ACTIVE", json!({})),
                entity(
                    4,
                    "LOCATION",
                    "warehouse",
                    "旧仓库",
                    "LOCKED",
                    json!({"unlocked":false,"isUnlocked":false}),
                ),
                entity(
                    5,
                    "TASK",
                    "clue",
                    "寻找线索",
                    "ACTIVE",
                    json!({"progression":{"version":1,"objectives":[
                    {"id":"ask","kind":"TALK","targetKey":"witness","description":"询问证人仓库线索","requiredReplyText":"旧仓库"},
                    {"id":"look","kind":"INSPECT","targetKey":"square","description":"检查广场"}],
                    "completedObjectiveIds":[],"unlockLocationKeys":["warehouse"],"nextTaskKey":"arrive"},
                    "eventLifecycle":{"status":"ACTIVE","lockedActionIds":["travel"]}}),
                ),
                entity(
                    6,
                    "TASK",
                    "arrive",
                    "进入仓库",
                    "OPEN",
                    json!({"progression":{"version":1,"objectives":[
                    {"id":"go","kind":"TRAVEL","targetKey":"warehouse","description":"到达旧仓库"}],"completedObjectiveIds":[]}}),
                ),
            ],
            relations: vec![
                relation(1, "ACTOR_AT", 1, 3),
                relation(2, "ACTOR_AT", 2, 3),
                relation(3, "ACTOR_FOCUS_ON", 1, 5),
                relation(4, "LOCATION_CONNECTS", 3, 4),
                relation(5, "LOCATION_CONNECTS", 4, 3),
            ],
            player_entity_key: "player".into(),
            current_scene: "广场".into(),
            current_task: "寻找线索".into(),
            known_regions: vec![],
            transition_rules: crate::commands::state_machine::schema::default_transition_rules(),
        }
    }
    fn action(context: &RuntimeActionResolverContext, id: &str) -> RuntimeResolvedAction {
        resolve_dynamic_actions(context)
            .into_iter()
            .find(|action| action.id == id)
            .unwrap()
    }
    fn turn<'a>(
        action: &'a RuntimeResolvedAction,
        reply: Option<&'a str>,
        destination: Option<&'a str>,
    ) -> StoryTurnEvidence<'a> {
        StoryTurnEvidence {
            selected_action: Some(action),
            npc_reply: reply,
            npc_clue_decision: None,
            narrative_prose: reply.unwrap_or("你仔细检查现场，并完成了所选行动。"),
            destination_location_key: destination,
        }
    }

    fn chapter_context() -> RuntimeActionResolverContext {
        let mut context = context();
        context.entities[4].payload = json!({"progression":{"version":1,
            "chapter":{"question":"纸页留下了什么新信息？","resolution":"取得的纸页提供了待比对的索引，并未证明作者身份。","nextHook":"比较旧账册对应行的笔迹。"},
            "objectives":[
                {"id":"look","kind":"INSPECT","targetKey":"square","description":"调查纸页",
                    "authoredFinding":{"id":"index-page","title":"残页索引","content":"夹缝中的纸页写着：七号账册第九行，签名栏空白。"}},
                {"id":"ask","kind":"TALK","targetKey":"witness","description":"询问账册存放地","requiredReplyText":"旧仓库"}],
            "completedObjectiveIds":[],"objectiveEvidence":{},"confirmedFindings":[]}});
        context
    }

    fn answer_context(partial: bool) -> RuntimeActionResolverContext {
        let mut context = chapter_context();
        context.entities[4].payload["progression"]["chapter"]["answer"] = json!({
            "version":1,"questionId":"record-index","status":if partial {"PARTIAL"} else {"ANSWERED"},
            "values":[{"key":"index","label":"纸页记载的索引","value":"七号账册第九行",
                "findingId":"index-page","quote":"夹缝中的纸页写着：七号账册第九行，签名栏空白。"}],
            "remainingUnknowns":if partial {vec!["纸页作者身份仍不明。"]} else {vec![]}
        });
        context
    }

    fn inspect_answer_material(context: &mut RuntimeActionResolverContext) {
        let inspect = action(context, "inspect_location_square");
        let mut outcome = prepare_story_progression(context, &turn(&inspect, None, None)).unwrap();
        finalize_story_progression_source(&mut outcome, 51).unwrap();
        apply(context, &outcome);
    }

    #[test]
    fn chapter_answer_only_publishes_after_earned_completion_and_survives_roundtrip() {
        let mut context = answer_context(false);
        let original = context.entities[4].payload.clone();
        let safe = sanitize_story_payload(&original);
        assert!(safe["progression"].get("chapter").is_none());
        assert!(safe["progression"].get("chapterResolution").is_none());
        inspect_answer_material(&mut context);
        assert!(completed_story_resolution(&context.entities[4].payload).is_none());
        assert!(
            sanitize_story_payload(&context.entities[4].payload)["progression"]
                .get("chapterResolution")
                .is_none()
        );
        let talk = action(&context, "talk_witness");
        let mut outcome =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        assert!(outcome
            .narrative_addendum
            .as_ref()
            .unwrap()
            .contains("纸页记载的索引：七号账册第九行"));
        assert!(
            completed_story_resolution(&outcome.state_proposal["entities"][0]["payload"]).is_none()
        );
        finalize_story_progression_source(&mut outcome, 52).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let resolution = completed_story_resolution(payload).unwrap();
        let answer = &resolution["answer"];
        assert_eq!(answer["claimScope"], "OBSERVED_MATERIAL_ANSWER");
        assert_eq!(
            answer["values"][0]["evidence"],
            json!({"taskKey":context.entities[4].entity_key,
            "objectiveId":"look","sourceNodeId":51,"claimScope":"OBSERVED_ARTIFACT"})
        );
        assert_eq!(
            resolution["sourceNodeId"], 52,
            "completion differs from material execution source"
        );
        let persisted: Value =
            serde_json::from_str(&serde_json::to_string(payload).unwrap()).unwrap();
        assert_eq!(
            completed_story_resolution(&persisted),
            Some(resolution.clone())
        );
        assert_eq!(
            sanitize_story_payload(&persisted)["progression"]["chapterResolution"],
            resolution
        );
        let public_change = outcome
            .changes
            .iter()
            .find(|c| c.kind == "CHAPTER_RESOLVED")
            .unwrap();
        assert_eq!(public_change.evidence.as_ref().unwrap()["answer"], *answer);
        assert_eq!(original["progression"]["completedObjectiveIds"], json!([]));
    }

    #[test]
    fn final_inspection_stamps_answer_after_material_and_preserves_partial_unknowns() {
        let mut context = answer_context(true);
        context.entities[4].payload["progression"]["objectives"]
            .as_array_mut()
            .unwrap()
            .pop();
        let inspect = action(&context, "inspect_location_square");
        let mut outcome = prepare_story_progression(&context, &turn(&inspect, None, None)).unwrap();
        assert!(outcome
            .narrative_addendum
            .as_ref()
            .unwrap()
            .contains("仍待确认：纸页作者身份仍不明。"));
        finalize_story_progression_source(&mut outcome, 55).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let resolution = completed_story_resolution(payload).unwrap();
        assert_eq!(resolution["answer"]["status"], "PARTIAL");
        assert_eq!(
            resolution["answer"]["values"][0]["evidence"]["sourceNodeId"],
            55
        );
        assert_eq!(
            resolution["answer"]["remainingUnknowns"],
            json!(["纸页作者身份仍不明。"])
        );
        assert_eq!(resolution["sourceNodeId"], 55);
    }

    #[test]
    fn answer_reader_rejects_forged_earned_source_and_talk_cannot_replace_inspection() {
        let mut context = answer_context(false);
        inspect_answer_material(&mut context);
        let talk = action(&context, "talk_witness");
        let mut outcome =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        let mut forged = outcome.clone();
        forged.state_proposal["entities"][0]["payload"]["progression"]["confirmedFindings"][0]
            ["sourceNodeId"] = json!(999);
        assert!(finalize_story_progression_source(&mut forged, 52).is_err());
        finalize_story_progression_source(&mut outcome, 52).unwrap();
        let good = &outcome.state_proposal["entities"][0]["payload"];
        for field in ["sourceNodeId", "taskKey", "objectiveId", "claimScope"] {
            let mut bad = good.clone();
            bad["progression"]["chapterResolution"]["answer"]["values"][0]["evidence"][field] =
                Value::Null;
            assert!(completed_story_resolution(&bad).is_none(), "{field}");
            assert!(sanitize_story_payload(&bad)["progression"]
                .get("chapterResolution")
                .is_none());
        }
        let mut only_talk = answer_context(false);
        only_talk.entities[4].payload["progression"]["chapter"]["answer"]["values"][0]
            ["findingId"] = json!("npc-claim");
        only_talk.entities[4].payload["progression"]["objectives"][1]["authoredFinding"] = json!({
            "id":"npc-claim","title":"NPC说法","content":"夹缝中的纸页写着：七号账册第九行，签名栏空白。"});
        let inspect = action(&only_talk, "inspect_location_square");
        assert!(prepare_story_progression(&only_talk, &turn(&inspect, None, None)).is_err());
    }

    #[test]
    fn final_talk_recheck_keeps_answer_at_original_inspection_source() {
        let mut context = answer_context(false);
        inspect_answer_material(&mut context);
        let talk = action(&context, "talk_witness");
        let request = pending_npc_clue_request(&context, Some(&talk), "账册放在旧仓库。").unwrap();
        let decision = NpcClueDecision {
            request,
            probability: 0.96,
            model: "test".into(),
        };
        let outcome =
            prepare_npc_clue_recheck_progression(&context, &talk, &decision, 52, 53, 100).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let resolution = completed_story_resolution(payload).unwrap();
        assert_eq!(
            resolution["answer"]["values"][0]["evidence"]["sourceNodeId"],
            51
        );
        assert_eq!(resolution["sourceNodeId"], 53);
        assert_eq!(
            payload["progression"]["objectiveEvidence"]["ask"]["sourceNodeId"],
            52
        );
        assert_eq!(
            payload["progression"]["objectiveEvidence"]["ask"]["evidence"]["claimScope"],
            "NPC_SAID"
        );
    }

    #[test]
    fn legacy_chapter_never_acquires_an_answer_by_reading_or_injected_resolution() {
        let mut context = chapter_context();
        inspect_answer_material(&mut context);
        let talk = action(&context, "talk_witness");
        let mut outcome =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        finalize_story_progression_source(&mut outcome, 52).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let before = payload.clone();
        assert!(completed_story_resolution(payload)
            .unwrap()
            .get("answer")
            .is_none());
        assert!(
            sanitize_story_payload(payload)["progression"]["chapterResolution"]
                .get("answer")
                .is_none()
        );
        assert_eq!(*payload, before);
        let mut bad = payload.clone();
        bad["progression"]["chapterResolution"]["answer"] =
            answer_context(false).entities[4].payload["progression"]["chapter"]["answer"].clone();
        assert!(completed_story_resolution(&bad).is_none());
    }

    #[test]
    fn partial_then_new_material_completes_cumulative_answer_with_frozen_prior_proof() {
        let mut context = answer_context(true);
        context
            .entities
            .retain(|entity| entity.entity_key != "arrive");
        context.entities[1].payload = json!({"knownFacts":["账册放在旧仓库。"]});
        inspect_answer_material(&mut context);
        let talk = action(&context, "talk_witness");
        let mut first =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        finalize_story_progression_source(&mut first, 52).unwrap();
        apply(&mut context, &first);
        let first_resolution = completed_story_resolution(&context.entities[4].payload).unwrap();
        assert_eq!(first_resolution["answer"]["status"], "PARTIAL");
        let old_value =
            context.entities[4].payload["progression"]["chapter"]["answer"]["values"][0].clone();
        let response = json!({"title":"补足柜号","prose":"已有索引还缺柜号，继续核对材料。","summary":"沿已有索引检查另一张纸页。",
            "chapter":{"question":"索引与柜号是什么？","resolution":"两份材料分别记载了索引与柜号。","nextHook":"这些记录对应的作者尚待调查。",
                "answer":{"version":1,"questionId":"record-index","status":"ANSWERED","values":[old_value,
                    {"key":"cabinet","label":"柜号","value":"九号","findingId":"cabinet-page","quote":"补充纸页写明柜号为九号。"}],"remainingUnknowns":[]}},
            "objectives":[{"id":"ask-again","kind":"TALK","targetKey":"witness","description":"确认账册存放位置","requiredReplyText":"旧仓库"},
                {"id":"look-b","kind":"INSPECT","targetKey":"square","description":"检查补充纸页",
                    "authoredFinding":{"id":"cabinet-page","title":"柜号纸页","content":"补充纸页写明柜号为九号。"}}]});
        let plan = crate::services::story_continuation::validate_story_continuation(
            &context, 60, &response,
        )
        .unwrap();
        let prior =
            super::super::story_answers::plan_answer_prior_findings(&plan.state_proposal).unwrap();
        assert_eq!(prior.len(), 1);
        assert_eq!(prior[0]["sourceNodeId"], 51);
        let planned_payload = &plan.state_proposal["entities"][0]["payload"];
        assert!(completed_story_resolution(planned_payload).is_none());
        assert!(sanitize_story_payload(planned_payload)["progression"]
            .get("answerPriorEvidence")
            .is_none());
        let mut injected = response.clone();
        injected["answerPriorEvidence"] =
            planned_payload["progression"]["answerPriorEvidence"].clone();
        assert!(
            crate::services::story_continuation::validate_story_continuation(
                &context, 60, &injected
            )
            .is_err()
        );
        let mut invalid_source = context.clone();
        invalid_source.entities[4].payload["progression"]["confirmedFindings"][0]["sourceNodeId"] =
            Value::Null;
        assert!(
            crate::services::story_continuation::validate_story_continuation(
                &invalid_source,
                60,
                &response
            )
            .is_err()
        );
        let mut foreign = context.clone();
        foreign.entities[4].branch_id = 2;
        assert!(super::super::story_answers::freeze_prior_evidence(
            &foreign,
            &response["chapter"],
            60
        )
        .unwrap()
        .is_none());
        context.entities.push(entity(
            7,
            "TASK",
            "chapter-node-60",
            &plan.task_name,
            "ACTIVE",
            planned_payload.clone(),
        ));
        context.current_task = plan.task_name;
        context
            .relations
            .iter_mut()
            .find(|relation| relation.relation_type == "ACTOR_FOCUS_ON")
            .unwrap()
            .to_entity_id = 7;
        let talk = action(&context, "talk_witness");
        let mut spoke =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        finalize_story_progression_source(&mut spoke, 61).unwrap();
        apply(&mut context, &spoke);
        let inspect = action(&context, "inspect_location_square");
        let mut finished =
            prepare_story_progression(&context, &turn(&inspect, None, None)).unwrap();
        finalize_story_progression_source(&mut finished, 62).unwrap();
        apply(&mut context, &finished);
        let payload = &context.entities.last().unwrap().payload;
        let resolution = completed_story_resolution(payload).unwrap();
        assert_eq!(resolution["answer"]["status"], "ANSWERED");
        assert_eq!(
            resolution["answer"]["values"][0]["evidence"]["sourceNodeId"],
            51
        );
        assert_eq!(
            resolution["answer"]["values"][0]["evidence"]["taskKey"],
            "clue"
        );
        assert_eq!(
            resolution["answer"]["values"][1]["evidence"]["sourceNodeId"],
            62
        );
        assert_eq!(
            resolution["findingIds"],
            json!(["cabinet-page"]),
            "old material is not earned twice"
        );
        let serialized = serde_json::to_string(&context.entities).unwrap();
        let mut restored: Value = serde_json::from_str(&serialized).unwrap();
        for entity in restored.as_array_mut().unwrap() {
            entity["branchId"] = json!(2);
        }
        let restored_payload = &restored.as_array().unwrap().last().unwrap()["payload"];
        assert_eq!(
            completed_story_resolution(restored_payload),
            Some(resolution.clone())
        );
        assert_eq!(
            restored_payload["progression"]["answerPriorEvidence"]["scope"]["branchId"],
            1
        );
        for pointer in [
            "/scope/branchId",
            "/authorNodeId",
            "/tasks/0/payload/progression/objectiveEvidence/look/sourceNodeId",
            "/tasks/0/payload/progression/confirmedFindings/0/claimScope",
        ] {
            let mut bad = restored_payload.clone();
            *bad["progression"]["answerPriorEvidence"]
                .pointer_mut(pointer)
                .unwrap() = Value::Null;
            assert!(completed_story_resolution(&bad).is_none(), "{pointer}");
        }
        let mut duplicate = restored_payload.clone();
        let task = duplicate["progression"]["answerPriorEvidence"]["tasks"][0].clone();
        duplicate["progression"]["answerPriorEvidence"]["tasks"]
            .as_array_mut()
            .unwrap()
            .push(task);
        assert!(completed_story_resolution(&duplicate).is_none());
    }

    fn tool_chapter_context() -> RuntimeActionResolverContext {
        let mut context = chapter_context();
        context.entities[0].payload = json!({"isPlayable":true,"attributes":{"energy":2}});
        context.property_schemas.insert(
            "ACTOR".into(),
            crate::services::world_properties::parse_property_schema(&json!({"attributes":[
                {"key":"energy","name":"电量","type":"number","min":0,"max":10}
            ]}))
            .unwrap(),
        );
        context.entities.push(entity(
            7,
            "ITEM",
            "probe",
            "探测器",
            "AVAILABLE",
            json!({"quantity":1}),
        ));
        context.relations.push(relation(6, "ACTOR_OWNS_ITEM", 1, 7));
        context.transition_rules.action_templates.push(serde_json::from_value(json!({
            "id":"tool:{itemKey}","name":"探测","intent":"use_item","kind":"ITEM",
            "labelTemplate":"使用{itemName}","difficulty":"低","isDialogueAction":false,
            "preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"probe"},{"type":"PLAYER_FREE"}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":1}]
        })).unwrap());
        context.entities[4].payload["progression"]["objectives"][0]["toolAction"] =
            json!({"actionId":"tool:probe","itemKey":"probe"});
        context
    }

    #[test]
    fn tool_binding_requires_explicit_non_null_concrete_action_contract() {
        assert_eq!(
            authored_tool_action(&json!({"actionId":"tool:probe","itemKey":"probe"})).unwrap(),
            json!({"actionId":"tool:probe","itemKey":"probe"})
        );
        for value in [
            Value::Null,
            json!({}),
            json!({"actionId":" ","itemKey":"probe"}),
            json!({"actionId":"tool:{itemKey}","itemKey":"probe"}),
            json!({"actionId":"host:view_item_record:probe","itemKey":"probe"}),
            json!({"actionId":"tool:probe","itemKey":"probe","result":"已修好"}),
        ] {
            assert!(authored_tool_action(&value).is_err(), "{value}");
        }
        for (kind, finding, chapter) in [
            ("TALK", true, true),
            ("INSPECT", false, true),
            ("INSPECT", true, false),
        ] {
            let mut context = tool_chapter_context();
            let progression = &mut context.entities[4].payload["progression"];
            progression["objectives"][0]["kind"] = json!(kind);
            if !finding {
                progression["objectives"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("authoredFinding");
            }
            if !chapter {
                progression.as_object_mut().unwrap().remove("chapter");
            }
            assert!(objectives(progression).is_err());
        }
    }

    #[test]
    fn tool_finding_requires_tool_and_records_exact_action_item_and_execution_node() {
        let context = tool_chapter_context();
        let tool = action(&context, "tool:probe");
        let generic = action(&context, "inspect_location_square");
        assert!(pending_story_finding(&context, Some(&generic)).is_none());
        assert!(
            prepare_story_progression(&context, &turn(&generic, None, None))
                .unwrap()
                .changes
                .is_empty()
        );
        assert!(pending_story_finding(&context, Some(&tool)).is_some());
        let mut outcome = prepare_story_progression(&context, &turn(&tool, None, None)).unwrap();
        finalize_story_progression_source(&mut outcome, 73).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let evidence = &payload["progression"]["objectiveEvidence"]["look"];
        assert_eq!(evidence["kind"], "INSPECT");
        assert_eq!(evidence["targetKey"], "square");
        assert_eq!(evidence["sourceNodeId"], 73);
        assert_eq!(
            evidence["evidence"]["toolAction"],
            json!({"actionId":"tool:probe","itemKey":"probe"})
        );
        assert_eq!(confirmed_story_findings(payload).len(), 1);
        assert_eq!(confirmed_story_findings(payload)[0]["sourceNodeId"], 73);
        let mut forged = payload.clone();
        forged["progression"]["objectiveEvidence"]["look"]["evidence"]["toolAction"]["itemKey"] =
            json!("other");
        assert!(confirmed_story_findings(&forged).is_empty());
        assert_eq!(
            context.entities[0].payload["attributes"]["energy"], 2,
            "progression does not independently charge effects"
        );
    }

    #[test]
    fn tool_finding_rejects_unknown_quantity_scope_ownership_location_and_stale_contract() {
        let original = tool_chapter_context();
        let selected = action(&original, "tool:probe");
        for case in 0..12 {
            let mut context = original.clone();
            match case {
                0 => context.entities[6].payload["quantity"] = Value::Null,
                1 => context.entities[6].payload["quantity"] = json!(0),
                2 => context.entities[6].branch_id = 2,
                3 => context.relations[5].status = "INACTIVE".into(),
                4 => context.relations.push(relation(7, "ACTOR_OWNS_ITEM", 2, 7)),
                5 => context.relations[0].to_entity_id = 4,
                6 => context.relations.push(relation(7, "ACTOR_AT", 1, 3)),
                7 => context
                    .relations
                    .retain(|r| !(r.relation_type == "ACTOR_AT" && r.from_entity_id == 1)),
                8 => context.entities[0].payload["attributes"]["energy"] = json!(0),
                9 => {
                    context.entities[4].payload["eventLifecycle"] =
                        json!({"status":"ACTIVE","lockedActionIds":["tool:probe"]})
                }
                10 => {
                    context.entities[4].payload["progression"]["objectives"][0]["targetKey"] =
                        json!("clue")
                }
                _ => context.entities[6].payload["visibility"] = json!("SECRET"),
            }
            assert!(
                pending_story_finding(&context, Some(&selected)).is_none(),
                "case {case}"
            );
        }
        for case in 0..4 {
            let mut changed = selected.clone();
            match case {
                0 => changed.target_item_key = Some("other".into()),
                1 => changed.kind = "INTERACT".into(),
                2 => changed.label = "伪造不同动作".into(),
                _ => changed.is_dialogue_action = true,
            }
            assert!(pending_story_finding(&original, Some(&changed)).is_none());
        }
    }

    #[test]
    fn tool_finding_rejects_risk_and_explicit_event_gates_even_without_player_free_condition() {
        let mut baseline = tool_chapter_context();
        baseline
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .preconditions
            .retain(|condition| {
                condition.condition_type != crate::models::PreconditionType::PlayerFree
            });
        baseline.entities[4].payload["eventLifecycle"] = json!({"status":"ACTIVE"});
        for difficulty in ["低", "中", "low", "easy", "normal", "medium"] {
            let mut context = baseline.clone();
            context
                .transition_rules
                .action_templates
                .last_mut()
                .unwrap()
                .difficulty = difficulty.into();
            let selected = action(&context, "tool:probe");
            assert!(
                pending_story_finding(&context, Some(&selected)).is_some(),
                "ordinary {difficulty}"
            );
        }
        for difficulty in ["高", "high", "risk", "unknown", ""] {
            let mut context = baseline.clone();
            context
                .transition_rules
                .action_templates
                .last_mut()
                .unwrap()
                .difficulty = difficulty.into();
            let selected = action(&context, "tool:probe");
            assert!(
                selected.availability.available,
                "resolver alone does not decide local risk"
            );
            assert!(pending_story_finding(&context, Some(&selected)).is_none());
            assert!(
                prepare_story_progression(&context, &turn(&selected, None, None))
                    .unwrap()
                    .changes
                    .is_empty()
            );
        }
        for gate in [
            json!({"lifecycle":{"interactionMode":"EVENT_LOCKED"}}),
            json!({"eventLifecycle":{"interactionMode":"STORY_LOCKED"}}),
            json!({"interactionMode":"EVENT_LOCKED"}),
            json!({"lifecycle":{"freeInputAllowed":false}}),
            json!({"eventLifecycle":{"freeInputAllowed":false}}),
            json!({"eventLifecycle":{"status":"ACTIVE","phase":"CHASE"}}),
            json!({"eventLifecycle":{"status":"IDLE","cooldownUntil":"later"}}),
            json!({"eventLifecycle":{"status":"IDLE","activeEventKey":"ambush"}}),
        ] {
            let mut context = baseline.clone();
            for (key, value) in gate.as_object().unwrap() {
                context.entities[4].payload[key] = value.clone();
            }
            let selected = action(&context, "tool:probe");
            assert!(
                selected.availability.available,
                "the omitted precondition must not be the guard: {gate}"
            );
            assert!(
                pending_story_finding(&context, Some(&selected)).is_none(),
                "{gate}"
            );
            assert!(
                prepare_story_progression(&context, &turn(&selected, None, None))
                    .unwrap()
                    .changes
                    .is_empty(),
                "evidence {gate}"
            );
        }
    }

    #[test]
    fn tool_finding_blocks_related_independent_events_but_not_distant_or_resolved_tasks() {
        let mut baseline = tool_chapter_context();
        baseline
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .preconditions
            .clear();
        baseline.entities.push(entity(
            8,
            "TASK",
            "alarm",
            "独立警报",
            "ACTIVE",
            json!({"eventLifecycle":{"status":"ACTIVE"}}),
        ));
        let selected = action(&baseline, "tool:probe");
        assert!(
            pending_story_finding(&baseline, Some(&selected)).is_some(),
            "unrelated event is not local"
        );
        for (kind, from) in [("ACTOR_FOCUS_ON", 1), ("LOCATION_HOSTS_TASK", 3)] {
            let mut related = baseline.clone();
            related.relations.push(relation(8, kind, from, 8));
            let selected = action(&related, "tool:probe");
            assert!(selected.availability.available);
            assert!(
                pending_story_finding(&related, Some(&selected)).is_none(),
                "{kind}"
            );
            assert!(
                prepare_story_progression(&related, &turn(&selected, None, None))
                    .unwrap()
                    .changes
                    .is_empty()
            );
            related.entities[7].status = "COMPLETED".into();
            related.entities[7].payload = json!({"eventLifecycle":{"status":"RESOLVED","phase":"COMPLETED","lockedActionIds":["tool:probe"]}});
            let selected = action(&related, "tool:probe");
            assert!(
                pending_story_finding(&related, Some(&selected)).is_some(),
                "resolved {kind}"
            );
        }
    }

    #[test]
    fn authored_discovery_requires_current_inspection_and_is_hidden_until_committed() {
        let context = chapter_context();
        let inspect = action(&context, "inspect_location_square");
        let talk = action(&context, "talk_witness");
        assert!(pending_story_finding(&context, Some(&inspect)).is_some());
        assert!(pending_story_finding(&context, Some(&talk)).is_none());
        assert!(pending_story_finding(&context, None).is_none());
        let safe = sanitize_story_payload(&context.entities[4].payload).to_string();
        for pending in [
            "七号账册第九行",
            "取得的纸页提供",
            "比较旧账册",
            "authoredFinding",
            "chapterResolution",
        ] {
            assert!(!safe.contains(pending), "{pending}");
        }
        let mut future = context.clone();
        future.entities[4].payload["progression"]["objectives"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert!(pending_story_finding(&future, Some(&inspect)).is_none());
        for status in ["OPEN", "LOCKED", "COMPLETED", "FAILED"] {
            let mut inactive = context.clone();
            inactive.entities[4].status = status.into();
            assert!(
                pending_story_finding(&inactive, Some(&inspect)).is_none(),
                "{status}"
            );
        }
        let mut stale = inspect.clone();
        stale.availability.available = false;
        assert!(pending_story_finding(&context, Some(&stale)).is_none());
        let mut moved = context.clone();
        moved.current_scene = "旧仓库".into();
        moved.relations[0].to_entity_id = 4;
        assert!(pending_story_finding(&moved, Some(&inspect)).is_none());
    }

    #[test]
    fn self_observation_and_personal_recall_do_not_reveal_or_complete_site_inspection() {
        let mut context = chapter_context();
        let mut recall = context
            .transition_rules
            .action_templates
            .iter()
            .find(|template| template.id == "observe_current_scene")
            .unwrap()
            .clone();
        recall.id = "recall".into();
        recall.label_template = "翻看随身档案".into();
        context.transition_rules.action_templates.push(recall);
        let before = context.entities[4].payload.clone();
        for id in ["observe_current_scene", "recall"] {
            let selected = action(&context, id);
            assert!(selected.availability.available);
            assert!(selected.target_location_key.is_none());
            assert!(pending_story_finding(&context, Some(&selected)).is_none());
            let outcome =
                prepare_story_progression(&context, &turn(&selected, None, None)).unwrap();
            assert!(outcome.changes.is_empty());
            assert_eq!(
                outcome.state_proposal,
                json!({"entities":[],"relations":[]})
            );
        }
        assert_eq!(context.entities[4].payload, before);
        let targeted = action(&context, "inspect_location_square");
        assert_eq!(targeted.target_location_key.as_deref(), Some("square"));
        assert!(pending_story_finding(&context, Some(&targeted)).is_some());
        assert!(
            prepare_story_progression(&context, &turn(&targeted, None, None))
                .unwrap()
                .changes
                .iter()
                .any(|change| change.kind == "OBJECTIVE_COMPLETED")
        );
    }

    #[test]
    fn inspection_then_dialogue_commits_new_artifact_and_earned_conclusion_once() {
        let mut context = chapter_context();
        let original_npc = context.entities[1].payload.clone();
        let original_branch = context.clone();
        let inspect = action(&context, "inspect_location_square");
        let mut inspected =
            prepare_story_progression(&context, &turn(&inspect, None, None)).unwrap();
        let task_payload = &inspected.state_proposal["entities"][0]["payload"];
        assert_eq!(
            task_payload["progression"]["completedObjectiveIds"],
            json!(["look"])
        );
        assert!(task_payload["progression"]
            .get("chapterResolution")
            .is_none());
        assert!(
            confirmed_story_findings(task_payload).is_empty(),
            "unstamped results are not public facts"
        );
        assert!(inspected
            .narrative_addendum
            .as_deref()
            .unwrap()
            .contains("七号账册第九行"));
        assert!(!inspected
            .narrative_addendum
            .as_deref()
            .unwrap()
            .contains("阶段结局"));
        finalize_story_progression_source(&mut inspected, 51).unwrap();
        assert_eq!(
            confirmed_story_findings(&inspected.state_proposal["entities"][0]["payload"]).len(),
            1
        );
        apply(&mut context, &inspected);
        assert!(pending_story_finding(&context, Some(&inspect)).is_none());
        assert!(
            prepare_story_progression(&context, &turn(&inspect, None, None))
                .unwrap()
                .changes
                .is_empty()
        );
        let talk = action(&context, "talk_witness");
        assert!(prepare_story_progression(
            &context,
            &turn(&talk, Some("我不清楚账册在哪。"), None)
        )
        .unwrap()
        .changes
        .is_empty());
        let mut finished =
            prepare_story_progression(&context, &turn(&talk, Some("账册放在旧仓库。"), None))
                .unwrap();
        assert!(finished
            .narrative_addendum
            .as_deref()
            .unwrap()
            .contains("阶段结局"));
        assert!(finished
            .narrative_addendum
            .as_deref()
            .unwrap()
            .contains("后续线索（待验证）"));
        finalize_story_progression_source(&mut finished, 52).unwrap();
        finalize_story_progression_source(&mut finished, 52).unwrap();
        assert!(finalize_story_progression_source(&mut finished, 53).is_err());
        apply(&mut context, &finished);
        let payload = &context.entities[4].payload;
        let resolution = completed_story_resolution(payload).unwrap();
        assert_eq!(
            payload["progression"]["chapterResolution"]["claimScope"],
            "AUTHORED_RESOLUTION"
        );
        assert_eq!(resolution["claimScope"], "AUTHORED_RESOLUTION");
        assert!(resolution["interpretationBoundary"]
            .as_str()
            .unwrap()
            .contains("不能独立作为新证据"));
        assert_eq!(resolution["sourceNodeId"], 52);
        assert_eq!(resolution["findingIds"], json!(["index-page"]));
        assert_eq!(resolution["nextHook"]["status"], "UNVERIFIED_LEAD");
        assert_eq!(confirmed_story_findings(payload)[0]["sourceNodeId"], 51);
        let safe = sanitize_story_payload(payload);
        assert_eq!(
            safe["progression"]["confirmedFindings"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(safe["progression"].get("chapter").is_none());
        assert!(safe["progression"]["objectives"][0]
            .get("authoredFinding")
            .is_none());
        assert_eq!(safe["progression"]["chapterResolution"], resolution);
        let mut legacy_payload = payload.clone();
        legacy_payload["progression"]["chapterResolution"]["claimScope"] =
            json!("EVIDENCE_SUMMARY");
        let stored_legacy = legacy_payload.clone();
        assert_eq!(
            completed_story_resolution(&legacy_payload).unwrap(),
            resolution
        );
        assert_eq!(
            sanitize_story_payload(&legacy_payload)["progression"]["chapterResolution"],
            resolution
        );
        assert_eq!(
            legacy_payload, stored_legacy,
            "reading old conclusions never rewrites storage or execution evidence"
        );
        assert_eq!(
            context.entities[1].payload, original_npc,
            "player discovery does not become NPC knowledge"
        );
        assert_eq!(
            original_branch.entities[4].payload["progression"]["completedObjectiveIds"],
            json!([])
        );
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );

        let mut mismatched = payload.clone();
        mismatched["progression"]["objectiveEvidence"]["look"]["sourceNodeId"] = json!(99);
        assert!(confirmed_story_findings(&mismatched).is_empty());
        assert!(completed_story_resolution(&mismatched).is_none());
        assert!(
            sanitize_story_payload(&mismatched)["progression"]["confirmedFindings"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    // Apply the public patch shape to a cloned in-memory graph. Persistence and
    // branch snapshots are tested separately by the graph/branch modules.
    fn apply(context: &mut RuntimeActionResolverContext, outcome: &StoryProgressionOutcome) {
        for patch in outcome.state_proposal["entities"].as_array().unwrap() {
            let entity = context
                .entities
                .iter_mut()
                .find(|entity| patch["entityKey"] == entity.entity_key)
                .unwrap();
            entity.status = patch["status"].as_str().unwrap().into();
            entity.payload = patch["payload"].clone();
        }
        if let Some(name) = &outcome.next_task_name {
            context.current_task = name.clone();
            let id = context
                .entities
                .iter()
                .find(|entity| entity.entity_type == "TASK" && entity.name == *name)
                .unwrap()
                .id;
            context
                .relations
                .iter_mut()
                .find(|relation| relation.relation_type == "ACTOR_FOCUS_ON")
                .unwrap()
                .to_entity_id = id;
        }
    }

    #[test]
    fn dialogue_then_inspection_unlocks_route_and_travel_finishes_next_task() {
        let mut context = context();
        let untouched_branch = context.clone();
        assert!(!action(&context, "travel_warehouse").availability.available);
        assert!(!action(&context, "inspect_arrive").availability.available);
        let talk = action(&context, "talk_witness");
        let first = prepare_story_progression(
            &context,
            &turn(&talk, Some("我看到他往旧、仓 库方向去了。"), None),
        )
        .unwrap();
        assert_eq!(first.changes.len(), 1);
        assert_eq!(first.current_objective.as_deref(), Some("检查广场"));
        assert_eq!(
            first.state_proposal["entities"][0]["payload"]["progression"]["objectiveEvidence"]
                ["ask"]["evidence"]["claimScope"],
            "NPC_SAID"
        );
        assert_eq!(
            first.changes[0].evidence.as_ref().unwrap()["evidence"]["text"],
            "我看到他往旧、仓 库方向去了。"
        );
        apply(&mut context, &first);
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
        let observe = action(&context, "inspect_location_square");
        let second = prepare_story_progression(&context, &turn(&observe, None, None)).unwrap();
        assert_eq!(second.next_task_name.as_deref(), Some("进入仓库"));
        assert_eq!(second.state_proposal["entities"][0]["status"], "COMPLETED");
        apply(&mut context, &second);
        assert!(derive_event_lifecycle(Some(&context.entities[4].payload))
            .locked_action_ids
            .is_empty());
        assert!(!action(&context, "inspect_clue").availability.available);
        let travel = action(&context, "travel_warehouse");
        assert!(travel.availability.available);
        assert!(
            prepare_story_progression(&context, &turn(&travel, None, None))
                .unwrap()
                .changes
                .is_empty()
        );
        assert!(
            prepare_story_progression(&context, &turn(&travel, None, Some("square")))
                .unwrap()
                .changes
                .is_empty()
        );
        let third =
            prepare_story_progression(&context, &turn(&travel, None, Some("warehouse"))).unwrap();
        assert_eq!(third.state_proposal["entities"][0]["status"], "COMPLETED");
        assert!(third.next_task_name.is_none());
        assert_eq!(untouched_branch.entities[4].status, "ACTIVE");
        assert_eq!(untouched_branch.entities[3].payload["unlocked"], false);
    }

    #[test]
    fn dialogue_requires_successful_exact_target_reply_and_authored_anchor() {
        let context = context();
        let talk = action(&context, "talk_witness");
        for reply in [None, Some(""), Some("我不知道，你自己去找吧。")] {
            assert!(
                prepare_story_progression(&context, &turn(&talk, reply, None))
                    .unwrap()
                    .changes
                    .is_empty()
            );
        }
        let free = action(&context, "free_dialogue");
        assert!(
            prepare_story_progression(&context, &turn(&free, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
        let mut forged = talk.clone();
        forged.target_actor_key = Some("someone-else".into());
        assert!(
            prepare_story_progression(&context, &turn(&forged, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
        let mut locked = context.clone();
        locked.entities[4].payload["eventLifecycle"]["lockedActionIds"] = json!(["talk"]);
        assert!(
            prepare_story_progression(&locked, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
    }

    fn location_object_clue_context() -> RuntimeActionResolverContext {
        let mut context = context();
        context.entities[1].name = "叶岚".into();
        context.entities[3].name = "堤岸仓库".into();
        let progression = &mut context.entities[4].payload["progression"];
        progression["objectives"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        progression["objectives"][0]["requiredReplyText"] = json!("堤岸仓库的交接记录");
        context
    }

    #[test]
    fn exact_semantic_receipt_can_complete_a_paraphrased_clue_and_preserves_audit() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let reply = "  那叠单子还留在石堤尽头的库房，进门找铁皮柜就能看到。\n";
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some(reply), None))
                .unwrap()
                .changes
                .is_empty(),
            "this paraphrase is outside the finite lexical fallback"
        );
        let request = pending_npc_clue_request(&context, Some(&talk), reply).unwrap();
        assert_eq!(request.npc_reply, reply.trim());
        assert_eq!(request.required_information, None);
        let decision = NpcClueDecision {
            request,
            probability: 0.90,
            model: "jev-test".into(),
        };
        let mut evidence = turn(&talk, Some(reply), None);
        evidence.npc_clue_decision = Some(&decision);
        let outcome = prepare_story_progression(&context, &evidence).unwrap();
        assert_eq!(outcome.state_proposal["entities"][0]["status"], "COMPLETED");
        let stored = &outcome.state_proposal["entities"][0]["payload"]["progression"]
            ["objectiveEvidence"]["ask"]["evidence"];
        assert_eq!(stored["claimScope"], "NPC_SAID");
        assert_eq!(stored["anchorMatch"]["mode"], "SEMANTIC_RECEIPT");
        assert_eq!(stored["anchorMatch"]["model"], "jev-test");
        assert_eq!(stored["anchorMatch"]["probability"], 0.90);
        assert_eq!(
            stored["anchorMatch"]["request"],
            serde_json::to_value(&decision.request).unwrap()
        );
    }

    #[test]
    fn travel_then_talk_requests_semantic_evidence_for_an_in_progress_task() {
        let mut context = context();
        context.entities[1].name = "沈砚".into();
        context.entities[1].payload["knownFacts"] = json!(["电台旁的返航信号会引导归船。"]);
        context.entities[3].name = "电台".into();
        context.entities[3].status = "ACTIVE".into();
        context.entities[3].payload = json!({"unlocked":true,"isUnlocked":true});
        context.relations[1].to_entity_id = 4;
        context.entities[4].payload = json!({"progression":{
            "version":1,
            "objectives":[
                {"id":"go","kind":"TRAVEL","targetKey":"warehouse","description":"前往电台"},
                {"id":"q3-talk-shenyan","kind":"TALK","targetKey":"witness",
                    "description":"向沈砚确认返航信号","requiredReplyText":"电台旁的返航信号"}
            ],
            "completedObjectiveIds":[]
        }});
        let travel = action(&context, "travel_warehouse");
        assert!(travel.availability.available);
        let arrived =
            prepare_story_progression(&context, &turn(&travel, None, Some("warehouse"))).unwrap();
        assert_eq!(
            arrived.state_proposal["entities"][0]["status"],
            "IN_PROGRESS"
        );
        assert_eq!(
            arrived.current_objective.as_deref(),
            Some("向沈砚确认返航信号")
        );
        apply(&mut context, &arrived);
        // The caller also commits the validated travel scene and player location.
        context.current_scene = "电台".into();
        context.relations[0].to_entity_id = 4;

        let talk = action(&context, "talk_witness");
        assert!(talk.availability.available);
        assert_eq!(
            pending_npc_disclosure(&context, Some(&talk)).as_deref(),
            Some("电台旁的返航信号会引导归船。")
        );
        let reply = "那组引船回来的灯号，就在发报室外侧。";
        let request = pending_npc_clue_request(&context, Some(&talk), reply).unwrap();
        assert_eq!(request.task_key, "clue");
        assert_eq!(request.objective_id, "q3-talk-shenyan");
        assert_eq!(request.required_reply_text, "电台旁的返航信号");
        assert_eq!(
            request.required_information.as_deref(),
            Some("电台旁的返航信号会引导归船。")
        );
        let decision = NpcClueDecision {
            request,
            probability: 0.97,
            model: "jev-test".into(),
        };
        let mut evidence = turn(&talk, Some(reply), None);
        evidence.npc_clue_decision = Some(&decision);
        let finished = prepare_story_progression(&context, &evidence).unwrap();
        assert_eq!(
            finished.state_proposal["entities"][0]["status"],
            "COMPLETED"
        );
        let progression = &finished.state_proposal["entities"][0]["payload"]["progression"];
        assert_eq!(
            progression["completedObjectiveIds"],
            json!(["go", "q3-talk-shenyan"])
        );
        let stored = &progression["objectiveEvidence"]["q3-talk-shenyan"]["evidence"];
        assert_eq!(stored["claimScope"], "NPC_SAID");
        assert_eq!(stored["anchorMatch"]["mode"], "SEMANTIC_RECEIPT");
        assert_eq!(stored["anchorMatch"]["request"]["npcReply"], reply);
    }

    #[test]
    fn disclosure_selects_only_a_matching_flat_owned_fact() {
        let mut context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let fact = "堤岸仓库的交接记录放在靠门的铁皮柜里。";
        context.entities[1].payload = json!({
            "knownFacts":["另一个无关事实",fact],
            "profile":{"secrets":["不可公开的秘密"]}
        });
        assert_eq!(
            pending_npc_disclosure(&context, Some(&talk)).as_deref(),
            Some(fact)
        );
        let request = pending_npc_clue_request(&context, Some(&talk), fact).unwrap();
        assert_eq!(request.required_information.as_deref(), Some(fact));
        assert_eq!(
            serde_json::to_value(&request).unwrap()["requiredInformation"],
            fact
        );
        let decision = NpcClueDecision {
            request,
            probability: 0.97,
            model: "jev-test".into(),
        };
        let mut evidence = turn(&talk, Some(fact), None);
        evidence.npc_clue_decision = Some(&decision);
        assert!(!prepare_story_progression(&context, &evidence)
            .unwrap()
            .changes
            .is_empty());
        context.entities[1].payload["knownFacts"] = json!(["堤岸仓库的交接记录已经移走。"]);
        assert!(
            prepare_story_progression(&context, &evidence)
                .unwrap()
                .changes
                .is_empty(),
            "a receipt for an earlier owned fact must not authorize changed information"
        );
        context.entities[1].payload = json!({"profile":{"knownFacts":fact}});
        assert_eq!(
            pending_npc_disclosure(&context, Some(&talk)).as_deref(),
            Some(fact)
        );
        assert!(pending_npc_clue_request(&context, Some(&talk), " \n ").is_none());

        // Another actor knowing the clue cannot authorize this actor to tell it.
        context.entities[0].payload["knownFacts"] = json!([fact]);
        for known in [
            Value::Null,
            json!(["只知道另一件事"]),
            json!({"private":fact}),
            json!([{"text":fact,"visibility":"public"}]),
            json!([fact,{"private":"混合结构不作公开授权"}]),
            json!(format!("{fact}\n另一段笔记")),
            json!(format!("{fact}{}", "字".repeat(512))),
        ] {
            context.entities[1].payload = json!({"knownFacts":known});
            assert!(pending_npc_disclosure(&context, Some(&talk)).is_none());
            let request = pending_npc_clue_request(&context, Some(&talk), fact).unwrap();
            assert_eq!(request.required_reply_text, "堤岸仓库的交接记录");
            assert_eq!(request.required_information, None);
        }
    }

    #[test]
    fn invalid_semantic_receipts_never_fall_back_to_a_matching_literal_clue() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let reply = "堤岸仓库的交接记录放在靠门的柜子里。";
        let request = pending_npc_clue_request(&context, Some(&talk), reply).unwrap();
        assert!(
            !prepare_story_progression(&context, &turn(&talk, Some(reply), None))
                .unwrap()
                .changes
                .is_empty()
        );
        let valid = NpcClueDecision {
            request,
            probability: 0.99,
            model: "jev-test".into(),
        };
        let mut invalid = Vec::new();
        // 台词逐字含锚点，门槛 0.85：0.84 仍不够
        for probability in [-1.0, 0.84, 1.01, f64::NAN, f64::INFINITY] {
            let mut decision = valid.clone();
            decision.probability = probability;
            invalid.push(decision);
        }
        for field in [
            "task",
            "objective",
            "target",
            "anchor",
            "information",
            "reply",
            "model",
        ] {
            let mut decision = valid.clone();
            match field {
                "task" => decision.request.task_key.push_str("-other"),
                "objective" => decision.request.objective_id.push_str("-other"),
                "target" => decision.request.target_key.push_str("-other"),
                "anchor" => decision.request.required_reply_text.push_str("-other"),
                "information" => {
                    decision.request.required_information = Some("伪造线索事实".into())
                }
                "reply" => decision.request.npc_reply.push(' '),
                "model" => decision.model = "  ".into(),
                _ => unreachable!(),
            }
            invalid.push(decision);
        }
        for decision in invalid {
            let mut evidence = turn(&talk, Some(reply), None);
            evidence.npc_clue_decision = Some(&decision);
            assert!(
                prepare_story_progression(&context, &evidence)
                    .unwrap()
                    .changes
                    .is_empty(),
                "{decision:?}"
            );
        }
    }

    #[test]
    fn a_verbatim_anchor_lowers_the_semantic_threshold_to_085_only() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let reply = "堤岸仓库的交接记录放在靠门的柜子里。";
        let request = pending_npc_clue_request(&context, Some(&talk), reply).unwrap();
        assert_eq!(request.acceptance_threshold(), 0.85);
        let accepted = |probability: f64| {
            let decision = NpcClueDecision { request: request.clone(), probability, model: "jev-test".into() };
            let mut evidence = turn(&talk, Some(reply), None);
            evidence.npc_clue_decision = Some(&decision);
            !prepare_story_progression(&context, &evidence).unwrap().changes.is_empty()
        };
        // 草原世界真实台词判过 0.89：逐字含锚点时算完成
        assert!(accepted(0.89) && accepted(0.85));
        assert!(!accepted(0.84));
        // 没有逐字出现锚点（改写、换说法）时门槛仍是 0.90
        let mut paraphrased = request.clone();
        paraphrased.npc_reply = "交接单就放在仓库门边那个柜子里。".into();
        assert_eq!(paraphrased.acceptance_threshold(), 0.90);
        let mut empty_anchor = request.clone();
        empty_anchor.required_reply_text = "  ".into();
        assert_eq!(empty_anchor.acceptance_threshold(), 0.90);
    }

    #[test]
    fn a_judgment_made_with_the_player_line_still_binds_this_turn() {
        // 茶馆世界：「是您换的吗？」「是我换的。」判定带着玩家这句话，结果仍要对上本轮目标、人物与原话
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let reply = "对，交接记录就在那儿。";
        let request = pending_npc_clue_request(&context, Some(&talk), reply).unwrap()
            .with_player_line(Some("  交接记录是放在堤岸仓库靠门的柜子里吗？ "));
        assert_eq!(request.player_line.as_deref(), Some("交接记录是放在堤岸仓库靠门的柜子里吗？"));
        let completes = |request: &NpcClueRequest, reply: &str| {
            let decision = NpcClueDecision { request: request.clone(), probability: 0.93, model: "jev-test".into() };
            let mut evidence = turn(&talk, Some(reply), None);
            evidence.npc_clue_decision = Some(&decision);
            !prepare_story_progression(&context, &evidence).unwrap().changes.is_empty()
        };
        assert!(completes(&request, reply));
        // 判定的是另一段原话时仍不算
        assert!(!completes(&request, "对，交接记录就在那儿。别声张。"));
        // 空白的玩家话不带上
        assert!(pending_npc_clue_request(&context, Some(&talk), reply).unwrap().with_player_line(Some(" ")).player_line.is_none());
        // 没有玩家话时序列化结果与旧版一致（旧存档的待复核绑定照常对上）
        let plain = pending_npc_clue_request(&context, Some(&talk), reply).unwrap();
        assert!(serde_json::to_value(&plain).unwrap().get("playerLine").is_none());
    }

    #[test]
    fn semantic_receipt_and_public_evidence_preserve_the_full_reply_including_tail_limits() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let reply = format!(
            "{}但我只是转述：只有当天的那份记录可能如此，不能保证它真的发生。",
            "交接记录就在堤岸仓库。".repeat(400)
        );
        assert!(reply.chars().count() > 4000);
        let mut decision = NpcClueDecision {
            request: pending_npc_clue_request(&context, Some(&talk), &reply).unwrap(),
            probability: 0.99,
            model: "jev-test".into(),
        };
        let mut evidence = turn(&talk, Some(&reply), None);
        evidence.npc_clue_decision = Some(&decision);
        let mut outcome = prepare_story_progression(&context, &evidence).unwrap();
        finalize_story_progression_source(&mut outcome, 48).unwrap();
        let payload = &outcome.state_proposal["entities"][0]["payload"];
        let stored = &payload["progression"]["objectiveEvidence"][&decision.request.objective_id]
            ["evidence"];
        assert_eq!(stored["text"], reply);
        assert!(npc_reply_text_is_complete(stored));
        assert_eq!(stored["textCoverage"]["storedChars"], reply.chars().count());
        let public = public_objective_evidence(payload);
        let public_reply = &public[&decision.request.objective_id]["evidence"];
        assert_eq!(public_reply["text"], reply);
        assert_eq!(public_reply["textCoverage"]["completeness"], "COMPLETE");
        assert!(public_reply.get("anchorMatch").is_none());
        decision.request.npc_reply.push_str("已修改结尾");
        let mut evidence = turn(&talk, Some(&reply), None);
        evidence.npc_clue_decision = Some(&decision);
        assert!(prepare_story_progression(&context, &evidence)
            .unwrap()
            .changes
            .is_empty());
    }

    #[test]
    fn npc_reply_coverage_requires_character_count_and_exact_original_not_length_guessing() {
        let reply = "🙂只在这次看过，并不保证别处也一样。";
        let legacy = json!({"source":"NPC_REPLY","claimScope":"NPC_SAID","text":reply});
        assert!(!npc_reply_text_is_complete(&legacy));
        assert_eq!(
            public_npc_reply_coverage(&legacy)["completeness"],
            "LEGACY_UNKNOWN"
        );
        assert!(npc_reply_matches_evidence(reply, &legacy));
        let mut complete = legacy.clone();
        complete["textCoverage"] =
            json!({"version":1,"completeness":"COMPLETE","storedChars":reply.chars().count()});
        complete["anchorMatch"] = json!({"request":{"npcReply":reply}});
        assert!(npc_reply_text_is_complete(&complete));
        assert!(npc_reply_matches_evidence(reply, &complete));
        assert!(!npc_reply_matches_evidence(
            &format!("{reply}另一段"),
            &complete
        ));
        complete["textCoverage"]["storedChars"] = json!(reply.len());
        assert!(!npc_reply_text_is_complete(&complete));
        assert!(!npc_reply_matches_evidence(reply, &complete));
        complete["textCoverage"]["storedChars"] = json!(reply.chars().count());
        complete["anchorMatch"]["request"]["npcReply"] = json!(format!("{reply}除非还有条件。"));
        assert!(!npc_reply_text_is_complete(&complete));
        complete["anchorMatch"]["request"]["npcReply"] = Value::Null;
        assert!(!npc_reply_text_is_complete(&complete));
        complete["anchorMatch"] = json!({"mode":"SEMANTIC_RECEIPT"});
        assert!(!npc_reply_text_is_complete(&complete));
        complete["textCoverage"] = Value::Null;
        assert!(!npc_reply_matches_evidence(reply, &complete));
    }

    #[test]
    fn semantic_requests_require_the_active_next_goal_and_allowed_present_npc() {
        let mut baseline = location_object_clue_context();
        baseline.entities[1].payload["knownFacts"] = json!(["堤岸仓库的交接记录"]);
        let talk = action(&baseline, "talk_witness");
        let reply = "堤岸仓库的交接记录";
        assert!(pending_npc_disclosure(&baseline, Some(&talk)).is_some());
        for status in [
            "OPEN",
            "LOCKED",
            "COMPLETED",
            "RESOLVED",
            "FAILED",
            "CANCELLED",
            "INACTIVE",
        ] {
            let mut context = baseline.clone();
            context.entities[4].status = status.into();
            assert!(pending_npc_clue_request(&context, Some(&talk), reply).is_none());
            assert!(pending_npc_disclosure(&context, Some(&talk)).is_none());
        }
        let mut locked = baseline.clone();
        locked.entities[4].payload["eventLifecycle"]["lockedActionIds"] = json!(["talk"]);
        assert!(pending_npc_clue_request(&locked, Some(&talk), reply).is_none());
        assert!(pending_npc_disclosure(&locked, Some(&talk)).is_none());
        let mut remote = baseline.clone();
        remote.relations[1].to_entity_id = 4;
        assert!(pending_npc_clue_request(&remote, Some(&talk), reply).is_none());
        assert!(pending_npc_disclosure(&remote, Some(&talk)).is_none());
        let mut finished = baseline.clone();
        finished.entities[4].payload["progression"]["completedObjectiveIds"] = json!(["ask"]);
        assert!(pending_npc_clue_request(&finished, Some(&talk), reply).is_none());
        assert!(pending_npc_disclosure(&finished, Some(&talk)).is_none());
        let mut no_anchor = baseline.clone();
        no_anchor.entities[4].payload["progression"]["objectives"][0]["requiredReplyText"] =
            json!(" ");
        assert!(pending_npc_clue_request(&no_anchor, Some(&talk), reply).is_none());
        assert!(pending_npc_disclosure(&no_anchor, Some(&talk)).is_none());
        let inspect = action(&baseline, "inspect_location_square");
        assert!(pending_npc_clue_request(&baseline, Some(&inspect), reply).is_none());
        assert!(pending_npc_disclosure(&baseline, Some(&inspect)).is_none());
        let mut next_is_inspect = baseline.clone();
        next_is_inspect.entities[4].payload["progression"]["objectives"] =
            context().entities[4].payload["progression"]["objectives"].clone();
        next_is_inspect.entities[4].payload["progression"]["completedObjectiveIds"] =
            json!(["ask"]);
        assert!(pending_npc_clue_request(&next_is_inspect, Some(&talk), reply).is_none());
        assert!(pending_npc_disclosure(&next_is_inspect, Some(&talk)).is_none());
        let mut old_task = baseline.clone();
        old_task.entities[4].payload = json!({});
        assert!(pending_npc_disclosure(&old_task, Some(&talk)).is_none());
        let mut other_target = baseline.clone();
        other_target.entities[4].payload["progression"]["objectives"][0]["targetKey"] =
            json!("player");
        assert!(pending_npc_disclosure(&other_target, Some(&talk)).is_none());
    }

    #[test]
    fn real_npc_clue_split_across_sentences_completes_task_and_unlocks_route() {
        let mut context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        // Actual DeepSeek reply from world 3 / branch 5 / node 29. The model
        // conveyed the authored clue without reciting its contiguous wording.
        let reply = "叶岚把钢笔搁在灯次本边上，没抬头，只是伸手把暖水瓶往桌里侧挪了挪。\n\n\
            “失约的送信人。”她重复了一遍，像是称了称这几个字的分量，“周叙上次来值班室，是去年雾季末。他问了那天涨潮的时刻，问完就走了。”\n\n\
            她终于看了你一眼，目光在你手里那封信的落款上停了停。\n\n\
            “他走的时候没把东西带走。一叠单子留在堤岸仓库了，说等有人来取。沿着石堤走一段就到，仓库晚上不上锁。交接记录他放在靠门的铁皮柜里——你要找线索，那儿比问我强。”\n\n\
            说完她又低头去翻灯次本，翻到当天那页，笔尖悬着，没落下去。";
        let outcome = prepare_story_progression(&context, &turn(&talk, Some(reply), None)).unwrap();
        assert_eq!(outcome.state_proposal["entities"][0]["status"], "COMPLETED");
        assert_eq!(outcome.next_task_name.as_deref(), Some("进入仓库"));
        let evidence = &outcome.state_proposal["entities"][0]["payload"]["progression"]
            ["objectiveEvidence"]["ask"]["evidence"];
        assert_eq!(evidence["claimScope"], "NPC_SAID");
        assert_eq!(evidence["anchorMatch"]["mode"], "LOCAL_LOCATION_OBJECT");
        assert_eq!(
            evidence["anchorMatch"]["anchors"],
            json!(["堤岸仓库", "交接记录"])
        );
        assert!(reply.contains(evidence["anchorMatch"]["text"].as_str().unwrap()));
        apply(&mut context, &outcome);
        assert!(action(&context, "travel_warehouse").availability.available);
        assert_eq!(
            context.entities[4].payload["progression"]["completedObjectiveIds"],
            json!(["ask"])
        );
    }

    #[test]
    fn short_spatial_clues_allow_bounded_location_object_rephrasing() {
        let context = location_object_clue_context();
        for (anchor, reply) in [
            (
                "堤岸仓库的交接记录",
                "交接记录就在堤岸仓库，靠门的铁皮柜里。",
            ),
            ("堤岸仓库的交接记录", "堤岸仓库里放着交接记录。"),
            (
                "堤岸仓库的交接记录",
                "我不知道周叙去了哪里，但交接记录在堤岸仓库。",
            ),
            (
                "堤岸仓库的交接记录",
                "交接记录在堤岸仓库，要是你想找就去看看。",
            ),
            ("堤岸仓库的交接记录", "东西留在堤岸仓库，交接记录放在里面。"),
            ("堤岸仓库的交接记录", "堤岸仓库的交接记录放在铁皮柜里。"),
            ("电台旁的返航信号", "电台旁留有返航信号。"),
            ("电台旁的返航信号", "返航信号来自电台旁。"),
        ] {
            assert!(
                reply_anchor_evidence(&context, reply, anchor).is_some(),
                "{reply}"
            );
        }
    }

    #[test]
    fn real_npc_relative_container_before_object_completes_clue() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        // Actual follow-up from node 33: location topic, then local container,
        // then object. The unrelated final question topic is not the clue.
        let reply = "叶岚没有立刻回答。她把灯次本翻回上一页，指尖点了点当天记录边上那处涂改过的地方，又合上。\n\n\
            “去年雾季末，他最后一次来值班室。”她声音不高，“问的是当天涨潮的时刻，问完就走，伞也没拿。”\n\n\
            她抬眼看你，目光又在你手里那封信的落款上停了一下。\n\n\
            “我能给的就这些。石堤走一段，堤岸仓库晚上不上锁，靠门的铁皮柜里有他的交接记录——比我嘴里的东西实在。你要真想知道他最后去了哪儿，去翻单子，别在这儿耗。”";
        let outcome = prepare_story_progression(&context, &turn(&talk, Some(reply), None)).unwrap();
        assert_eq!(outcome.state_proposal["entities"][0]["status"], "COMPLETED");
        assert_eq!(
            outcome.state_proposal["entities"][0]["payload"]["progression"]["objectiveEvidence"]
                ["ask"]["evidence"]["anchorMatch"]["mode"],
            "ADJACENT_LOCAL_CONTAINER"
        );
        assert!(outcome
            .changes
            .iter()
            .any(|change| change.kind == "LOCATION_UNLOCKED"));
    }

    #[test]
    fn local_container_requires_adjacent_location_and_cannot_introduce_another_place() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        for reply in [
            "堤岸仓库晚上不上锁，我家靠门的铁皮柜里有交接记录。",
            "堤岸仓库晚上不上锁，靠门的我家铁皮柜里有交接记录。",
            "堤岸仓库晚上不上锁，顺便说件别的事，靠门的柜里有交接记录。",
            "堤岸仓库晚上不上锁，靠门的柜里没有交接记录。",
            "堤岸仓库晚上不上锁，靠门的房子里有交接记录。",
        ] {
            assert!(
                prepare_story_progression(&context, &turn(&talk, Some(reply), None))
                    .unwrap()
                    .changes
                    .is_empty(),
                "{reply}"
            );
        }
    }

    #[test]
    fn clue_mentions_do_not_pass_when_denied_uncertain_or_unrelated() {
        let context = location_object_clue_context();
        let talk = action(&context, "talk_witness");
        let far_apart = format!(
            "东西留在堤岸仓库。{}交接记录放在柜子里。",
            "潮水又涨了。".repeat(30)
        );
        for reply in [
            "我不知道堤岸仓库的交接记录。",
            "我不知道交接记录在哪；堤岸仓库就在海边。",
            "堤岸仓库的交接记录？我不知道。",
            "交接记录不在堤岸仓库。",
            "堤岸仓库的交接记录没有留在那里。",
            "我没见过堤岸仓库的交接记录。",
            "如果交接记录在堤岸仓库，你就能找到它。",
            "也许交接记录就在堤岸仓库。",
            "难道堤岸仓库的交接记录还在那儿？",
            "一叠单子留在堤岸仓库了。",
            "交接记录在靠门的铁皮柜里。",
            "东西留在堤岸仓库。\n\n交接记录放在柜子里。",
            "堤岸仓库很旧，交接记录有三页。",
            "东西留在堤岸仓库，交接记录放在广场。",
            "东西留在堤岸仓库，交接记录放在我家。",
            "堤岸仓库和交接记录都在我家。",
            &far_apart,
        ] {
            assert!(
                prepare_story_progression(&context, &turn(&talk, Some(reply), None))
                    .unwrap()
                    .changes
                    .is_empty(),
                "{reply}"
            );
        }
        assert!(
            reply_anchor_evidence(&context, "叶岚很安静，钥匙在桌上。", "叶岚的钥匙").is_none(),
            "the bounded fallback must not split arbitrary possessive clauses"
        );
    }

    #[test]
    fn custom_dialogue_without_location_preconditions_cannot_complete_a_remote_goal() {
        let mut context = context();
        context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.id == "talk_{targetKey}")
            .unwrap()
            .preconditions
            .clear();
        for (destination, status) in [(4, "ACTIVE"), (3, "INACTIVE")] {
            let placement = context
                .relations
                .iter_mut()
                .find(|relation| {
                    relation.from_entity_id == 2 && relation.relation_type == "ACTOR_AT"
                })
                .unwrap();
            placement.to_entity_id = destination;
            placement.status = status.into();
            let talk = action(&context, "talk_witness");
            assert!(
                talk.availability.available,
                "the template itself allows this custom action"
            );
            assert!(
                prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                    .unwrap()
                    .changes
                    .is_empty()
            );
        }
        context
            .relations
            .retain(|relation| relation.from_entity_id != 2);
        let talk = action(&context, "talk_witness");
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
        context.relations.push(relation(20, "ACTOR_AT", 2, 3));
        assert_eq!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .len(),
            1
        );
    }

    #[test]
    fn custom_inspection_without_location_preconditions_requires_actual_presence() {
        let mut context = context();
        let mut inspect = context
            .transition_rules
            .action_templates
            .iter()
            .find(|template| template.intent == "inspect_task")
            .unwrap()
            .clone();
        inspect.id = "custom_inspect_{targetKey}".into();
        inspect.intent = "inspect_location".into();
        inspect.target_entity_type = Some("LOCATION".into());
        inspect.preconditions.clear();
        context.transition_rules.action_templates.push(inspect);
        context.entities[4].payload["progression"]["completedObjectiveIds"] = json!(["ask"]);
        context.entities[4].payload["progression"]["objectives"][1]["targetKey"] =
            json!("warehouse");
        let remote = action(&context, "custom_inspect_warehouse");
        assert!(remote.availability.available);
        assert!(
            prepare_story_progression(&context, &turn(&remote, None, None))
                .unwrap()
                .changes
                .is_empty()
        );
        let observe = action(&context, "inspect_location_square");
        assert!(
            prepare_story_progression(&context, &turn(&observe, None, None))
                .unwrap()
                .changes
                .is_empty()
        );
        context
            .relations
            .iter_mut()
            .find(|relation| relation.from_entity_id == 1 && relation.relation_type == "ACTOR_AT")
            .unwrap()
            .to_entity_id = 4;
        context.current_scene = "旧仓库".into();
        assert!(
            prepare_story_progression(&context, &turn(&remote, None, None))
                .unwrap()
                .changes
                .iter()
                .any(|change| change.kind == "TASK_COMPLETED")
        );
    }

    #[test]
    fn invalid_unlock_route_rolls_back_the_entire_local_proposal() {
        let mut context = context();
        context.entities[4].payload["progression"]["completedObjectiveIds"] = json!(["ask"]);
        context
            .relations
            .retain(|relation| relation.relation_type != "LOCATION_CONNECTS");
        let before = context.entities[4].payload.clone();
        let observe = action(&context, "inspect_location_square");
        assert!(
            prepare_story_progression(&context, &turn(&observe, None, None))
                .unwrap_err()
                .contains("连接")
        );
        assert_eq!(context.entities[4].payload, before);
        context
            .relations
            .push(relation(6, "LOCATION_CONNECTS", 2, 4));
        assert!(
            prepare_story_progression(&context, &turn(&observe, None, None)).is_err(),
            "actor cannot manufacture a location route"
        );
    }

    #[test]
    fn legacy_and_terminal_tasks_do_not_guess_or_repeat_completion() {
        let mut context = context();
        let talk = action(&context, "talk_witness");
        context.entities[4].status = "COMPLETED".into();
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
        context.entities[4].status = "ACTIVE".into();
        context.entities[4].payload = json!({"description":"寻找线索"});
        assert!(
            prepare_story_progression(&context, &turn(&talk, Some("旧仓库"), None))
                .unwrap()
                .changes
                .is_empty()
        );
    }

    #[test]
    fn untrusted_model_cannot_complete_tasks_unlock_routes_or_teleport_player() {
        let context = context();
        let actions = resolve_dynamic_actions(&context);
        let validation = NarrativePatchValidationContext {
            entities: context.entities.clone(),
            relations: context.relations.clone(),
            player_entity_key: context.player_entity_key.clone(),
            playable_actor_identity: json!({}),
            allowed_actions: actions,
            selected_action: Some(action(&context, "inspect_location_square")),
        };
        for patch in [
            json!({"entities":[{"entityType":"TASK","entityKey":"clue","status":"COMPLETED"}]}),
            json!({"entities":[{"entityType":"TASK","entityKey":"clue","payload":{"progression":null}}]}),
            json!({"entities":[{"entityType":"LOCATION","entityKey":"warehouse","payload":{"unlocked":true}}]}),
            json!({"relations":[{"relationType":"LOCATION_CONNECTS","fromEntityType":"LOCATION","fromEntityKey":"square","toEntityType":"LOCATION","toEntityKey":"warehouse"}]}),
            json!({"relations":[{"relationType":"ACTOR_FOCUS_ON","fromEntityType":"ACTOR","fromEntityKey":"player","toEntityType":"TASK","toEntityKey":"arrive"}]}),
            json!({"relations":[{"relationType":"ACTOR_AT","fromEntityType":"ACTOR","fromEntityKey":"player","toEntityType":"LOCATION","toEntityKey":"warehouse"}]}),
        ] {
            assert!(
                !validate_narrative_state_patch(&validation, &patch).is_empty(),
                "{patch}"
            );
        }
        let same_location = json!({"relations":[{"relationType":"ACTOR_AT","fromEntityType":"ACTOR","fromEntityKey":"player","toEntityType":"LOCATION","toEntityKey":"square"}]});
        assert!(validate_narrative_state_patch(&validation, &same_location).is_empty());
    }

    #[test]
    fn resolved_events_release_locks_and_declared_routes_do_not_gain_shortcuts() {
        for status in ["RESOLVED", "FAILED"] {
            assert!(derive_event_lifecycle(Some(&json!({"eventLifecycle":{"status":status,"lockedActionIds":["talk"]},"lockedActionIds":["travel"]}))).locked_action_ids.is_empty());
        }
        let mut context = context();
        context.entities.push(entity(
            7,
            "LOCATION",
            "unconnected",
            "远处",
            "ACTIVE",
            json!({}),
        ));
        context.known_regions.push("远处".into());
        context.relations.retain(|relation| {
            !(relation.relation_type == "LOCATION_CONNECTS" && relation.from_entity_id == 3)
        });
        assert!(resolve_dynamic_actions(&context)
            .iter()
            .all(|action| action.target_location_key.as_deref() != Some("unconnected")));
        assert!(resolve_dynamic_actions(&context)
            .iter()
            .all(|action| action.id != "travel_square"));
    }
}
