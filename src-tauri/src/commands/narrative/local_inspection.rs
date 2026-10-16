//! A legacy inspection objective can already have a complete local action
//! contract. Its completion must not depend on a narrator inventing a clue.
use serde_json::json;

use super::{
    generation_context::has_local_turn_event_gate,
    public_observation::build_public_observation_context,
};
use crate::{
    models::{ActionEffectType, ActionTemplateKind, PreconditionType, SceneInteractionModelDto},
    services::{
        action_effects::{prepare_action_effects, ActionEffectPlan},
        state_machine::{
            resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
        },
        story_progression::{
            pending_local_inspection, prepare_story_progression, StoryProgressionOutcome,
            StoryTurnEvidence,
        },
        world_runtime::RuntimeExecutionResult,
    },
};

pub(super) fn prepare_local_inspection_turn(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    effects: &ActionEffectPlan,
    current_time: &str,
    scene: &SceneInteractionModelDto,
) -> Result<Option<RuntimeExecutionResult>, String> {
    if has_local_turn_event_gate(scene)
        || context.entities.iter().any(|entity| {
            entity.worldbook_id != scene.worldbook_id || entity.branch_id != scene.branch_id
        })
    {
        return Ok(None);
    }
    let Some(pending) = pending_local_inspection(context, selected_action) else {
        return Ok(None);
    };
    let action = selected_action.ok_or("本地调查缺少已选行动")?;
    if !matches!(
        action.difficulty.trim().to_ascii_lowercase().as_str(),
        "低" | "中" | "low" | "easy" | "normal" | "medium"
    ) || !scene.location.as_ref().is_some_and(|location| {
        location.entity_type == "LOCATION"
            && location.entity_key == pending.location_key
            && location.name == context.current_scene
    }) {
        return Ok(None);
    }
    // A selected action carries no independent authority. Re-resolve its full
    // public contract, including difficulty and target, before the shortcut.
    if !resolve_dynamic_actions(context).iter().any(|current| {
        current.availability.available && current.to_prompt_value() == action.to_prompt_value()
    }) {
        return Ok(None);
    }
    let templates = context
        .transition_rules
        .action_templates
        .iter()
        .filter(|template| {
            ((template.kind == ActionTemplateKind::Location && action.kind == "LOCATION")
                || (template.kind == ActionTemplateKind::Interact
                    && action.kind == "INTERACT"
                    && template.target_entity_type.as_deref() == Some("LOCATION")))
                && template
                    .id
                    .replace("{targetKey}", &pending.location_key)
                    .replace("{itemKey}", &pending.location_key)
                    == action.id
        })
        .collect::<Vec<_>>();
    if templates.len() != 1 {
        return Ok(None);
    }
    let template = templates[0];
    // Only already authored, positive player-resource costs extend the legacy
    // path. Other effects or semantic gates still need their dedicated flow.
    if !template.effects.is_empty()
        && (template.effects.iter().any(|effect| {
            effect.effect_type != ActionEffectType::ConsumeResource
                || !effect.amount.is_some_and(|amount| amount > 0)
                || !effect
                    .resource
                    .as_deref()
                    .is_some_and(|key| !key.trim().is_empty())
        }) || template.preconditions.iter().any(|condition| {
            !matches!(
                condition.condition_type,
                PreconditionType::SameLocation
                    | PreconditionType::PlayerFree
                    | PreconditionType::PlayerResourceGte
            )
        }))
    {
        return Ok(None);
    }
    let fresh_effects = prepare_action_effects(context, Some(action))?;
    if serde_json::to_value(&fresh_effects).map_err(|_| "读取本地调查成本失败")?
        != serde_json::to_value(effects).map_err(|_| "读取本轮调查成本失败")?
    {
        return Err("本地调查成本与当前结算计划不一致，本轮未保存".into());
    }
    if effects.changes.len() != template.effects.len()
        || effects.changes.iter().any(|change| {
            change.kind != "RESOURCE_CONSUMED"
                || change.entity_key != context.player_entity_key
                || change.source["entityType"] != "ACTOR"
                || change.source["effectType"] != "CONSUME_RESOURCE"
        })
    {
        return Err("本地调查包含非玩家资源成本，本轮未保存".into());
    }
    let public = build_public_observation_context(
        pending.worldbook_id,
        pending.branch_id,
        context,
        Some(action),
        None,
    );
    let location = public["sceneGraph"]["entities"]
        .as_array()
        .and_then(|entities| {
            entities.iter().find(|entity| {
                entity["entityType"] == "LOCATION"
                    && entity["entityKey"] == pending.location_key
                    && entity["status"] == "ACTIVE"
            })
        });
    let Some(location) = location else {
        return Ok(None);
    };
    let Some(name) = location["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty() && name.chars().count() <= 300)
    else {
        return Ok(None);
    };
    // Only a whole, public location description is a source here. In particular
    // summary may contain old generated prose, so it is not a fallback source.
    let Some(description) = location["payload"]["description"]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.chars().count() <= 6_000)
    else {
        return Ok(None);
    };
    let mut prose = format!("你在{name}仔细查看了一番。\n\n{description}");
    if !effects.changes.is_empty() {
        prose.push_str("\n\n本次调查的资源消耗：");
        for change in &effects.changes {
            prose.push_str(&format!("\n{}", change.label));
        }
    }
    let summary = format!("调查{name}，完成当前调查目标。");
    let source = json!({
        "source":"LOCAL_INSPECTION_RESULT","worldbookId":pending.worldbook_id,
        "branchId":pending.branch_id,"taskKey":pending.task_key,"objectiveId":pending.objective_id,
        "locationKey":pending.location_key,"actionId":action.id,"resourceCosts":effects.changes,
        "descriptionSource":{"entityKey":pending.location_key,"field":"payload.description","text":description}
    });
    let data = json!({
        "prose":prose,"summary":summary,"currentScene":context.current_scene,
        "currentTask":context.current_task,"currentTime":current_time,
        "choiceSet":[],"stateProposal":{"entities":[],"relations":[]},
        "stateDelta":{"sceneChanged":false,"taskChanged":false,"roundAdvanced":true},
        "inspectionResult":source
    });
    let result = RuntimeExecutionResult {
        raw_content:serde_json::to_string(&data).map_err(|_| "序列化本地调查结果失败")?,data,
        rendered_system_prompt:"按当前分支实际可用的调查行动完成旧受管调查目标，逐字展示公开地点描述；不新增发现、人物原话或世界真相。本轮未调用模型。".into(),
        rendered_user_prompt:source.to_string(),skill_key:"story.local_inspection".into(),skill_version:1,
        model_name:"local-inspection-result".into(),provider_name:Some("local".into()),
        input_tokens:Some(0),output_tokens:Some(0),latency_ms:0,error_type:None,error_message:None,
        world_skill_pack_id:None,world_skill_module_key:Some("LOCAL_INSPECTION_RESULT".into()),
        world_skill_module_version_id:None,generated_from_meta_skill_key:None,generated_from_meta_skill_version:None,
    };
    let outcome = prepare_story_progression(
        context,
        &StoryTurnEvidence {
            selected_action: Some(action),
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: result.data["prose"].as_str().ok_or("本地调查缺少正文")?,
            destination_location_key: None,
        },
    )?;
    validate_local_inspection_completion(&result, &outcome)?;
    Ok(Some(result))
}

/// Called again on the actual progression outcome before commit. Rejected
/// model prose is never used as evidence for this locally completed action.
pub(super) fn validate_local_inspection_completion(
    result: &RuntimeExecutionResult,
    outcome: &StoryProgressionOutcome,
) -> Result<(), String> {
    let source = &result.data["inspectionResult"];
    let prose = result.data["prose"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or("本地调查缺少已执行的正文记录")?;
    let objective_id = source["objectiveId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("本地调查缺少目标来源")?;
    let completed = outcome
        .changes
        .iter()
        .filter(|change| change.kind == "OBJECTIVE_COMPLETED")
        .collect::<Vec<_>>();
    if source["source"] != "LOCAL_INSPECTION_RESULT"
        || completed.len() != 1
        || outcome.changes.iter().any(|change| {
            matches!(
                change.kind.as_str(),
                "DISCOVERY_CONFIRMED" | "CHAPTER_RESOLVED"
            )
        })
    {
        return Err("本地调查结果与实际完成目标不一致，本轮未保存".into());
    }
    let change = completed[0];
    let record = change.evidence.as_ref().ok_or("本地调查缺少实际完成证据")?;
    let recorded_text = prose.chars().take(4000).collect::<String>();
    if source["taskKey"] != change.entity_key
        || record["kind"] != "INSPECT"
        || record["objectiveId"] != objective_id
        || record["targetKey"] != source["locationKey"]
        || record["evidence"]["source"] != "ACTION"
        || record["evidence"]["actionId"] != source["actionId"]
        || record["evidence"]["text"] != recorded_text
    {
        return Err("本地调查行动与完成证据不一致，本轮未保存".into());
    }
    let patch = outcome.state_proposal["entities"]
        .as_array()
        .and_then(|entities| {
            entities.iter().find(|entity| {
                entity["entityType"] == "TASK" && entity["entityKey"] == source["taskKey"]
            })
        })
        .ok_or("本地调查缺少任务提交")?;
    if patch["payload"]["progression"]["objectiveEvidence"][objective_id] != *record
        || !patch["payload"]["progression"]["completedObjectiveIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == objective_id))
    {
        return Err("本地调查证据与任务提交不一致，本轮未保存".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::{
            InteractionEntityDto, InteractiveEntitySummaryDto, InteractiveRelationDto,
            TransitionRules,
        },
        services::story_progression::finalize_story_progression_source,
    };
    use serde_json::Value;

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
            worldbook_id: 3,
            branch_id: 40,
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
    fn public_entity(entity: &InteractiveEntitySummaryDto) -> InteractionEntityDto {
        InteractionEntityDto {
            entity_type: entity.entity_type.clone(),
            entity_key: entity.entity_key.clone(),
            name: entity.name.clone(),
            summary: entity.summary.clone(),
            status: entity.status.clone(),
            payload: entity.payload.clone(),
        }
    }
    fn fixture() -> (RuntimeActionResolverContext, SceneInteractionModelDto) {
        let entities = vec![
            entity(
                1,
                "ACTOR",
                "player",
                "林舟",
                "ACTIVE",
                json!({"profile":{"secret":"PRIVATE_PLAYER"}}),
            ),
            entity(
                2,
                "LOCATION",
                "warehouse",
                "堤岸仓库",
                "ACTIVE",
                json!({
                    "description":"靠门铁皮柜第二层放着交接单，纸边发潮。纸上没有签名，不能据此认定交接人。",
                    "secret":"PRIVATE_LOCATION","unlocked":true
                }),
            ),
            entity(
                3,
                "TASK",
                "inspect-records",
                "检查交接记录",
                "IN_PROGRESS",
                json!({
                    "eventLifecycle":{"status":"ACTIVE"},"progression":{"version":1,
                        "objectives":[
                            {"id":"arrive","kind":"TRAVEL","targetKey":"warehouse","description":"前往堤岸仓库"},
                            {"id":"inspect","kind":"INSPECT","targetKey":"warehouse","description":"检查铁皮柜里的交接记录"}
                        ],"completedObjectiveIds":["arrive"],"objectiveEvidence":{},
                        "unlockLocationKeys":["pier"],"nextTaskKey":"ask-signal"
                    }
                }),
            ),
            entity(
                4,
                "LOCATION",
                "pier",
                "旧码头",
                "LOCKED",
                json!({"unlocked":false,"isUnlocked":false,"description":"FUTURE_PLACE"}),
            ),
            entity(
                5,
                "TASK",
                "ask-signal",
                "询问信号",
                "OPEN",
                json!({"progression":{"version":1,
                "objectives":[{"id":"ask","kind":"TALK","targetKey":"keeper","description":"询问守夜人","requiredReplyText":"FUTURE_CLUE"}],
                "completedObjectiveIds":[]}}),
            ),
            entity(
                6,
                "ACTOR",
                "keeper",
                "守夜人",
                "ACTIVE",
                json!({"knownFacts":["PRIVATE_NPC_FACT"],"profile":{"secret":"PRIVATE_NPC_PROFILE"}}),
            ),
        ];
        let scene = SceneInteractionModelDto {
            worldbook_id: 3,
            branch_id: 40,
            mode: "FREE_ROAM".into(),
            location: Some(public_entity(&entities[1])),
            visible_actors: vec![],
            active_events: vec![public_entity(&entities[2])],
            exits: vec![],
            usable_items: vec![],
            free_input_allowed: true,
            locked_reason: None,
            action_groups: vec![],
        };
        let context = RuntimeActionResolverContext {
            property_schemas:Default::default(),entities,
            relations:vec![relation(1,"ACTOR_AT",1,2),relation(2,"ACTOR_FOCUS_ON",1,3),
                relation(3,"LOCATION_CONNECTS",2,4),relation(4,"ACTOR_AT",6,4)],
            player_entity_key:"player".into(),current_scene:"堤岸仓库".into(),current_task:"检查交接记录".into(),known_regions:vec![],
            transition_rules:serde_json::from_value::<TransitionRules>(json!({"actionTemplates":[
                {"id":"inspect","name":"检查地点","kind":"LOCATION","intent":"observe","labelTemplate":"检查{targetName}",
                    "difficulty":"中","preconditions":[{"type":"SAME_LOCATION"}],"effects":[]},
                {"id":"observe","name":"观察四周","kind":"SELF","intent":"observe","labelTemplate":"观察四周","preconditions":[],"effects":[]}
            ]})).unwrap(),
        };
        (context, scene)
    }
    fn action(context: &RuntimeActionResolverContext) -> RuntimeResolvedAction {
        resolve_dynamic_actions(context)
            .into_iter()
            .find(|action| {
                action.id == "inspect" && action.target_location_key.as_deref() == Some("warehouse")
            })
            .unwrap()
    }
    fn costed_fixture() -> (RuntimeActionResolverContext, SceneInteractionModelDto) {
        let (mut context, scene) = fixture();
        context.entities[0].payload["attributes"] = json!({"oxygen":66,"battery":56});
        context.property_schemas.insert(
            "ACTOR".into(),
            crate::services::world_properties::parse_property_schema(&json!({"attributes":[
                {"key":"oxygen","name":"氧气储量","type":"number","min":0,"max":100},
                {"key":"battery","name":"电池电量","type":"number","min":0,"max":100}
            ]}))
            .unwrap(),
        );
        context.transition_rules.action_templates[0] = serde_json::from_value(json!({
            "id":"inspect","name":"检查现场","kind":"INTERACT","targetEntityType":"LOCATION",
            "intent":"inspect","labelTemplate":"检查{targetName}","difficulty":"中",
            "preconditions":[{"type":"SAME_LOCATION"},{"type":"PLAYER_FREE"},
                {"type":"PLAYER_RESOURCE_GTE","resource":"battery","value":6}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"battery","amount":6},
                {"type":"CONSUME_RESOURCE","resource":"oxygen","amount":4}]
        }))
        .unwrap();
        (context, scene)
    }
    fn outcome(
        context: &RuntimeActionResolverContext,
        action: &RuntimeResolvedAction,
        result: &RuntimeExecutionResult,
    ) -> StoryProgressionOutcome {
        prepare_story_progression(
            context,
            &StoryTurnEvidence {
                selected_action: Some(action),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: result.data["prose"].as_str().unwrap(),
                destination_location_key: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn legacy_local_inspection_completes_unlocks_and_keeps_exact_public_source() {
        let (context, scene) = fixture();
        let before = serde_json::to_value(&context.entities).unwrap();
        let selected = action(&context);
        let result = prepare_local_inspection_turn(
            &context,
            Some(&selected),
            &ActionEffectPlan::default(),
            "",
            &scene,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.model_name, "local-inspection-result");
        assert_eq!(result.input_tokens, Some(0));
        assert_eq!(result.data["currentTime"], "");
        assert_eq!(
            result.data["stateProposal"],
            json!({"entities":[],"relations":[]})
        );
        assert!(result.data.get("mechanicalFallback").is_none());
        assert_eq!(
            result.data["prose"],
            format!(
                "你在堤岸仓库仔细查看了一番。\n\n{}",
                context.entities[1].payload["description"].as_str().unwrap()
            )
        );
        for forbidden in [
            "PRIVATE_",
            "FUTURE_",
            "requiredReplyText",
            "confirmedFindings",
        ] {
            assert!(!result.data.to_string().contains(forbidden));
        }
        let mut outcome = outcome(&context, &selected, &result);
        validate_local_inspection_completion(&result, &outcome).unwrap();
        assert_eq!(outcome.next_task_name.as_deref(), Some("询问信号"));
        for kind in [
            "OBJECTIVE_COMPLETED",
            "TASK_COMPLETED",
            "LOCATION_UNLOCKED",
            "TASK_ACTIVATED",
        ] {
            assert!(outcome.changes.iter().any(|change| change.kind == kind));
        }
        assert!(!outcome
            .changes
            .iter()
            .any(|change| change.kind == "DISCOVERY_CONFIRMED"));
        finalize_story_progression_source(&mut outcome, 278).unwrap();
        validate_local_inspection_completion(&result, &outcome).unwrap();
        let evidence = &outcome.state_proposal["entities"][0]["payload"]["progression"]
            ["objectiveEvidence"]["inspect"];
        assert_eq!(evidence["sourceNodeId"], 278);
        assert_eq!(
            evidence["evidence"]["actionId"],
            result.data["inspectionResult"]["actionId"]
        );
        assert_eq!(evidence["evidence"]["text"], result.data["prose"]);
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
    }

    #[test]
    fn default_interact_location_inspection_has_the_same_local_contract() {
        let (mut context, scene) = fixture();
        context.transition_rules =
            crate::commands::state_machine::schema::default_transition_rules();
        let selected = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| action.id == "inspect_location_warehouse")
            .unwrap();
        assert_eq!(selected.kind, "INTERACT");
        assert_eq!(selected.target_location_key.as_deref(), Some("warehouse"));
        let result = prepare_local_inspection_turn(
            &context,
            Some(&selected),
            &ActionEffectPlan::default(),
            "傍晚",
            &scene,
        )
        .unwrap()
        .unwrap();
        validate_local_inspection_completion(&result, &outcome(&context, &selected, &result))
            .unwrap();
        assert_eq!(result.data["currentTime"], "傍晚");
    }

    #[test]
    fn costed_local_inspection_uses_exact_player_costs_and_completes_the_existing_goal() {
        let (context, scene) = costed_fixture();
        let before = serde_json::to_value(&context.entities).unwrap();
        let selected = action(&context);
        assert!(selected.availability.available);
        let effects = prepare_action_effects(&context, Some(&selected)).unwrap();
        let result = prepare_local_inspection_turn(&context, Some(&selected), &effects, "", &scene)
            .unwrap()
            .unwrap();
        let costs = &result.data["inspectionResult"]["resourceCosts"];
        assert_eq!(costs[0]["before"], 56);
        assert_eq!(costs[0]["after"], 50);
        assert_eq!(costs[1]["before"], 66);
        assert_eq!(costs[1]["after"], 62);
        assert_eq!(costs[0]["entityKey"], "player");
        assert_eq!(costs[1]["entityKey"], "player");
        let prose = result.data["prose"].as_str().unwrap();
        assert!(prose.contains(context.entities[1].payload["description"].as_str().unwrap()));
        assert!(prose.contains("电池电量：56 → 50"));
        assert!(prose.contains("氧气储量：66 → 62"));
        for forbidden in [
            "PRIVATE_",
            "FUTURE_",
            "诊断仪",
            "测量",
            "已修复",
            "confirmedFindings",
        ] {
            assert!(!result.data.to_string().contains(forbidden), "{forbidden}");
        }
        assert_eq!(result.data["currentTime"], "");
        assert_eq!(result.input_tokens, Some(0));
        assert_eq!(result.output_tokens, Some(0));
        // Only the caller's existing effect plan carries the numeric write.
        assert_eq!(
            result.data["stateProposal"],
            json!({"entities":[],"relations":[]})
        );
        assert_eq!(
            effects.state_proposal["entities"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            effects.state_proposal["entities"][0]["payload"]["attributes"],
            json!({"battery":50,"oxygen":62})
        );
        let mut progression = outcome(&context, &selected, &result);
        finalize_story_progression_source(&mut progression, 311).unwrap();
        validate_local_inspection_completion(&result, &progression).unwrap();
        assert!(progression
            .changes
            .iter()
            .any(|change| change.kind == "TASK_COMPLETED"));
        assert!(progression
            .changes
            .iter()
            .any(|change| change.kind == "LOCATION_UNLOCKED"));
        assert_eq!(progression.next_task_name.as_deref(), Some("询问信号"));
        let evidence = &progression.state_proposal["entities"][0]["payload"]["progression"]
            ["objectiveEvidence"]["inspect"];
        assert_eq!(evidence["sourceNodeId"], 311);
        assert_eq!(evidence["evidence"]["text"], result.data["prose"]);
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
    }

    #[test]
    fn costed_local_inspection_rejects_insufficient_or_stale_cost_plans() {
        let (context, scene) = costed_fixture();
        let selected = action(&context);
        let effects = prepare_action_effects(&context, Some(&selected)).unwrap();
        let mut insufficient = context.clone();
        insufficient.entities[0].payload["attributes"]["oxygen"] = json!(3);
        let unavailable = action(&insufficient);
        assert!(!unavailable.availability.available);
        assert!(prepare_action_effects(&insufficient, Some(&unavailable)).is_err());
        assert!(prepare_local_inspection_turn(
            &insufficient,
            Some(&unavailable),
            &effects,
            "",
            &scene
        )
        .unwrap()
        .is_none());
        for variant in ["missing", "owner", "amount", "patch", "facts"] {
            let mut changed = effects.clone();
            match variant {
                "missing" => changed = ActionEffectPlan::default(),
                "owner" => changed.changes[0].entity_key = "keeper".into(),
                "amount" => changed.changes[0].after = json!(0),
                "patch" => {
                    changed.state_proposal["entities"][0]["payload"]["attributes"]["battery"] =
                        json!(0)
                }
                "facts" => changed.prompt_facts["templateId"] = json!("other"),
                _ => unreachable!(),
            }
            assert!(
                prepare_local_inspection_turn(&context, Some(&selected), &changed, "", &scene)
                    .unwrap_err()
                    .contains("结算计划不一致"),
                "{variant}"
            );
        }
    }

    #[test]
    fn costed_local_inspection_does_not_admit_other_effects_or_additional_semantic_gates() {
        for variant in [
            "restore",
            "consume_item",
            "zero",
            "negative",
            "extra_precondition",
            "chapter",
            "finding",
        ] {
            let (mut context, scene) = costed_fixture();
            let template = &mut context.transition_rules.action_templates[0];
            match variant {
                "restore" => template.effects[0].effect_type = ActionEffectType::RestoreResource,
                "consume_item" => template.effects[0].effect_type = ActionEffectType::ConsumeItem,
                "zero" => template.effects[0].amount = Some(0),
                "negative" => template.effects[0].amount = Some(-1),
                "extra_precondition" => template
                    .preconditions
                    .push(serde_json::from_value(json!({"type":"TARGET_VISIBLE"})).unwrap()),
                "chapter" => {
                    context.entities[2].payload["progression"]["chapter"] =
                        json!({"question":"已有问题","resolution":"作者结论","nextHook":"后续"})
                }
                "finding" => {
                    context.entities[2].payload["progression"]["objectives"][1]["authoredFinding"] =
                        json!({"id":"new","title":"原有发现","content":"AUTHOR_FINDING"})
                }
                _ => unreachable!(),
            }
            let selected = action(&context);
            // Unsupported/invalid cases are never converted into a local success.
            let effects = prepare_action_effects(&context, Some(&selected)).unwrap_or_default();
            assert!(
                prepare_local_inspection_turn(&context, Some(&selected), &effects, "", &scene)
                    .unwrap()
                    .is_none(),
                "{variant}"
            );
        }
    }

    #[test]
    fn pending_and_target_guards_do_not_turn_other_actions_into_inspections() {
        let (context, scene) = fixture();
        let selected = action(&context);
        for variant in [
            "future",
            "completed",
            "inactive",
            "self",
            "disabled",
            "remote",
            "cross_branch",
            "cross_world",
            "missing_position",
        ] {
            let mut context = context.clone();
            let mut selected = selected.clone();
            match variant {
                "future" => {
                    context.entities[2].payload["progression"]["completedObjectiveIds"] = json!([])
                }
                "completed" => {
                    context.entities[2].payload["progression"]["completedObjectiveIds"] =
                        json!(["arrive", "inspect"])
                }
                "inactive" => context.entities[2].status = "LOCKED".into(),
                "self" => {
                    selected = resolve_dynamic_actions(&context)
                        .into_iter()
                        .find(|a| a.id == "observe")
                        .unwrap()
                }
                "disabled" => selected.availability.available = false,
                "remote" => context.relations[0].to_entity_id = 4,
                "cross_branch" => context.entities[1].branch_id = 41,
                "cross_world" => context.entities[1].worldbook_id = 4,
                "missing_position" => context.relations[0].status = "INACTIVE".into(),
                _ => unreachable!(),
            }
            assert!(
                prepare_local_inspection_turn(
                    &context,
                    Some(&selected),
                    &ActionEffectPlan::default(),
                    "夜",
                    &scene
                )
                .unwrap()
                .is_none(),
                "{variant}"
            );
        }
    }

    #[test]
    fn effect_risk_event_and_authored_paths_are_not_bypassed() {
        let (context, scene) = fixture();
        let selected = action(&context);
        for variant in [
            "effect",
            "risk",
            "event",
            "chapter",
            "authored_finding",
            "stale_template",
        ] {
            let mut context = context.clone();
            let mut scene = scene.clone();
            let mut selected = selected.clone();
            match variant {
                "effect" => {
                    context.transition_rules.action_templates[0].effects = serde_json::from_value(
                        json!([{"type":"CONSUME_RESOURCE","resource":"energy","amount":1}]),
                    )
                    .unwrap()
                }
                "risk" => {
                    context.transition_rules.action_templates[0].difficulty = "高".into();
                    selected.difficulty = "高".into();
                }
                "event" => scene.mode = "STORY_LOCKED".into(),
                "chapter" => {
                    context.entities[2].payload["progression"]["chapter"] =
                        json!({"question":"未知问题","resolution":"不得提前披露","nextHook":"未来"})
                }
                "authored_finding" => {
                    context.entities[2].payload["progression"]["objectives"][1]["authoredFinding"] =
                        json!({"id":"finding","title":"记录","content":"FUTURE_FINDING"})
                }
                "stale_template" => {
                    context.transition_rules.action_templates[0].difficulty = "高".into()
                }
                _ => unreachable!(),
            }
            assert!(
                prepare_local_inspection_turn(
                    &context,
                    Some(&selected),
                    &ActionEffectPlan::default(),
                    "夜",
                    &scene
                )
                .unwrap()
                .is_none(),
                "{variant}"
            );
        }
    }

    #[test]
    fn public_description_must_be_present_visible_and_whole() {
        let (context, scene) = fixture();
        let selected = action(&context);
        for variant in [
            "missing",
            "complex",
            "oversized",
            "hidden",
            "private_visibility",
            "summary_only",
            "wrong_scene_scope",
        ] {
            let mut context = context.clone();
            let mut scene = scene.clone();
            match variant {
                "missing" => context.entities[1].payload["description"] = Value::Null,
                "complex" => {
                    context.entities[1].payload["description"] = json!({"text":"not flat"})
                }
                "oversized" => {
                    context.entities[1].payload["description"] = json!("没有发生。".repeat(1500))
                }
                "hidden" => context.entities[1].status = "HIDDEN".into(),
                "private_visibility" => context.entities[1].payload["visibility"] = json!("SECRET"),
                "summary_only" => {
                    context.entities[1].payload = json!({});
                    context.entities[1].summary = Some("OLD_GENERATED_CLAIM".into());
                }
                "wrong_scene_scope" => scene.branch_id = 41,
                _ => unreachable!(),
            }
            assert!(
                prepare_local_inspection_turn(
                    &context,
                    Some(&selected),
                    &ActionEffectPlan::default(),
                    "夜",
                    &scene
                )
                .unwrap()
                .is_none(),
                "{variant}"
            );
        }
    }

    #[test]
    fn completion_requires_matching_action_record_and_real_patch() {
        let (context, scene) = fixture();
        let selected = action(&context);
        let result = prepare_local_inspection_turn(
            &context,
            Some(&selected),
            &ActionEffectPlan::default(),
            "夜",
            &scene,
        )
        .unwrap()
        .unwrap();
        let original = outcome(&context, &selected, &result);
        for variant in [
            "missing",
            "wrong_action",
            "wrong_target",
            "candidate_text",
            "wrong_patch",
        ] {
            let mut changed = original.clone();
            let evidence = changed
                .changes
                .iter_mut()
                .find(|change| change.kind == "OBJECTIVE_COMPLETED")
                .unwrap()
                .evidence
                .as_mut()
                .unwrap();
            match variant {
                "missing" => changed.changes.clear(),
                "wrong_action" => evidence["evidence"]["actionId"] = json!("other"),
                "wrong_target" => evidence["targetKey"] = json!("pier"),
                "candidate_text" => evidence["evidence"]["text"] = json!("未通过验收的模型猜测"),
                "wrong_patch" => {
                    changed.state_proposal["entities"][0]["payload"]["progression"]
                        ["completedObjectiveIds"] = json!(["arrive"])
                }
                _ => unreachable!(),
            }
            assert!(
                validate_local_inspection_completion(&result, &changed).is_err(),
                "{variant}"
            );
        }
    }
}
