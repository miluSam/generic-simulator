//! Deterministic turns whose permitted result is already known locally.
//! Authored observations and ordinary travel do not need a second model writer.
use serde_json::{json, Value};

use super::generation_context::{
    build_location_visit_context, build_public_scene_presence, has_local_turn_event_gate,
    is_brief_effect_turn,
};
use crate::{
    models::{ActionTemplateKind, PreconditionType, SceneInteractionModelDto},
    services::{
        action_effects::{prepare_action_effects, ActionEffectPlan},
        state_machine::{
            resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
        },
        story_progression::{pending_story_finding, StoryProgressionOutcome},
        world_runtime::RuntimeExecutionResult,
    },
};

/// Ordinary numeric settlement has one factual result. Do not ask a writer to
/// invent an explanation, elapsed time, item history or a second outcome.
pub(super) fn prepare_action_effect_turn(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    effects: &ActionEffectPlan,
    current_time: &str,
    scene: &SceneInteractionModelDto,
) -> Result<Option<RuntimeExecutionResult>, String> {
    if !is_brief_effect_turn(context, selected_action, effects, scene) {
        return Ok(None);
    }
    let action = selected_action.ok_or("本地行动结果缺少已选动作")?;
    let fresh = prepare_action_effects(context, Some(action))?;
    if fresh.state_proposal != effects.state_proposal || fresh.prompt_facts != effects.prompt_facts
    {
        return Err("本地行动结果与当前结算计划不一致，本轮未保存".into());
    }
    let template_id = effects.prompt_facts["templateId"]
        .as_str()
        .ok_or("本地行动缺少模板来源")?;
    let template = context
        .transition_rules
        .action_templates
        .iter()
        .find(|template| template.id == template_id)
        .ok_or("本地行动模板已不存在")?;
    let action_name = template.name.trim();
    if action_name.is_empty() {
        return Err("本地行动缺少可显示的名称".into());
    }
    let mut prose = if let Some(item_key) = action.target_item_key.as_deref() {
        let item = context
            .entities
            .iter()
            .find(|entity| entity.entity_type == "ITEM" && entity.entity_key == item_key)
            .ok_or("本地行动缺少所用物品")?;
        format!("你使用了{}。", item.name)
    } else {
        format!("你完成了{action_name}。")
    };
    for change in &effects.changes {
        let entity_type = change.source["entityType"]
            .as_str()
            .ok_or("本地效果缺少实体类型")?;
        let key = change.source["propertyKey"]
            .as_str()
            .ok_or("本地效果缺少属性来源")?;
        let before =
            display_effect_number(change.before.as_number().ok_or("本地效果前值不是数字")?);
        let after = display_effect_number(change.after.as_number().ok_or("本地效果后值不是数字")?);
        let sentence = match change.kind.as_str() {
            "RESOURCE_CONSUMED" | "RESOURCE_RESTORED" => {
                let property = context
                    .property_schemas
                    .get(entity_type)
                    .and_then(|schema| {
                        schema
                            .attributes
                            .iter()
                            .find(|attribute| attribute.key == key)
                    })
                    .ok_or("本地效果缺少属性定义")?;
                if change.kind == "RESOURCE_RESTORED" {
                    format!("{}从{before}恢复至{after}。", property.name)
                } else {
                    format!("{}从{before}降至{after}。", property.name)
                }
            }
            "ITEM_CONSUMED" => {
                let item = context
                    .entities
                    .iter()
                    .find(|entity| {
                        entity.entity_type == "ITEM" && entity.entity_key == change.entity_key
                    })
                    .ok_or("本地效果缺少物品")?;
                if change.after.as_i64() == Some(0) {
                    format!("{}已用完。", item.name)
                } else {
                    format!("{}剩余数量：{after}。", item.name)
                }
            }
            _ => return Err("本地行动包含不支持的效果类型".into()),
        };
        prose.push_str(&sentence);
    }
    let source = json!({"source":"LOCAL_ACTION_EFFECT_RESULT","worldbookId":scene.worldbook_id,"branchId":scene.branch_id,
        "actionId":action.id,"templateId":template_id,"actionName":action_name,"targetItemKey":action.target_item_key,
        "changes":effects.changes});
    let data = json!({"prose":prose,"summary":prose,"currentScene":context.current_scene,"currentTask":context.current_task,
        "currentTime":current_time,"choiceSet":[],"stateDelta":{"sceneChanged":false,"taskChanged":false,"roundAdvanced":true},
        "actionEffectResult":source});
    Ok(Some(RuntimeExecutionResult {
        raw_content: serde_json::to_string(&data).map_err(|_| "序列化本地行动结果失败")?,
        data,
        rendered_system_prompt:
            "按已获准的普通行动和本地效果生成简短结果，保持时间与任务。本轮未调用模型。".into(),
        rendered_user_prompt: source.to_string(),
        skill_key: "story.local_action_effect".into(),
        skill_version: 1,
        model_name: "local-action-effect-result".into(),
        provider_name: Some("local".into()),
        input_tokens: Some(0),
        output_tokens: Some(0),
        latency_ms: 0,
        error_type: None,
        error_message: None,
        world_skill_pack_id: None,
        world_skill_module_key: None,
        world_skill_module_version_id: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    }))
}

fn display_effect_number(number: &serde_json::Number) -> String {
    let exact = number.to_string();
    exact.strip_suffix(".0").unwrap_or(&exact).to_string()
}

/// Only an ordinary, free-roam route has a fully local result. Risk, authored
/// choices, event gates and resource effects retain their existing writer path.
pub(super) fn prepare_travel_turn(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    current_time: &str,
    scene: &SceneInteractionModelDto,
) -> Result<Option<RuntimeExecutionResult>, String> {
    let Some(action) = selected_action else {
        return Ok(None);
    };
    if action.kind != "LOCATION"
        || action.intent != "travel"
        || !action.availability.available
        || action.is_dialogue_action
        || action.target_actor_key.is_some()
        || action.target_item_key.is_some()
        || action.target_task_key.is_some()
        || has_local_turn_event_gate(scene)
        || !matches!(
            action.difficulty.trim().to_ascii_lowercase().as_str(),
            "低" | "中" | "low" | "easy" | "normal"
        )
    {
        return Ok(None);
    }
    let Some(destination_key) = action.target_location_key.as_deref() else {
        return Ok(None);
    };
    // Match the same target-key substitution used by build_dynamic_action.
    // Ambiguous template identities cannot authorize the local shortcut.
    let templates = context
        .transition_rules
        .action_templates
        .iter()
        .filter(|template| {
            template.kind == ActionTemplateKind::Location
                && template
                    .id
                    .replace("{targetKey}", destination_key)
                    .replace("{itemKey}", destination_key)
                    == action.id
        })
        .collect::<Vec<_>>();
    if templates.len() != 1
        || !templates[0].effects.is_empty()
        || templates[0]
            .preconditions
            .iter()
            .any(|condition| !match condition.condition_type {
                PreconditionType::PlayerFree | PreconditionType::LocationReachable => true,
                PreconditionType::LocationStatusIs => condition.status.as_deref() == Some("ACTIVE"),
                PreconditionType::LocationStatusNot => matches!(
                    condition.status.as_deref(),
                    Some("LOCKED" | "HIDDEN" | "DESTROYED")
                ),
                _ => false,
            })
    {
        return Ok(None);
    }
    if !resolve_dynamic_actions(context).iter().any(|current| {
        current.availability.available
            && current.id == action.id
            && current.kind == action.kind
            && current.intent == action.intent
            && current.difficulty == action.difficulty
            && current.target_location_key == action.target_location_key
            && current.target_location_name == action.target_location_name
    }) {
        return Ok(None);
    }
    if context.entities.iter().any(|entity| {
        entity.worldbook_id != scene.worldbook_id || entity.branch_id != scene.branch_id
    }) {
        return Ok(None);
    }
    let presence = build_public_scene_presence(
        scene.worldbook_id,
        scene.branch_id,
        &context.player_entity_key,
        Some(action),
        &context.entities,
        &context.relations,
    );
    let Some(current) = presence["currentLocations"]
        .as_array()
        .filter(|locations| locations.len() == 1)
        .and_then(|locations| locations.first())
    else {
        return Ok(None);
    };
    let destination = &presence["destinationLocation"];
    let Some(from_key) = current["entityKey"].as_str() else {
        return Ok(None);
    };
    let Some(to_key) = destination["entityKey"].as_str() else {
        return Ok(None);
    };
    let (Some(from_name), Some(to_name)) = (current["name"].as_str(), destination["name"].as_str())
    else {
        return Ok(None);
    };
    if from_key == to_key
        || to_key != destination_key
        || from_name != context.current_scene
        || !scene
            .location
            .as_ref()
            .is_some_and(|location| location.entity_key == from_key)
    {
        return Ok(None);
    }
    let visits = build_location_visit_context(
        scene.worldbook_id,
        scene.branch_id,
        &context.player_entity_key,
        &context.entities,
        &context.relations,
    );
    let revisit = visits["visitedLocations"]
        .as_array()
        .is_some_and(|locations| {
            locations
                .iter()
                .any(|location| location["entityKey"] == to_key)
        });
    let mut prose = format!(
        "你从{from_name}{}{to_name}。",
        if revisit { "回到" } else { "来到" }
    );
    let names = destination["presentActors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|actor| actor["name"].as_str())
        .collect::<Vec<_>>();
    if !names.is_empty() {
        prose.push_str(&format!("{}在这里。", names.join("、")));
    }
    let source = json!({
        "source":"LOCAL_TRAVEL_RESULT","worldbookId":scene.worldbook_id,"branchId":scene.branch_id,
        "actionId":action.id,"fromLocationKey":from_key,"toLocationKey":to_key,
        "revisit":revisit,"presentActors":destination["presentActors"],
    });
    let data = json!({
        "prose":prose,"summary":format!("从{from_name}前往{to_name}。"),
        "currentScene":to_name,"currentTask":context.current_task,"currentTime":current_time,
        "choiceSet":[],"stateDelta":{"sceneChanged":true,"taskChanged":false,"roundAdvanced":true},
        "travelResult":source,
    });
    Ok(Some(RuntimeExecutionResult {
        raw_content:serde_json::to_string(&data).map_err(|_|"序列化本地移动结果失败")?, data,
        rendered_system_prompt:"按当前分支图谱完成已获准的普通移动；仅叙述地点和公开在场人物，不推进时间。本轮未调用模型。".into(),
        rendered_user_prompt:source.to_string(),skill_key:"story.local_travel".into(),skill_version:1,
        model_name:"local-travel-result".into(),provider_name:Some("local".into()),input_tokens:Some(0),output_tokens:Some(0),latency_ms:0,
        error_type:None,error_message:None,world_skill_pack_id:None,world_skill_module_key:None,world_skill_module_version_id:None,
        generated_from_meta_skill_key:None,generated_from_meta_skill_version:None,
    }))
}

pub(super) fn prepare_authored_turn(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    current_time: &str,
    initial_author: Option<&super::initial_story_source::InitialStoryAuthor>,
    effects: &ActionEffectPlan,
) -> Result<Option<RuntimeExecutionResult>, String> {
    let Some(finding) = pending_story_finding(context, selected_action) else {
        return Ok(None);
    };
    let task = context
        .entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.entity_key == finding.task_key)
        .ok_or("调查发现缺少所属章节")?;
    let mut source = json!({"source":"LOCAL_AUTHORED_RESULT",
        "taskKey":finding.task_key,"objectiveId":finding.objective_id,
        "locationKey":finding.location_key,"findingId":finding.id});
    let objective = task.payload["progression"]["objectives"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|objective| objective["id"] == finding.objective_id)
        })
        .ok_or("调查发现缺少本轮作者目标")?;
    let tool_action = objective
        .get("toolAction")
        .map(crate::services::story_progression::authored_tool_action)
        .transpose()?;
    let mut prose = format!("你在{}仔细查看眼前的痕迹。", context.current_scene);
    if let Some(tool_action) = &tool_action {
        let action = selected_action.ok_or("工具调查缺少明确行动")?;
        let fresh = prepare_action_effects(context, Some(action))?;
        if serde_json::to_value(&fresh).map_err(|_| "读取工具调查成本失败")?
            != serde_json::to_value(effects).map_err(|_| "读取本轮工具成本失败")?
        {
            return Err("工具调查成本与当前计划不一致，本轮未保存".into());
        }
        let item = context
            .entities
            .iter()
            .find(|entity| {
                entity.entity_type == "ITEM" && tool_action["itemKey"] == entity.entity_key
            })
            .ok_or("工具调查缺少实际物品")?;
        prose = format!(
            "你在{}使用{}完成了本次调查。",
            context.current_scene, item.name
        );
        if !effects.changes.is_empty() {
            prose.push_str("\n\n本次行动的变化：");
            for change in &effects.changes {
                prose.push_str(&format!("\n{}", change.label));
            }
        }
        source["toolAction"] = tool_action.clone();
        source["actionEffects"] =
            serde_json::to_value(&effects.changes).map_err(|_| "记录工具调查成本失败")?;
    }
    if task.payload["source"] == "WORLD_TEMPLATE" {
        source["authorSource"] = initial_author
            .ok_or("初始调查缺少已核对的世界作者来源，本轮未保存")?
            .receipt_for(&finding.task_key, &finding.objective_id)?;
    } else {
        source["authorNodeId"] = json!(task
            .payload
            .get("sourceNodeId")
            .and_then(Value::as_i64)
            .filter(|id| *id > 0)
            .ok_or("调查发现缺少有效章节作者来源，本轮未保存")?);
    }
    let data = json!({
        "prose":prose,
        "summary":format!("调查{}。",context.current_scene),
        "currentScene":context.current_scene,"currentTask":context.current_task,"currentTime":current_time,
        "choiceSet":[],"stateDelta":{"sceneChanged":false,"taskChanged":false,"roundAdvanced":true},
        "authoredResult":source,
        "authoredFinding":finding,
    });
    Ok(Some(RuntimeExecutionResult {
        raw_content: serde_json::to_string(&data).map_err(|_| "序列化本地调查结果失败")?,
        data,
        rendered_system_prompt: "本地揭示已经生成并验证的调查发现；本轮未调用模型。".into(),
        rendered_user_prompt: String::new(),
        skill_key: "story.authored_finding".into(),
        skill_version: 1,
        model_name: "local-authored-result".into(),
        provider_name: Some("local".into()),
        input_tokens: Some(0),
        output_tokens: Some(0),
        latency_ms: 0,
        error_type: None,
        error_message: None,
        world_skill_pack_id: None,
        world_skill_module_key: None,
        world_skill_module_version_id: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    }))
}

/// Use the local service's earned result as the only observation and summary.
/// Failure here propagates before the transaction, never saving a bare reveal.
pub(super) fn complete_authored_turn(
    result: &RuntimeExecutionResult,
    outcome: &StoryProgressionOutcome,
) -> Result<(String, String), String> {
    let finding = &result.data["authoredFinding"];
    let source = &result.data["authoredResult"];
    if let Some(binding) = source.get("toolAction") {
        let binding = crate::services::story_progression::authored_tool_action(binding)?;
        if !outcome.changes.iter().any(|change| {
            change.kind == "OBJECTIVE_COMPLETED"
                && source["taskKey"] == change.entity_key
                && change.evidence.as_ref().is_some_and(|record| {
                    record["objectiveId"] == source["objectiveId"]
                        && record["evidence"]["actionId"] == binding["actionId"]
                        && record["evidence"]["toolAction"] == binding
                })
        }) {
            return Err("工具调查行动与本轮完成证据不一致，本轮未保存".into());
        }
    }
    if source["source"] != "LOCAL_AUTHORED_RESULT"
        || !outcome.changes.iter().any(|change| {
            change.kind == "DISCOVERY_CONFIRMED"
                && source["taskKey"] == change.entity_key
                && change.evidence.as_ref().is_some_and(|record| {
                    record["claimScope"] == "OBSERVED_ARTIFACT"
                        && [
                            "taskKey",
                            "objectiveId",
                            "locationKey",
                            "id",
                            "title",
                            "content",
                        ]
                        .iter()
                        .all(|key| record.get(*key) == finding.get(*key))
                })
        })
    {
        return Err("调查结果与本轮实际完成目标不一致，本轮未保存".into());
    }
    let addendum = outcome
        .narrative_addendum
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .ok_or("本轮调查缺少可展示的已确认发现")?;
    let transition = result.data["prose"].as_str().ok_or("本地调查缺少正文")?;
    Ok((format!("{transition}\n\n{addendum}"), addendum.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_legacy_author_plan_yields_real_tool_discovery_with_separate_execution_source() {
        use crate::services::story_progression::{
            finalize_story_progression_source, prepare_story_progression, StoryTurnEvidence,
        };
        let context = crate::commands::state_machine::task_repair::tests::applied_context();
        let task = context
            .entities
            .iter()
            .find(|entity| entity.entity_type == "TASK")
            .unwrap();
        let author_id = task.payload["sourceNodeId"].as_i64().unwrap();
        assert_eq!(task.payload["source"], "AUTHOR_PLAN");
        assert_eq!(task.payload["progression"]["objectiveEvidence"], json!({}));
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "scan:probe")
            .unwrap();
        let effects = prepare_action_effects(&context, Some(&action)).unwrap();
        let result = prepare_authored_turn(&context, Some(&action), "", None, &effects)
            .unwrap()
            .unwrap();
        assert_eq!(result.model_name, "local-authored-result");
        assert_eq!(result.data["authoredResult"]["authorNodeId"], author_id);
        let mut outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: result.data["prose"].as_str().unwrap(),
                destination_location_key: None,
            },
        )
        .unwrap();
        let (prose, _) = complete_authored_turn(&result, &outcome).unwrap();
        assert!(prose.contains("白色粉痕"));
        assert!(!prose.contains("平行短线"));
        finalize_story_progression_source(&mut outcome, author_id + 100).unwrap();
        let progress = &outcome.state_proposal["entities"][0]["payload"]["progression"];
        assert_eq!(progress["completedObjectiveIds"], json!(["scan"]));
        assert_eq!(
            progress["objectiveEvidence"]["scan"]["sourceNodeId"],
            author_id + 100
        );
        assert_eq!(
            progress["confirmedFindings"][0]["sourceNodeId"],
            author_id + 100
        );
        assert_eq!(progress["confirmedFindings"].as_array().unwrap().len(), 1);
        assert!(progress.get("chapterResolution").is_none());
    }
    use crate::{
        models::{
            ActionEffect, ActionEffectType, InteractionEntityDto, InteractiveEntitySummaryDto,
            InteractiveRelationDto, Precondition,
        },
        services::{
            state_machine::resolve_dynamic_actions,
            story_progression::{prepare_story_progression, StoryTurnEvidence},
        },
    };

    fn context() -> RuntimeActionResolverContext {
        let entity = |id, kind: &str, key: &str, name: &str, payload| InteractiveEntitySummaryDto {
            id,
            worldbook_id: 1,
            branch_id: 1,
            entity_type: kind.into(),
            entity_key: key.into(),
            name: name.into(),
            summary: None,
            status: "ACTIVE".into(),
            payload,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        };
        RuntimeActionResolverContext {
            property_schemas: Default::default(),
            entities: vec![
                entity(1, "ACTOR", "player", "旅人", json!({})),
                entity(2, "LOCATION", "store", "仓库", json!({})),
                entity(
                    3,
                    "TASK",
                    "chapter-node-70",
                    "潮痕",
                    json!({"sourceNodeId":70,"progression":{"version":1,
                    "chapter":{"question":"水位留下了什么？","resolution":"材料仍需核对。","nextHook":"比对旧记录。"},
                    "objectives":[{"id":"look","kind":"INSPECT","targetKey":"store","description":"检查门口",
                        "authoredFinding":{"id":"seven","title":"七道划痕","content":"水已经漫过第七道划痕。"}},
                        {"id":"ask","kind":"TALK","targetKey":"keeper","description":"核对记录","requiredReplyText":"旧记录"}],
                    "completedObjectiveIds":[],"objectiveEvidence":{},"confirmedFindings":[]}}),
                ),
            ],
            relations: vec![InteractiveRelationDto {
                id: 1,
                from_entity_id: 1,
                to_entity_id: 2,
                relation_type: "ACTOR_AT".into(),
                status: "ACTIVE".into(),
                payload: json!({}),
                updated_at: None,
            }],
            player_entity_key: "player".into(),
            current_scene: "仓库".into(),
            current_task: "潮痕".into(),
            known_regions: vec![],
            transition_rules: crate::commands::state_machine::schema::default_transition_rules(),
        }
    }

    fn travel_context() -> (
        RuntimeActionResolverContext,
        SceneInteractionModelDto,
        RuntimeResolvedAction,
    ) {
        let mut context = context();
        let mut destination = context.entities[1].clone();
        destination.id = 5;
        destination.entity_key = "reading".into();
        destination.name = "阅读角".into();
        destination.payload = json!({"description":"PRIVATE_LOCATION_PLAN"});
        let mut npc = context.entities[0].clone();
        npc.id = 4;
        npc.entity_key = "keeper".into();
        npc.name = "阿榆".into();
        npc.payload = json!({"profile":{"secrets":["PRIVATE_NPC_SECRET"]},"knownFacts":["PRIVATE_FACT"],"npcState":{"anger":99}});
        context.entities.extend([destination, npc]);
        let mut route = context.relations[0].clone();
        route.id = 2;
        route.from_entity_id = 2;
        route.to_entity_id = 5;
        route.relation_type = "LOCATION_CONNECTS".into();
        route.payload = json!({"private":"PRIVATE_ROUTE_PAYLOAD"});
        let mut position = context.relations[0].clone();
        position.id = 3;
        position.from_entity_id = 4;
        position.to_entity_id = 5;
        context.relations.extend([route, position]);
        context.entities[2].payload["progression"]["objectives"] = json!([
            {"id":"go","kind":"TRAVEL","targetKey":"reading","description":"前往阅读角"},
            {"id":"look","kind":"INSPECT","targetKey":"reading","description":"查看桌边",
             "authoredFinding":{"id":"note","title":"纸条","content":"PRIVATE_FUTURE_FINDING"}}
        ]);
        let public_entity = |entity: &InteractiveEntitySummaryDto| InteractionEntityDto {
            entity_type: entity.entity_type.clone(),
            entity_key: entity.entity_key.clone(),
            name: entity.name.clone(),
            summary: entity.summary.clone(),
            status: entity.status.clone(),
            payload: entity.payload.clone(),
        };
        let scene = SceneInteractionModelDto {
            worldbook_id: 1,
            branch_id: 1,
            mode: "FREE_ROAM".into(),
            location: Some(public_entity(&context.entities[1])),
            visible_actors: vec![],
            active_events: vec![public_entity(&context.entities[2])],
            exits: vec![],
            usable_items: vec![],
            free_input_allowed: true,
            locked_reason: None,
            action_groups: vec![],
        };
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| {
                action.intent == "travel"
                    && action.target_location_key.as_deref() == Some("reading")
            })
            .unwrap();
        (context, scene, action)
    }

    fn effect_context() -> (RuntimeActionResolverContext, SceneInteractionModelDto) {
        let (mut context, mut scene, _) = travel_context();
        context.entities[0].payload =
            json!({"attributes":{"energy":3},"profile":{"secret":"PRIVATE_PROFILE"}});
        context.property_schemas.insert(
            "ACTOR".into(),
            crate::services::world_properties::parse_property_schema(&json!({"attributes":[
                {"key":"energy","name":"体力","type":"number","min":0,"max":5}
            ]}))
            .unwrap(),
        );
        let mut item = context.entities[0].clone();
        item.id = 9;
        item.entity_type = "ITEM".into();
        item.entity_key = "tea".into();
        item.name = "温茶".into();
        item.status = "AVAILABLE".into();
        item.payload =
            json!({"quantity":1,"description":"休息时喝的温茶。","secret":"PRIVATE_ITEM"});
        context.entities.push(item);
        context.relations.push(InteractiveRelationDto {
            id: 9,
            from_entity_id: 1,
            to_entity_id: 9,
            relation_type: "ACTOR_OWNS_ITEM".into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        });
        let rules:crate::models::TransitionRules=serde_json::from_value(json!({"actionTemplates":[
            {"id":"tidy_internal_id","name":"整理柜台","intent":"arrange","kind":"SELF","preconditions":[],"labelTemplate":"整理柜台（体力 −2）","difficulty":"低","effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":2}]},
            {"id":"drink_{itemKey}","name":"喝茶","intent":"use_item","kind":"ITEM","preconditions":[],"labelTemplate":"喝{itemName}","difficulty":"低","effects":[{"type":"RESTORE_RESOURCE","resource":"energy","amount":4},{"type":"CONSUME_ITEM","amount":1}]}
        ]})).unwrap();
        context
            .transition_rules
            .action_templates
            .extend(rules.action_templates);
        scene.active_events[0].status = "ACTIVE".into();
        scene.active_events[0].payload["eventLifecycle"] = json!({"status":"ACTIVE"});
        (context, scene)
    }

    fn tool_investigation_context() -> (
        RuntimeActionResolverContext,
        RuntimeResolvedAction,
        ActionEffectPlan,
    ) {
        let chapter = context().entities[2].clone();
        let (mut context, _) = effect_context();
        context.entities[2] = chapter;
        context.entities[0].payload["isPlayable"] = json!(true);
        let item = context
            .entities
            .iter_mut()
            .find(|entity| entity.id == 9)
            .unwrap();
        item.entity_key = "probe".into();
        item.name = "刻痕探测器".into();
        item.payload = json!({"quantity":1,"secret":"UNRELATED_TOOL_SECRET"});
        context.transition_rules.action_templates.push(serde_json::from_value(json!({
            "id":"scan:{itemKey}","name":"探查刻痕","intent":"use_item","kind":"ITEM",
            "labelTemplate":"使用{itemName}探查刻痕","difficulty":"低","isDialogueAction":false,
            "preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"probe"},{"type":"PLAYER_FREE"}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":2}]
        })).unwrap());
        context.entities[2].payload["progression"]["objectives"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        context.entities[2].payload["progression"]["objectives"][0]["toolAction"] =
            json!({"actionId":"scan:probe","itemKey":"probe"});
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "scan:probe")
            .unwrap();
        let effects = prepare_action_effects(&context, Some(&action)).unwrap();
        (context, action, effects)
    }

    #[test]
    fn tool_investigation_delivers_one_finding_and_exact_cost_without_duplicate_effect_patch() {
        use crate::services::story_progression::finalize_story_progression_source;
        let (context, action, effects) = tool_investigation_context();
        let before = serde_json::to_value(&context.entities).unwrap();
        let local = prepare_authored_turn(&context, Some(&action), "", None, &effects)
            .unwrap()
            .unwrap();
        let transition = local.data["prose"].as_str().unwrap();
        assert!(transition.contains("仓库使用刻痕探测器"));
        assert!(transition.contains(effects.changes[0].label.as_str()));
        assert_eq!(effects.changes[0].before, 3);
        assert_eq!(effects.changes[0].after, 1);
        assert_eq!(
            local.data["authoredResult"]["toolAction"],
            json!({"actionId":"scan:probe","itemKey":"probe"})
        );
        assert_eq!(
            local.data["authoredResult"]["actionEffects"],
            serde_json::to_value(&effects.changes).unwrap()
        );
        assert_eq!(local.data["authoredResult"]["authorNodeId"], 70);
        assert_eq!(local.data["currentTime"], "");
        assert_eq!(
            (local.input_tokens, local.output_tokens),
            (Some(0), Some(0))
        );
        assert!(local.data.get("stateProposal").is_none());
        assert!(!local.raw_content.contains("UNRELATED_TOOL_SECRET"));
        let mut outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: transition,
                destination_location_key: None,
            },
        )
        .unwrap();
        let (prose, summary) = complete_authored_turn(&local, &outcome).unwrap();
        assert_eq!(prose.matches("水已经漫过第七道划痕。").count(), 1);
        assert_eq!(summary.matches("水已经漫过第七道划痕。").count(), 1);
        assert_eq!(prose.matches(effects.changes[0].label.as_str()).count(), 1);
        finalize_story_progression_source(&mut outcome, 123).unwrap();
        let patches = outcome.state_proposal["entities"].as_array().unwrap();
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0]["entityType"], "TASK");
        assert_eq!(patches[0]["status"], "COMPLETED");
        let progression = &patches[0]["payload"]["progression"];
        assert_eq!(
            progression["confirmedFindings"].as_array().unwrap().len(),
            1
        );
        assert_eq!(progression["confirmedFindings"][0]["sourceNodeId"], 123);
        assert_eq!(
            progression["objectiveEvidence"]["look"]["sourceNodeId"],
            123
        );
        assert_eq!(
            progression["objectiveEvidence"]["look"]["evidence"]["toolAction"],
            local.data["authoredResult"]["toolAction"]
        );
        assert_eq!(effects.state_proposal["entities"][0]["entityType"], "ACTOR");
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
    }

    #[test]
    fn tool_investigation_rejects_forged_costs_mismatched_evidence_and_generic_inspection() {
        let (context, action, effects) = tool_investigation_context();
        for case in 0..3 {
            let mut invalid = effects.clone();
            match case {
                0 => invalid.changes[0].after = json!(3),
                1 => {
                    invalid.state_proposal = json!({"entities":[],"relations":[],"transitions":[]})
                }
                _ => invalid.prompt_facts = json!({}),
            }
            assert!(
                prepare_authored_turn(&context, Some(&action), "下午", None, &invalid).is_err()
            );
        }
        let local = prepare_authored_turn(&context, Some(&action), "下午", None, &effects)
            .unwrap()
            .unwrap();
        let outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: local.data["prose"].as_str().unwrap(),
                destination_location_key: None,
            },
        )
        .unwrap();
        for case in 0..3 {
            let mut invalid = outcome.clone();
            let evidence = invalid
                .changes
                .iter_mut()
                .find(|change| change.kind == "OBJECTIVE_COMPLETED")
                .unwrap()
                .evidence
                .as_mut()
                .unwrap();
            match case {
                0 => evidence["evidence"]["actionId"] = json!("inspect_location_store"),
                1 => evidence["evidence"]["toolAction"]["itemKey"] = json!("different-tool"),
                _ => {
                    evidence["evidence"]
                        .as_object_mut()
                        .unwrap()
                        .remove("toolAction");
                }
            }
            assert!(complete_authored_turn(&local, &invalid).is_err());
        }
        let generic = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "inspect_location_store")
            .unwrap();
        assert!(prepare_authored_turn(
            &context,
            Some(&generic),
            "下午",
            None,
            &ActionEffectPlan::default()
        )
        .unwrap()
        .is_none());
        assert!(prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&generic),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: "查看了现场。",
                destination_location_key: None,
            }
        )
        .unwrap()
        .changes
        .is_empty());
    }

    #[test]
    fn initial_tool_author_rejects_added_removed_changed_bindings_and_changed_version_baseline() {
        use super::super::initial_story_source::load_initial_story_author;
        let (mut context, action, effects) = tool_investigation_context();
        let task = &mut context.entities[2];
        task.payload.as_object_mut().unwrap().remove("sourceNodeId");
        task.payload["source"] = json!("WORLD_TEMPLATE");
        task.payload["worldbookVersionId"] = json!(9);
        let objective = &task.payload["progression"]["objectives"][0];
        let definition = json!({"initialQuest":{"name":task.name,"chapter":task.payload["progression"]["chapter"],
            "objectives":[{"id":"look","kind":"INSPECT","targetName":"仓库",
                "authoredFinding":objective["authoredFinding"],"toolAction":objective["toolAction"]}]}});
        let database = rusqlite::Connection::open_in_memory().unwrap();
        database.execute_batch("CREATE TABLE WorldbookVersion(id INTEGER, worldbookId INTEGER, rawDefinition TEXT)").unwrap();
        database
            .execute(
                "INSERT INTO WorldbookVersion VALUES(9,1,?1)",
                [definition.to_string()],
            )
            .unwrap();
        let source = load_initial_story_author(&database, &context, Some(&action), Some(9))
            .unwrap()
            .unwrap();
        let local = prepare_authored_turn(&context, Some(&action), "", Some(&source), &effects)
            .unwrap()
            .unwrap();
        assert_eq!(
            local.data["authoredResult"]["authorSource"]["worldbookVersionId"],
            9
        );
        assert!(local.data["authoredResult"].get("authorNodeId").is_none());
        source.validate_baseline(&database).unwrap();

        // Adding a tool requirement in the saved author cannot match an older
        // plain inspection goal, even though that plain action is available.
        let mut plain_context = context.clone();
        plain_context.entities[2].payload["progression"]["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("toolAction");
        let plain_action = resolve_dynamic_actions(&plain_context)
            .into_iter()
            .find(|action| action.id == "inspect_location_store")
            .unwrap();
        assert!(
            load_initial_story_author(&database, &plain_context, Some(&plain_action), Some(9))
                .is_err()
        );
        for case in 0..4 {
            let mut changed = definition.clone();
            let objective = &mut changed["initialQuest"]["objectives"][0];
            match case {
                0 => {
                    objective.as_object_mut().unwrap().remove("toolAction");
                }
                1 => objective["toolAction"]["actionId"] = json!("scan:other"),
                2 => objective["toolAction"]["itemKey"] = json!("other"),
                _ => objective["toolAction"] = Value::Null,
            }
            database
                .execute(
                    "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=9",
                    [changed.to_string()],
                )
                .unwrap();
            assert!(
                load_initial_story_author(&database, &context, Some(&action), Some(9)).is_err(),
                "case {case}"
            );
            assert!(
                source.validate_baseline(&database).is_err(),
                "author changed during generation: case {case}"
            );
        }
    }

    #[test]
    fn ordinary_effect_turns_have_exact_local_prose_and_zero_token_provenance() {
        let (context, scene) = effect_context();
        let before = serde_json::to_value(&context.entities).unwrap();
        for (id, expected) in [
            ("tidy_internal_id", "你完成了整理柜台。体力从3降至1。"),
            ("drink_tea", "你使用了温茶。体力从3恢复至5。温茶已用完。"),
        ] {
            let action = resolve_dynamic_actions(&context)
                .into_iter()
                .find(|action| action.id == id)
                .unwrap();
            let effects = prepare_action_effects(&context, Some(&action)).unwrap();
            for time in ["", "下午四点出头"] {
                let local =
                    prepare_action_effect_turn(&context, Some(&action), &effects, time, &scene)
                        .unwrap()
                        .unwrap();
                assert_eq!(local.data["prose"], expected);
                assert_eq!(local.data["summary"], expected);
                assert_eq!(local.data["currentTime"], time);
                assert_eq!(local.data["currentTask"], context.current_task);
                assert!(
                    local.data.get("stateProposal").is_none(),
                    "effects are committed once by the common transaction"
                );
                assert_eq!(local.model_name, "local-action-effect-result");
                assert_eq!(local.provider_name.as_deref(), Some("local"));
                assert_eq!(local.skill_key, "story.local_action_effect");
                assert_eq!(
                    (local.input_tokens, local.output_tokens),
                    (Some(0), Some(0))
                );
                assert_eq!(
                    local.data["actionEffectResult"]["source"],
                    "LOCAL_ACTION_EFFECT_RESULT"
                );
                assert_eq!(
                    local.data["actionEffectResult"]["changes"],
                    serde_json::to_value(&effects.changes).unwrap()
                );
                assert_eq!(
                    serde_json::from_str::<Value>(&local.raw_content).unwrap(),
                    local.data
                );
                assert_eq!(
                    serde_json::from_str::<Value>(&local.rendered_user_prompt).unwrap(),
                    local.data["actionEffectResult"]
                );
                assert!(!local.raw_content.contains("PRIVATE_"));
                assert!(!local.data["prose"].as_str().unwrap().contains(id));
            }
        }
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
    }

    #[test]
    fn default_and_explicit_medium_item_and_self_effects_route_to_zero_token_local_results() {
        for difficulty in [None, Some("中"), Some("normal"), Some("medium")] {
            let (mut context, scene) = effect_context();
            let mut raw = serde_json::to_value(&context.transition_rules).unwrap();
            for template in raw["actionTemplates"].as_array_mut().unwrap() {
                if let Some(difficulty) = difficulty {
                    template["difficulty"] = json!(difficulty);
                } else {
                    template.as_object_mut().unwrap().remove("difficulty");
                }
            }
            context.transition_rules = serde_json::from_value(raw).unwrap();
            let before = serde_json::to_value(&context.entities).unwrap();
            for (id, expected) in [
                ("tidy_internal_id", "你完成了整理柜台。体力从3降至1。"),
                ("drink_tea", "你使用了温茶。体力从3恢复至5。温茶已用完。"),
            ] {
                let action = resolve_dynamic_actions(&context)
                    .into_iter()
                    .find(|action| action.id == id)
                    .unwrap();
                assert_eq!(action.difficulty, difficulty.unwrap_or("中"));
                let effects = prepare_action_effects(&context, Some(&action)).unwrap();
                let local = prepare_action_effect_turn(
                    &context,
                    Some(&action),
                    &effects,
                    "本轮原时间",
                    &scene,
                )
                .unwrap()
                .unwrap();
                assert_eq!(local.data["prose"], expected);
                assert_eq!(local.data["currentTime"], "本轮原时间");
                assert_eq!(local.data["currentTask"], context.current_task);
                assert_eq!(local.data["currentScene"], context.current_scene);
                assert_eq!(local.model_name, "local-action-effect-result");
                assert_eq!(local.provider_name.as_deref(), Some("local"));
                assert_eq!(
                    (local.input_tokens, local.output_tokens),
                    (Some(0), Some(0))
                );
                assert_eq!(
                    local.data["actionEffectResult"]["source"],
                    "LOCAL_ACTION_EFFECT_RESULT"
                );
                assert!(local.data.get("stateProposal").is_none());
                assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
                for excluded in ["高", "hard", "extreme", "未知", ""] {
                    let mut risky = action.clone();
                    risky.difficulty = excluded.into();
                    assert!(
                        prepare_action_effect_turn(
                            &context,
                            Some(&risky),
                            &effects,
                            "本轮原时间",
                            &scene
                        )
                        .unwrap()
                        .is_none(),
                        "{excluded}"
                    );
                }
            }
        }
    }

    #[test]
    fn local_effect_prose_preserves_real_fractional_resource_values() {
        let (mut context, scene) = effect_context();
        context.entities[0].payload["attributes"]["energy"] = json!(3.5);
        context
            .property_schemas
            .get_mut("ACTOR")
            .unwrap()
            .attributes[0]
            .max = Some(5.25);
        for (id, expected, after) in [
            (
                "tidy_internal_id",
                "你完成了整理柜台。体力从3.5降至1.5。",
                json!(1.5),
            ),
            (
                "drink_tea",
                "你使用了温茶。体力从3.5恢复至5.25。温茶已用完。",
                json!(5.25),
            ),
        ] {
            let action = resolve_dynamic_actions(&context)
                .into_iter()
                .find(|action| action.id == id)
                .unwrap();
            let effects = prepare_action_effects(&context, Some(&action)).unwrap();
            let local = prepare_action_effect_turn(&context, Some(&action), &effects, "", &scene)
                .unwrap()
                .unwrap();
            assert_eq!(local.data["prose"], expected);
            assert_eq!(
                local.data["actionEffectResult"]["changes"][0]["after"],
                after
            );
            assert_eq!(
                effects.state_proposal["entities"][0]["payload"]["attributes"]["energy"],
                after
            );
        }
    }

    #[test]
    fn local_effect_results_reject_stale_plans_and_preserve_plot_or_risk_paths() {
        let (context, scene) = effect_context();
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "tidy_internal_id")
            .unwrap();
        let effects = prepare_action_effects(&context, Some(&action)).unwrap();
        let mut stale = context.clone();
        stale.entities[0].payload["attributes"]["energy"] = json!(2);
        assert!(prepare_action_effect_turn(&stale, Some(&action), &effects, "", &scene).is_err());
        let mut insufficient = context.clone();
        insufficient.entities[0].payload["attributes"]["energy"] = json!(1);
        assert!(
            prepare_action_effect_turn(&insufficient, Some(&action), &effects, "", &scene).is_err()
        );
        assert!(prepare_action_effect_turn(
            &context,
            Some(&action),
            &ActionEffectPlan::default(),
            "",
            &scene
        )
        .unwrap()
        .is_none());
        for (kind, intent) in [
            ("SELF", "observe"),
            ("INTERACT", "talk"),
            ("NARRATIVE_CHOICE", "arrange"),
            ("SELF", "trigger_event"),
        ] {
            let mut special = action.clone();
            special.kind = kind.into();
            special.intent = intent.into();
            assert!(
                prepare_action_effect_turn(&context, Some(&special), &effects, "", &scene)
                    .unwrap()
                    .is_none()
            );
        }
        let mut risky = action.clone();
        risky.difficulty = "高".into();
        assert!(
            prepare_action_effect_turn(&context, Some(&risky), &effects, "", &scene)
                .unwrap()
                .is_none()
        );
        let mut locked = scene.clone();
        locked.mode = "EVENT_LOCKED".into();
        assert!(
            prepare_action_effect_turn(&context, Some(&action), &effects, "", &locked)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn ordinary_travel_is_short_public_and_truthful_while_advancing_only_the_arrival_goal() {
        let (context, scene, action) = travel_context();
        let local = prepare_travel_turn(&context, Some(&action), "下午五点五十五", &scene)
            .unwrap()
            .unwrap();
        assert_eq!(local.data["prose"], "你从仓库来到阅读角。阿榆在这里。");
        assert_eq!(local.data["currentTime"], "下午五点五十五");
        assert_eq!(local.data["currentScene"], "阅读角");
        assert_eq!(local.model_name, "local-travel-result");
        assert_eq!(local.provider_name.as_deref(), Some("local"));
        assert_eq!(local.skill_key, "story.local_travel");
        assert_eq!(
            (local.input_tokens, local.output_tokens),
            (Some(0), Some(0))
        );
        assert!(local.world_skill_module_key.is_none());
        assert!(local.data.get("stateProposal").is_none());
        let raw: Value = serde_json::from_str(&local.raw_content).unwrap();
        assert_eq!(raw, local.data);
        assert_eq!(
            raw["travelResult"],
            serde_json::from_str::<Value>(&local.rendered_user_prompt).unwrap()
        );
        assert_eq!(raw["travelResult"]["source"], "LOCAL_TRAVEL_RESULT");
        assert!(!format!(
            "{}{}{}",
            local.raw_content, local.rendered_user_prompt, local.rendered_system_prompt
        )
        .contains("PRIVATE_"));
        let outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: local.data["prose"].as_str().unwrap(),
                destination_location_key: Some("reading"),
            },
        )
        .unwrap();
        let task = outcome.state_proposal["entities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entity| entity["entityKey"] == "chapter-node-70")
            .unwrap();
        assert_eq!(
            task["payload"]["progression"]["completedObjectiveIds"],
            json!(["go"])
        );
        assert_eq!(
            task["payload"]["progression"]["objectiveEvidence"]["go"]["evidence"]["source"],
            "ARRIVAL"
        );
        assert_eq!(
            task["payload"]["progression"]["confirmedFindings"],
            json!([])
        );
        assert!(outcome.narrative_addendum.is_none());
        assert_eq!(
            context.entities[2].payload["progression"]["completedObjectiveIds"],
            json!([])
        );
    }

    #[test]
    fn return_travel_uses_recorded_visits_and_never_invents_an_empty_scene() {
        let (mut context, scene, action) = travel_context();
        let mut previous = context.relations[0].clone();
        previous.id = 4;
        previous.to_entity_id = 5;
        previous.status = "INACTIVE".into();
        previous.payload = json!({"sourceNodeId":60});
        context.relations.push(previous);
        context.entities.last_mut().unwrap().payload["visibility"] = json!("HIDDEN");
        let local = prepare_travel_turn(&context, Some(&action), "下午", &scene)
            .unwrap()
            .unwrap();
        assert_eq!(local.data["prose"], "你从仓库回到阅读角。");
        assert_eq!(local.data["travelResult"]["presentActors"], json!([]));
        assert_eq!(local.data["travelResult"]["revisit"], true);
    }

    #[test]
    fn terminal_task_phases_do_not_block_ordinary_travel_but_live_gates_still_do() {
        let (mut context, mut scene, action) = travel_context();
        context.entities[2].status = "COMPLETED".into();
        context.entities[2].payload["progression"]["completedObjectiveIds"] = json!(["go", "look"]);
        for (status, phase) in [
            ("RESOLVED", "COMPLETED"),
            ("RESOLVED", "RESOLVED"),
            ("FAILED", "FAILED"),
        ] {
            let lifecycle = json!({"status":status,"phase":phase,"activeEventKey":null,
                "lockedActionIds":[],"cooldownUntil":null});
            context.entities[2].status = if status == "FAILED" {
                "FAILED"
            } else {
                "COMPLETED"
            }
            .into();
            context.entities[2].payload["eventLifecycle"] = lifecycle.clone();
            scene.active_events[0].status = context.entities[2].status.clone();
            scene.active_events[0].payload = context.entities[2].payload.clone();
            let local = prepare_travel_turn(&context, Some(&action), "下午", &scene)
                .unwrap()
                .expect("a recorded terminal phase is not an active travel gate");
            assert_eq!(local.model_name, "local-travel-result");
            assert_eq!(local.data["prose"], "你从仓库来到阅读角。阿榆在这里。");

            for (field, value) in [
                ("activeEventKey", json!("unfinished-event")),
                ("cooldownUntil", json!("tomorrow")),
                ("phase", json!("追逐")),
                ("status", json!("ACTIVE")),
                ("status", json!("IDLE")),
            ] {
                scene.active_events[0].payload["eventLifecycle"] = lifecycle.clone();
                scene.active_events[0].payload["eventLifecycle"][field] = value;
                assert!(
                    prepare_travel_turn(&context, Some(&action), "下午", &scene)
                        .unwrap()
                        .is_none(),
                    "remaining gate {field} must retain the normal path"
                );
            }
        }
    }

    #[test]
    fn risk_choices_effects_and_special_gates_keep_the_model_path() {
        let (context, scene, action) = travel_context();
        for intent in ["risk", "force_travel"] {
            let mut selected = action.clone();
            selected.intent = intent.into();
            assert!(
                prepare_travel_turn(&context, Some(&selected), "下午", &scene)
                    .unwrap()
                    .is_none()
            );
        }
        let mut choice = action.clone();
        choice.kind = "NARRATIVE_CHOICE".into();
        assert!(prepare_travel_turn(&context, Some(&choice), "下午", &scene)
            .unwrap()
            .is_none());
        let mut hard = action.clone();
        hard.difficulty = "高".into();
        assert!(prepare_travel_turn(&context, Some(&hard), "下午", &scene)
            .unwrap()
            .is_none());
        for mode in ["EVENT_LOCKED", "STORY_LOCKED", "DIALOGUE"] {
            let mut gated = scene.clone();
            gated.mode = mode.into();
            assert!(prepare_travel_turn(&context, Some(&action), "下午", &gated)
                .unwrap()
                .is_none());
        }
        let mut gated = scene.clone();
        gated.free_input_allowed = false;
        assert!(prepare_travel_turn(&context, Some(&action), "下午", &gated)
            .unwrap()
            .is_none());
        let mut event = scene.clone();
        event.active_events[0].payload["eventLifecycle"] =
            json!({"status":"ACTIVE","phase":"追逐"});
        assert!(prepare_travel_turn(&context, Some(&action), "下午", &event)
            .unwrap()
            .is_none());
        let mut costs = context.clone();
        costs
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.kind == ActionTemplateKind::Location)
            .unwrap()
            .effects
            .push(ActionEffect {
                effect_type: ActionEffectType::ConsumeResource,
                resource: Some("energy".into()),
                amount: Some(1),
            });
        assert!(prepare_travel_turn(&costs, Some(&action), "下午", &scene)
            .unwrap()
            .is_none());
        let mut prerequisite = context.clone();
        prerequisite
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.kind == ActionTemplateKind::Location)
            .unwrap()
            .preconditions
            .push(Precondition {
                condition_type: PreconditionType::PlayerHasItem,
                item_key: Some("key".into()),
                status: None,
                tag: None,
                resource: None,
                value: None,
                attribute: None,
                desc: None,
            });
        assert!(
            prepare_travel_turn(&prerequisite, Some(&action), "下午", &scene)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn activated_successor_tasks_keep_ordinary_travel_local_without_advancing_their_other_goals() {
        // Same lifecycle/progression shapes as the real Mars follow-up task:
        // activation writes only eventLifecycle.status=ACTIVE; later objectives
        // retain it while the entity status becomes IN_PROGRESS.
        for (status, completed, advances_arrival) in [
            ("ACTIVE", json!([]), false),
            ("IN_PROGRESS", json!(["ask"]), true),
            ("IN_PROGRESS", json!(["ask", "go", "inspect"]), false),
        ] {
            let (mut context, mut scene, action) = travel_context();
            let task = &mut context.entities[2];
            task.status = status.into();
            task.payload = json!({"eventLifecycle":{"status":"ACTIVE"},"progression":{
                "version":1,"completedObjectiveIds":completed,
                "objectives":[
                    {"id":"ask","kind":"TALK","targetKey":"keeper","description":"先问人物"},
                    {"id":"go","kind":"TRAVEL","targetKey":"reading","description":"前往阅读角"},
                    {"id":"inspect","kind":"INSPECT","targetKey":"reading","description":"检查当地"},
                    {"id":"report","kind":"TALK","targetKey":"keeper","description":"汇报发现"}
                ]
            }});
            scene.active_events[0].status = status.into();
            scene.active_events[0].payload = task.payload.clone();
            let mut previous = scene.active_events[0].clone();
            previous.entity_key = "completed-previous-task".into();
            previous.status = "COMPLETED".into();
            previous.payload["eventLifecycle"] = json!({"status":"RESOLVED","phase":"COMPLETED","activeEventKey":null,"lockedActionIds":[],"cooldownUntil":null});
            scene.active_events.insert(0, previous);
            let before = serde_json::to_value(&context.entities).unwrap();
            let local = prepare_travel_turn(&context, Some(&action), "原时间", &scene)
                .unwrap()
                .unwrap();
            assert_eq!(local.model_name, "local-travel-result");
            assert_eq!(
                (local.input_tokens, local.output_tokens),
                (Some(0), Some(0))
            );
            assert_eq!(local.data["currentTime"], "原时间");
            assert_eq!(local.data["prose"], "你从仓库来到阅读角。阿榆在这里。");
            assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
            let outcome = prepare_story_progression(
                &context,
                &StoryTurnEvidence {
                    selected_action: Some(&action),
                    npc_reply: None,
                    npc_clue_decision: None,
                    narrative_prose: local.data["prose"].as_str().unwrap(),
                    destination_location_key: Some("reading"),
                },
            )
            .unwrap();
            if advances_arrival {
                let task = outcome.state_proposal["entities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|entity| entity["entityKey"] == "chapter-node-70")
                    .unwrap();
                assert_eq!(
                    task["payload"]["progression"]["completedObjectiveIds"],
                    json!(["ask", "go"])
                );
                assert_eq!(
                    task["payload"]["progression"]["objectiveEvidence"]["go"]["evidence"]["source"],
                    "ARRIVAL"
                );
            } else {
                assert!(
                    outcome.changes.is_empty(),
                    "travel must not complete a pending TALK"
                );
            }
        }
    }

    #[test]
    fn ordinary_travel_still_defers_to_independent_events_and_all_explicit_gates() {
        let (context, scene, action) = travel_context();
        for payload in [
            json!({"eventLifecycle":{"status":"ACTIVE"}}),
            json!({"eventLifecycle":{"status":"ACTIVE","phase":"CHASE"}}),
            json!({"eventLifecycle":{"status":"IDLE","interactionMode":"EVENT_LOCKED"}}),
            json!({"lifecycle":{"freeInputAllowed":false}}),
            json!({"eventLifecycle":{"status":"COOLDOWN","cooldownUntil":"later"}}),
            json!({"eventLifecycle":{"status":"ACTIVE"},"progression":{"version":1,"objectives":[{"kind":"UNKNOWN"}]}}),
        ] {
            let mut gated = scene.clone();
            let mut independent = gated.active_events[0].clone();
            independent.entity_key = "other-event".into();
            independent.payload = payload;
            gated.active_events.push(independent);
            assert!(
                prepare_travel_turn(&context, Some(&action), "原时间", &gated)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn stale_locked_foreign_or_unpositioned_travel_cannot_use_a_local_result() {
        let (context, scene, action) = travel_context();
        for mutation in 0..7 {
            let mut invalid = context.clone();
            let mut selected = action.clone();
            let mut scope = scene.clone();
            match mutation {
                0 => selected.availability.available = false,
                1 => invalid.entities[3].status = "LOCKED".into(),
                2 => invalid
                    .relations
                    .retain(|relation| relation.relation_type != "LOCATION_CONNECTS"),
                3 => invalid
                    .relations
                    .retain(|relation| relation.from_entity_id != 1),
                4 => scope.branch_id = 2,
                5 => selected.target_location_key = Some("store".into()),
                _ => invalid.entities[4].worldbook_id = 2,
            }
            assert!(
                prepare_travel_turn(&invalid, Some(&selected), "下午", &scope)
                    .unwrap()
                    .is_none(),
                "case {mutation}"
            );
        }
    }

    #[test]
    fn local_reveal_has_one_canonical_observation_and_truthful_provenance() {
        let context = context();
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "inspect_location_store")
            .unwrap();
        let local = prepare_authored_turn(
            &context,
            Some(&action),
            "深夜",
            None,
            &ActionEffectPlan::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(local.model_name, "local-authored-result");
        assert_eq!(local.provider_name.as_deref(), Some("local"));
        assert_eq!(local.input_tokens, Some(0));
        assert_eq!(local.output_tokens, Some(0));
        assert_eq!(local.data["authoredResult"]["authorNodeId"], 70);
        assert!(!local.data["prose"].as_str().unwrap().contains("第七道"));
        assert!(local.data.get("stateProposal").is_none());
        let outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: local.data["prose"].as_str().unwrap(),
                destination_location_key: None,
            },
        )
        .unwrap();
        let (prose, summary) = complete_authored_turn(&local, &outcome).unwrap();
        assert_eq!(prose.matches("水已经漫过第七道划痕。").count(), 1);
        assert_eq!(summary.matches("水已经漫过第七道划痕。").count(), 1);
        assert!(!summary.contains("调查仓库"));
        assert_eq!(local.data["currentScene"], "仓库");
        assert_eq!(local.data["currentTime"], "深夜");
        assert_eq!(
            serde_json::from_str::<Value>(&local.raw_content).unwrap()["authoredResult"],
            local.data["authoredResult"]
        );
        let mut mismatched = outcome;
        mismatched
            .changes
            .iter_mut()
            .find(|change| change.kind == "DISCOVERY_CONFIRMED")
            .unwrap()
            .evidence
            .as_mut()
            .unwrap()["content"] = json!("水刚好齐到划痕。");
        assert!(complete_authored_turn(&local, &mismatched).is_err());
        assert_eq!(
            context.entities[2].payload["progression"]["completedObjectiveIds"],
            json!([])
        );
    }

    #[test]
    fn initial_discovery_uses_verified_world_author_and_real_observation_node() {
        use super::super::initial_story_source::load_initial_story_author;
        use crate::services::story_progression::{
            finalize_story_progression_source, sanitize_story_payload,
        };
        let mut context = context();
        let task = &mut context.entities[2];
        task.payload.as_object_mut().unwrap().remove("sourceNodeId");
        task.payload["source"] = json!("WORLD_TEMPLATE");
        task.payload["worldbookVersionId"] = json!(9);
        // A one-objective fixture earns the conclusion in this same real turn.
        task.payload["progression"]["objectives"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        let definition = json!({"initialQuest":{"name":task.name,
            "chapter":task.payload["progression"]["chapter"],
            "objectives":[{"id":"look","kind":"INSPECT","targetName":"仓库",
                "authoredFinding":task.payload["progression"]["objectives"][0]["authoredFinding"]}]}});
        let database = rusqlite::Connection::open_in_memory().unwrap();
        database.execute_batch("CREATE TABLE WorldbookVersion(id INTEGER, worldbookId INTEGER, rawDefinition TEXT)").unwrap();
        database
            .execute(
                "INSERT INTO WorldbookVersion VALUES(9,1,?1)",
                [definition.to_string()],
            )
            .unwrap();
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "inspect_location_store")
            .unwrap();
        let source = load_initial_story_author(&database, &context, Some(&action), Some(9))
            .unwrap()
            .unwrap();
        assert!(!sanitize_story_payload(&context.entities[2].payload)
            .to_string()
            .contains("水已经漫过"));
        let local = prepare_authored_turn(
            &context,
            Some(&action),
            "",
            Some(&source),
            &ActionEffectPlan::default(),
        )
        .unwrap()
        .unwrap();
        assert!(local.data["authoredResult"].get("authorNodeId").is_none());
        assert_eq!(
            local.data["authoredResult"]["authorSource"]["worldbookVersionId"],
            9
        );
        assert_eq!(local.data["currentTime"], "");
        assert_eq!(
            (local.input_tokens, local.output_tokens),
            (Some(0), Some(0))
        );
        let mut outcome = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: local.data["prose"].as_str().unwrap(),
                destination_location_key: None,
            },
        )
        .unwrap();
        let (prose, _) = complete_authored_turn(&local, &outcome).unwrap();
        assert_eq!(prose.matches("水已经漫过第七道划痕。").count(), 1);
        assert!(prose.contains("材料仍需核对。"));
        finalize_story_progression_source(&mut outcome, 123).unwrap();
        let patch = &outcome.state_proposal["entities"][0];
        assert_eq!(patch["status"], "COMPLETED");
        assert_eq!(
            patch["payload"]["progression"]["confirmedFindings"][0]["sourceNodeId"],
            123
        );
        assert_eq!(
            patch["payload"]["progression"]["chapterResolution"]["sourceNodeId"],
            123
        );
        assert_eq!(patch["payload"]["worldbookVersionId"], 9);
        source.validate_baseline(&database).unwrap();

        // Neither a bare marker nor a different version/target/result authorizes a reveal.
        assert!(prepare_authored_turn(
            &context,
            Some(&action),
            "",
            None,
            &ActionEffectPlan::default()
        )
        .is_err());
        assert!(source.receipt_for("other-task", "look").is_err());
        assert!(load_initial_story_author(&database, &context, Some(&action), Some(8)).is_err());
        for mutation in 0..5 {
            let mut changed = context.clone();
            match mutation {
                0 => {
                    changed.entities[2].payload["progression"]["objectives"][0]["authoredFinding"]
                        ["content"] = json!("无来源测量值")
                }
                1 => {
                    changed.entities[2].payload["progression"]["chapter"]["resolution"] =
                        json!("供水已经修复")
                }
                2 => changed.entities[2].payload["sourceNodeId"] = json!(70),
                3 => {
                    changed.entities[1].name = "别处".into();
                    changed.current_scene = "别处".into();
                }
                _ => {
                    for entity in &mut changed.entities {
                        entity.worldbook_id = 2;
                    }
                }
            }
            let changed_action = resolve_dynamic_actions(&changed)
                .into_iter()
                .find(|candidate| candidate.id == action.id)
                .unwrap();
            assert!(
                load_initial_story_author(&database, &changed, Some(&changed_action), Some(9))
                    .is_err(),
                "mutation {mutation}"
            );
        }
        database
            .execute(
                "UPDATE WorldbookVersion SET rawDefinition = ?1 WHERE id = 9",
                [json!({}).to_string()],
            )
            .unwrap();
        assert!(source.validate_baseline(&database).is_err());
        assert!(load_initial_story_author(&database, &context, Some(&action), Some(9)).is_err());
    }

    #[test]
    fn only_an_available_current_authored_inspection_uses_local_delivery() {
        let context = context();
        let action = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "inspect_location_store")
            .unwrap();
        assert!(
            prepare_authored_turn(&context, None, "深夜", None, &ActionEffectPlan::default())
                .unwrap()
                .is_none()
        );
        let mut legacy = context.clone();
        legacy.entities[2].payload["progression"]["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("authoredFinding");
        assert!(prepare_authored_turn(
            &legacy,
            Some(&action),
            "深夜",
            None,
            &ActionEffectPlan::default()
        )
        .unwrap()
        .is_none());
        let mut unavailable = action.clone();
        unavailable.availability.available = false;
        assert!(prepare_authored_turn(
            &context,
            Some(&unavailable),
            "深夜",
            None,
            &ActionEffectPlan::default()
        )
        .unwrap()
        .is_none());
        let mut missing_source = context.clone();
        missing_source.entities[2].payload["sourceNodeId"] = Value::Null;
        assert!(prepare_authored_turn(
            &missing_source,
            Some(&action),
            "深夜",
            None,
            &ActionEffectPlan::default()
        )
        .is_err());
        let mut finished = context.clone();
        finished.entities[2].payload["progression"]["completedObjectiveIds"] = json!(["look"]);
        assert!(prepare_authored_turn(
            &finished,
            Some(&action),
            "深夜",
            None,
            &ActionEffectPlan::default()
        )
        .unwrap()
        .is_none());
    }
}
