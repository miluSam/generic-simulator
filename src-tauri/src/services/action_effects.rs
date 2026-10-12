//! Pure, ordered settlement of explicitly authored action costs and recovery.
//! The caller commits the trusted patch with the narrative node under its graph
//! baseline / branch CAS. This module neither calls a model nor writes a DB.
use std::collections::HashMap;

use serde::Serialize;
use serde_json::{json, Number, Value};

use super::{
    state_machine::{RuntimeActionResolverContext, RuntimeResolvedAction},
    world_properties::{
        project_current_attributes, read_property_value, resolve_property_definition,
        validate_attributes_patch,
    },
};
use crate::models::{
    ActionEffectType, ActionTemplate, ActionTemplateKind, InteractiveEntitySummaryDto,
    PayloadAttributeType, PayloadSchema,
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionEffectChange {
    pub kind: String,
    pub entity_key: String,
    pub label: String,
    pub before: Value,
    pub after: Value,
    pub source: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionEffectPlan {
    pub state_proposal: Value,
    pub changes: Vec<ActionEffectChange>,
    /// Safe prompt facts only; never includes complete ACTOR / ITEM payloads.
    pub prompt_facts: Value,
}

impl Default for ActionEffectPlan {
    fn default() -> Self {
        Self {
            state_proposal: json!({"entities":[],"relations":[],"transitions":[]}),
            changes: Vec::new(),
            prompt_facts: json!([]),
        }
    }
}

/// Used by the resolver as a preflight and by selected-action preparation.
/// It intentionally does not call `resolve_dynamic_actions` (no recursion).
/// The target and player must be from one world / branch. Ownership is checked
/// by `prepare_action_effects`, because relations are not part of this API.
pub(crate) fn evaluate_template_effects(
    template: &ActionTemplate,
    player: Option<&InteractiveEntitySummaryDto>,
    target: Option<&InteractiveEntitySummaryDto>,
    schema_map: &HashMap<String, PayloadSchema>,
) -> Result<ActionEffectPlan, String> {
    if template.effects.is_empty() {
        return Ok(ActionEffectPlan::default());
    }
    let player = player
        .filter(|entity| entity.entity_type == "ACTOR")
        .ok_or("行动效果缺少有效的主控角色")?;
    if !player.payload.is_object() {
        return Err("人物运行数据无效，本轮未结算".into());
    }
    if target.is_some_and(|target| {
        target.worldbook_id != player.worldbook_id || target.branch_id != player.branch_id
    }) {
        return Err("行动效果目标不属于当前世界与时间线".into());
    }
    if template.kind == ActionTemplateKind::Item {
        if let Some(target) = target {
            if target.entity_type != "ITEM"
                || !matches!(target.status.as_str(), "AVAILABLE" | "EQUIPPED" | "ACTIVE")
                || !target
                    .payload
                    .get("quantity")
                    .and_then(Value::as_i64)
                    .is_some_and(|quantity| quantity > 0)
            {
                return Err("目标物品当前无法使用或缺少有效数量".into());
            }
        }
    }
    let mut player_payload = player.payload.clone();
    let mut item = target.cloned();
    let mut player_changed = false;
    let mut item_changed = false;
    let mut has_restore = false;
    let mut restored = false;
    let mut changes = Vec::new();
    for (effect_index, effect) in template.effects.iter().enumerate() {
        let amount = effect
            .amount
            .filter(|amount| *amount > 0)
            .ok_or("行动效果的 amount 必须是正整数")?;
        match effect.effect_type {
            ActionEffectType::ConsumeResource | ActionEffectType::RestoreResource => {
                let schema = schema_map
                    .get("ACTOR")
                    .ok_or("当前世界未定义人物属性，无法结算资源")?;
                let resource = effect
                    .resource
                    .as_deref()
                    .filter(|key| !key.trim().is_empty())
                    .ok_or("资源效果必须指定已定义的属性")?;
                let definition = resolve_property_definition(schema, resource)
                    .filter(|definition| definition.attr_type == PayloadAttributeType::Number)
                    .ok_or_else(|| format!("资源属性未定义、名称有歧义或不是数值：{resource}"))?;
                if let Some(canonical) = player_payload.get("attributes") {
                    validate_attributes_patch(schema, canonical)?;
                }
                let before = read_property_value(schema, &player_payload, &definition.key)
                    .ok_or_else(|| {
                        format!("{} 尚无有效当前值，不能用默认值结算", definition.name)
                    })?;
                let restore = effect.effect_type == ActionEffectType::RestoreResource;
                has_restore |= restore;
                let after = apply_numeric_amount(&before, amount, restore, definition.max)
                    .map_err(|error| format!("{}：{error}", definition.name))?;
                validate_attributes_patch(
                    schema,
                    &json!({(definition.key.clone()):after.clone()}),
                )?;
                if before == after {
                    // A capped restore may be a no-op in a multi-property heal.
                    // If every restore is a no-op, reject the complete plan.
                    continue;
                }
                restored |= restore;
                let mut attributes = project_current_attributes(schema, &player_payload);
                attributes[&definition.key] = after.clone();
                player_payload["attributes"] = attributes;
                player_changed = true;
                changes.push(ActionEffectChange {
                    kind: if restore {
                        "RESOURCE_RESTORED"
                    } else {
                        "RESOURCE_CONSUMED"
                    }
                    .into(),
                    entity_key: player.entity_key.clone(),
                    label: format!("{}：{} → {}", definition.name, before, after),
                    before,
                    after,
                    source: json!({"source":"LOCAL_ACTION_EFFECT","templateId":template.id,
                        "effectIndex":effect_index,"effectType":effect.effect_type,
                        "entityType":"ACTOR","propertyKey":definition.key}),
                });
            }
            ActionEffectType::ConsumeItem => {
                if template.kind != ActionTemplateKind::Item {
                    return Err("消耗物品只能用于已选定物品的 ITEM 动作".into());
                }
                if effect
                    .resource
                    .as_deref()
                    .is_some_and(|key| !key.trim().is_empty())
                {
                    return Err("消耗物品按选定物品数量结算，不接受 resource 重定向".into());
                }
                let item = item
                    .as_mut()
                    .filter(|item| item.entity_type == "ITEM")
                    .ok_or("消耗物品缺少明确物品目标")?;
                if !matches!(item.status.as_str(), "AVAILABLE" | "EQUIPPED" | "ACTIVE") {
                    return Err(format!("{} 当前无法使用", item.name));
                }
                let before = item
                    .payload
                    .get("quantity")
                    .and_then(Value::as_i64)
                    .filter(|quantity| *quantity > 0)
                    .ok_or("物品缺少有效当前数量")?;
                let after = before
                    .checked_sub(amount)
                    .filter(|quantity| *quantity >= 0)
                    .ok_or_else(|| format!("{} 数量不足", item.name))?;
                item.payload["quantity"] = json!(after);
                if after == 0 {
                    item.status = "CONSUMED".into();
                }
                item_changed = true;
                changes.push(ActionEffectChange {
                    kind: "ITEM_CONSUMED".into(),
                    entity_key: item.entity_key.clone(),
                    label: format!("{}：{before} → {after} 件", item.name),
                    before: json!(before),
                    after: json!(after),
                    source: json!({"source":"LOCAL_ACTION_EFFECT","templateId":template.id,
                        "effectIndex":effect_index,"effectType":effect.effect_type,
                        "entityType":"ITEM","propertyKey":"quantity"}),
                });
            }
        }
    }
    if has_restore && !restored {
        return Err("需要恢复的属性已达上限，本轮未消耗资源或物品".into());
    }
    let mut entities = Vec::new();
    if player_changed {
        entities.push(entity_patch(
            player,
            &player.status,
            json!({"attributes":player_payload["attributes"]}),
        ));
    }
    if item_changed {
        let item = item.as_ref().expect("changed item");
        entities.push(entity_patch(
            item,
            &item.status,
            json!({"quantity":item.payload["quantity"]}),
        ));
    }
    let prompt_facts =
        json!({"source":"LOCAL_ACTION_EFFECT","templateId":template.id,"changes":changes});
    Ok(ActionEffectPlan {
        state_proposal: json!({"entities":entities,"relations":[],"transitions":[]}),
        changes,
        prompt_facts,
    })
}

fn entity_patch(entity: &InteractiveEntitySummaryDto, status: &str, payload: Value) -> Value {
    json!({"entityType":entity.entity_type,"entityKey":entity.entity_key,
        "name":entity.name,"summary":entity.summary,"status":status,"payload":payload})
}

fn apply_numeric_amount(
    before: &Value,
    amount: i64,
    restore: bool,
    max: Option<f64>,
) -> Result<Value, String> {
    if restore && max.is_some_and(|max| before.as_f64().is_some_and(|value| value >= max)) {
        return Ok(before.clone());
    }
    let integer = before
        .as_i64()
        .map(i128::from)
        .or_else(|| before.as_u64().map(i128::from));
    if let Some(integer) = integer {
        if !restore && integer < i128::from(amount) {
            return Err("当前资源不足".into());
        }
        let after = if restore {
            integer + i128::from(amount)
        } else {
            integer - i128::from(amount)
        };
        if restore && max.is_some_and(|max| after as f64 > max) {
            return Number::from_f64(max.unwrap())
                .map(Value::Number)
                .ok_or("恢复上限不是有限数值".into());
        }
        return i64::try_from(after)
            .map(|value| json!(value))
            .or_else(|_| u64::try_from(after).map(|value| json!(value)))
            .map_err(|_| "资源数值超出可表示范围".into());
    }
    let number = before
        .as_f64()
        .filter(|number| number.is_finite())
        .ok_or("当前资源值无效")?;
    if !restore && number < amount as f64 {
        return Err("当前资源不足".into());
    }
    let computed = if restore {
        number + amount as f64
    } else {
        number - amount as f64
    };
    if !computed.is_finite() {
        return Err("资源数值超出可表示范围".into());
    }
    let after = if restore {
        max.map_or(computed, |max| computed.min(max))
    } else {
        computed
    };
    if after == number && !(restore && max.is_some_and(|max| number >= max)) {
        return Err("当前数值精度不足以结算此效果".into());
    }
    Number::from_f64(after)
        .map(Value::Number)
        .ok_or("资源数值无效".into())
}

/// Match the selected runtime action back to one authored template. The caller
/// still re-resolves preconditions at commit; a client-provided action is never
/// sufficient authority to apply this plan.
pub(crate) fn prepare_action_effects(
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> Result<ActionEffectPlan, String> {
    let Some(action) = selected_action else {
        return Ok(ActionEffectPlan::default());
    };
    if action.kind == "NARRATIVE_CHOICE" {
        return Ok(ActionEffectPlan::default());
    }
    let target_fields = [
        ("ACTOR", action.target_actor_key.as_deref()),
        ("ITEM", action.target_item_key.as_deref()),
        ("LOCATION", action.target_location_key.as_deref()),
        ("TASK", action.target_task_key.as_deref()),
    ]
    .into_iter()
    .filter_map(|(kind, key)| key.map(|key| (kind, key)))
    .collect::<Vec<_>>();
    if target_fields.len() > 1 {
        return Err("行动效果存在多个不同目标".into());
    }
    let target_key = target_fields.first().map(|(_, key)| *key).unwrap_or("");
    let templates = context
        .transition_rules
        .action_templates
        .iter()
        .filter(|template| {
            kind_name(&template.kind) == action.kind
                && template
                    .id
                    .replace("{targetKey}", target_key)
                    .replace("{itemKey}", target_key)
                    == action.id
        })
        .collect::<Vec<_>>();
    if templates.len() != 1 {
        return Err("行动效果无法对应唯一当前动作模板".into());
    }
    let template = templates[0];
    if template.effects.is_empty() {
        return Ok(ActionEffectPlan::default());
    }
    if !action.availability.available
        || template.intent != action.intent
        || template.is_dialogue_action != action.is_dialogue_action
    {
        return Err("此行动当前不可用或与动作定义不一致".into());
    }
    let expected_target = match template.kind {
        ActionTemplateKind::ActionSelf => None,
        ActionTemplateKind::Item => Some("ITEM"),
        ActionTemplateKind::Location => Some("LOCATION"),
        ActionTemplateKind::Interact => {
            Some(template.target_entity_type.as_deref().unwrap_or("ACTOR"))
        }
    };
    if expected_target != target_fields.first().map(|(kind, _)| *kind) {
        return Err("行动效果目标类型与模板不一致".into());
    }
    let players = context
        .entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "ACTOR" && entity.entity_key == context.player_entity_key
        })
        .collect::<Vec<_>>();
    if players.len() != 1 {
        return Err("行动效果缺少唯一主控角色".into());
    }
    let player = players[0];
    let target = if let Some((entity_type, key)) = target_fields.first() {
        let targets = context
            .entities
            .iter()
            .filter(|entity| {
                entity.entity_type == *entity_type
                    && entity.entity_key == *key
                    && entity.worldbook_id == player.worldbook_id
                    && entity.branch_id == player.branch_id
            })
            .collect::<Vec<_>>();
        if targets.len() != 1 {
            return Err("行动效果目标不存在或不属于当前时间线".into());
        }
        Some(targets[0])
    } else {
        None
    };
    if let Some(item) = target.filter(|target| target.entity_type == "ITEM") {
        let owners = context
            .relations
            .iter()
            .filter(|relation| {
                relation.relation_type == "ACTOR_OWNS_ITEM"
                    && relation.status == "ACTIVE"
                    && relation.to_entity_id == item.id
            })
            .collect::<Vec<_>>();
        if owners.len() != 1 || owners[0].from_entity_id != player.id {
            return Err("只能使用当前角色实际持有的物品".into());
        }
        if !matches!(item.status.as_str(), "AVAILABLE" | "EQUIPPED" | "ACTIVE") {
            return Err(format!("{} 当前无法使用", item.name));
        }
    }
    evaluate_template_effects(template, Some(player), target, &context.property_schemas)
}

fn kind_name(kind: &ActionTemplateKind) -> &'static str {
    match kind {
        ActionTemplateKind::ActionSelf => "SELF",
        ActionTemplateKind::Interact => "INTERACT",
        ActionTemplateKind::Location => "LOCATION",
        ActionTemplateKind::Item => "ITEM",
    }
}

/// Preflight only: carry the same settled costs into the next simulated step.
/// Apply the complete trusted plan to a private copy before replacing entities,
/// so a rejected step cannot leave even the simulated context half-updated.
pub(crate) fn simulate_action_effects(
    context: &mut RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
) -> Result<(), String> {
    let plan = prepare_action_effects(context, Some(action))?;
    let mut entities = context.entities.clone();
    for patch in plan.state_proposal["entities"]
        .as_array()
        .ok_or("行动预检缺少实体结算计划")?
    {
        let entity = entities
            .iter_mut()
            .find(|entity| {
                patch["entityType"] == entity.entity_type && patch["entityKey"] == entity.entity_key
            })
            .ok_or("行动预检结算对象不在当前世界与时间线")?;
        if let Some(status) = patch["status"].as_str() {
            entity.status = status.into();
        }
        if let Some(attributes) = patch["payload"]
            .get("attributes")
            .and_then(Value::as_object)
        {
            if !entity.payload["attributes"].is_object() {
                entity.payload["attributes"] = json!({});
            }
            for (key, value) in attributes {
                entity.payload["attributes"][key] = value.clone();
            }
        }
        if let Some(quantity) = patch["payload"].get("quantity") {
            entity.payload["quantity"] = quantity.clone();
        }
    }
    context.entities = entities;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        models::{ActionEffect, InteractiveRelationDto, TransitionRules},
        services::{
            state_machine::RuntimeActionAvailability, world_properties::parse_property_schema,
        },
    };

    fn actor(value: Value) -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id: 1,
            worldbook_id: 1,
            branch_id: 2,
            entity_type: "ACTOR".into(),
            entity_key: "player".into(),
            name: "旅人".into(),
            summary: None,
            status: "FREE".into(),
            payload: json!({"attributes":{"energy":value},"profile":{"secret":"PRIVATE"},"npcState":{"anger":80}}),
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }
    fn item(quantity: i64) -> InteractiveEntitySummaryDto {
        let mut item = actor(json!(10));
        item.id = 3;
        item.entity_type = "ITEM".into();
        item.entity_key = "medicine".into();
        item.name = "回气散".into();
        item.status = "AVAILABLE".into();
        item.payload =
            json!({"quantity":quantity,"attributes":{"quality":"普通"},"secret":"PRIVATE_ITEM"});
        item
    }
    fn schemas() -> HashMap<String, PayloadSchema> {
        HashMap::from([(
            "ACTOR".into(),
            parse_property_schema(&json!({"attributes":[
                {"key":"energy","name":"灵力","type":"number","min":0,"max":100,"default":100}
            ]}))
            .unwrap(),
        )])
    }
    fn effect(effect_type: ActionEffectType, resource: Option<&str>, amount: i64) -> ActionEffect {
        ActionEffect {
            effect_type,
            resource: resource.map(str::to_string),
            amount: Some(amount),
        }
    }
    fn template(effects: Vec<ActionEffect>) -> ActionTemplate {
        ActionTemplate {
            id: "use-{itemKey}".into(),
            name: "服用".into(),
            intent: "use".into(),
            kind: ActionTemplateKind::Item,
            preconditions: vec![],
            label_template: "服用{itemName}".into(),
            difficulty: "低".into(),
            effects,
            is_dialogue_action: false,
            target_entity_type: Some("ITEM".into()),
        }
    }
    fn context(template: ActionTemplate) -> (RuntimeActionResolverContext, RuntimeResolvedAction) {
        let action = RuntimeResolvedAction {
            id: "use-medicine".into(),
            label: "服用回气散".into(),
            intent: "use".into(),
            difficulty: "低".into(),
            kind: "ITEM".into(),
            target_item_key: Some("medicine".into()),
            target_item_name: Some("回气散".into()),
            target_actor_key: None,
            target_actor_name: None,
            target_location_key: None,
            target_location_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: false,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        };
        (
            RuntimeActionResolverContext {
                entities: vec![actor(json!(30)), item(2)],
                relations: vec![InteractiveRelationDto {
                    id: 1,
                    from_entity_id: 1,
                    to_entity_id: 3,
                    relation_type: "ACTOR_OWNS_ITEM".into(),
                    status: "ACTIVE".into(),
                    payload: json!({}),
                    updated_at: None,
                }],
                player_entity_key: "player".into(),
                current_scene: "药铺".into(),
                current_task: "寻药".into(),
                known_regions: vec![],
                transition_rules: TransitionRules {
                    action_templates: vec![template],
                },
                property_schemas: schemas(),
            },
            action,
        )
    }

    #[test]
    fn ordered_costs_accumulate_and_cannot_overdraw_or_cross_declared_minimum() {
        let costs = template(vec![
            effect(ActionEffectType::ConsumeResource, Some("灵力"), 20),
            effect(ActionEffectType::ConsumeResource, Some("energy"), 15),
        ]);
        let original = actor(json!(40));
        let plan = evaluate_template_effects(&costs, Some(&original), None, &schemas()).unwrap();
        assert_eq!(plan.changes[0].before, 40);
        assert_eq!(plan.changes[0].after, 20);
        assert_eq!(plan.changes[1].before, 20);
        assert_eq!(plan.changes[1].after, 5);
        assert_eq!(
            plan.state_proposal["entities"][0]["payload"],
            json!({"attributes":{"energy":5}})
        );
        assert_eq!(original.payload["attributes"]["energy"], 40);
        assert!(!plan.prompt_facts.to_string().contains("PRIVATE"));
        assert!(
            evaluate_template_effects(&costs, Some(&actor(json!(30))), None, &schemas()).is_err()
        );
        let mut bounded = schemas();
        bounded.get_mut("ACTOR").unwrap().attributes[0].min = Some(10.0);
        assert!(evaluate_template_effects(&costs, Some(&original), None, &bounded).is_err());
    }

    #[test]
    fn capped_restore_and_item_consumption_have_one_quantity_and_no_private_patch() {
        let use_item = template(vec![
            effect(ActionEffectType::ConsumeItem, None, 1),
            effect(ActionEffectType::RestoreResource, Some("energy"), 20),
        ]);
        let player = actor(json!(95));
        let medicine = item(1);
        let plan = evaluate_template_effects(&use_item, Some(&player), Some(&medicine), &schemas())
            .unwrap();
        assert_eq!(plan.changes[0].after, 0);
        assert_eq!(plan.changes[1].after.as_f64(), Some(100.0));
        let patch = &plan.state_proposal["entities"][1];
        assert_eq!(patch["status"], "CONSUMED");
        assert_eq!(patch["payload"], json!({"quantity":0}));
        assert!(!plan.state_proposal.to_string().contains("PRIVATE"));
        assert!(evaluate_template_effects(
            &use_item,
            Some(&actor(json!(100))),
            Some(&medicine),
            &schemas()
        )
        .is_err());
        assert_eq!(medicine.payload["quantity"], 1);
        assert_eq!(medicine.status, "AVAILABLE");
    }

    #[test]
    fn effects_require_explicit_valid_current_values_and_each_world_definition() {
        let costs = template(vec![effect(
            ActionEffectType::ConsumeResource,
            Some("灵力"),
            5,
        )]);
        let mut missing = actor(json!(10));
        missing.payload["attributes"] = json!({});
        assert!(evaluate_template_effects(&costs, Some(&missing), None, &schemas()).is_err());
        for value in [json!("10"), json!({"amount":10}), json!(101)] {
            assert!(
                evaluate_template_effects(&costs, Some(&actor(value)), None, &schemas()).is_err()
            );
        }
        let other = HashMap::from([(
            "ACTOR".into(),
            parse_property_schema(&json!({"attributes":[
                {"key":"cash","name":"金钱","type":"number","min":0}
            ]}))
            .unwrap(),
        )]);
        assert!(evaluate_template_effects(&costs, Some(&actor(json!(10))), None, &other).is_err());
        assert!(
            evaluate_template_effects(&costs, Some(&actor(json!(10))), None, &HashMap::new())
                .is_err()
        );
        for amount in [0, -1] {
            let invalid = template(vec![effect(
                ActionEffectType::ConsumeResource,
                Some("energy"),
                amount,
            )]);
            assert!(
                evaluate_template_effects(&invalid, Some(&actor(json!(10))), None, &schemas())
                    .is_err()
            );
        }
    }

    #[test]
    fn whole_integer_costs_do_not_lose_precision_at_large_values() {
        let mut unbounded = schemas();
        unbounded.get_mut("ACTOR").unwrap().attributes[0].max = None;
        let costs = template(vec![effect(
            ActionEffectType::ConsumeResource,
            Some("energy"),
            1,
        )]);
        let plan = evaluate_template_effects(
            &costs,
            Some(&actor(json!(9_007_199_254_740_993i64))),
            None,
            &unbounded,
        )
        .unwrap();
        assert_eq!(plan.changes[0].after.as_i64(), Some(9_007_199_254_740_992));
    }

    #[test]
    fn broken_consumed_insufficient_or_foreign_items_cannot_be_used() {
        let use_item = template(vec![effect(ActionEffectType::ConsumeItem, None, 2)]);
        for mutation in 0..6 {
            let mut medicine = item(2);
            match mutation {
                0 => medicine.status = "BROKEN".into(),
                1 => medicine.status = "CONSUMED".into(),
                2 => medicine.payload["quantity"] = json!(1),
                3 => medicine.payload["quantity"] = json!("2"),
                4 => medicine.branch_id = 3,
                _ => medicine.worldbook_id = 2,
            }
            assert!(
                evaluate_template_effects(
                    &use_item,
                    Some(&actor(json!(10))),
                    Some(&medicine),
                    &schemas()
                )
                .is_err(),
                "case {mutation}"
            );
        }
        assert!(
            evaluate_template_effects(&use_item, Some(&actor(json!(10))), None, &schemas())
                .is_err()
        );
    }

    #[test]
    fn selection_requires_unique_template_and_unique_current_ownership() {
        let (context, action) = context(template(vec![effect(
            ActionEffectType::ConsumeItem,
            None,
            1,
        )]));
        let plan = prepare_action_effects(&context, Some(&action)).unwrap();
        assert_eq!(plan.changes[0].before, 2);
        assert_eq!(plan.changes[0].after, 1);
        for mutation in 0..7 {
            let mut invalid = context.clone();
            let mut selected = action.clone();
            match mutation {
                0 => invalid.relations.clear(),
                1 => invalid.relations[0].from_entity_id = 99,
                2 => {
                    let mut owner = invalid.relations[0].clone();
                    owner.from_entity_id = 99;
                    invalid.relations.push(owner);
                }
                3 => invalid
                    .transition_rules
                    .action_templates
                    .push(invalid.transition_rules.action_templates[0].clone()),
                4 => selected.target_item_key = Some("other-item".into()),
                5 => selected.availability.available = false,
                _ => invalid.entities[1].branch_id = 3,
            }
            assert!(
                prepare_action_effects(&invalid, Some(&selected)).is_err(),
                "case {mutation}"
            );
        }
        assert!(prepare_action_effects(&context, None)
            .unwrap()
            .changes
            .is_empty());
        let (empty, selected) = self::context(template(vec![]));
        assert!(prepare_action_effects(&empty, Some(&selected))
            .unwrap()
            .changes
            .is_empty());
    }
}
