//! Explicit continuation of a completed authored chain on the existing branch map.
//! The caller owns CONTINUE_STORY authorization and an atomic graph/head CAS.
use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{json, Value};

use super::{
    action_effects::{prepare_action_effects, simulate_action_effects},
    state_machine::{
        derive_event_lifecycle, resolve_dynamic_actions, RuntimeActionResolverContext,
        RuntimeResolvedAction,
    },
    story_progression::{
        authored_chapter, authored_finding, authored_tool_action, completed_story_resolution,
        confirmed_story_findings, matches_authored_tool_action, npc_reply_matches_evidence,
        owned_npc_facts, public_objective_evidence, NpcClueRequest,
    },
    world_properties::read_property_value,
};
use crate::models::{ActionTemplateKind, InteractiveEntitySummaryDto, TaskAuthorStep};

/// Shared by the continuation author and its reviewer. Current presentation has
/// a different evidence time from a future authored investigation.
pub(crate) const CONTINUATION_PRESENTATION_BOUNDARY: &str = r#"续章的 prose/summary 是新目标执行前的公开承接，不是重新创建世界。currentScene 和 NPC 的 locationKey 是当前图谱位置；confirmedFindings 是在 sourceNodeId 时取得的材料，heardNpcStatements 只证明该人物当时说过这些话。旧观察地点、人物说法或 nextHook 不能单独证明某个具体物件现在仍在那里、已被搬回或从未离开；同一说法重复出现在旧摘要中也不增加证据。
承接旧话时保留人物与当时的归属，例如“某人之前提到柜边的盒子，可以去核对”，不能改成“盒子仍在柜边”。若已知当前位置有明确支持则直接描述，不要求一律加“可能”；没有记录也不反向断言物件不在、已被移动或过去未发生。当前普通光线、陈设、纸张外观可以自然描写，但不能借背景创作确定旧物件的新位置、历史成因、检测结果或新增行动门槛。
新章可以在已有地点创作待调查的纸张、痕迹、文字和合规工具读数，放进对应 INSPECT 的 authoredFinding；chapter.resolution/answer 评价这些材料取得后的有限结论。未来材料和私有答案不能为当前 prose/summary 的事实断言提供依据，也不能提前公布尚未取得的结果。"#;

#[derive(Debug, Clone)]
pub struct StoryContinuationPlan {
    pub task_name: String,
    pub prose: String,
    pub summary: String,
    pub current_objective: String,
    /// Only one new TASK. The caller resets player focus through normal graph sync.
    pub state_proposal: Value,
    pub action_steps: Vec<TaskAuthorStep>,
}

fn text(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn required_text(value: &Value, field: &str, limit: usize) -> Result<String, String> {
    let text = text(value, field);
    if text.is_empty() || text.chars().count() > limit {
        return Err(format!("续章 {field} 为空或超出长度限制"));
    }
    Ok(text)
}

fn exact_fields(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("续章内容必须为 JSON 对象")?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("续章包含未许可字段，不能创建人物、地点或自由修改状态".into());
    }
    Ok(())
}

fn key_entity<'a>(
    context: &'a RuntimeActionResolverContext,
    key: &str,
) -> Option<&'a InteractiveEntitySummaryDto> {
    context
        .entities
        .iter()
        .find(|entity| entity.entity_key == key)
}

fn open_location(entity: &InteractiveEntitySummaryDto) -> bool {
    entity.entity_type == "LOCATION"
        && entity.status == "ACTIVE"
        && entity.payload.get("unlocked").and_then(Value::as_bool) != Some(false)
        && entity.payload.get("isUnlocked").and_then(Value::as_bool) != Some(false)
        && entity
            .payload
            .get("visibility")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_uppercase()
            != "HIDDEN"
}

fn actor_location<'a>(
    context: &'a RuntimeActionResolverContext,
    actor_id: i64,
) -> Option<&'a InteractiveEntitySummaryDto> {
    let positions = context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == actor_id
        })
        .collect::<Vec<_>>();
    if positions.len() != 1 {
        return None;
    }
    context
        .entities
        .iter()
        .find(|entity| entity.id == positions[0].to_entity_id && entity.entity_type == "LOCATION")
}

fn signature(objective: &Value) -> (String, String, String) {
    (
        text(objective, "kind").to_ascii_uppercase(),
        text(objective, "targetKey"),
        if text(objective, "kind") == "INSPECT" {
            text(&objective["authoredFinding"], "content")
        } else {
            text(objective, "requiredReplyText")
        }
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect(),
    )
}

pub(crate) fn check_completed_task(task: &InteractiveEntitySummaryDto) -> Result<(), String> {
    if task.status != "COMPLETED" {
        return Err("请先完成全部现有受管任务，失败或锁定任务不能跳过".into());
    }
    let progression = &task.payload["progression"];
    if progression["version"].as_u64() != Some(1) {
        return Err("现有任务进度版本无效，不能续章".into());
    }
    let objectives = progression["objectives"]
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or("现有任务缺少目标，不能续章")?;
    let completed = progression["completedObjectiveIds"]
        .as_array()
        .ok_or("现有任务完成记录无效")?;
    let mut ids = HashSet::new();
    for objective in objectives {
        let id = text(objective, "id");
        if id.is_empty()
            || !ids.insert(id)
            || text(objective, "targetKey").is_empty()
            || !matches!(
                text(objective, "kind").as_str(),
                "TALK" | "TRAVEL" | "INSPECT"
            )
        {
            return Err("现有任务目标无效，不能续章".into());
        }
    }
    let done = completed
        .iter()
        .filter_map(Value::as_str)
        .collect::<HashSet<_>>();
    if done.len() != completed.len()
        || done.len() != ids.len()
        || ids.iter().any(|id| !done.contains(id.as_str()))
    {
        return Err("现有任务尚有未完成或不一致的目标记录".into());
    }
    Ok(())
}

fn continuation_baseline(
    context: &RuntimeActionResolverContext,
) -> Result<(&InteractiveEntitySummaryDto, &InteractiveEntitySummaryDto), String> {
    authoring_baseline(context, true)
}

fn authoring_baseline(
    context: &RuntimeActionResolverContext,
    require_completed: bool,
) -> Result<(&InteractiveEntitySummaryDto, &InteractiveEntitySummaryDto), String> {
    let player = key_entity(context, &context.player_entity_key)
        .filter(|entity| entity.entity_type == "ACTOR")
        .ok_or("续章缺少当前玩家")?;
    if matches!(
        player.status.as_str(),
        "DEAD" | "ABSENT" | "CAPTURED" | "HIDDEN"
    ) {
        return Err("玩家当前状态不能开始续章".into());
    }
    let mut keys = HashSet::new();
    let mut ids = HashSet::new();
    if context.entities.iter().any(|entity| {
        entity.worldbook_id != player.worldbook_id
            || entity.branch_id != player.branch_id
            || !keys.insert(entity.entity_key.as_str())
            || !ids.insert(entity.id)
    }) {
        return Err("续章图谱不属于同一分支或包含重复实体".into());
    }
    let location = actor_location(context, player.id)
        .filter(|entity| open_location(entity))
        .ok_or("续章需要唯一且已开放的玩家所在地点")?;
    if location.name.trim() != context.current_scene.trim() {
        return Err("玩家位置与当前场景不一致，不能续章".into());
    }
    if require_completed {
        let blockers = super::task_repair::continuation_blockers(&context.entities);
        if !blockers.is_empty() {
            return Err(blockers.join("；"));
        }
        let tasks = context
            .entities
            .iter()
            .filter(|entity| {
                entity.entity_type == "TASK" && entity.payload.get("progression").is_some()
            })
            .collect::<Vec<_>>();
        if tasks.is_empty()
            || !tasks
                .iter()
                .any(|task| task.name.trim() == context.current_task.trim())
        {
            return Err("当前任务不是已完成的受管剧情链，不能续章".into());
        }
        for task in &tasks {
            check_completed_task(task)?;
            let next = text(&task.payload["progression"], "nextTaskKey");
            if !next.is_empty() && !tasks.iter().any(|task| task.entity_key == next) {
                return Err("现有任务链引用了缺失的后续任务".into());
            }
        }
    }
    for entity in &context.entities {
        let relevant_task = entity.entity_type == "TASK"
            && (entity.name.trim() == context.current_task.trim()
                || context.relations.iter().any(|relation| {
                    relation.status == "ACTIVE"
                        && relation.to_entity_id == entity.id
                        && ((relation.relation_type == "ACTOR_FOCUS_ON"
                            && relation.from_entity_id == player.id)
                            || (relation.relation_type == "LOCATION_HOSTS_TASK"
                                && relation.from_entity_id == location.id))
                }));
        if entity.entity_type != "WORLD"
            && entity.id != player.id
            && entity.id != location.id
            && !relevant_task
        {
            continue;
        }
        let lifecycle = derive_event_lifecycle(Some(&entity.payload));
        let explicit_lock = [
            "/lifecycle/interactionMode",
            "/eventLifecycle/interactionMode",
            "/interactionMode",
        ]
        .iter()
        .any(|path| entity.payload.pointer(path).and_then(Value::as_str) == Some("STORY_LOCKED"));
        let input_locked = [
            "/lifecycle/freeInputAllowed",
            "/eventLifecycle/freeInputAllowed",
        ]
        .iter()
        .any(|path| entity.payload.pointer(path).and_then(Value::as_bool) == Some(false));
        if explicit_lock
            || input_locked
            || lifecycle.status == "LOCKED"
            || !lifecycle.locked_action_ids.is_empty()
        {
            return Err("当前剧情或事件仍被锁定，不能开始续章".into());
        }
    }
    Ok((player, location))
}

fn place_player(
    context: &mut RuntimeActionResolverContext,
    location: &InteractiveEntitySummaryDto,
) {
    let player_id = key_entity(context, &context.player_entity_key).unwrap().id;
    for relation in &mut context.relations {
        if relation.relation_type == "ACTOR_AT"
            && relation.status == "ACTIVE"
            && relation.from_entity_id == player_id
        {
            relation.to_entity_id = location.id;
        }
    }
    context.current_scene = location.name.clone();
}

fn direct_route(
    context: &RuntimeActionResolverContext,
    from: &InteractiveEntitySummaryDto,
    to: &InteractiveEntitySummaryDto,
) -> bool {
    context.relations.iter().any(|relation| {
        relation.relation_type == "LOCATION_CONNECTS"
            && relation.status == "ACTIVE"
            && relation.from_entity_id == from.id
            && relation.to_entity_id == to.id
    }) || [
        "connectedLocationKeys",
        "connectedLocationNames",
        "connections",
    ]
    .iter()
    .any(|field| {
        from.payload
            .get(*field)
            .and_then(Value::as_array)
            .is_some_and(|values| {
                values.iter().any(|value| {
                    value.as_str()
                        == Some(if *field == "connectedLocationKeys" {
                            &to.entity_key
                        } else {
                            &to.name
                        })
                })
            })
    })
}

fn travel_action(action: &RuntimeResolvedAction, target: &str) -> bool {
    action.availability.available
        && action.target_location_key.as_deref() == Some(target)
        && matches!(action.intent.as_str(), "travel" | "force_travel" | "risk")
}

fn simulation_key(
    context: &RuntimeActionResolverContext,
    location: &InteractiveEntitySummaryDto,
) -> String {
    json!({"location":location.id,"budgets":context.entities.iter()
        .filter(|entity|matches!(entity.entity_type.as_str(),"ACTOR"|"ITEM"))
        .map(|entity|json!({"id":entity.id,"status":entity.status,
            "attributes":entity.payload.get("attributes"),"quantity":entity.payload.get("quantity")}))
        .collect::<Vec<_>>()}).to_string()
}

fn advance_objective_paths(
    paths: Vec<(
        RuntimeActionResolverContext,
        InteractiveEntitySummaryDto,
        Vec<TaskAuthorStep>,
    )>,
    objective_id: &str,
    kind: &str,
    target: &InteractiveEntitySummaryDto,
    tool_action: Option<&Value>,
) -> Vec<(
    RuntimeActionResolverContext,
    InteractiveEntitySummaryDto,
    Vec<TaskAuthorStep>,
)> {
    let mut next_paths = Vec::new();
    let mut seen = HashSet::new();
    for (simulated, location, prior_steps) in paths {
        let eligible = match kind {
            "TALK" => {
                target.entity_type == "ACTOR"
                    && actor_location(&simulated, target.id).map(|at| at.id) == Some(location.id)
            }
            "TRAVEL" => {
                open_location(target)
                    && target.id != location.id
                    && direct_route(&simulated, &location, target)
            }
            "INSPECT" => open_location(target) && target.id == location.id,
            _ => false,
        };
        if !eligible {
            continue;
        }
        for action in resolve_dynamic_actions(&simulated) {
            let matches = match kind {
                "TALK" => talk_action(&action, target),
                "TRAVEL" => travel_action(&action, &target.entity_key),
                "INSPECT" => {
                    if let Some(tool) = tool_action {
                        matches_authored_tool_action(&simulated, &action, &target.entity_key, tool)
                    } else {
                        action.availability.available
                            && crate::services::story_progression::targets_location_inspection(
                                &action,
                                &target.entity_key,
                            )
                    }
                }
                _ => false,
            };
            if !matches {
                continue;
            }
            let mut next = simulated.clone();
            let Ok(effects) =
                super::action_effects::prepare_action_effects(&simulated, Some(&action))
            else {
                continue;
            };
            if simulate_action_effects(&mut next, &action).is_err() {
                continue;
            }
            let next_location = if kind == "TRAVEL" {
                place_player(&mut next, target);
                target.clone()
            } else {
                location.clone()
            };
            if seen.insert(simulation_key(&next, &next_location)) {
                let mut steps = prior_steps.clone();
                steps.push(TaskAuthorStep {
                    objective_id: objective_id.into(),
                    action_id: action.id.clone(),
                    action_label: action.label.clone(),
                    costs: effects
                        .changes
                        .iter()
                        .map(|change| change.label.clone())
                        .collect(),
                });
                next_paths.push((next, next_location, steps));
                if next_paths.len() >= 256 {
                    return next_paths;
                }
            }
        }
    }
    next_paths
}

fn legal_routes(
    context: &RuntimeActionResolverContext,
    start: &InteractiveEntitySummaryDto,
) -> (
    HashMap<String, Vec<RuntimeActionResolverContext>>,
    Vec<Value>,
) {
    let mut reached = HashMap::from([(start.entity_key.clone(), vec![context.clone()])]);
    let mut seen = HashSet::from([simulation_key(context, start)]);
    let mut pending = VecDeque::from([(context.clone(), start.clone())]);
    let mut route_keys = HashSet::new();
    let mut routes = Vec::new();
    while let Some((simulated, from)) = pending.pop_front() {
        let actions = resolve_dynamic_actions(&simulated);
        for to in context
            .entities
            .iter()
            .filter(|entity| open_location(entity) && entity.id != from.id)
        {
            if !direct_route(&simulated, &from, to) {
                continue;
            }
            for action in actions
                .iter()
                .filter(|action| travel_action(action, &to.entity_key))
            {
                let mut next = simulated.clone();
                if simulate_action_effects(&mut next, action).is_err() {
                    continue;
                }
                place_player(&mut next, to);
                let state_key = simulation_key(&next, to);
                if !seen.contains(&state_key) {
                    if seen.len() >= 256 {
                        continue;
                    }
                    seen.insert(state_key);
                    reached
                        .entry(to.entity_key.clone())
                        .or_default()
                        .push(next.clone());
                    pending.push_back((next, to.clone()));
                }
                if route_keys.insert((from.entity_key.clone(), to.entity_key.clone())) {
                    routes.push(json!({"fromKey":from.entity_key,"toKey":to.entity_key}));
                }
            }
        }
    }
    (reached, routes)
}

/// Allowlisted current-branch data; never serialize entity payloads or evidence.
pub fn prepare_story_continuation_context(
    context: &RuntimeActionResolverContext,
) -> Result<Value, String> {
    continuation_baseline(context)?;
    let mut result = prepare_task_authoring_context(context)?;
    let player = key_entity(context, &context.player_entity_key).ok_or("续章缺少当前玩家")?;
    let mut records = Vec::new();
    let mut selected_chars = 0;
    let mut eligible = 0;
    for fact in earned_talk_facts(context, player) {
        if !result["npcs"]
            .as_array()
            .is_some_and(|npcs| npcs.iter().any(|npc| npc["key"] == fact.npc_key))
        {
            continue;
        }
        eligible += 1;
        let mut record = json!({"npcKey":fact.npc_key,"knownFactIndex":fact.known_fact_index,
            "taskKey":fact.task_key,"objectiveId":fact.objective_id,"sourceNodeId":fact.source_node_id,
            "basis":"SEMANTIC_RECEIPT","claimScope":"NPC_SAID"});
        if let Some(recheck) = fact.recheck {
            record["recheck"] = recheck;
        }
        let chars = record.to_string().chars().count();
        if records.len() < HEARD_NPC_MAX_RECORDS && selected_chars + chars <= HEARD_NPC_MAX_CHARS {
            selected_chars += chars;
            records.push(record);
        }
    }
    // Author-only derived hints. The general sources used by review/repair keep
    // their exact historical shape, including all knowledge and heard excerpts.
    result["earnedTalkFacts"] = json!({"records":records,
        "boundary":"knownFactIndex 从0开始，指向同 npcKey 的 npcs[].knownFacts 整条命题。这里只列本支已完成 TALK 的成功语义收据明确核验过的信息（原门槛至少0.90），不再设为新目标；不是世界真相。短标签出现不代表整条知识已听，未列出也不表示未听过；完整原话仍见 heardNpcStatements，可向同一人物询问确实不同的信息。",
        "retrieval":{"maxRecords":HEARD_NPC_MAX_RECORDS,"maxChars":HEARD_NPC_MAX_CHARS,
            "eligibleRecords":eligible,"omittedRecords":eligible-records.len(),
            "selectedChars":selected_chars,"omittedRecordsAreNotAbsenceEvidence":true}});
    Ok(result)
}

/// Project only fields touched by the real settlement plan. The baseline values
/// are current; the before/after pair belongs to one uncommitted route simulation.
fn tool_settlement_preview(
    current: &RuntimeActionResolverContext,
    simulated: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
) -> Option<Value> {
    let plan = prepare_action_effects(simulated, Some(action)).ok()?;
    let changes = plan
        .changes
        .iter()
        .map(|change| {
            let entity_type = change.source["entityType"].as_str()?;
            let property_key = change.source["propertyKey"].as_str()?;
            let entity = current.entities.iter().find(|entity| {
                entity.entity_type == entity_type && entity.entity_key == change.entity_key
            })?;
            let (subject, field, current_value) = match entity_type {
                "ACTOR" if entity.entity_key == current.player_entity_key => (
                    "PLAYER",
                    format!("payload.attributes.{property_key}"),
                    read_property_value(
                        current.property_schemas.get("ACTOR")?,
                        &entity.payload,
                        property_key,
                    )?,
                ),
                "ITEM"
                    if action.target_item_key.as_deref() == Some(entity.entity_key.as_str())
                        && property_key == "quantity" =>
                {
                    (
                        "ITEM",
                        "payload.quantity".into(),
                        entity.payload.get("quantity")?.clone(),
                    )
                }
                _ => return None,
            };
            let effect = simulated
                .transition_rules
                .action_templates
                .iter()
                .find(|template| {
                    template.kind == ActionTemplateKind::Item
                        && change.source["templateId"] == template.id
                })?
                .effects
                .get(usize::try_from(change.source["effectIndex"].as_u64()?).ok()?)?;
            Some(json!({"source":"LOCAL_ACTION_EFFECT","effectType":change.source["effectType"],
                "subject":subject,"entityType":entity_type,"entityKey":entity.entity_key,
                "field":field,"declaredAmount":effect.amount?,"currentValue":current_value,
                "simulatedBefore":change.before,"simulatedAfter":change.after,"label":change.label}))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(json!({"basis":"SIMULATED_REACHABLE_PATH","committed":false,"changes":changes}))
}

/// Shared author inputs without claiming unfinished tasks have been completed.
const HEARD_NPC_MAX_RECORDS: usize = 12;
const HEARD_NPC_MAX_CHARS: usize = 8_000;

fn publicly_recorded(entity: &InteractiveEntitySummaryDto) -> bool {
    let private_marker = |value: &str| {
        matches!(
            value.trim().to_ascii_uppercase().as_str(),
            "HIDDEN" | "SECRET"
        )
    };
    !private_marker(&entity.status)
        && entity.payload["isVisible"].as_bool() != Some(false)
        && !private_marker(&text(&entity.payload, "visibility"))
}

struct EarnedTalkFact {
    npc_key: String,
    known_fact_index: usize,
    information: String,
    task_key: String,
    objective_id: String,
    source_node_id: i64,
    recheck: Option<Value>,
}

/// A completed short anchor does not establish every fact containing it. Only
/// the exact full proposition bound to a successful stored receipt is reusable.
/// No private memory, live ancestor node, or model-supplied new proof is read.
fn earned_talk_facts(
    context: &RuntimeActionResolverContext,
    player: &InteractiveEntitySummaryDto,
) -> Vec<EarnedTalkFact> {
    let in_scope = |entity: &&InteractiveEntitySummaryDto| {
        entity.worldbook_id == player.worldbook_id && entity.branch_id == player.branch_id
    };
    let mut facts = Vec::new();
    for task in context.entities.iter().filter(in_scope).filter(|entity| {
        entity.entity_type == "TASK"
            && publicly_recorded(entity)
            && check_completed_task(entity).is_ok()
    }) {
        for (objective_id, public) in public_objective_evidence(&task.payload) {
            if public["kind"] != "TALK" {
                continue;
            }
            let matching_npcs = context
                .entities
                .iter()
                .filter(in_scope)
                .filter(|npc| {
                    npc.entity_type == "ACTOR"
                        && npc.id != player.id
                        && public["targetKey"] == npc.entity_key
                        && publicly_recorded(npc)
                })
                .collect::<Vec<_>>();
            if matching_npcs.len() != 1 {
                continue;
            }
            let npc = matching_npcs[0];
            let source =
                &task.payload["progression"]["objectiveEvidence"][&objective_id]["evidence"];
            let receipt = &source["anchorMatch"];
            if receipt["mode"] != "SEMANTIC_RECEIPT"
                || !receipt["probability"]
                    .as_f64()
                    .is_some_and(|p| p.is_finite() && (0.90..=1.0).contains(&p))
                || text(receipt, "model").is_empty()
            {
                continue;
            }
            let Ok(request) = serde_json::from_value::<NpcClueRequest>(receipt["request"].clone())
            else {
                continue;
            };
            let objective = task.payload["progression"]["objectives"]
                .as_array()
                .and_then(|objectives| objectives.iter().find(|o| o["id"] == objective_id));
            if request.task_key != task.entity_key
                || request.objective_id != objective_id
                || request.target_key != npc.entity_key
                || request.required_reply_text.trim().is_empty()
                || objective.and_then(|o| o["requiredReplyText"].as_str())
                    != Some(request.required_reply_text.as_str())
                || !npc_reply_matches_evidence(&request.npc_reply, source)
            {
                continue;
            }
            // Match the same first owned fact that pending_npc_clue_request
            // selects at runtime. A shared short anchor cannot earn later facts.
            let known = owned_npc_facts(&npc.payload);
            let Some((index, information)) = known
                .iter()
                .enumerate()
                .find(|(_, fact)| fact.contains(request.required_reply_text.trim()))
            else {
                continue;
            };
            if request.required_information.as_deref() != Some(information.as_str()) {
                continue;
            }
            facts.push(EarnedTalkFact {
                npc_key: npc.entity_key.clone(),
                known_fact_index: index,
                information: information.clone(),
                task_key: task.entity_key.clone(),
                objective_id,
                source_node_id: public["sourceNodeId"]
                    .as_i64()
                    .expect("validated public source"),
                recheck: public.get("recheck").cloned(),
            });
        }
    }
    facts.sort_by(|a, b| {
        b.source_node_id
            .cmp(&a.source_node_id)
            .then_with(|| a.task_key.cmp(&b.task_key))
            .then_with(|| a.objective_id.cmp(&b.objective_id))
    });
    let mut seen = HashSet::new();
    facts.retain(|fact| seen.insert((fact.npc_key.clone(), fact.information.clone())));
    facts
}

/// Read only the current branch's saved, completed objective excerpts. Restored
/// excerpts may retain ancestor source ids; no live ancestor or private memory
/// lookup is performed and the current branch never becomes their source node.
fn heard_npc_statements(
    context: &RuntimeActionResolverContext,
    player: &InteractiveEntitySummaryDto,
) -> Value {
    let in_scope = |entity: &&InteractiveEntitySummaryDto| {
        entity.worldbook_id == player.worldbook_id && entity.branch_id == player.branch_id
    };
    let mut candidates = Vec::new();
    for task in context
        .entities
        .iter()
        .filter(in_scope)
        .filter(|entity| entity.entity_type == "TASK" && publicly_recorded(entity))
    {
        for (_, record) in public_objective_evidence(&task.payload) {
            if record["kind"] != "TALK" {
                continue;
            }
            let matches = context
                .entities
                .iter()
                .filter(in_scope)
                .filter(|npc| {
                    npc.entity_type == "ACTOR"
                        && npc.id != player.id
                        && record["targetKey"] == npc.entity_key
                        && publicly_recorded(npc)
                })
                .collect::<Vec<_>>();
            if matches.len() != 1 {
                continue;
            }
            let npc = matches[0];
            let mut excerpt = json!({"worldbookId":player.worldbook_id,"branchId":player.branch_id,
                "taskKey":task.entity_key,"objectiveId":record["objectiveId"],
                "targetKey":npc.entity_key,"npcName":npc.name,"sourceNodeId":record["sourceNodeId"],
                "source":"TASK_OBJECTIVE_EVIDENCE","sourceKind":"SAVED_EXCERPT",
                "claimScope":"NPC_SAID","mechanicalAuthority":false,"text":record["evidence"]["text"],
                "textCoverage":record["evidence"]["textCoverage"]});
            if let Some(recheck) = record.get("recheck") {
                excerpt["recheck"] = recheck.clone();
            }
            candidates.push(excerpt);
        }
    }
    candidates.sort_by(|left, right| {
        right["sourceNodeId"]
            .as_i64()
            .cmp(&left["sourceNodeId"].as_i64())
            .then_with(|| text(left, "taskKey").cmp(&text(right, "taskKey")))
            .then_with(|| text(left, "objectiveId").cmp(&text(right, "objectiveId")))
    });
    let eligible_count = candidates.len();
    let mut selected_chars = 0;
    let mut records = Vec::new();
    for record in candidates {
        let chars = record.to_string().chars().count();
        if records.len() < HEARD_NPC_MAX_RECORDS && selected_chars + chars <= HEARD_NPC_MAX_CHARS {
            selected_chars += chars;
            records.push(record);
        }
    }
    json!({"records":records,"retrieval":{"maxRecords":HEARD_NPC_MAX_RECORDS,
        "maxChars":HEARD_NPC_MAX_CHARS,"selectedChars":selected_chars,
        "eligibleRecords":eligible_count,"omittedRecords":eligible_count-records.len(),
        "wholeStoredExcerptsOnly":true,"order":"source_node_id_desc_then_task_and_objective",
        "scope":"CURRENT_BRANCH_COMPLETED_OBJECTIVE_EXCERPTS",
        "omittedRecordsAreNotAbsenceEvidence":true}})
}

pub(crate) fn prepare_task_authoring_context(
    context: &RuntimeActionResolverContext,
) -> Result<Value, String> {
    let (player, location) = authoring_baseline(context, false)?;
    let (reached, routes) = legal_routes(context, location);
    let locations = context
        .entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "LOCATION" && reached.contains_key(&entity.entity_key)
        })
        .map(|entity| json!({"key":entity.entity_key,"name":entity.name}))
        .collect::<Vec<_>>();
    let npcs = context.entities.iter().filter(|entity| entity.entity_type == "ACTOR" && entity.id != player.id).filter_map(|npc| {
        let at = actor_location(context, npc.id)?;
        let paths = reached.get(&at.entity_key)?;
        if !paths.iter().any(|simulated| resolve_dynamic_actions(simulated).iter().any(|action| talk_action(action,npc))) { return None; }
        Some(json!({"key":npc.entity_key,"name":npc.name,"locationKey":at.entity_key,"knownFacts":owned_npc_facts(&npc.payload)}))
    }).collect::<Vec<_>>();
    let mut tool_actions = Vec::new();
    let mut seen_tools = HashSet::new();
    for (location_key, paths) in &reached {
        for simulated in paths {
            for action in resolve_dynamic_actions(simulated) {
                let Some(item_key) = action.target_item_key.as_deref() else {
                    continue;
                };
                let binding = json!({"actionId":action.id,"itemKey":item_key});
                if !matches_authored_tool_action(simulated, &action, location_key, &binding) {
                    continue;
                }
                let Some(preview) = tool_settlement_preview(context, simulated, &action) else {
                    continue;
                };
                if seen_tools.insert((
                    location_key.clone(),
                    action.id.clone(),
                    item_key.to_string(),
                )) {
                    tool_actions.push(json!({"locationKey":location_key,"actionId":action.id,
                        "itemKey":item_key,"itemName":action.target_item_name,"label":action.label,
                        "settlementPreview":preview}));
                }
            }
        }
    }
    tool_actions.sort_by_key(|tool| {
        (
            text(tool, "locationKey"),
            text(tool, "actionId"),
            text(tool, "itemKey"),
        )
    });
    let completed_tasks = context.entities.iter().filter(|entity| entity.entity_type == "TASK" && check_completed_task(entity).is_ok())
        .map(|task| json!({"key":task.entity_key,"title":task.name,"objectives":task.payload["progression"]["objectives"].as_array().unwrap().iter().map(|objective| {
            json!({"kind":text(objective,"kind"),"targetKey":text(objective,"targetKey"),"requiredReplyText":text(objective,"requiredReplyText")})
        }).collect::<Vec<_>>()})).collect::<Vec<_>>();
    let confirmed_findings = context
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK")
        .flat_map(|task| {
            confirmed_story_findings(&task.payload)
                .into_iter()
                .filter(|finding| finding["taskKey"] == task.entity_key)
        })
        .collect::<Vec<_>>();
    let chapter_resolutions = context
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK" && entity.status == "COMPLETED")
        .filter_map(|task| {
            completed_story_resolution(&task.payload)
                .filter(|resolution| resolution["taskKey"] == task.entity_key)
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"currentScene":{"key":location.entity_key,"name":location.name},"player":{"key":player.entity_key,"name":player.name},
        "locations":locations,"routes":routes,"npcs":npcs,"toolActions":tool_actions,"completedTasks":completed_tasks,
        "toolActionBoundary":"toolActions 只列在该地点某条可达路径模拟后仍可用的真实工具行动，不表示玩家已经到达或执行。settlementPreview 直接取本地结算计划；currentValue 是当前分支原值，simulatedBefore/After 是该路径后单次执行的预估，不是当前事实或整章预算保证。declaredAmount 是规则金额，实际变动以 before/after 为准（恢复可能受上限限制）。PLAYER 只扣除或恢复该玩家 payload.attributes 指定字段，ITEM 只消耗该工具 payload.quantity；同名工具属性不是玩家资源副本，不跟随改变。changes 为空表示无已声明数值变动，不授予额外效果。按目标顺序累计移动与工具费用仍由本地预检；不能据消耗或行动标签宣称维修成功、测得特定读数、取得物品或产生新事实，调查材料须另由合法的作者发现合同约定。",
        "confirmedFindings":confirmed_findings,"chapterResolutions":chapter_resolutions,
        "heardNpcStatements":heard_npc_statements(context,player),
        "interpretationBoundary":"confirmedFindings 只证明曾观察到所记载的材料；其解释不自动为真。chapterResolutions 是带来源的作者归纳（AUTHORED_RESOLUTION），不是独立证据，不优先于原材料，也不能证明人物身份、唯一因果、数量相符或后来无人行动。旧结论和重复摘录不能互相证明；新章节应保留未核实事项。"}),
    )
}

fn talk_action(action: &RuntimeResolvedAction, npc: &InteractiveEntitySummaryDto) -> bool {
    !matches!(npc.status.as_str(), "DEAD" | "ABSENT" | "HIDDEN")
        && npc.payload.get("isVisible").and_then(Value::as_bool) != Some(false)
        && !matches!(
            npc.payload
                .get("visibility")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_ascii_uppercase()
                .as_str(),
            "HIDDEN" | "SECRET"
        )
        && action.availability.available
        && action.target_actor_key.as_deref() == Some(npc.entity_key.as_str())
        && matches!(action.intent.as_str(), "talk" | "dialogue" | "ask" | "chat")
}

pub fn validate_story_continuation(
    context: &RuntimeActionResolverContext,
    source_node_id: i64,
    response: &Value,
) -> Result<StoryContinuationPlan, String> {
    continuation_baseline(context)?;
    let canonical = canonicalize_continuation_answer(response)?;
    validate_task_authoring(
        context,
        source_node_id,
        canonical.as_ref().unwrap_or(response),
        None,
    )
}

/// Accept one unambiguous layout error without rewriting the audited response.
/// The relocated value still passes every ordinary chapter and evidence check.
/// This compatibility is deliberately outside the shared task-repair validator.
fn canonicalize_continuation_answer(response: &Value) -> Result<Option<Value>, String> {
    // 目标写进了 chapter 里（白鸥角灯塔第五章，后台预备与玩家开启连续两次）：顶层没有 objectives、
    // 只有 chapter.objectives 时移回顶层，其余检查不变
    let hoisted = (response.get("objectives").is_none() && response.pointer("/chapter/objectives").is_some_and(Value::is_array))
        .then(|| {
            let mut moved = response.clone();
            let objectives = moved["chapter"].as_object_mut().and_then(|chapter| chapter.remove("objectives"));
            moved["objectives"] = objectives.unwrap_or(Value::Null);
            moved
        });
    let response = hoisted.as_ref().unwrap_or(response);
    let relocated = relocate_continuation_answer(response)?.or(hoisted.clone());
    // 标成完整解答却又列出尚未解答的事（真实茶馆世界 771、776 连续两次）：按更保守的
    // 「部分解答」处理，列出的未知照常保留；其余检查不变。只改本地副本，审计原文不动。
    let answer = relocated.as_ref().unwrap_or(response).pointer("/chapter/answer");
    let overclaims = answer.is_some_and(|answer| {
        answer["status"] == "ANSWERED"
            && answer["remainingUnknowns"].as_array().is_some_and(|unknowns| {
                !unknowns.is_empty()
                    && unknowns.iter().all(|text| text.as_str().is_some_and(|text| !text.trim().is_empty()))
            })
    });
    if !overclaims {
        return Ok(relocated);
    }
    let mut canonical = relocated.unwrap_or_else(|| response.clone());
    canonical["chapter"]["answer"]["status"] = json!("PARTIAL");
    Ok(Some(canonical))
}

fn relocate_continuation_answer(response: &Value) -> Result<Option<Value>, String> {
    let Some(answer) = response.get("answer") else {
        return Ok(None);
    };
    if !answer.is_object() {
        return Err("续章顶层 answer 必须是对象，不能自动修正".into());
    }
    let chapter = response
        .get("chapter")
        .and_then(Value::as_object)
        .ok_or("续章顶层 answer 只能移入已有 chapter 对象")?;
    if chapter.contains_key("answer") {
        return Err("续章不能同时提供顶层 answer 与 chapter.answer".into());
    }
    let mut canonical = response.clone();
    let answer = canonical
        .as_object_mut()
        .expect("a named answer requires an object")
        .remove("answer")
        .expect("answer was present");
    canonical["chapter"]["answer"] = answer;
    Ok(Some(canonical))
}

pub(crate) fn validate_task_authoring(
    context: &RuntimeActionResolverContext,
    source_node_id: i64,
    response: &Value,
    existing_task_key: Option<&str>,
) -> Result<StoryContinuationPlan, String> {
    let mut projected = context.clone();
    if let Some(key) = existing_task_key {
        let task = projected
            .entities
            .iter_mut()
            .find(|entity| entity.entity_type == "TASK" && entity.entity_key == key)
            .ok_or("需要补充玩法的任务不存在")?;
        super::task_repair::ensure_repairable(task)?;
        task.status = "ACTIVE".into();
        task.payload["progression"] = json!({"version":1,"objectives":response["objectives"],"completedObjectiveIds":[],"chapter":response["chapter"]});
    }
    let context = &projected;
    let (player, start) = authoring_baseline(context, false)?;
    if source_node_id <= 0 {
        return Err("续章缺少有效来源节点".into());
    }
    let task_key = existing_task_key
        .map(str::to_string)
        .unwrap_or_else(|| format!("chapter-node-{source_node_id}"));
    if existing_task_key.is_none() && key_entity(context, &task_key).is_some() {
        return Err("该来源节点已创建续章，不能重复创建".into());
    }
    exact_fields(
        response,
        &["title", "prose", "summary", "objectives", "chapter"],
    )?;
    let chapter = authored_chapter(&response["chapter"])?;
    let task_name = required_text(response, "title", 120)?;
    if let Some(key) = existing_task_key {
        let task = key_entity(context, key)
            .filter(|entity| entity.entity_type == "TASK")
            .ok_or("需要补充玩法的任务不存在")?;
        if task.name != task_name {
            return Err("补充玩法不能更改原任务名称".into());
        }
    }
    if context.entities.iter().any(|entity| {
        entity.entity_type == "TASK"
            && Some(entity.entity_key.as_str()) != existing_task_key
            && entity.name.trim().to_lowercase() == task_name.to_lowercase()
    }) {
        return Err("续章任务名称与已有任务重复".into());
    }
    let prose = required_text(response, "prose", 12000)?;
    let summary = required_text(response, "summary", 1000)?;
    let minimum_objectives = if existing_task_key.is_some() { 2 } else { 1 };
    let objectives = response["objectives"]
        .as_array()
        .filter(|items| (minimum_objectives..=4).contains(&items.len()))
        .ok_or(if existing_task_key.is_some() {
            "补充玩法必须包含 2 至 4 个有序目标"
        } else {
            "续章必须包含 1 至 4 个有序目标"
        })?;
    let earned_talk = if existing_task_key.is_none() {
        earned_talk_facts(context, player)
    } else {
        Vec::new()
    };
    let mut seen_ids = HashSet::new();
    let mut seen_targets = HashSet::new();
    let normalize = |value: &str| {
        value
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let mut finding_ids = HashSet::new();
    let mut finding_contents = HashSet::new();
    for entity in &context.entities {
        if entity.entity_type == "TASK" && Some(entity.entity_key.as_str()) != existing_task_key {
            for objective in entity.payload["progression"]["objectives"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if let Ok(finding) = authored_finding(&objective["authoredFinding"]) {
                    finding_ids.insert(normalize(&text(&finding, "id")));
                    finding_contents.insert(normalize(&text(&finding, "content")));
                }
            }
        }
        if entity.entity_type == "ACTOR" {
            for fact in owned_npc_facts(&entity.payload) {
                finding_contents.insert(normalize(&fact));
            }
        }
    }
    let mut new_finding_count = 0;
    let mut normalized = Vec::new();
    let mut simulated_paths = vec![(context.clone(), start.clone(), Vec::new())];
    for objective in objectives {
        exact_fields(
            objective,
            &[
                "id",
                "kind",
                "targetKey",
                "description",
                "requiredReplyText",
                "authoredFinding",
                "toolAction",
            ],
        )?;
        let id = required_text(objective, "id", 80)?;
        let kind = required_text(objective, "kind", 16)?;
        let target_key = required_text(objective, "targetKey", 160)?;
        // 移动目标的描述之后一律改写成「前往某地」：作者漏写时不因此整份退回（白鸥角灯塔第五章）
        let description = if kind == "TRAVEL"
            && objective["description"].as_str().is_none_or(|text| text.trim().is_empty())
        {
            "前往".to_string()
        } else {
            required_text(objective, "description", 300)?
        };
        if !seen_ids.insert(id.clone()) || !seen_targets.insert(signature(objective)) {
            return Err("续章目标重复".into());
        }
        let target = key_entity(context, &target_key).ok_or("续章引用了不存在的目标")?;
        let mut entry =
            json!({"id":id,"kind":kind,"targetKey":target_key,"description":description});
        if let Some(value) = objective
            .get("authoredFinding")
            .filter(|value| !value.is_null())
        {
            if kind != "INSPECT" {
                return Err("只有现场调查目标可以产生新发现".into());
            }
            let finding = authored_finding(value)?;
            let content = normalize(&text(&finding, "content"));
            let finding_id = normalize(&text(&finding, "id"));
            if content.is_empty()
                || finding_id.is_empty()
                || !finding_ids.insert(finding_id)
                || !finding_contents.insert(content.clone())
            {
                return Err("续章调查发现与已有内容或本章其他发现重复".into());
            }
            if [prose.as_str(), summary.as_str(), description.as_str()]
                .iter()
                .any(|visible| normalize(visible).contains(&content))
            {
                return Err("续章开场或目标提前透露了待调查发现".into());
            }
            entry["authoredFinding"] = finding;
            new_finding_count += 1;
        }
        if let Some(tool) = objective.get("toolAction") {
            if kind != "INSPECT"
                || target.entity_type != "LOCATION"
                || entry.get("authoredFinding").is_none()
            {
                return Err("工具调查只允许带 authoredFinding 的地点 INSPECT 目标".into());
            }
            entry["toolAction"] = authored_tool_action(tool)?;
        }
        match kind.as_str() {
            "TALK" => {
                let anchor = required_text(objective, "requiredReplyText", 32)?;
                if target.entity_type != "ACTOR" || target.id == player.id {
                    return Err("续章交谈目标尚未到达、不可见或当前不可交谈".into());
                }
                let information = owned_npc_facts(&target.payload)
                    .into_iter()
                    .find(|fact| fact.contains(&anchor))
                    .ok_or("续章线索不属于该 NPC 已有的平铺知识")?;
                if earned_talk.iter().any(|fact| {
                    fact.npc_key == target.entity_key && fact.information == information
                }) {
                    return Err("该人物的这条完整信息已通过交谈取得，不能再次设为续章目标".into());
                }
                entry["requiredReplyText"] = json!(anchor);
            }
            "TRAVEL" => {
                if objective
                    .get("requiredReplyText")
                    .is_some_and(|value| !value.is_null())
                {
                    return Err("只有交谈目标可以指定线索".into());
                }
            }
            "INSPECT" => {
                if objective
                    .get("requiredReplyText")
                    .is_some_and(|value| !value.is_null())
                {
                    return Err("只有交谈目标可以指定线索".into());
                }
            }
            _ => return Err("续章目标仅支持 TALK、TRAVEL、INSPECT".into()),
        }
        simulated_paths =
            advance_objective_paths(simulated_paths, &id, &kind, target, entry.get("toolAction"));
        if simulated_paths.is_empty() {
            return Err(match kind.as_str() {
                "TALK" => "续章交谈目标尚未到达、不可见、资源不足或当前不可交谈",
                "TRAVEL" => "续章移动目标未开放、无直接路线、重复当前位置、资源不足或当前不可到达",
                _ => "续章调查必须针对届时所在地点且有预算足够的可用调查动作",
            }
            .into());
        }
        normalized.push(entry);
    }
    if new_finding_count == 0 {
        return Err("续章必须通过现场调查取得至少一条新发现，不能只重复旧问答".into());
    }
    if normalized
        .last()
        .is_some_and(|objective| objective["kind"] == "TRAVEL")
    {
        return Err("章节不能以仅到达地点作为结局，请安排实际调查或交谈".into());
    }
    let new_signature = normalized.iter().map(signature).collect::<Vec<_>>();
    if context
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK")
        .filter(|entity| Some(entity.entity_key.as_str()) != existing_task_key)
        .any(|task| {
            task.payload
                .pointer("/progression/objectives")
                .and_then(Value::as_array)
                .is_some_and(|old| old.iter().map(signature).collect::<Vec<_>>() == new_signature)
        })
    {
        return Err("续章与已有任务使用了相同目标序列，请提出新的章节".into());
    }
    let action_steps = simulated_paths
        .into_iter()
        .next()
        .map(|path| path.2)
        .ok_or("作者目标缺少完整可执行路径")?;
    // A travel objective authorizes movement only. Keep the final affordable
    // action and costs in the preview, but do not treat its author-editable
    // label as permission to pick up, carry, inspect, or deliver materials.
    for objective in &mut normalized {
        if objective["kind"] == "TRAVEL" {
            let id = text(objective, "id");
            action_steps
                .iter()
                .find(|step| step.objective_id == id && !step.action_label.trim().is_empty())
                .ok_or("移动目标缺少实际授权行动说明")?;
            let target = key_entity(context, &text(objective, "targetKey"))
                .filter(|target| target.entity_type == "LOCATION")
                .ok_or("移动目标缺少已验证的地点")?;
            objective["description"] = json!(format!("前往{}", target.name));
        }
    }
    let prior_proof =
        super::story_answers::freeze_prior_evidence(context, &chapter, source_node_id)?;
    let prior_payload = json!({"source":if existing_task_key.is_some() {"AUTHOR_PLAN"} else {"STORY_CONTINUATION"},
        "sourceNodeId":source_node_id,"progression":prior_proof.as_ref().map(|proof|json!({"answerPriorEvidence":proof})).unwrap_or_else(||json!({}))});
    let prior_findings = super::story_answers::frozen_prior_findings(&prior_payload)?;
    super::story_answers::validate_answer_bindings_with_prior(
        &chapter,
        &normalized,
        &prior_findings,
    )?;
    let current_objective = text(&normalized[0], "description");
    let mut state_proposal = json!({"entities":[{"entityType":"TASK","entityKey":task_key,"name":task_name,"summary":summary,"status":"ACTIVE",
        "payload":{"description":summary,"source":if existing_task_key.is_some() {"AUTHOR_PLAN"} else {"STORY_CONTINUATION"},"sourceNodeId":source_node_id,
            "progression":{"version":1,"objectives":normalized,"completedObjectiveIds":[],"objectiveEvidence":{},"unlockLocationKeys":[],
                "chapter":chapter,"confirmedFindings":[]},
            "eventStatus":"ACTIVE","eventLifecycle":{"status":"ACTIVE","lockedActionIds":[]}}}],"relations":[]});
    if let Some(proof) = prior_proof {
        state_proposal["entities"][0]["payload"]["progression"]["answerPriorEvidence"] = proof;
    }
    Ok(StoryContinuationPlan {
        task_name,
        prose,
        summary,
        current_objective,
        state_proposal,
        action_steps,
    })
}

#[cfg(test)]
#[path = "story_continuation_format_tests.rs"]
mod format_tests;

#[cfg(test)]
#[path = "story_continuation_talk_tests.rs"]
mod talk_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::InteractiveRelationDto;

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
            branch_id: 3,
            entity_type: kind.into(),
            entity_key: key.into(),
            name: name.into(),
            summary: None,
            status: status.into(),
            payload,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }

    fn relation(id: i64, kind: &str, from: i64, to: i64) -> InteractiveRelationDto {
        InteractiveRelationDto {
            id,
            from_entity_id: from,
            to_entity_id: to,
            relation_type: kind.into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        }
    }

    pub(crate) fn context() -> RuntimeActionResolverContext {
        RuntimeActionResolverContext {
            property_schemas: Default::default(),
            entities: vec![
                entity(
                    1,
                    "ACTOR",
                    "player",
                    "旅人",
                    "ACTIVE",
                    json!({"profile":{"secret":"PLAYER_SECRET"}}),
                ),
                entity(
                    2,
                    "ACTOR",
                    "keeper",
                    "看守",
                    "ACTIVE",
                    json!({"profile":{"knownFacts":["北档案室的旧账册仍在书架。"],"secrets":["NPC_SECRET"]},"personalMemories":["PRIVATE_MEMORY"]}),
                ),
                entity(3, "LOCATION", "square", "广场", "ACTIVE", json!({})),
                entity(4, "LOCATION", "archive", "北档案室", "ACTIVE", json!({})),
                entity(
                    5,
                    "LOCATION",
                    "locked",
                    "地下室",
                    "LOCKED",
                    json!({"unlocked":false}),
                ),
                entity(
                    6,
                    "TASK",
                    "old",
                    "已结束的旧章",
                    "COMPLETED",
                    json!({"progression":{"version":1,
                    "objectives":[{"id":"old-look","kind":"INSPECT","targetKey":"square","description":"检查旧现场"}],
                    "completedObjectiveIds":["old-look"],"objectiveEvidence":{"old-look":{"text":"OLD_NPC_REPLY"}}},
                    "eventLifecycle":{"status":"RESOLVED","lockedActionIds":["talk"]}}),
                ),
                entity(7, "LOCATION", "island", "孤岛", "ACTIVE", json!({})),
                entity(
                    8,
                    "WORLD",
                    "world",
                    "海港",
                    "ACTIVE",
                    json!({"secrets":["WORLD_SECRET"]}),
                ),
            ],
            relations: vec![
                relation(1, "ACTOR_AT", 1, 3),
                relation(2, "ACTOR_AT", 2, 4),
                relation(3, "ACTOR_FOCUS_ON", 1, 6),
                relation(4, "LOCATION_CONNECTS", 3, 4),
                relation(5, "LOCATION_CONNECTS", 4, 3),
                relation(6, "LOCATION_CONNECTS", 4, 5),
            ],
            player_entity_key: "player".into(),
            current_scene: "广场".into(),
            current_task: "已结束的旧章".into(),
            known_regions: vec!["孤岛".into()],
            transition_rules: crate::commands::state_machine::schema::default_transition_rules(),
        }
    }

    pub(crate) fn response() -> Value {
        json!({"title":"整理海港旧账","prose":"旧案告一段落，你决定沿着现有路线继续调查。","summary":"检查现场后到档案室询问看守。",
        "chapter":{"question":"广场遗留纸页能否补足旧账索引？","resolution":"纸页提供了一条可与账册比对的新索引；这只是材料记录，尚不能断定是谁留下。","nextHook":"比较账册对应行的字迹。"},
        "objectives":[
            {"id":"look","kind":"INSPECT","targetKey":"square","description":"检查广场","authoredFinding":{"id":"torn-index","title":"残缺索引页","content":"石缝里夹着一张纸页，页上写着：北册第七行，签字处留空。"}},
            {"id":"go","kind":"TRAVEL","targetKey":"archive","description":"前往北档案室"},
            {"id":"ask","kind":"TALK","targetKey":"keeper","description":"询问旧账册","requiredReplyText":"北档案室的旧账册"}
        ]})
    }

    fn budgeted_context(energy: i64) -> RuntimeActionResolverContext {
        let mut context = context();
        context.property_schemas.insert(
            "ACTOR".into(),
            crate::services::world_properties::parse_property_schema(&json!({"attributes":[
                {"key":"energy","name":"体力","type":"number","min":0,"max":100}
            ]}))
            .unwrap(),
        );
        context.entities[0].payload["attributes"] = json!({"energy":energy});
        context
    }

    fn charge(context: &mut RuntimeActionResolverContext, intent: &str, amount: i64) {
        for template in &mut context.transition_rules.action_templates {
            if template.intent == intent {
                template.effects = vec![crate::models::ActionEffect {
                    effect_type: crate::models::ActionEffectType::ConsumeResource,
                    resource: Some("energy".into()),
                    amount: Some(amount),
                }];
            }
        }
    }

    fn tool_context(energy: i64) -> RuntimeActionResolverContext {
        let mut context = budgeted_context(energy);
        context.entities[0].payload["isPlayable"] = json!(true);
        context.entities.push(entity(
            9,
            "ITEM",
            "probe",
            "探测器",
            "AVAILABLE",
            json!({"quantity":1,"secret":"TOOL_SECRET"}),
        ));
        context.relations.push(relation(9, "ACTOR_OWNS_ITEM", 1, 9));
        context.transition_rules.action_templates.push(serde_json::from_value(json!({
            "id":"scan:{itemKey}","name":"检测","intent":"use_item","kind":"ITEM",
            "labelTemplate":"使用{itemName}","difficulty":"低","isDialogueAction":false,
            "preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"probe"},{"type":"PLAYER_FREE"}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":2}]
        })).unwrap());
        charge(&mut context, "travel", 1);
        context
    }

    fn tool_response() -> Value {
        let mut response = response();
        response["objectives"][0]["toolAction"] =
            json!({"actionId":"scan:probe","itemKey":"probe"});
        response["objectives"][2] = json!({"id":"scan-archive","kind":"INSPECT","targetKey":"archive",
            "description":"使用探测器检查档案室","toolAction":{"actionId":"scan:probe","itemKey":"probe"},
            "authoredFinding":{"id":"archive-reading","title":"检测结果","content":"探测器显示：纸页夹层有另一条连续折线，其年代未定。"}});
        response
    }

    #[test]
    fn tool_objectives_simulate_the_exact_tool_cost_across_travel_not_free_generic_inspection() {
        let insufficient = tool_context(4);
        assert!(resolve_dynamic_actions(&insufficient)
            .iter()
            .any(|action| action.id == "inspect_location_square" && action.availability.available));
        assert!(
            validate_story_continuation(&insufficient, 45, &tool_response()).is_err(),
            "2 + 1 + 2 cannot fit four energy"
        );
        let context = tool_context(5);
        let before = serde_json::to_value(&context.entities).unwrap();
        let plan = validate_story_continuation(&context, 45, &tool_response()).unwrap();
        assert_eq!(
            plan.state_proposal["entities"][0]["payload"]["progression"]["objectives"][0]
                ["toolAction"],
            json!({"actionId":"scan:probe","itemKey":"probe"})
        );
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
    }

    #[test]
    fn continuation_exposes_only_real_owned_available_tool_bindings_without_private_payloads() {
        let mut context = tool_context(5);
        let safe = prepare_story_continuation_context(&context).unwrap();
        let tools = safe["toolActions"].as_array().unwrap();
        assert!(tools.iter().any(|tool| tool["locationKey"] == "square"
            && tool["actionId"] == "scan:probe"
            && tool["itemKey"] == "probe"));
        assert!(tools.iter().any(|tool| tool["locationKey"] == "archive"));
        assert!(tools
            .iter()
            .all(|tool| !text(tool, "actionId").starts_with("host:")));
        assert!(!safe.to_string().contains("TOOL_SECRET"));
        context.entities[8].payload["quantity"] = Value::Null;
        assert!(
            prepare_story_continuation_context(&context).unwrap()["toolActions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(validate_story_continuation(&context, 45, &tool_response()).is_err());
    }

    #[test]
    fn tool_cost_context_keeps_player_resources_and_item_quantity_distinct_and_private() {
        let mut context = tool_context(7);
        context.entities[8].payload["attributes"] = json!({"energy":91,"quantity":77});
        context.entities[8].payload["privateMemory"] = json!("ITEM_PRIVATE_MEMORY");
        context
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .effects
            .push(crate::models::ActionEffect {
                effect_type: crate::models::ActionEffectType::ConsumeItem,
                resource: None,
                amount: Some(1),
            });
        let before = serde_json::to_value(&context.entities).unwrap();
        let safe = prepare_story_continuation_context(&context).unwrap();
        let tool = safe["toolActions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["locationKey"] == "square" && tool["actionId"] == "scan:probe")
            .unwrap();
        let preview = &tool["settlementPreview"];
        assert_eq!(preview["basis"], "SIMULATED_REACHABLE_PATH");
        assert_eq!(preview["committed"], false);
        let changes = preview["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0]["subject"], "PLAYER");
        assert_eq!(changes[0]["entityKey"], "player");
        assert_eq!(changes[0]["effectType"], "CONSUME_RESOURCE");
        assert_eq!(changes[0]["field"], "payload.attributes.energy");
        assert_eq!(changes[0]["declaredAmount"], 2);
        assert_eq!(changes[0]["currentValue"], 7);
        assert_eq!(changes[0]["simulatedBefore"], 7);
        assert_eq!(changes[0]["simulatedAfter"], 5);
        assert_eq!(changes[1]["subject"], "ITEM");
        assert_eq!(changes[1]["entityKey"], "probe");
        assert_eq!(changes[1]["effectType"], "CONSUME_ITEM");
        assert_eq!(changes[1]["field"], "payload.quantity");
        assert_eq!(changes[1]["declaredAmount"], 1);
        assert_eq!(changes[1]["currentValue"], 1);
        assert_eq!(changes[1]["simulatedBefore"], 1);
        assert_eq!(changes[1]["simulatedAfter"], 0);
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
        for private in [
            "PLAYER_SECRET",
            "NPC_SECRET",
            "PRIVATE_MEMORY",
            "TOOL_SECRET",
            "ITEM_PRIVATE_MEMORY",
            "WORLD_SECRET",
        ] {
            assert!(!safe.to_string().contains(private), "{private}");
        }
        assert!(safe["toolActionBoundary"]
            .as_str()
            .unwrap()
            .contains("不能据消耗或行动标签宣称维修成功"));
    }

    #[test]
    fn tool_cost_context_distinguishes_current_budget_from_route_preview_and_excludes_unaffordable()
    {
        let context = tool_context(5);
        let safe = prepare_story_continuation_context(&context).unwrap();
        let tool = safe["toolActions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["locationKey"] == "archive" && tool["actionId"] == "scan:probe")
            .unwrap();
        let change = &tool["settlementPreview"]["changes"][0];
        assert_eq!(change["currentValue"], 5);
        assert_eq!(change["simulatedBefore"], 4);
        assert_eq!(change["simulatedAfter"], 2);
        assert_eq!(safe["currentScene"]["key"], "square");

        // Compare with the actual shared sequential settlement, not a second
        // arithmetic implementation in the author projection.
        let mut simulated = context.clone();
        let travel = resolve_dynamic_actions(&simulated)
            .into_iter()
            .find(|action| travel_action(action, "archive"))
            .unwrap();
        simulate_action_effects(&mut simulated, &travel).unwrap();
        place_player(&mut simulated, &context.entities[3]);
        let scan = resolve_dynamic_actions(&simulated)
            .into_iter()
            .find(|action| action.id == "scan:probe")
            .unwrap();
        let actual = prepare_action_effects(&simulated, Some(&scan)).unwrap();
        assert_eq!(change["simulatedBefore"], actual.changes[0].before);
        assert_eq!(change["simulatedAfter"], actual.changes[0].after);

        let insufficient = prepare_story_continuation_context(&tool_context(2)).unwrap();
        let tools = insufficient["toolActions"].as_array().unwrap();
        assert!(tools
            .iter()
            .any(|tool| tool["locationKey"] == "square" && tool["actionId"] == "scan:probe"));
        assert!(!tools
            .iter()
            .any(|tool| tool["locationKey"] == "archive" && tool["actionId"] == "scan:probe"));
    }

    #[test]
    fn tool_cost_context_preserves_capped_restore_and_does_not_export_untouched_fields() {
        let mut context = tool_context(99);
        let effect = &mut context
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .effects[0];
        effect.effect_type = crate::models::ActionEffectType::RestoreResource;
        let safe = prepare_story_continuation_context(&context).unwrap();
        let tools = safe["toolActions"].as_array().unwrap();
        let tool = tools
            .iter()
            .find(|tool| tool["locationKey"] == "square" && tool["actionId"] == "scan:probe")
            .unwrap();
        let changes = tool["settlementPreview"]["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["effectType"], "RESTORE_RESOURCE");
        assert_eq!(changes[0]["subject"], "PLAYER");
        assert_eq!(changes[0]["declaredAmount"], 2);
        assert_eq!(changes[0]["simulatedBefore"], 99);
        assert_eq!(changes[0]["simulatedAfter"].as_f64(), Some(100.0));
        assert!(changes
            .iter()
            .all(|change| change["field"] != "payload.quantity"));
        let no_effect = tools
            .iter()
            .find(|tool| tool["locationKey"] == "square" && tool["actionId"] == "use_probe")
            .unwrap();
        assert_eq!(no_effect["settlementPreview"]["changes"], json!([]));
    }

    #[test]
    fn continuation_tool_binding_rejects_null_wrong_item_wrong_action_and_non_inspection() {
        let context = tool_context(5);
        for tool in [
            Value::Null,
            json!({"actionId":"scan:missing","itemKey":"probe"}),
            json!({"actionId":"scan:probe","itemKey":"missing"}),
            json!({"actionId":"inspect_location_square","itemKey":"probe"}),
            json!({"actionId":"scan:{itemKey}","itemKey":"probe"}),
        ] {
            let mut response = tool_response();
            response["objectives"][0]["toolAction"] = tool;
            assert!(validate_story_continuation(&context, 45, &response).is_err());
        }
        let mut no_finding = tool_response();
        no_finding["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("authoredFinding");
        assert!(validate_story_continuation(&context, 45, &no_finding).is_err());
        let mut travel_tool = tool_response();
        travel_tool["objectives"][1]["toolAction"] =
            json!({"actionId":"scan:probe","itemKey":"probe"});
        assert!(validate_story_continuation(&context, 45, &travel_tool).is_err());
    }

    #[test]
    fn continuation_tool_preflight_rejects_risk_and_independent_event_at_later_destination() {
        let mut context = tool_context(5);
        context
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .preconditions
            .clear();
        let mut risky = context.clone();
        risky
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .difficulty = "高".into();
        assert!(validate_story_continuation(&risky, 45, &tool_response()).is_err());
        let risky_context = prepare_story_continuation_context(&risky).unwrap();
        let tools = risky_context["toolActions"].as_array().unwrap();
        assert!(!tools.iter().any(|tool| tool["actionId"] == "scan:probe"));
        assert!(
            tools.iter().any(|tool| tool["actionId"] == "use_probe"
                && tool["itemKey"] == "probe"
                && tool["locationKey"] == "square"),
            "the independent ordinary default use action remains available"
        );
        context.entities.push(entity(
            10,
            "TASK",
            "alarm",
            "档案室警报",
            "ACTIVE",
            json!({"eventLifecycle":{"status":"ACTIVE"}}),
        ));
        context
            .relations
            .push(relation(10, "LOCATION_HOSTS_TASK", 4, 10));
        assert!(
            prepare_story_continuation_context(&context)
                .unwrap_err()
                .contains("档案室警报"),
            "unfinished legacy tasks cannot be skipped by continuing a managed chain"
        );
        let safe = prepare_task_authoring_context(&context).unwrap();
        assert!(safe["toolActions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["locationKey"] == "square"));
        assert!(!safe["toolActions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["locationKey"] == "archive"));
        assert!(
            validate_story_continuation(&context, 45, &tool_response()).is_err(),
            "reaching the later destination must not bypass its independent event"
        );
        let event = context.entities.last_mut().unwrap();
        event.status = "COMPLETED".into();
        event.payload = json!({"eventLifecycle":{"status":"RESOLVED","phase":"COMPLETED"}});
        assert!(validate_story_continuation(&context, 45, &tool_response()).is_ok());
    }

    #[test]
    fn objectives_share_one_resource_budget_without_mutating_the_real_graph() {
        let mut context = budgeted_context(3);
        charge(&mut context, "inspect_location", 2);
        charge(&mut context, "travel", 2);
        let before = serde_json::to_value(&context.entities).unwrap();
        assert!(validate_story_continuation(&context, 45, &response()).is_err());
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
        context.entities[0].payload["attributes"]["energy"] = json!(4);
        assert!(validate_story_continuation(&context, 45, &response()).is_ok());
        assert_eq!(context.entities[0].payload["attributes"]["energy"], 4);
    }

    #[test]
    fn reachable_map_and_npc_actions_use_resources_left_after_each_trip() {
        let mut context = budgeted_context(3);
        charge(&mut context, "travel", 2);
        charge(&mut context, "talk", 2);
        context
            .relations
            .push(relation(7, "LOCATION_CONNECTS", 4, 7));
        let safe = prepare_story_continuation_context(&context).unwrap();
        assert!(safe["locations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["key"] == "archive"));
        assert!(!safe["locations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["key"] == "island"));
        assert!(
            safe["npcs"].as_array().unwrap().is_empty(),
            "arriving with one point cannot pay two for talk"
        );
        context.entities[0].payload["attributes"]["energy"] = json!(4);
        let safe = prepare_story_continuation_context(&context).unwrap();
        assert!(safe["locations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["key"] == "island"));
        assert_eq!(safe["npcs"][0]["key"], "keeper");
    }

    #[test]
    fn an_affordable_alternative_action_can_complete_the_whole_sequence() {
        let mut context = budgeted_context(3);
        charge(&mut context, "inspect_location", 2);
        charge(&mut context, "travel", 2);
        let mut cheaper = context
            .transition_rules
            .action_templates
            .iter()
            .find(|template| template.intent == "inspect_location")
            .unwrap()
            .clone();
        cheaper.id = "quick_observe".into();
        cheaper.effects[0].amount = Some(1);
        context.transition_rules.action_templates.push(cheaper);
        assert!(validate_story_continuation(&context, 45, &response()).is_ok());
        assert_eq!(context.entities[0].payload["attributes"]["energy"], 3);
    }

    #[test]
    fn travel_description_is_host_movement_even_when_the_affordable_action_label_promises_more() {
        let mut context = budgeted_context(3);
        charge(&mut context, "travel", 2);
        charge(&mut context, "inspect_location", 2);
        let mut cheaper = context
            .transition_rules
            .action_templates
            .iter()
            .find(|template| template.intent == "travel")
            .unwrap()
            .clone();
        cheaper.id = "walk:{targetKey}".into();
        cheaper.label_template = "携带样片步行前往{targetName}并交付扫描输出".into();
        cheaper.effects[0].amount = Some(1);
        context.transition_rules.action_templates.push(cheaper);
        let mut original = response();
        original["objectives"] = json!([
            {"id":"go","kind":"TRAVEL","targetKey":"archive","description":"携带样片与第一步保存的扫描输出前往接收台，准备核对纸面接收记录。"},
            {"id":"look","kind":"INSPECT","targetKey":"archive","description":"检查档案室","authoredFinding":response()["objectives"][0]["authoredFinding"]}
        ]);
        let raw = original.clone();
        let plan = validate_story_continuation(&context, 45, &original).unwrap();
        assert_eq!(plan.action_steps[0].action_id, "walk:archive");
        assert_eq!(plan.current_objective, "前往北档案室");
        assert!(plan.action_steps[0].action_label.contains("携带样片"));
        assert_eq!(
            plan.state_proposal["entities"][0]["payload"]["progression"]["objectives"][0]
                ["description"],
            "前往北档案室"
        );
        assert!(!plan.current_objective.contains("样片"));
        assert_eq!(
            original, raw,
            "normalization must not rewrite the raw author response"
        );
        assert_eq!(context.entities[0].payload["attributes"]["energy"], 3);
    }

    #[test]
    fn a_travel_goal_without_description_is_named_after_its_destination() {
        // 白鸥角灯塔第五章：两个 TRAVEL 目标漏写 description，整份退回
        let context = context();
        let mut missing = response();
        missing["objectives"][1].as_object_mut().unwrap().remove("description");
        let plan = validate_story_continuation(&context, 45, &missing).unwrap();
        let expected = validate_story_continuation(&context, 45, &response()).unwrap();
        assert_eq!(plan.state_proposal, expected.state_proposal);
        // 调查与交谈目标仍须写明
        let mut inspect = response();
        inspect["objectives"][0]["description"] = json!("");
        assert!(validate_story_continuation(&context, 45, &inspect).is_err());
    }

    #[test]
    fn objectives_written_inside_the_chapter_are_moved_back_to_the_top() {
        // 白鸥角灯塔第五章：后台预备与玩家开启连续两次把 objectives 写进 chapter
        let context = context();
        let expected = validate_story_continuation(&context, 45, &response()).unwrap();
        let mut nested = response();
        let objectives = nested.as_object_mut().unwrap().remove("objectives").unwrap();
        nested["chapter"]["objectives"] = objectives;
        let plan = validate_story_continuation(&context, 45, &nested).unwrap();
        assert_eq!(plan.task_name, expected.task_name);
        assert_eq!(plan.current_objective, expected.current_objective);
        // 两处都有时不猜
        let mut both = response();
        both["chapter"]["objectives"] = both["objectives"].clone();
        assert!(validate_story_continuation(&context, 45, &both).is_err());
    }

    #[test]
    fn continuation_creates_only_one_new_task_and_validates_sequential_arrival() {
        let context = context();
        let before = serde_json::to_value(&context.entities).unwrap();
        let plan = validate_story_continuation(&context, 45, &response()).unwrap();
        assert_eq!(plan.task_name, "整理海港旧账");
        assert_eq!(plan.current_objective, "检查广场");
        assert_eq!(plan.prose, response()["prose"]);
        assert_eq!(plan.summary, response()["summary"]);
        assert_eq!(plan.state_proposal["entities"].as_array().unwrap().len(), 1);
        assert_eq!(plan.state_proposal["relations"], json!([]));
        let task = &plan.state_proposal["entities"][0];
        assert_eq!(task["entityKey"], "chapter-node-45");
        assert_eq!(task["status"], "ACTIVE");
        assert_eq!(task["payload"]["sourceNodeId"], 45);
        assert_eq!(task["payload"]["progression"]["version"], 1);
        assert_eq!(
            task["payload"]["progression"]["completedObjectiveIds"],
            json!([])
        );
        assert_eq!(
            task["payload"]["progression"]["objectiveEvidence"],
            json!({})
        );
        assert!(task["payload"]["progression"].get("nextTaskKey").is_none());
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
        let mut remote_first = response();
        remote_first["objectives"]
            .as_array_mut()
            .unwrap()
            .swap(0, 2);
        assert!(validate_story_continuation(&context, 45, &remote_first).is_err());
        let mut inspect_after_arrival = response();
        inspect_after_arrival["objectives"] = json!([
            {"id":"go","kind":"TRAVEL","targetKey":"archive","description":"前往档案室"},
            {"id":"look","kind":"INSPECT","targetKey":"archive","description":"检查档案室","authoredFinding":response()["objectives"][0]["authoredFinding"]}
        ]);
        assert!(validate_story_continuation(&context, 45, &inspect_after_arrival).is_ok());
    }

    #[test]
    fn continuation_cannot_promise_site_inspection_from_self_observation_only() {
        let mut context = context();
        context
            .transition_rules
            .action_templates
            .retain(|template| template.intent != "inspect_location");
        assert!(resolve_dynamic_actions(&context)
            .iter()
            .any(|action| action.kind == "SELF"
                && action.intent == "observe"
                && action.availability.available));
        assert!(validate_story_continuation(&context, 45, &response()).is_err());
    }

    #[test]
    fn non_talk_null_clues_normalize_to_absent_but_actual_values_are_rejected() {
        let context = context();
        let absent = validate_story_continuation(&context, 45, &response()).unwrap();
        let mut nullable = response();
        for index in [0, 1] {
            nullable["objectives"][index]["requiredReplyText"] = Value::Null;
        }
        let plan = validate_story_continuation(&context, 45, &nullable).unwrap();
        assert_eq!(plan.state_proposal, absent.state_proposal);

        for index in [0, 1] {
            for value in [
                json!(""),
                json!("线索"),
                json!(0),
                json!(false),
                json!([]),
                json!({}),
            ] {
                let mut invalid = response();
                invalid["objectives"][index]["requiredReplyText"] = value.clone();
                let error = validate_story_continuation(&context, 45, &invalid)
                    .err()
                    .expect("non-TALK clues must remain invalid");
                assert_eq!(
                    error, "只有交谈目标可以指定线索",
                    "index={index}, value={value}"
                );
            }
        }
    }

    #[test]
    fn talk_clues_still_require_nonempty_owned_text() {
        let context = context();
        let valid = validate_story_continuation(&context, 45, &response()).unwrap();
        assert_eq!(
            valid.state_proposal["entities"][0]["payload"]["progression"]["objectives"][2]
                ["requiredReplyText"],
            json!("北档案室的旧账册")
        );
        for value in [
            Value::Null,
            json!(""),
            json!(" "),
            json!(false),
            json!([]),
            json!({}),
            json!("他人私有线索"),
        ] {
            let mut invalid = response();
            invalid["objectives"][2]["requiredReplyText"] = value.clone();
            assert!(
                validate_story_continuation(&context, 45, &invalid).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn prompt_context_is_allowlisted_and_only_lists_reachable_existing_locations() {
        let mut context = context();
        context.entities[5].summary = Some("SECRET_TASK_SUMMARY".into());
        let safe = prepare_story_continuation_context(&context).unwrap();
        let json = safe.to_string();
        for hidden in [
            "PLAYER_SECRET",
            "NPC_SECRET",
            "PRIVATE_MEMORY",
            "OLD_NPC_REPLY",
            "WORLD_SECRET",
            "SECRET_TASK_SUMMARY",
            "island",
            "locked",
        ] {
            assert!(!json.contains(hidden), "leaked {hidden}");
        }
        assert_eq!(safe["locations"].as_array().unwrap().len(), 2);
        assert_eq!(safe["npcs"][0]["locationKey"], "archive");
        assert_eq!(
            safe["npcs"][0]["knownFacts"],
            json!(["北档案室的旧账册仍在书架。"])
        );
        assert_eq!(
            safe["completedTasks"][0]["objectives"][0]["targetKey"],
            "square"
        );
        context.entities[1].payload =
            json!({"knownFacts":{"private":"北档案室的旧账册仍在书架。"}});
        assert_eq!(
            prepare_story_continuation_context(&context).unwrap()["npcs"][0]["knownFacts"],
            json!([])
        );
    }

    fn heard_context(reply: &str) -> RuntimeActionResolverContext {
        let mut context = context();
        context.entities[5].payload["progression"] = json!({"version":1,
            "objectives":[{"id":"ask","kind":"TALK","targetKey":"keeper",
                "requiredReplyText":"PRIVATE_COMPLETION_RULE"}],
            "completedObjectiveIds":["ask"],"objectiveEvidence":{"ask":{
                "objectiveId":"ask","kind":"TALK","targetKey":"keeper","sourceNodeId":360,
                "evidence":{"source":"NPC_REPLY","claimScope":"NPC_SAID","text":reply,
                    "anchorMatch":{"request":{"requiredInformation":"PRIVATE_RECEIPT"}}}}}});
        context
    }

    #[test]
    fn heard_statements_preserve_actual_reply_and_dual_sources_without_private_context() {
        let reply = "你刚说灯下像七和月；我没有亲眼看。先看接收簿，再核对登记册，仍不能断定页片归属。\n不要把一册当页片数。";
        let mut context = heard_context(reply);
        let recheck = json!({"version":1,"originalDialogueNodeId":360,
            "verificationNodeId":370,"reviewCallId":440});
        context.entities[5].payload["progression"]["objectiveEvidence"]["ask"]["recheck"] =
            recheck.clone();
        let original = context.entities[5].payload.clone();
        let safe = prepare_task_authoring_context(&context).unwrap();
        let heard = &safe["heardNpcStatements"];
        assert_eq!(heard["records"].as_array().unwrap().len(), 1);
        let record = &heard["records"][0];
        assert_eq!(record["text"], reply);
        assert_eq!(record["sourceNodeId"], 360);
        assert_eq!(record["recheck"], recheck);
        assert_eq!(record["worldbookId"], 1);
        assert_eq!(record["branchId"], 3);
        assert_eq!(record["targetKey"], "keeper");
        assert_eq!(record["claimScope"], "NPC_SAID");
        assert_eq!(record["sourceKind"], "SAVED_EXCERPT");
        assert_eq!(record["textCoverage"]["completeness"], "LEGACY_UNKNOWN");
        assert_eq!(record["mechanicalAuthority"], false);
        for secret in [
            "PRIVATE_COMPLETION_RULE",
            "PRIVATE_RECEIPT",
            "NPC_SECRET",
            "PRIVATE_MEMORY",
            "knownFacts",
        ] {
            assert!(!heard.to_string().contains(secret), "leaked {secret}");
        }
        assert_eq!(context.entities[5].payload, original);

        // A restored branch holds the frozen excerpt and retains the original
        // source ids. No other branch's live node is read or relabeled.
        for entity in &mut context.entities {
            entity.branch_id = 4;
        }
        let restored = prepare_task_authoring_context(&context).unwrap();
        assert_eq!(restored["heardNpcStatements"]["records"][0]["branchId"], 4);
        assert_eq!(
            restored["heardNpcStatements"]["records"][0]["sourceNodeId"],
            360
        );
        assert_eq!(
            restored["heardNpcStatements"]["records"][0]["recheck"],
            recheck
        );
        assert_eq!(restored["heardNpcStatements"]["records"][0]["text"], reply);
    }

    #[test]
    fn heard_whole_replies_keep_long_tail_or_omit_the_whole_record_with_budget_count() {
        for length in [4500, 8000] {
            let tail = "但只限当时所见，不能证明其它日期发生过。";
            let reply = format!("{}{tail}", "字".repeat(length - tail.chars().count()));
            let mut context = heard_context(&reply);
            let source = &mut context.entities[5].payload["progression"]["objectiveEvidence"]
                ["ask"]["evidence"];
            source["textCoverage"] =
                json!({"version":1,"completeness":"COMPLETE","storedChars":reply.chars().count()});
            source["anchorMatch"]["request"]["npcReply"] = json!(reply);
            let safe = prepare_task_authoring_context(&context).unwrap();
            let heard = &safe["heardNpcStatements"];
            assert_eq!(heard["retrieval"]["eligibleRecords"], 1);
            if length == 4500 {
                assert_eq!(heard["records"][0]["text"], reply);
                assert_eq!(
                    heard["records"][0]["textCoverage"]["completeness"],
                    "COMPLETE"
                );
                assert_eq!(heard["retrieval"]["omittedRecords"], 0);
            } else {
                assert!(heard["records"].as_array().unwrap().is_empty());
                assert_eq!(heard["retrieval"]["omittedRecords"], 1);
                assert_eq!(
                    heard["retrieval"]["omittedRecordsAreNotAbsenceEvidence"],
                    true
                );
            }
            assert_eq!(
                context.entities[5].payload["progression"]["objectiveEvidence"]["ask"]["evidence"]
                    ["text"],
                reply
            );
        }
    }

    #[test]
    fn heard_statements_reject_incomplete_mismatched_hidden_or_unsourced_records() {
        let baseline = heard_context("我说过，但没有确认。");
        for (pointer, value) in [
            ("/progression/completedObjectiveIds", json!([])),
            (
                "/progression/objectiveEvidence/ask/objectiveId",
                json!("other"),
            ),
            (
                "/progression/objectiveEvidence/ask/targetKey",
                json!("player"),
            ),
            ("/progression/objectiveEvidence/ask/kind", json!("INSPECT")),
            (
                "/progression/objectiveEvidence/ask/sourceNodeId",
                json!(null),
            ),
            ("/progression/objectiveEvidence/ask/sourceNodeId", json!(0)),
            (
                "/progression/objectiveEvidence/ask/evidence/claimScope",
                json!("WORLD_FACT"),
            ),
            (
                "/progression/objectiveEvidence/ask/evidence/source",
                json!("NPC_EPISODE"),
            ),
            (
                "/progression/objectiveEvidence/ask/evidence/text",
                json!(" "),
            ),
        ] {
            let mut context = baseline.clone();
            *context.entities[5].payload.pointer_mut(pointer).unwrap() = value;
            let result = prepare_task_authoring_context(&context).unwrap();
            assert!(
                result["heardNpcStatements"]["records"]
                    .as_array()
                    .unwrap()
                    .is_empty(),
                "{pointer}"
            );
        }
        for index in [1, 5] {
            for marker in ["HIDDEN", "SECRET", " hidden ", " sEcReT "] {
                for in_status in [false, true] {
                    let mut context = baseline.clone();
                    if in_status {
                        context.entities[index].status = marker.to_string();
                    } else {
                        context.entities[index].payload["visibility"] = json!(marker);
                    }
                    assert!(
                        heard_npc_statements(&context, &context.entities[0])["records"]
                            .as_array()
                            .unwrap()
                            .is_empty(),
                        "entity {index}, status={in_status}, marker={marker}"
                    );
                }
            }
            let mut context = baseline.clone();
            context.entities[index].payload["isVisible"] = json!(false);
            assert!(
                heard_npc_statements(&context, &context.entities[0])["records"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            let mut context = baseline.clone();
            context.entities[index].branch_id = 999;
            assert!(prepare_task_authoring_context(&context).is_err());
            context.entities[index].worldbook_id = 999;
            assert!(
                heard_npc_statements(&context, &context.entities[0])["records"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
        let mut context = baseline.clone();
        context.entities[5].payload["progression"]["objectives"][0]["targetKey"] = json!("square");
        context.entities[5].payload["progression"]["objectiveEvidence"]["ask"]["targetKey"] =
            json!("square");
        assert!(
            prepare_task_authoring_context(&context).unwrap()["heardNpcStatements"]["records"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        for recheck in [
            Value::Null,
            json!({"version":1,"originalDialogueNodeId":359,"verificationNodeId":370,"reviewCallId":440}),
            json!({"version":1,"originalDialogueNodeId":360,"verificationNodeId":360,"reviewCallId":440}),
            json!({"version":1,"originalDialogueNodeId":360,"verificationNodeId":370,"reviewCallId":0}),
        ] {
            let mut context = baseline.clone();
            context.entities[5].payload["progression"]["objectiveEvidence"]["ask"]["recheck"] =
                recheck;
            assert!(
                prepare_task_authoring_context(&context).unwrap()["heardNpcStatements"]["records"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn heard_statement_budget_omits_whole_records_and_keeps_saved_order_and_negation() {
        let mut context = heard_context("旧说法尚未核实，不是事实。");
        for index in 1..=14 {
            let mut task = context.entities[5].clone();
            task.id = 100 + index;
            task.entity_key = format!("old-{index}");
            let evidence = &mut task.payload["progression"]["objectiveEvidence"]["ask"];
            evidence["sourceNodeId"] = json!(360 + index);
            evidence["evidence"]["text"] = json!(format!("第{index}条只是我的猜测，尚未确认。"));
            context.entities.push(task);
        }
        // Oversized recent records do not get cut before their final negation,
        // and do not prevent older, complete excerpts from filling the budget.
        let record = &mut context.entities.last_mut().unwrap().payload["progression"]
            ["objectiveEvidence"]["ask"];
        record["evidence"]["text"] = json!(format!("{}但这不是事实。", "旧记载，".repeat(2100)));
        let original = context.entities.clone();
        let safe = prepare_task_authoring_context(&context).unwrap();
        let heard = &safe["heardNpcStatements"];
        let records = heard["records"].as_array().unwrap();
        assert_eq!(records.len(), HEARD_NPC_MAX_RECORDS);
        assert_eq!(heard["retrieval"]["eligibleRecords"], 15);
        assert_eq!(heard["retrieval"]["omittedRecords"], 3);
        assert_eq!(heard["retrieval"]["wholeStoredExcerptsOnly"], true);
        assert_eq!(
            heard["retrieval"]["omittedRecordsAreNotAbsenceEvidence"],
            true
        );
        assert!(
            heard["retrieval"]["selectedChars"].as_u64().unwrap() <= HEARD_NPC_MAX_CHARS as u64
        );
        assert_eq!(records[0]["sourceNodeId"], 373);
        assert_eq!(records[0]["text"], "第13条只是我的猜测，尚未确认。");
        assert!(records
            .windows(2)
            .all(|pair| pair[0]["sourceNodeId"].as_i64() > pair[1]["sourceNodeId"].as_i64()));
        assert!(!heard.to_string().contains("但这不是事实。"));
        assert_eq!(
            serde_json::to_value(&context.entities).unwrap(),
            serde_json::to_value(original).unwrap()
        );
    }

    #[test]
    fn incomplete_failed_and_legacy_tasks_cannot_be_skipped() {
        let baseline = context();
        for status in [
            "ACTIVE",
            "IN_PROGRESS",
            "OPEN",
            "LOCKED",
            "FAILED",
            "RESOLVED",
            "CANCELLED",
        ] {
            let mut context = baseline.clone();
            context.entities[5].status = status.into();
            assert!(
                prepare_story_continuation_context(&context).is_err(),
                "{status}"
            );
            assert!(validate_story_continuation(&context, 45, &response()).is_err());
        }
        for progression in [
            json!({}),
            json!({"version":2}),
            json!({"version":1,"objectives":[{"id":"a","kind":"TALK","targetKey":"keeper"}],"completedObjectiveIds":[]}),
            json!({"version":1,"objectives":[{"id":"a","kind":"TALK","targetKey":"keeper"}],"completedObjectiveIds":["a","a"]}),
        ] {
            let mut context = baseline.clone();
            context.entities[5].payload["progression"] = progression;
            assert!(prepare_story_continuation_context(&context).is_err());
        }
        let mut legacy = baseline.clone();
        legacy.entities[5].payload = json!({});
        assert!(prepare_story_continuation_context(&legacy).is_err());
        let mut another_unfinished = baseline.clone();
        let mut task = baseline.entities[5].clone();
        task.id = 9;
        task.entity_key = "unfinished".into();
        task.name = "未完成的支线".into();
        task.status = "FAILED".into();
        another_unfinished.entities.push(task);
        assert!(prepare_story_continuation_context(&another_unfinished).is_err());
    }

    #[test]
    fn story_event_position_and_branch_guards_remain_authoritative() {
        let baseline = context();
        for payload in [
            json!({"lifecycle":{"interactionMode":"STORY_LOCKED"}}),
            json!({"eventLifecycle":{"status":"LOCKED"}}),
            json!({"eventLifecycle":{"status":"ACTIVE","lockedActionIds":["travel"]}}),
            json!({"lifecycle":{"freeInputAllowed":false}}),
        ] {
            let mut context = baseline.clone();
            context.entities[7].payload = payload;
            assert!(prepare_story_continuation_context(&context).is_err());
        }
        let mut foreign = baseline.clone();
        foreign.entities[1].branch_id = 99;
        assert!(prepare_story_continuation_context(&foreign).is_err());
        let mut no_position = baseline.clone();
        no_position.relations.remove(0);
        assert!(prepare_story_continuation_context(&no_position).is_err());
        let mut bad_scene = baseline.clone();
        bad_scene.current_scene = "不存在".into();
        assert!(prepare_story_continuation_context(&bad_scene).is_err());
        let mut captured = baseline.clone();
        captured.entities[0].status = "CAPTURED".into();
        assert!(prepare_story_continuation_context(&captured).is_err());
    }

    #[test]
    fn routes_and_runtime_action_preconditions_are_checked_at_each_step() {
        let baseline = context();
        for target in ["square", "locked", "island", "missing"] {
            let mut proposal = response();
            proposal["objectives"][1]["targetKey"] = json!(target);
            assert!(
                validate_story_continuation(&baseline, 45, &proposal).is_err(),
                "{target}"
            );
        }
        let mut no_talk = baseline.clone();
        no_talk
            .transition_rules
            .action_templates
            .retain(|template| template.intent != "talk");
        assert!(validate_story_continuation(&no_talk, 45, &response()).is_err());
        let mut no_inspect = baseline.clone();
        no_inspect
            .transition_rules
            .action_templates
            .retain(|template| template.intent != "inspect_location");
        assert!(validate_story_continuation(&no_inspect, 45, &response()).is_err());
        let mut hidden = baseline.clone();
        hidden.entities[1].payload["visibility"] = json!("SECRET");
        assert!(validate_story_continuation(&hidden, 45, &response()).is_err());
        let mut absent = baseline.clone();
        absent.relations[1].status = "INACTIVE".into();
        assert!(validate_story_continuation(&absent, 45, &response()).is_err());
    }

    #[test]
    fn speak_only_actions_cannot_create_talk_goals_outside_the_npc_pipeline() {
        let mut context = context();
        let template = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "talk")
            .unwrap();
        template.intent = "speak".into();
        template.id = "speak_{targetKey}".into();
        let mut at_npc = context.clone();
        place_player(&mut at_npc, &context.entities[3]);
        assert!(resolve_dynamic_actions(&at_npc).iter().any(|action| {
            action.intent == "speak"
                && action.target_actor_key.as_deref() == Some("keeper")
                && action.availability.available
        }));
        assert!(validate_story_continuation(&context, 45, &response()).is_err());
        assert_eq!(
            prepare_story_continuation_context(&context).unwrap()["npcs"],
            json!([])
        );
    }

    #[test]
    fn malformed_or_unauthorized_model_fields_never_become_a_patch() {
        let context = context();
        let mut bad = Vec::new();
        for (key, value) in [
            ("stateProposal", json!({"entities":[]})),
            ("actors", json!([])),
            ("locations", json!([])),
            ("title", json!("")),
            ("prose", Value::Null),
        ] {
            let mut response = response();
            response[key] = value;
            bad.push(response);
        }
        for field in ["profile", "unlocks", "statePatch"] {
            let mut response = response();
            response["objectives"][0][field] = json!({});
            bad.push(response);
        }
        let mut duplicate = response();
        duplicate["objectives"][1]["id"] = json!("look");
        bad.push(duplicate);
        let mut repeated = response();
        repeated["objectives"][1] = repeated["objectives"][0].clone();
        repeated["objectives"][1]["id"] = json!("look-again");
        bad.push(repeated);
        let mut unknown = response();
        unknown["objectives"][0]["kind"] = json!("FIGHT");
        bad.push(unknown);
        let mut no_anchor = response();
        no_anchor["objectives"][2]
            .as_object_mut()
            .unwrap()
            .remove("requiredReplyText");
        bad.push(no_anchor);
        let mut invented = response();
        invented["objectives"][2]["requiredReplyText"] = json!("无人知道的秘密");
        bad.push(invented);
        let mut empty = response();
        empty["objectives"] = json!([]);
        bad.push(empty);
        let mut five = response();
        let first = five["objectives"][0].clone();
        five["objectives"]
            .as_array_mut()
            .unwrap()
            .extend([first.clone(), first]);
        bad.push(five);
        for response in bad {
            assert!(
                validate_story_continuation(&context, 45, &response).is_err(),
                "{response}"
            );
        }
    }

    #[test]
    fn existing_task_names_keys_and_objective_sequences_cannot_be_replayed() {
        let baseline = context();
        let mut same_name = response();
        same_name["title"] = json!(baseline.current_task);
        assert!(validate_story_continuation(&baseline, 45, &same_name).is_err());
        assert!(validate_story_continuation(&baseline, 0, &response()).is_err());
        let mut collision = baseline.clone();
        collision.entities[5].entity_key = "chapter-node-45".into();
        assert!(validate_story_continuation(&collision, 45, &response()).is_err());
        let mut repeated = baseline.clone();
        repeated.entities[5].payload["progression"]["objectives"] =
            response()["objectives"].clone();
        repeated.entities[5].payload["progression"]["completedObjectiveIds"] =
            json!(["look", "go", "ask"]);
        let mut renamed = response();
        renamed["objectives"][0]["id"] = json!("new-id");
        renamed["objectives"][0]["description"] = json!("换个文案");
        assert!(validate_story_continuation(&repeated, 45, &renamed).is_err());
    }

    #[test]
    fn a_new_chapter_requires_a_new_observable_result_not_another_old_question_or_arrival() {
        let context = context();
        let mut no_result = response();
        no_result["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("authoredFinding");
        assert!(validate_story_continuation(&context, 45, &no_result).is_err());
        let mut only_arrival = response();
        only_arrival["objectives"]
            .as_array_mut()
            .unwrap()
            .truncate(2);
        assert!(validate_story_continuation(&context, 45, &only_arrival).is_err());
        let mut old_fact = response();
        old_fact["objectives"][0]["authoredFinding"]["content"] =
            json!("北档案室的旧账册仍在书架！");
        assert!(validate_story_continuation(&context, 45, &old_fact).is_err());
        let mut npc_invention = response();
        npc_invention["objectives"][2]["authoredFinding"] =
            response()["objectives"][0]["authoredFinding"].clone();
        assert!(validate_story_continuation(&context, 45, &npc_invention).is_err());
        let mut free_patch = response();
        free_patch["chapter"]["statePatch"] = json!({"world":"changed"});
        assert!(validate_story_continuation(&context, 45, &free_patch).is_err());
        let mut spoiled = response();
        spoiled["prose"] = spoiled["objectives"][0]["authoredFinding"]["content"].clone();
        assert!(validate_story_continuation(&context, 45, &spoiled).is_err());
    }

    #[test]
    fn findings_cannot_be_recycled_by_renaming_but_new_evidence_can_revisit_a_location() {
        let mut context = context();
        context.entities[5].payload["progression"]["objectives"] = response()["objectives"].clone();
        context.entities[5].payload["progression"]["completedObjectiveIds"] =
            json!(["look", "go", "ask"]);
        let mut renamed_id = response();
        renamed_id["objectives"][0]["authoredFinding"]["id"] = json!("different-id");
        assert!(validate_story_continuation(&context, 45, &renamed_id).is_err());
        let mut reused_id = response();
        reused_id["objectives"][0]["authoredFinding"]["content"] =
            json!("门框里留下了一枚带日期的纸签。");
        assert!(validate_story_continuation(&context, 45, &reused_id).is_err());
        reused_id["objectives"][0]["authoredFinding"]["id"] = json!("dated-paper-tag");
        assert!(
            validate_story_continuation(&context, 45, &reused_id).is_ok(),
            "same physical route is allowed when it yields genuinely new authored material"
        );
    }

    #[test]
    fn later_chapter_context_carries_only_committed_artifacts_and_completed_results() {
        let mut context = context();
        let plan = validate_story_continuation(&context, 45, &response()).unwrap();
        let task = &mut context.entities[5];
        task.entity_key = "chapter-node-45".into();
        task.name = plan.task_name.clone();
        task.payload = plan.state_proposal["entities"][0]["payload"].clone();
        task.payload["progression"]["completedObjectiveIds"] = json!(["look", "go", "ask"]);
        task.payload["progression"]["objectiveEvidence"] = json!({
            "look":{"kind":"INSPECT","targetKey":"square","sourceNodeId":46,"evidence":{"source":"ACTION","actionId":"observe_current_scene"}},
            "ask":{"kind":"TALK","targetKey":"keeper","sourceNodeId":48,"evidence":{"source":"NPC_REPLY","text":"PRIVATE_OLD_QUOTE"}}
        });
        let authored = response()["objectives"][0]["authoredFinding"].clone();
        let record = json!({"taskKey":"chapter-node-45","objectiveId":"look","locationKey":"square",
            "id":authored["id"],"title":authored["title"],"content":authored["content"],"claimScope":"OBSERVED_ARTIFACT","sourceNodeId":46});
        task.payload["progression"]["confirmedFindings"] = json!([record]);
        task.payload["progression"]["chapterResolution"] = json!({"taskKey":"chapter-node-45",
            "question":response()["chapter"]["question"],"summary":response()["chapter"]["resolution"],
            "claimScope":"EVIDENCE_SUMMARY","findingIds":["torn-index"],
            "nextHook":{"text":response()["chapter"]["nextHook"],"status":"UNVERIFIED_LEAD"},"sourceNodeId":48});
        context.current_task = plan.task_name;
        let safe = prepare_story_continuation_context(&context).unwrap();
        assert_eq!(safe["confirmedFindings"].as_array().unwrap().len(), 1);
        assert_eq!(safe["chapterResolutions"].as_array().unwrap().len(), 1);
        assert_eq!(
            safe["chapterResolutions"][0]["claimScope"],
            "AUTHORED_RESOLUTION"
        );
        assert!(safe["interpretationBoundary"]
            .as_str()
            .unwrap()
            .contains("不优先于原材料"));
        assert_eq!(
            context.entities[5].payload["progression"]["chapterResolution"]["claimScope"],
            "EVIDENCE_SUMMARY"
        );
        assert_eq!(context.entities[5].status, "COMPLETED");
        assert!(!safe.to_string().contains("PRIVATE_OLD_QUOTE"));
        assert!(!safe.to_string().contains("authoredFinding"));
        assert!(!safe.to_string().contains("NPC_SECRET"));
        context.entities[5].payload["progression"]["confirmedFindings"][0]["sourceNodeId"] =
            json!(999);
        let invalid = prepare_story_continuation_context(&context).unwrap();
        assert!(invalid["confirmedFindings"].as_array().unwrap().is_empty());
        assert!(invalid["chapterResolutions"].as_array().unwrap().is_empty());
    }
}
