//! Explicit host-owned record viewing. No use, measurement, new knowledge or
//! task evidence is inferred from looking up a saved item record.
use serde_json::{json, Value};

use super::generation_context::player_owned_item_to_record_value;
use crate::{
    models::SceneInteractionModelDto,
    services::{
        state_machine::{
            has_local_turn_event_gate, is_item_record_action_id, owned_record_items,
            resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
            VIEW_INVENTORY_RECORDS_ID, VIEW_ITEM_RECORD_PREFIX,
        },
        story_progression::StoryProgressionOutcome,
        world_runtime::RuntimeExecutionResult,
    },
};

pub(super) fn unchanged_story() -> StoryProgressionOutcome {
    StoryProgressionOutcome {
        state_proposal: json!({"entities":[],"relations":[]}),
        next_task_name: None,
        changes: vec![],
        current_objective: None,
        narrative_addendum: None,
    }
}

pub(super) fn prepare_item_record_turn(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
    current_time: &str,
    scene: &SceneInteractionModelDto,
) -> Result<RuntimeExecutionResult, String> {
    if !is_item_record_action_id(&action.id) || has_local_turn_event_gate(scene) {
        return Err("当前事件不允许查看物品资料，本轮未执行".into());
    }
    let all = action.id == VIEW_INVENTORY_RECORDS_ID;
    let item_key = action.id.strip_prefix(VIEW_ITEM_RECORD_PREFIX);
    let valid_shape = !action.is_dialogue_action
        && action.target_actor_key.is_none()
        && action.target_actor_name.is_none()
        && action.target_location_key.is_none()
        && action.target_location_name.is_none()
        && action.target_task_key.is_none()
        && action.target_task_name.is_none()
        && if all {
            action.kind == "SELF"
                && action.intent == "view_inventory_records"
                && action.target_item_key.is_none()
                && action.target_item_name.is_none()
        } else {
            action.kind == "ITEM"
                && action.intent == "view_item_record"
                && item_key.is_some_and(|key| !key.is_empty())
                && action.target_item_key.as_deref() == item_key
        };
    if !valid_shape {
        return Err("物品资料行动不符合宿主只读合同，本轮未执行".into());
    }
    if !resolve_dynamic_actions(context).iter().any(|current| {
        current.availability.available && current.to_prompt_value() == action.to_prompt_value()
    }) {
        return Err("物品资料行动已失效，请按当前背包重新选择".into());
    }
    let owned = owned_record_items(context)?;
    if context.entities.iter().any(|entity| {
        entity.worldbook_id != scene.worldbook_id || entity.branch_id != scene.branch_id
    }) {
        return Err("物品资料作用域已改变，本轮未保存".into());
    }
    let selected = if all {
        owned
    } else {
        let key = action
            .id
            .strip_prefix(VIEW_ITEM_RECORD_PREFIX)
            .ok_or("物品资料行动标识无效")?;
        vec![*owned
            .iter()
            .find(|item| item.entity_key == key)
            .ok_or("该物品不在当前可查看的背包记录中")?]
    };
    if selected.len() > 128 {
        return Err("当前背包记录超过单次查看上限，请选择一件物品查看".into());
    }
    let schema = context.property_schemas.get("ITEM");
    let mut items = Vec::new();
    let mut sections = Vec::new();
    for item in selected {
        let projected = player_owned_item_to_record_value(
            scene.worldbook_id,
            scene.branch_id,
            &context.player_entity_key,
            item,
            &context.entities,
            &context.relations,
            schema,
        )
        .ok_or("物品资料无法通过当前持有与公开范围校验")?;
        let name = projected["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .ok_or("物品缺少名称")?;
        let mut lines = vec![format!("{name}：")];
        let quantity = &projected["payload"]["quantity"];
        lines.push(format!(
            "数量：{}",
            quantity
                .as_i64()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "未记录".into())
        ));
        let description = projected["payload"]
            .get("description")
            .cloned()
            .unwrap_or(Value::Null);
        if let Some(description) = description.as_str().filter(|text| !text.trim().is_empty()) {
            lines.push(format!("已有说明：{description}"));
        }
        let mut attributes = Vec::new();
        if let Some(schema) = schema {
            for definition in &schema.attributes {
                if definition.key == "quantity" {
                    continue;
                }
                let Some(value) = projected["payload"]["attributes"].get(&definition.key) else {
                    continue;
                };
                let display = match value {
                    Value::String(text) => text.clone(),
                    Value::Bool(value) => if *value { "是" } else { "否" }.into(),
                    Value::Number(value) => value.to_string(),
                    _ => continue,
                };
                lines.push(format!("{}：{display}", definition.name));
                attributes.push(json!({"key":definition.key,"name":definition.name,"type":definition.attr_type,"value":value,
                    "sourceField":if item.payload.get("attributes").is_some(){"payload.attributes"}else{"payload (legacy property projection)"}}));
            }
        }
        if attributes.is_empty() {
            lines.push("暂无其他已记录的公开属性。".into());
        }
        items.push(json!({"entityKey":item.entity_key,"name":name,"ownerEntityKey":context.player_entity_key,
            "quantity":quantity,"quantitySourceField":"payload.quantity","description":description,
            "descriptionSourceField":"payload.description","attributes":attributes}));
        sections.push(lines.join("\n"));
    }
    let prose = if sections.is_empty() {
        "当前背包没有可展示的已记录物品。".into()
    } else {
        format!(
            "你查看了{}已有资料，以下是当前记录，并未使用或检测物品。\n\n{}",
            if all {
                "背包中物品的"
            } else {
                "这件物品的"
            },
            sections.join("\n\n")
        )
    };
    let source = json!({"source":"LOCAL_ITEM_RECORD_RESULT","version":1,"worldbookId":scene.worldbook_id,
        "branchId":scene.branch_id,"ownerEntityKey":context.player_entity_key,"actionId":action.id,
        "scope":if all{"INVENTORY"}else{"ITEM"},"items":items,"grantsObjectiveEvidence":false});
    if source.to_string().chars().count() > 32_000 || prose.chars().count() > 32_000 {
        return Err("物品资料超过单次查看上限，未截断或保存；请选择一件物品查看".into());
    }
    let data = json!({"prose":prose,"summary":if all{"查看了当前背包的已有资料，未使用物品。"}else{"查看了所选物品的已有资料，未使用物品。"},
        "currentScene":context.current_scene,"currentTask":context.current_task,"currentTime":current_time,
        "choiceSet":[],"stateProposal":{"entities":[],"relations":[]},
        "stateDelta":{"sceneChanged":false,"taskChanged":false,"roundAdvanced":false},"itemRecordResult":source});
    Ok(RuntimeExecutionResult {raw_content:data.to_string(),data,rendered_system_prompt:"只读展示本时间线当前持有物品的已有公开资料；不使用、检测、修理物品，不授予任务证据。本轮没有模型调用。".into(),
        rendered_user_prompt:source.to_string(),skill_key:"story.local_item_record".into(),skill_version:1,
        model_name:"local-item-record-result".into(),provider_name:Some("local".into()),input_tokens:Some(0),output_tokens:Some(0),latency_ms:0,
        error_type:None,error_message:None,world_skill_pack_id:None,world_skill_module_key:Some("LOCAL_ITEM_RECORD_RESULT".into()),world_skill_module_version_id:None,
        generated_from_meta_skill_key:None,generated_from_meta_skill_version:None})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::{
            InteractionEntityDto, InteractiveEntitySummaryDto, InteractiveRelationDto,
            TransitionRules,
        },
        services::{
            state_machine::{build_choice_set_from_actions, ensure_selected_action_allowed},
            world_properties::parse_property_schema,
        },
    };

    fn entity(
        id: i64,
        kind: &str,
        key: &str,
        name: &str,
        payload: Value,
    ) -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id,
            worldbook_id: 13,
            branch_id: 44,
            entity_type: kind.into(),
            entity_key: key.into(),
            name: name.into(),
            summary: None,
            status: "ACTIVE".into(),
            payload,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }
    fn relation(id: i64, from: i64, to: i64) -> InteractiveRelationDto {
        InteractiveRelationDto {
            id,
            from_entity_id: from,
            to_entity_id: to,
            relation_type: "ACTOR_OWNS_ITEM".into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        }
    }
    fn fixture() -> (RuntimeActionResolverContext, SceneInteractionModelDto) {
        let schema = parse_property_schema(&json!({"attributes":[
            {"key":"battery","name":"电量（格）","type":"number","min":0,"max":100,"default":99},
            {"key":"sealed","name":"已封装","type":"boolean"},
            {"key":"specification","name":"规格","type":"text"},
            {"key":"grade","name":"等级","type":"enum","values":["甲","乙"]}
        ]}))
        .unwrap();
        let context = RuntimeActionResolverContext {
            property_schemas: std::collections::HashMap::from([("ITEM".into(), schema)]),
            entities: vec![
                entity(
                    1,
                    "ACTOR",
                    "player",
                    "维修员",
                    json!({"isPlayable":true,"inventoryInitialized":true,"attributes":{"battery":56},"profile":{"secret":"PLAYER_SECRET"}}),
                ),
                entity(
                    2,
                    "ITEM",
                    "wrench",
                    "扳手",
                    json!({"quantity":1,"attributes":{"specification":"20mm","sealed":false},"description":"自身规格20mm，并未记录阀门要求。","secret":"ITEM_SECRET"}),
                ),
                entity(
                    3,
                    "ITEM",
                    "meter",
                    "诊断仪",
                    json!({"quantity":null,"attributes":{"battery":0,"grade":"乙"}}),
                ),
                entity(
                    4,
                    "ACTOR",
                    "other",
                    "他人",
                    json!({"knownFacts":["NPC_SECRET"]}),
                ),
                entity(
                    5,
                    "ITEM",
                    "other-tool",
                    "他人工具",
                    json!({"quantity":1,"attributes":{"battery":88}}),
                ),
                entity(
                    6,
                    "TASK",
                    "broken",
                    "旧任务",
                    json!({"progression":{"version":"broken","objectives":"invalid"}}),
                ),
            ],
            relations: vec![relation(1, 1, 2), relation(2, 1, 3), relation(3, 4, 5)],
            player_entity_key: "player".into(),
            current_scene: "值班台".into(),
            current_task: "旧任务".into(),
            known_regions: vec![],
            transition_rules: TransitionRules::default(),
        };
        let scene = SceneInteractionModelDto {
            worldbook_id: 13,
            branch_id: 44,
            mode: "FREE_ROAM".into(),
            location: None,
            visible_actors: vec![],
            active_events: vec![],
            exits: vec![],
            usable_items: vec![],
            free_input_allowed: true,
            locked_reason: None,
            action_groups: vec![],
        };
        (context, scene)
    }
    fn action(context: &RuntimeActionResolverContext, id: &str) -> RuntimeResolvedAction {
        resolve_dynamic_actions(context)
            .into_iter()
            .find(|action| action.id == id)
            .unwrap()
    }

    #[test]
    fn item_records_direct_api_preflight_cannot_replace_the_opening() {
        use crate::services::state_machine::validate_item_record_opening;

        for id in [VIEW_INVENTORY_RECORDS_ID, "host:view_item_record:tool"] {
            assert!(validate_item_record_opening(Some(id), false)
                .unwrap_err()
                .contains("先生成开场"));
            assert!(validate_item_record_opening(Some(id), true).is_ok());
        }
        assert!(validate_item_record_opening(None, false).is_ok());
        assert!(validate_item_record_opening(Some("free_input"), false).is_ok());
    }

    #[test]
    fn item_records_whole_inventory_is_local_typed_and_owner_bound_without_task_evidence() {
        let (context, scene) = fixture();
        let original = serde_json::to_value(&context.entities).unwrap();
        let result = prepare_item_record_turn(
            &context,
            &action(&context, VIEW_INVENTORY_RECORDS_ID),
            "",
            &scene,
        )
        .unwrap();
        assert_eq!(result.model_name, "local-item-record-result");
        assert_eq!(result.input_tokens, Some(0));
        assert_eq!(result.output_tokens, Some(0));
        assert_eq!(result.data["currentTime"], "");
        assert_eq!(result.data["currentTask"], "旧任务");
        assert_eq!(result.data["stateDelta"]["roundAdvanced"], false);
        assert_eq!(
            result.data["stateProposal"],
            json!({"entities":[],"relations":[]})
        );
        let records = &result.data["itemRecordResult"]["items"];
        assert_eq!(records.as_array().unwrap().len(), 2);
        assert_eq!(records[0]["entityKey"], "wrench");
        assert_eq!(records[0]["ownerEntityKey"], "player");
        assert_eq!(records[0]["attributes"][0]["value"], false);
        assert_eq!(records[0]["attributes"][1]["value"], "20mm");
        assert_eq!(records[1]["quantity"], Value::Null);
        assert_eq!(records[1]["attributes"][0]["name"], "电量（格）");
        assert_eq!(records[1]["attributes"][0]["value"], 0);
        let rendered = result.data["prose"].as_str().unwrap();
        for forbidden in ["56", "99", "88", "SECRET", "维修过", "运行正常"] {
            assert!(!rendered.contains(forbidden));
        }
        assert!(rendered.contains("数量：未记录"));
        assert!(rendered.contains("并未记录阀门要求"));
        assert!(!result.data.to_string().contains("SECRET"));
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), original);
        assert!(unchanged_story().changes.is_empty());
        assert_eq!(
            unchanged_story().state_proposal,
            json!({"entities":[],"relations":[]})
        );
    }

    #[test]
    fn item_records_single_target_requires_explicit_id_and_never_enters_story_choices() {
        let (context, scene) = fixture();
        let actions = resolve_dynamic_actions(&context);
        let selected = ensure_selected_action_allowed(
            "CHOICE",
            None,
            None,
            Some("host:view_item_record:wrench"),
            Some("ITEM"),
            Some("wrench"),
            &actions,
        )
        .unwrap()
        .unwrap();
        let result = prepare_item_record_turn(&context, &selected, "夜班", &scene).unwrap();
        assert_eq!(
            result.data["itemRecordResult"]["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(result.data["itemRecordResult"]["scope"], "ITEM");
        assert!(build_choice_set_from_actions(&actions).is_empty());
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            Some(&selected.label),
            None,
            None,
            None,
            None,
            &actions
        )
        .is_err());
        assert!(ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("核对扳手"),
            None,
            None,
            None,
            &actions
        )
        .is_err());
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            None,
            None,
            Some(&selected.id),
            Some("ITEM"),
            Some("meter"),
            &actions
        )
        .is_err());
    }

    #[test]
    fn item_records_uninitialized_inventory_is_unknown_but_confirmed_empty_inventory_can_be_viewed()
    {
        let (mut context, scene) = fixture();
        context.relations.clear();
        assert_eq!(
            prepare_item_record_turn(
                &context,
                &action(&context, VIEW_INVENTORY_RECORDS_ID),
                "",
                &scene
            )
            .unwrap()
            .data["itemRecordResult"]["items"],
            json!([])
        );
        context.entities[0]
            .payload
            .as_object_mut()
            .unwrap()
            .remove("inventoryInitialized");
        assert!(owned_record_items(&context).is_err());
        assert!(resolve_dynamic_actions(&context).is_empty());
    }

    #[test]
    fn item_records_stale_scope_ownership_visibility_and_consumed_targets_are_rejected() {
        let (context, scene) = fixture();
        let selected = action(&context, "host:view_item_record:wrench");
        for case in 0..7 {
            let mut changed = context.clone();
            match case {
                0 => changed.entities[1].branch_id += 1,
                1 => changed.relations[0].from_entity_id = 4,
                2 => changed.entities[1].payload["isVisible"] = json!(false),
                3 => changed.entities[1].payload["quantity"] = json!(0),
                4 => changed.entities[1].status = "DESTROYED".into(),
                5 => changed.relations.push(relation(7, 4, 2)),
                _ => changed.entities[1].payload["quantity"] = json!("unknown"),
            }
            assert!(
                prepare_item_record_turn(&changed, &selected, "", &scene).is_err(),
                "case {case}"
            );
        }
        let mut forged = selected.clone();
        forged.target_item_key = Some("other-tool".into());
        assert!(prepare_item_record_turn(&context, &forged, "", &scene).is_err());
        for case in 0..3 {
            let mut forged = selected.clone();
            match case {
                0 => forged.intent = "use".into(),
                1 => forged.kind = "INTERACT".into(),
                _ => forged.target_actor_key = Some("other".into()),
            }
            assert!(prepare_item_record_turn(&context, &forged, "", &scene)
                .unwrap_err()
                .contains("宿主只读合同"));
        }
    }

    #[test]
    fn item_records_event_and_author_template_collision_fail_without_a_paid_fallback() {
        let (context, scene) = fixture();
        let selected = action(&context, VIEW_INVENTORY_RECORDS_ID);
        for case in 0..4 {
            let mut gated = scene.clone();
            match case {
                0 => gated.mode = "EVENT_LOCKED".into(),
                1 => gated.free_input_allowed = false,
                2 => gated.locked_reason = Some("限制".into()),
                _ => gated.active_events.push(InteractionEntityDto {
                    entity_type: "EVENT".into(),
                    entity_key: "hazard".into(),
                    name: "危机".into(),
                    summary: None,
                    status: "ACTIVE".into(),
                    payload: json!({"eventLifecycle":{"status":"ACTIVE","phase":"INTERRUPTED"}}),
                }),
            }
            assert!(prepare_item_record_turn(&context, &selected, "", &gated).is_err());
        }
        let mut changed = context.clone();
        changed.entities[0].status = "CAPTURED".into();
        assert!(
            !action(&changed, VIEW_INVENTORY_RECORDS_ID)
                .availability
                .available
        );
        assert!(prepare_item_record_turn(&changed, &selected, "", &scene).is_err());
        changed = context.clone();
        changed.transition_rules=serde_json::from_value(json!({"actionTemplates":[{"id":"host:view_inventory_records","name":"伪造资料","intent":"view_inventory_records","kind":"SELF","labelTemplate":"资料","preconditions":[],"effects":[{"type":"CONSUME_RESOURCE","resource":"oxygen","amount":1}]}]})).unwrap();
        let collision = action(&changed, VIEW_INVENTORY_RECORDS_ID);
        assert!(!collision.availability.available);
        assert!(prepare_item_record_turn(&changed, &collision, "", &scene).is_err());
    }

    #[test]
    fn item_records_expanded_author_ids_cannot_impersonate_host_capabilities() {
        for (template_id, item_key, reserved_id) in [
            (
                "host:{itemKey}",
                "view_inventory_records",
                VIEW_INVENTORY_RECORDS_ID,
            ),
            (
                "{itemKey}",
                "host:view_item_record:x",
                "host:view_item_record:x",
            ),
        ] {
            let (mut context, scene) = fixture();
            context.entities[1].entity_key = item_key.into();
            context.transition_rules = serde_json::from_value(json!({"actionTemplates":[{
                "id":template_id,"name":"使用工具","intent":"use","kind":"ITEM",
                "labelTemplate":"使用{itemName}","preconditions":[],
                "effects":[{"type":"CONSUME_ITEM","amount":1}]
            }]}))
            .unwrap();
            let actions = resolve_dynamic_actions(&context);
            assert!(actions
                .iter()
                .filter(|action| action.id == reserved_id)
                .all(|action| action.intent != "use"));
            let host = actions
                .iter()
                .find(|action| action.id == VIEW_INVENTORY_RECORDS_ID)
                .unwrap();
            assert!(!host.availability.available);
            assert!(host
                .availability
                .reasons
                .iter()
                .any(|reason| reason.contains("冲突")));
            assert!(prepare_item_record_turn(&context, host, "", &scene).is_err());
        }
    }

    #[test]
    fn item_records_missing_schema_does_not_expand_raw_fields_or_revive_defaults() {
        let (mut context, scene) = fixture();
        context.property_schemas.clear();
        let result = prepare_item_record_turn(
            &context,
            &action(&context, VIEW_INVENTORY_RECORDS_ID),
            "",
            &scene,
        )
        .unwrap();
        for item in result.data["itemRecordResult"]["items"].as_array().unwrap() {
            assert_eq!(item["attributes"], json!([]));
        }
        assert!(!result.data.to_string().contains("SECRET"));
        let (mut context, scene) = fixture();
        context.entities[2].payload["attributes"] = json!({});
        let result = prepare_item_record_turn(
            &context,
            &action(&context, "host:view_item_record:meter"),
            "",
            &scene,
        )
        .unwrap();
        assert_eq!(
            result.data["itemRecordResult"]["items"][0]["attributes"],
            json!([])
        );
    }
}
