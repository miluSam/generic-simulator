use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use crate::models::{
    ActionTemplate, ActionTemplateKind, InteractiveEntitySummaryDto, InteractiveRelationDto,
    NarrativeChoiceDto, Precondition, PreconditionType, TransitionRules,
};

#[derive(Debug, Clone)]
pub struct RuntimeActionAvailability {
    pub available: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RuntimeResolvedAction {
    pub id: String,
    pub label: String,
    pub intent: String,
    pub difficulty: String,
    pub kind: String,
    pub target_location_key: Option<String>,
    pub target_location_name: Option<String>,
    pub target_actor_key: Option<String>,
    pub target_actor_name: Option<String>,
    pub target_item_key: Option<String>,
    pub target_item_name: Option<String>,
    pub target_task_key: Option<String>,
    pub target_task_name: Option<String>,
    pub is_dialogue_action: bool,
    pub availability: RuntimeActionAvailability,
}

impl RuntimeResolvedAction {
    /// A free-input template accepts intent; its label is not state authority.
    /// Keep this capability boundary aligned with the FREE_INPUT turn contract.
    pub fn is_free_input_entry(&self) -> bool {
        self.availability.available
            && self.kind == "SELF"
            && self.is_dialogue_action
            && self.target_actor_key.is_none()
            && self.target_actor_name.is_none()
            && self.target_location_key.is_none()
            && self.target_location_name.is_none()
            && self.target_item_key.is_none()
            && self.target_item_name.is_none()
            && self.target_task_key.is_none()
            && self.target_task_name.is_none()
    }

    pub fn to_prompt_value(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "intent": self.intent,
            "difficulty": self.difficulty,
            "kind": self.kind,
            "targetLocationKey": self.target_location_key,
            "targetLocationName": self.target_location_name,
            "targetActorKey": self.target_actor_key,
            "targetActorName": self.target_actor_name,
            "targetItemKey": self.target_item_key,
            "targetItemName": self.target_item_name,
            "targetTaskKey": self.target_task_key,
            "targetTaskName": self.target_task_name,
            "isDialogueAction": self.is_dialogue_action,
            "available": self.availability.available,
            "reasons": self.availability.reasons,
        })
    }

    pub fn allows_location_change(&self) -> bool {
        // A model-authored label is never a route authorization. Only a
        // resolved, currently available location action carries that authority.
        self.kind == "LOCATION"
            && self.availability.available
            && matches!(self.intent.as_str(), "travel" | "force_travel" | "risk")
            && self
                .target_location_key
                .as_deref()
                .is_some_and(|key| !key.trim().is_empty())
            && self
                .target_location_name
                .as_deref()
                .is_some_and(|name| !name.trim().is_empty())
    }
}

#[derive(Debug, Clone)]
pub struct EventLifecycleState {
    pub status: String,
    pub active_event_key: Option<String>,
    pub phase: Option<String>,
    pub locked_action_ids: Vec<String>,
    pub cooldown_until: Option<String>,
}

impl EventLifecycleState {
    pub fn to_prompt_value(&self) -> Value {
        json!({
            "status": self.status,
            "activeEventKey": self.active_event_key,
            "phase": self.phase,
            "lockedActionIds": self.locked_action_ids,
            "cooldownUntil": self.cooldown_until,
        })
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeActionResolverContext {
    pub property_schemas: HashMap<String, crate::models::PayloadSchema>,
    pub entities: Vec<InteractiveEntitySummaryDto>,
    pub relations: Vec<InteractiveRelationDto>,
    pub player_entity_key: String,
    pub current_scene: String,
    pub current_task: String,
    pub known_regions: Vec<String>,
    pub transition_rules: TransitionRules,
}

#[derive(Debug, Clone)]
pub struct NarrativePatchValidationContext {
    pub entities: Vec<InteractiveEntitySummaryDto>,
    pub relations: Vec<InteractiveRelationDto>,
    pub player_entity_key: String,
    pub playable_actor_identity: Value,
    pub allowed_actions: Vec<RuntimeResolvedAction>,
    pub selected_action: Option<RuntimeResolvedAction>,
}

// ─── 动态动作解析器 ───

/// Shared by deterministic travel and ordinary numeric settlement. An ACTIVE
/// managed task waiting for an ordinary objective is not itself a scene lock.
/// Explicit event phases, gates and unknown event contracts remain authoritative.
pub(crate) fn has_local_turn_event_gate(scene: &crate::models::SceneInteractionModelDto) -> bool {
    if scene.mode != "FREE_ROAM" || !scene.free_input_allowed || scene.locked_reason.is_some() {
        return true;
    }
    scene.active_events.iter().any(|event| {
        local_event_payload_blocks_turn(&event.entity_type, &event.status, &event.payload)
    })
}

/// The same event boundary is used before authoring, at local execution and
/// when accepting task evidence. It does not depend on PLAYER_FREE being
/// present in an author-provided action template.
pub(crate) fn local_event_payload_blocks_turn(
    entity_type: &str,
    status: &str,
    payload: &Value,
) -> bool {
    let explicit_gate = [
        "/lifecycle/interactionMode",
        "/eventLifecycle/interactionMode",
        "/interactionMode",
    ]
    .iter()
    .any(|path| {
        payload
            .pointer(path)
            .and_then(Value::as_str)
            .is_some_and(|mode| mode != "FREE_ROAM")
    }) || [
        "/lifecycle/freeInputAllowed",
        "/eventLifecycle/freeInputAllowed",
    ]
    .iter()
    .any(|path| payload.pointer(path).and_then(Value::as_bool) == Some(false));
    let lifecycle = derive_event_lifecycle(Some(payload));
    let terminal_phase = lifecycle.phase.as_deref().is_some_and(|phase| {
        matches!(
            (
                lifecycle.status.as_str(),
                phase.trim().to_ascii_uppercase().as_str()
            ),
            ("RESOLVED", "COMPLETED" | "RESOLVED") | ("FAILED", "FAILED")
        )
    });
    // The task still advances only through the common progression check;
    // an ordinary movement or supply action does not bypass its objectives.
    let waiting_managed_task = entity_type == "TASK"
        && lifecycle.status == "ACTIVE"
        && matches!(status, "ACTIVE" | "IN_PROGRESS")
        && payload
            .pointer("/progression/version")
            .and_then(Value::as_u64)
            == Some(1)
        && payload
            .pointer("/progression/objectives")
            .and_then(Value::as_array)
            .is_some_and(|goals| {
                !goals.is_empty()
                    && goals.iter().all(|goal| {
                        matches!(goal["kind"].as_str(), Some("TALK" | "TRAVEL" | "INSPECT"))
                    })
            });
    explicit_gate
        || (!matches!(lifecycle.status.as_str(), "IDLE" | "RESOLVED" | "FAILED")
            && !waiting_managed_task)
        || lifecycle.active_event_key.is_some()
        || (lifecycle.phase.is_some() && !terminal_phase)
        || !lifecycle.locked_action_ids.is_empty()
        || lifecycle.cooldown_until.is_some()
}

pub(crate) const VIEW_ITEM_RECORD_PREFIX: &str = "host:view_item_record:";
pub(crate) const VIEW_INVENTORY_RECORDS_ID: &str = "host:view_inventory_records";

pub(crate) fn is_item_record_action_id(id: &str) -> bool {
    id.starts_with(VIEW_ITEM_RECORD_PREFIX) || id == VIEW_INVENTORY_RECORDS_ID
}

pub(crate) fn validate_item_record_opening(
    action_id: Option<&str>,
    has_narrative_node: bool,
) -> Result<(), String> {
    if action_id.is_some_and(is_item_record_action_id) && !has_narrative_node {
        return Err("请先生成开场，再查看物品资料".into());
    }
    Ok(())
}

/// Current ownership only. This is shared by the host capability and its local
/// result; old template inventory and invalid/hidden ownership never qualify.
pub(crate) fn owned_record_items(
    context: &RuntimeActionResolverContext,
) -> Result<Vec<&InteractiveEntitySummaryDto>, String> {
    let players = context
        .entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "ACTOR"
                && entity.entity_key == context.player_entity_key
                && entity.payload["isPlayable"] == true
        })
        .collect::<Vec<_>>();
    if players.len() != 1 {
        return Err("物品资料缺少唯一主控角色".into());
    }
    let player = players[0];
    if player.worldbook_id <= 0
        || player.branch_id <= 0
        || context.entities.iter().any(|entity| {
            entity.worldbook_id != player.worldbook_id || entity.branch_id != player.branch_id
        })
    {
        return Err("物品资料不属于当前世界与时间线".into());
    }
    let mut keys = HashSet::new();
    let mut ids = HashSet::new();
    if context
        .entities
        .iter()
        .any(|entity| !keys.insert(entity.entity_key.as_str()) || !ids.insert(entity.id))
    {
        return Err("当前实体标识有歧义，无法查看物品资料".into());
    }
    let ownership = context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_OWNS_ITEM" && relation.from_entity_id == player.id
        })
        .collect::<Vec<_>>();
    if player.payload["inventoryInitialized"] != true && ownership.is_empty() {
        return Err("本时间线尚未记录当前背包，不能从初始模板推断物品".into());
    }
    let items = context
        .entities
        .iter()
        .filter(|item| {
            item.entity_type == "ITEM"
                && matches!(item.status.as_str(), "AVAILABLE" | "EQUIPPED" | "ACTIVE")
                && item.payload.get("quantity").is_none_or(|quantity| {
                    quantity.is_null() || quantity.as_i64().is_some_and(|quantity| quantity > 0)
                })
                && item.payload["isVisible"] != false
                && item.payload["isHidden"] != true
                && !item.payload["visibility"].as_str().is_some_and(|value| {
                    matches!(
                        value.trim().to_ascii_uppercase().as_str(),
                        "HIDDEN" | "SECRET" | "LOCAL_HIDDEN"
                    )
                })
                && ownership
                    .iter()
                    .any(|relation| relation.status == "ACTIVE" && relation.to_entity_id == item.id)
        })
        .collect::<Vec<_>>();
    for item in &items {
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
            return Err("物品持有关系有歧义，无法查看当前资料".into());
        }
    }
    Ok(items)
}

fn item_record_actions(context: &RuntimeActionResolverContext) -> Vec<RuntimeResolvedAction> {
    let Ok(items) = owned_record_items(context) else {
        return vec![];
    };
    let player = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == context.player_entity_key)
        .unwrap();
    let mut reasons = Vec::new();
    if matches!(player.status.as_str(), "CAPTURED" | "DEAD" | "ABSENT") {
        reasons.push("主控角色当前无法自由查看物品资料".into());
    }
    let host_ids = std::iter::once(VIEW_INVENTORY_RECORDS_ID.to_string())
        .chain(
            items
                .iter()
                .map(|item| format!("{VIEW_ITEM_RECORD_PREFIX}{}", item.entity_key)),
        )
        .collect::<Vec<_>>();
    if context
        .transition_rules
        .action_templates
        .iter()
        .any(|template| {
            is_item_record_action_id(&template.id)
                || host_ids
                    .iter()
                    .any(|id| matches_template_action_id(&template.id, id))
                || matches!(
                    template.intent.as_str(),
                    "view_item_record" | "view_inventory_records"
                )
        })
    {
        reasons.push("作者动作与宿主只读资料标识冲突，请先修正动作定义".into());
    }
    let make = |item: Option<&InteractiveEntitySummaryDto>| RuntimeResolvedAction {
        id: item
            .map(|item| format!("{VIEW_ITEM_RECORD_PREFIX}{}", item.entity_key))
            .unwrap_or_else(|| VIEW_INVENTORY_RECORDS_ID.into()),
        label: item
            .map(|item| format!("查看{}的已有资料", item.name))
            .unwrap_or_else(|| "查看整个背包的已有资料".into()),
        intent: if item.is_some() {
            "view_item_record"
        } else {
            "view_inventory_records"
        }
        .into(),
        difficulty: "低".into(),
        kind: if item.is_some() { "ITEM" } else { "SELF" }.into(),
        target_location_key: None,
        target_location_name: None,
        target_actor_key: None,
        target_actor_name: None,
        target_task_key: None,
        target_task_name: None,
        target_item_key: item.map(|item| item.entity_key.clone()),
        target_item_name: item.map(|item| item.name.clone()),
        is_dialogue_action: false,
        availability: RuntimeActionAvailability {
            available: reasons.is_empty(),
            reasons: reasons.clone(),
        },
    };
    std::iter::once(make(None))
        .chain(items.into_iter().map(|item| make(Some(item))))
        .collect()
}

pub fn resolve_dynamic_actions(
    context: &RuntimeActionResolverContext,
) -> Vec<RuntimeResolvedAction> {
    let entity_by_id: HashMap<i64, InteractiveEntitySummaryDto> = context
        .entities
        .iter()
        .cloned()
        .map(|entity| (entity.id, entity))
        .collect();
    let player = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == context.player_entity_key)
        .cloned();
    let current_location = resolve_current_location(context, &entity_by_id, player.as_ref());
    let current_task_entity = resolve_current_task_entity(context, &entity_by_id, player.as_ref());
    let event_lifecycle =
        derive_event_lifecycle(current_task_entity.as_ref().map(|entity| &entity.payload));
    let visible_actor_keys =
        resolve_visible_actor_keys(context, &entity_by_id, current_location.as_ref());
    let connected_locations = resolve_connected_locations(context, current_location.as_ref());

    let templates = &context.transition_rules.action_templates;
    let mut actions: Vec<RuntimeResolvedAction> = Vec::new();

    for template in templates {
        // Reserved host capabilities are not author-defined actions or effects.
        if is_item_record_action_id(&template.id)
            || matches!(
                template.intent.as_str(),
                "view_item_record" | "view_inventory_records"
            )
        {
            continue;
        }
        match template.kind {
            ActionTemplateKind::ActionSelf => {
                let availability = evaluate_preconditions(
                    template,
                    player.as_ref(),
                    None,
                    current_location.as_ref(),
                    &context.entities,
                    &context.relations,
                    &entity_by_id,
                    &visible_actor_keys,
                    &connected_locations,
                    &context.property_schemas,
                );
                actions.push(build_dynamic_action(template, None, availability));
            }
            ActionTemplateKind::Interact => {
                let target_type = template.target_entity_type.as_deref().unwrap_or("ACTOR");
                for entity in &context.entities {
                    if entity.entity_type != target_type {
                        continue;
                    }
                    if entity.entity_key == context.player_entity_key {
                        continue;
                    }
                    // A site interaction constrained to SAME_LOCATION belongs
                    // only to the current site. Do not disclose remote/hidden
                    // locations by emitting disabled candidates for them.
                    if target_type == "LOCATION"
                        && template.preconditions.iter().any(|condition| {
                            condition.condition_type == PreconditionType::SameLocation
                        })
                        && !current_location
                            .as_ref()
                            .is_some_and(|location| location.entity_key == entity.entity_key)
                    {
                        continue;
                    }
                    let availability = evaluate_preconditions(
                        template,
                        player.as_ref(),
                        Some(entity),
                        current_location.as_ref(),
                        &context.entities,
                        &context.relations,
                        &entity_by_id,
                        &visible_actor_keys,
                        &connected_locations,
                        &context.property_schemas,
                    );
                    actions.push(build_dynamic_action(template, Some(entity), availability));
                }
            }
            ActionTemplateKind::Location => {
                for location in &connected_locations {
                    if current_location
                        .as_ref()
                        .is_some_and(|current| current.entity_key == location.key)
                        && matches!(
                            template.intent.trim().to_ascii_lowercase().as_str(),
                            "travel" | "move" | "force_travel" | "risk"
                        )
                    {
                        continue;
                    }
                    let location_entity = context
                        .entities
                        .iter()
                        .find(|entity| entity.entity_key == location.key);
                    let availability = evaluate_preconditions(
                        template,
                        player.as_ref(),
                        location_entity,
                        current_location.as_ref(),
                        &context.entities,
                        &context.relations,
                        &entity_by_id,
                        &visible_actor_keys,
                        &connected_locations,
                        &context.property_schemas,
                    );
                    let mut action = build_dynamic_action(template, location_entity, availability);
                    action.target_location_key = Some(location.key.clone());
                    action.target_location_name = Some(location.name.clone());
                    actions.push(action);
                }
            }
            ActionTemplateKind::Item => {
                let player_items = find_player_items(context, player.as_ref());
                for item in &player_items {
                    // Explicit target selectors define which item the template
                    // belongs to. Resource/tool/effect failures remain visible
                    // as disabled actions on the correctly matched item.
                    if !template.preconditions.iter().all(|precondition| {
                        explicit_target_condition_matches(precondition, Some(item)).unwrap_or(true)
                    }) {
                        continue;
                    }
                    let availability = evaluate_preconditions(
                        template,
                        player.as_ref(),
                        Some(item),
                        current_location.as_ref(),
                        &context.entities,
                        &context.relations,
                        &entity_by_id,
                        &visible_actor_keys,
                        &connected_locations,
                        &context.property_schemas,
                    );
                    actions.push(build_dynamic_action(template, Some(item), availability));
                }
            }
        }
    }

    // Template placeholders can also expand into a reserved ID. Never let
    // an author action/effect impersonate the local read-only capability.
    actions.retain(|action| !is_item_record_action_id(&action.id));
    actions.extend(item_record_actions(context));
    // Apply event lifecycle locks
    actions
        .into_iter()
        .map(|mut action| {
            if let Some(key) = action.target_task_key.as_deref() {
                if let Some(task) = context
                    .entities
                    .iter()
                    .find(|entity| entity.entity_type == "TASK" && entity.entity_key == key)
                {
                    if matches!(
                        task.status.as_str(),
                        "COMPLETED" | "RESOLVED" | "FAILED" | "CANCELLED"
                    ) || current_task_entity
                        .as_ref()
                        .map(|current| current.entity_key != task.entity_key)
                        .unwrap_or(true)
                    {
                        action.availability.available = false;
                        action
                            .availability
                            .reasons
                            .push("该任务已结束或尚未成为当前任务".into());
                    }
                }
            }
            if action.kind == "LOCATION" && action.allows_location_change() {
                if let Some(location) = action.target_location_key.as_ref().and_then(|key| {
                    connected_locations
                        .iter()
                        .find(|location| &location.key == key)
                }) {
                    if !location.unlocked
                        && !matches!(action.intent.as_str(), "risk" | "force_travel")
                    {
                        action.availability.available = false;
                        action.availability.reasons.push("目标地点尚未解锁".into());
                    }
                }
            }
            if is_action_event_locked(&action.id, &action.intent, &action.kind, &event_lifecycle) {
                mark_action_event_locked(&mut action);
            }
            action
        })
        .collect()
}

pub fn resolve_available_actions(
    context: &RuntimeActionResolverContext,
) -> Vec<RuntimeResolvedAction> {
    resolve_dynamic_actions(context)
        .into_iter()
        .filter(|action| action.availability.available)
        .collect()
}

/// Read compatibility for stored authored choices. Unbound choices retain only
/// narrative authority and are never published as playable recommendations.
/// Resolve dynamic actions (including disabled ones) before calling this.
pub fn merge_narrative_choice_actions(
    actions: &mut Vec<RuntimeResolvedAction>,
    choices: &[NarrativeChoiceDto],
    context: &RuntimeActionResolverContext,
) {
    let entity_by_id = context
        .entities
        .iter()
        .cloned()
        .map(|entity| (entity.id, entity))
        .collect::<HashMap<_, _>>();
    let player = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == context.player_entity_key);
    let task = resolve_current_task_entity(context, &entity_by_id, player);
    let lifecycle = derive_event_lifecycle(task.as_ref().map(|entity| &entity.payload));

    for choice in choices {
        let id = choice.id.trim();
        let label = choice.label.trim();
        if !choice.available || id.is_empty() || label.is_empty() {
            continue;
        }
        if actions
            .iter()
            .any(|action| action.id == id || action.label == label)
        {
            continue;
        }
        // A removed target or missing precondition must not turn a template action into a free choice.
        if context
            .transition_rules
            .action_templates
            .iter()
            .any(|template| matches_template_action_id(&template.id, id))
        {
            continue;
        }
        let mut action = RuntimeResolvedAction {
            id: id.to_string(),
            label: label.to_string(),
            intent: choice.intent.trim().to_string(),
            difficulty: choice.difficulty.trim().to_string(),
            kind: "NARRATIVE_CHOICE".to_string(),
            target_location_key: None,
            target_location_name: None,
            target_actor_key: None,
            target_actor_name: None,
            target_item_key: None,
            target_item_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: false,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        };
        let locked = is_action_event_locked(&action.id, &action.intent, &action.kind, &lifecycle)
            || context
                .transition_rules
                .action_templates
                .iter()
                .any(|template| {
                    template.intent.eq_ignore_ascii_case(&action.intent)
                        && is_action_event_locked(
                            &action.id,
                            &action.intent,
                            action_template_kind_name(&template.kind),
                            &lifecycle,
                        )
                });
        if locked {
            mark_action_event_locked(&mut action);
        }
        actions.push(action);
    }
}

fn matches_template_action_id(template_id: &str, action_id: &str) -> bool {
    for placeholder in ["{targetKey}", "{itemKey}"] {
        if let Some((prefix, suffix)) = template_id.split_once(placeholder) {
            return action_id
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
                .map(|target| !target.is_empty())
                .unwrap_or(false);
        }
    }
    template_id == action_id
}

fn is_action_event_locked(
    id: &str,
    intent: &str,
    kind: &str,
    lifecycle: &EventLifecycleState,
) -> bool {
    lifecycle.locked_action_ids.iter().any(|locked| {
        locked.eq_ignore_ascii_case(id)
            || locked.eq_ignore_ascii_case(intent)
            || locked.eq_ignore_ascii_case(kind)
    })
}

fn mark_action_event_locked(action: &mut RuntimeResolvedAction) {
    action.availability.available = false;
    action
        .availability
        .reasons
        .push("当前事件暂时锁定了这类行动".to_string());
}

pub fn build_choice_set_from_actions(actions: &[RuntimeResolvedAction]) -> Vec<NarrativeChoiceDto> {
    actions
        .iter()
        .filter(|action| {
            !action.is_dialogue_action
                && !is_item_record_action_id(&action.id)
                && matches!(
                    action.kind.as_str(),
                    "SELF" | "INTERACT" | "LOCATION" | "ITEM"
                )
        })
        .map(|action| NarrativeChoiceDto {
            id: action.id.clone(),
            label: action.label.clone(),
            intent: action.intent.clone(),
            difficulty: action.difficulty.clone(),
            available: action.availability.available,
            reasons: action.availability.reasons.clone(),
        })
        .collect()
}

pub fn ensure_selected_action_allowed(
    mode: &str,
    selected_choice: Option<&str>,
    custom_input: Option<&str>,
    action_id: Option<&str>,
    target_entity_type: Option<&str>,
    target_entity_key: Option<&str>,
    actions: &[RuntimeResolvedAction],
) -> Result<Option<RuntimeResolvedAction>, String> {
    let normalized_mode = mode.trim().to_uppercase();
    let custom_text = custom_input.map(str::trim).unwrap_or_default();
    let action_id = action_id.map(str::trim).filter(|value| !value.is_empty());
    let target_type = target_entity_type
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let target_key = target_entity_key
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if action_id.is_some() || target_type.is_some() || target_key.is_some() {
        if action_id.is_none() {
            return Err("指定交互目标时必须同时提供行动 ID".to_string());
        }
        if target_type.is_some() != target_key.is_some() {
            return Err("交互目标类型与目标标识必须同时提供".to_string());
        }
        let action =
            find_explicit_action(actions, action_id, target_type, target_key).ok_or_else(|| {
                "指定的行动或目标不在当前允许列表中，请刷新当前场景后重试".to_string()
            })?;
        return accept_available_action(action);
    }

    if !custom_text.is_empty() || normalized_mode == "DIALOGUE" {
        let dialogue_allowed = actions
            .iter()
            .find(|action| action.is_dialogue_action && action.availability.available)
            .or_else(|| actions.iter().find(|action| action.is_dialogue_action));
        if custom_text.is_empty() {
            return Err("自由输入模式下至少需要一段输入".to_string());
        }
        let action = dialogue_allowed
            .cloned()
            .ok_or_else(|| "当前状态不允许进行自由输入".to_string())?;
        return accept_available_action(action);
    }

    let selected = selected_choice
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "选择行动模式下必须提供一个允许的动作".to_string())?;
    let selected_key = normalize_action_match_text(selected);
    let action = actions
        .iter()
        .find(|action| {
            !is_item_record_action_id(&action.id)
                && action_matches_selection(action, selected, selected_key.as_str())
        })
        .cloned()
        .ok_or_else(|| {
            let available = actions
                .iter()
                .map(|action| action.label.clone())
                .collect::<Vec<_>>()
                .join(" / ");
            if available.is_empty() {
                format!("当前动作不在允许列表中：{selected}")
            } else {
                format!("当前动作不在允许列表中：{selected}。可用行动：{available}")
            }
        })?;
    accept_available_action(action)
}

fn accept_available_action(
    action: RuntimeResolvedAction,
) -> Result<Option<RuntimeResolvedAction>, String> {
    if !action.availability.available {
        let reasons = if action.availability.reasons.is_empty() {
            "当前行动不可用".to_string()
        } else {
            action.availability.reasons.join("；")
        };
        return Err(format!("当前行动不可用：{}。{}", action.label, reasons));
    }
    Ok(Some(action))
}

fn find_explicit_action(
    actions: &[RuntimeResolvedAction],
    action_id: Option<&str>,
    target_entity_type: Option<&str>,
    target_entity_key: Option<&str>,
) -> Option<RuntimeResolvedAction> {
    let action_id = action_id.map(str::trim).filter(|value| !value.is_empty())?;
    let target_key = target_entity_key
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let target_type = target_entity_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_uppercase);

    actions
        .iter()
        .find(|action| {
            if action.id != action_id {
                return false;
            }
            let Some(target_key) = target_key else {
                return true;
            };
            match target_type.as_deref() {
                Some("ACTOR") => action.target_actor_key.as_deref() == Some(target_key),
                Some("LOCATION") => action.target_location_key.as_deref() == Some(target_key),
                Some("TASK") | Some("EVENT") => {
                    action.target_task_key.as_deref() == Some(target_key)
                }
                Some("ITEM") => action.target_item_key.as_deref() == Some(target_key),
                _ => false,
            }
        })
        .cloned()
}

fn action_matches_selection(
    action: &RuntimeResolvedAction,
    selected: &str,
    selected_key: &str,
) -> bool {
    action.id == selected
        || action.label == selected
        || normalize_action_match_text(action.id.as_str()) == selected_key
        || normalize_action_match_text(action.label.as_str()) == selected_key
}

fn normalize_action_match_text(text: &str) -> String {
    text.chars()
        .filter_map(|ch| {
            if ch.is_whitespace()
                || matches!(
                    ch,
                    '🎯' | '📍'
                        | '📋'
                        | '：'
                        | ':'
                        | '，'
                        | ','
                        | '。'
                        | '.'
                        | '、'
                        | '"'
                        | '\''
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | ' '
                )
            {
                None
            } else {
                Some(ch.to_ascii_lowercase())
            }
        })
        .collect()
}

// ─── 前置条件评估 ───

fn explicit_target_condition_matches(
    precondition: &Precondition,
    target: Option<&InteractiveEntitySummaryDto>,
) -> Option<bool> {
    match precondition.condition_type {
        PreconditionType::TargetItemIs => Some(
            precondition
                .item_key
                .as_deref()
                .filter(|key| !key.trim().is_empty())
                .zip(target)
                .is_some_and(|(key, entity)| {
                    entity.entity_type == "ITEM" && entity.entity_key == key
                }),
        ),
        PreconditionType::TargetHasTag => Some(
            precondition
                .tag
                .as_deref()
                .filter(|tag| !tag.trim().is_empty())
                .zip(target)
                .is_some_and(|(required_tag, entity)| {
                    entity
                        .payload
                        .get("tags")
                        .and_then(Value::as_array)
                        .is_some_and(|tags| {
                            tags.iter()
                                .filter_map(Value::as_str)
                                .any(|tag| tag.eq_ignore_ascii_case(required_tag))
                        })
                }),
        ),
        _ => None,
    }
}

fn evaluate_preconditions(
    template: &ActionTemplate,
    player: Option<&InteractiveEntitySummaryDto>,
    target: Option<&InteractiveEntitySummaryDto>,
    current_location: Option<&InteractiveEntitySummaryDto>,
    _entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    visible_actor_keys: &HashSet<String>,
    connected_locations: &[ResolvedLocation],
    property_schemas: &HashMap<String, crate::models::PayloadSchema>,
) -> RuntimeActionAvailability {
    let mut reasons: Vec<String> = Vec::new();

    for precondition in &template.preconditions {
        let desc = precondition.desc.clone();
        let failed = match precondition.condition_type {
            PreconditionType::PlayerFree => {
                let status = player.map(|p| p.status.as_str()).unwrap_or("ACTIVE");
                matches!(status, "CAPTURED" | "DEAD" | "ABSENT")
            }
            PreconditionType::PlayerStatusIs => {
                let required = precondition.status.as_deref().unwrap_or("");
                player
                    .map(|p| p.status.to_uppercase() != required.to_uppercase())
                    .unwrap_or(true)
            }
            PreconditionType::PlayerStatusNot => {
                let forbidden = precondition.status.as_deref().unwrap_or("");
                player
                    .map(|p| p.status.to_uppercase() == forbidden.to_uppercase())
                    .unwrap_or(false)
            }
            PreconditionType::PlayerResourceGte => {
                let resource_key = precondition.resource.as_deref().unwrap_or("");
                let required_value = precondition.value.as_ref().and_then(|v| v.as_f64());
                let actual = player
                    .and_then(|p| runtime_property(p, resource_key, property_schemas))
                    .and_then(|v| v.as_f64());
                match (actual, required_value) {
                    (Some(actual), Some(required)) => actual < required,
                    _ => true,
                }
            }
            PreconditionType::PlayerAttributeIs => {
                let attr_key = precondition.attribute.as_deref().unwrap_or("");
                let required_val = precondition.status.as_deref().unwrap_or("");
                let actual = player.and_then(|p| runtime_property(p, attr_key, property_schemas));
                !actual.is_some_and(|value| match value {
                    Value::String(text) => text.eq_ignore_ascii_case(required_val),
                    Value::Bool(value) => value.to_string().eq_ignore_ascii_case(required_val),
                    Value::Number(value) => value
                        .as_f64()
                        .zip(
                            precondition
                                .value
                                .as_ref()
                                .and_then(|value| value.as_f64())
                                .or_else(|| required_val.parse::<f64>().ok()),
                        )
                        .is_some_and(|(a, b)| a == b),
                    _ => false,
                })
            }
            PreconditionType::PlayerHasItem => {
                if let Some(item_key) = precondition.item_key.as_deref() {
                    let has = player
                        .map(|p| {
                            relations.iter().any(|r| {
                                r.relation_type == "ACTOR_OWNS_ITEM"
                                    && r.status == "ACTIVE"
                                    && r.from_entity_id == p.id
                                    && entity_by_id
                                        .get(&r.to_entity_id)
                                        .map(|e| e.entity_key == item_key && is_usable_item(e))
                                        .unwrap_or(false)
                            })
                        })
                        .unwrap_or(false);
                    !has
                } else {
                    false // ITEM kind auto-binds, no explicit check needed
                }
            }
            PreconditionType::TargetItemIs | PreconditionType::TargetHasTag => {
                !explicit_target_condition_matches(precondition, target).unwrap_or(false)
            }
            PreconditionType::SameLocation => {
                match (target, current_location) {
                    (Some(t), Some(loc)) => {
                        if t.entity_type == "LOCATION" {
                            t.entity_key != loc.entity_key
                        } else {
                            // Check if target actor is at same location
                            !relations.iter().any(|r| {
                                r.relation_type == "ACTOR_AT"
                                    && r.status == "ACTIVE"
                                    && r.from_entity_id == t.id
                                    && r.to_entity_id == loc.id
                            })
                        }
                    }
                    _ => true,
                }
            }
            PreconditionType::TargetVisible => target
                .map(|t| !visible_actor_keys.contains(&t.entity_key))
                .unwrap_or(true),
            PreconditionType::TargetStatusIs => {
                let required = precondition.status.as_deref().unwrap_or("");
                target
                    .map(|t| t.status.to_uppercase() != required.to_uppercase())
                    .unwrap_or(true)
            }
            PreconditionType::TargetStatusNot => {
                let forbidden = precondition.status.as_deref().unwrap_or("");
                target
                    .map(|t| t.status.to_uppercase() == forbidden.to_uppercase())
                    .unwrap_or(false)
            }
            PreconditionType::LocationReachable => target
                .map(|t| {
                    !connected_locations
                        .iter()
                        .any(|loc| loc.key == t.entity_key)
                })
                .unwrap_or(true),
            PreconditionType::LocationStatusIs => {
                let required = precondition.status.as_deref().unwrap_or("");
                let loc = target.or(current_location);
                loc.map(|l| l.status.to_uppercase() != required.to_uppercase())
                    .unwrap_or(true)
            }
            PreconditionType::LocationStatusNot => {
                let forbidden = precondition.status.as_deref().unwrap_or("");
                let loc = target.or(current_location);
                loc.map(|l| l.status.to_uppercase() == forbidden.to_uppercase())
                    .unwrap_or(false)
            }
            PreconditionType::LocationHasTag => {
                let required_tag = precondition.tag.as_deref().unwrap_or("");
                let loc = current_location;
                loc.map(|l| {
                    let tags = l
                        .payload
                        .get("tags")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str())
                                .any(|tag| tag.eq_ignore_ascii_case(required_tag))
                        })
                        .unwrap_or(false);
                    !tags
                })
                .unwrap_or(true)
            }
        };

        if failed {
            reasons.push(desc.unwrap_or_else(|| {
                precondition_block_reason(&precondition.condition_type).to_string()
            }));
        }
    }

    if let Err(error) = crate::services::action_effects::evaluate_template_effects(
        template,
        player,
        target,
        property_schemas,
    ) {
        reasons.push(error);
    }
    RuntimeActionAvailability {
        available: reasons.is_empty(),
        reasons,
    }
}

fn precondition_block_reason(condition: &PreconditionType) -> &'static str {
    match condition {
        PreconditionType::PlayerFree => "当前状态下无法自由行动",
        PreconditionType::PlayerStatusIs | PreconditionType::PlayerStatusNot => {
            "当前人物状态不允许此行动"
        }
        PreconditionType::PlayerResourceGte => "当前资源不足",
        PreconditionType::PlayerAttributeIs => "当前人物条件不满足此行动要求",
        PreconditionType::PlayerHasItem => "需要先取得所需物品",
        PreconditionType::TargetItemIs => "此行动只适用于指定物品",
        PreconditionType::SameLocation => "需要先到达目标所在地点",
        PreconditionType::TargetVisible => "当前场景看不到该对象",
        PreconditionType::TargetStatusIs | PreconditionType::TargetStatusNot => {
            "该对象当前状态不允许此行动"
        }
        PreconditionType::TargetHasTag => "该对象不具备行动所需的特征",
        PreconditionType::LocationReachable => "当前无法从这里到达目标地点",
        PreconditionType::LocationStatusIs | PreconditionType::LocationStatusNot => {
            "该地点当前状态不允许此行动"
        }
        PreconditionType::LocationHasTag => "当前地点不具备行动所需的条件",
    }
}

fn build_dynamic_action(
    template: &ActionTemplate,
    target: Option<&InteractiveEntitySummaryDto>,
    availability: RuntimeActionAvailability,
) -> RuntimeResolvedAction {
    let target_name = target.map(|t| t.name.clone()).unwrap_or_default();
    let target_key = target.map(|t| t.entity_key.clone()).unwrap_or_default();

    let label = template
        .label_template
        .replace("{targetName}", &target_name)
        .replace("{targetKey}", &target_key)
        .replace("{itemName}", &target_name)
        .replace("{itemKey}", &target_key);

    let id = template
        .id
        .replace("{targetKey}", &target_key)
        .replace("{itemKey}", &target_key);

    let kind_str = action_template_kind_name(&template.kind);

    RuntimeResolvedAction {
        id,
        label,
        intent: canonical_runtime_intent(template),
        difficulty: template.difficulty.clone(),
        kind: kind_str.to_string(),
        target_location_key: if template.kind == ActionTemplateKind::Location
            || (template.kind == ActionTemplateKind::Interact
                && template.target_entity_type.as_deref() == Some("LOCATION"))
        {
            Some(target_key.clone())
        } else {
            None
        },
        target_location_name: if template.kind == ActionTemplateKind::Location
            || (template.kind == ActionTemplateKind::Interact
                && template.target_entity_type.as_deref() == Some("LOCATION"))
        {
            Some(target_name.clone())
        } else {
            None
        },
        target_actor_key: if template.kind == ActionTemplateKind::Interact
            && template.target_entity_type.as_deref().unwrap_or("ACTOR") == "ACTOR"
        {
            Some(target_key.clone())
        } else {
            None
        },
        target_actor_name: if template.kind == ActionTemplateKind::Interact
            && template.target_entity_type.as_deref().unwrap_or("ACTOR") == "ACTOR"
        {
            Some(target_name.clone())
        } else {
            None
        },
        target_item_key: if template.kind == ActionTemplateKind::Item {
            Some(target_key.clone())
        } else {
            None
        },
        target_item_name: if template.kind == ActionTemplateKind::Item {
            Some(target_name.clone())
        } else {
            None
        },
        target_task_key: if template.kind == ActionTemplateKind::Interact
            && template.target_entity_type.as_deref() == Some("TASK")
        {
            Some(target_key.clone())
        } else {
            None
        },
        target_task_name: if template.kind == ActionTemplateKind::Interact
            && template.target_entity_type.as_deref() == Some("TASK")
        {
            Some(target_name.clone())
        } else {
            None
        },
        is_dialogue_action: template.is_dialogue_action,
        availability,
    }
}

/// Generated templates may label a conversation as generic "engage". Normalize only
/// clear speech actions here, so scene inference and the NPC runtime see the same intent.
/// is_dialogue_action remains the free-input marker; it must not hide targeted buttons.
fn canonical_runtime_intent(template: &ActionTemplate) -> String {
    let intent = template.intent.trim().to_ascii_lowercase();
    if template.kind != ActionTemplateKind::Interact
        || template.target_entity_type.as_deref().unwrap_or("ACTOR") != "ACTOR"
        || !matches!(intent.as_str(), "engage" | "interact" | "probe")
        || !template.effects.is_empty()
    {
        return template.intent.clone();
    }

    // Inspect the template, not the resolved NPC name or player input. A character's
    // name containing "问"/"Talk" cannot turn a physical action into a conversation.
    let label = template
        .label_template
        .replace("{targetName}", "")
        .replace("{targetKey}", "")
        .to_lowercase();
    let words: Vec<&str> = label
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .filter(|word| !word.is_empty())
        .collect();
    let physical = [
        "攻击", "袭击", "殴打", "打倒", "推搡", "推倒", "抓住", "拖走", "捆绑", "搜身", "偷窃",
        "抢夺", "递交", "交给", "赠送", "交易", "买卖", "购买", "治疗", "包扎", "跟随", "拔刀",
        "持刀", "开枪",
    ]
    .iter()
    .any(|cue| label.contains(*cue))
        || [
            "attack", "hit", "grab", "push", "steal", "trade", "buy", "sell", "give", "heal",
            "follow",
        ]
        .iter()
        .any(|cue| words.contains(cue));
    let speech = [
        "打听", "询问", "追问", "提问", "发问", "交谈", "对话", "聊天", "搭话", "攀谈", "问候",
        "道歉", "安慰", "夸奖", "辱骂", "威胁", "说服", "劝说", "说话",
    ]
    .iter()
    .any(|cue| label.contains(*cue))
        || [
            "ask",
            "talk",
            "chat",
            "inquire",
            "converse",
            "discuss",
            "apologize",
        ]
        .iter()
        .any(|cue| words.contains(cue));
    if speech && !physical {
        "talk".to_string()
    } else {
        template.intent.clone()
    }
}

fn action_template_kind_name(kind: &ActionTemplateKind) -> &'static str {
    match kind {
        ActionTemplateKind::ActionSelf => "SELF",
        ActionTemplateKind::Interact => "INTERACT",
        ActionTemplateKind::Location => "LOCATION",
        ActionTemplateKind::Item => "ITEM",
    }
}

/// One availability rule for the action resolver and scene inventory.
pub(crate) fn is_usable_item(entity: &InteractiveEntitySummaryDto) -> bool {
    entity.entity_type == "ITEM"
        && matches!(entity.status.as_str(), "AVAILABLE" | "EQUIPPED" | "ACTIVE")
        && entity
            .payload
            .get("quantity")
            .is_none_or(|value| value.as_i64().is_some_and(|quantity| quantity > 0))
}

fn runtime_property(
    entity: &InteractiveEntitySummaryDto,
    key: &str,
    schemas: &HashMap<String, crate::models::PayloadSchema>,
) -> Option<Value> {
    if key.is_empty() {
        return None;
    }
    if let Some(schema) = schemas.get(&entity.entity_type) {
        return crate::services::world_properties::read_property_value(
            schema,
            &entity.payload,
            key,
        );
    }
    // Unversioned legacy conditions may read an explicitly recorded primitive,
    // but never revive a removed canonical value or use an authored default.
    let value = if let Some(attributes) = entity.payload.get("attributes") {
        attributes.get(key)
    } else {
        entity
            .payload
            .get(key)
            .or_else(|| entity.payload.get("stats").and_then(|stats| stats.get(key)))
            .or_else(|| {
                entity
                    .payload
                    .pointer("/profile/stats")
                    .and_then(|stats| stats.get(key))
            })
            .or_else(|| {
                entity
                    .payload
                    .pointer("/profile/attributes")
                    .and_then(|stats| stats.get(key))
            })
    }?;
    (value.is_string() || value.is_number() || value.is_boolean()).then(|| value.clone())
}

fn find_player_items(
    context: &RuntimeActionResolverContext,
    player: Option<&InteractiveEntitySummaryDto>,
) -> Vec<InteractiveEntitySummaryDto> {
    let Some(player) = player else {
        return Vec::new();
    };
    let item_ids: HashSet<i64> = context
        .relations
        .iter()
        .filter(|r| {
            r.relation_type == "ACTOR_OWNS_ITEM"
                && r.status == "ACTIVE"
                && r.from_entity_id == player.id
        })
        .map(|r| r.to_entity_id)
        .collect();

    context
        .entities
        .iter()
        .filter(|e| is_usable_item(e) && item_ids.contains(&e.id))
        .cloned()
        .collect()
}

// ─── 事件生命周期 ───

pub fn derive_event_lifecycle(payload: Option<&Value>) -> EventLifecycleState {
    let root = payload.and_then(Value::as_object);
    let nested = root
        .and_then(|record| record.get("eventLifecycle"))
        .and_then(Value::as_object);

    let status = nested
        .and_then(|record| record.get("status"))
        .and_then(Value::as_str)
        .or_else(|| {
            root.and_then(|record| record.get("eventStatus"))
                .and_then(Value::as_str)
        })
        .unwrap_or("IDLE")
        .trim()
        .to_uppercase();

    let active_event_key = nested
        .and_then(|record| record.get("activeEventKey"))
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let phase = nested
        .and_then(|record| record.get("phase"))
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let cooldown_until = nested
        .and_then(|record| record.get("cooldownUntil"))
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let mut locked_action_ids = nested
        .and_then(|record| record.get("lockedActionIds"))
        .map(read_string_array_from_value)
        .unwrap_or_default()
        .into_iter()
        .chain(
            root.and_then(|record| record.get("lockedActionIds"))
                .map(read_string_array_from_value)
                .unwrap_or_default(),
        )
        .map(|value| value.to_lowercase())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if matches!(status.as_str(), "RESOLVED" | "FAILED") {
        locked_action_ids.clear();
    }

    EventLifecycleState {
        status,
        active_event_key,
        phase,
        locked_action_ids,
        cooldown_until,
    }
}

// ─── 叙事状态 patch 校验 ───

pub fn validate_narrative_state_patch(
    context: &NarrativePatchValidationContext,
    proposal: &Value,
) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(root) = proposal.as_object() else {
        return vec!["状态 patch 必须是一个对象".to_string()];
    };

    for (field, value) in root {
        match field.as_str() {
            "entities" | "relations" | "transitions" => match value.as_array() {
                None => errors.push(format!("状态 patch 的 {field} 必须为数组")),
                Some(items) => {
                    if items.iter().any(|item| !item.is_object()) {
                        errors.push(format!("状态 patch 的 {field} 数组项必须为对象"));
                    }
                    // Only entity/relation changes have a persistence contract.
                    // Accept legacy empty placeholders, never silently drop work.
                    if field == "transitions" && !items.is_empty() {
                        errors
                            .push("当前不支持独立 transitions，请使用明确的实体或关系变更".into());
                    }
                }
            },
            "flags" => {
                if !value.as_object().is_some_and(|flags| flags.is_empty()) {
                    errors.push("当前不支持全局 flags 状态变更".into());
                }
            }
            _ => errors.push("状态 patch 含未定义的顶层字段".into()),
        }
    }
    if !errors.is_empty() {
        return errors;
    }

    // A free-input entry or unbound authored choice is not authority to edit
    // entity facts (including descriptive fields that can change later actions).
    // Locally settled effects / story progress use separate trusted proposals.
    let has_graph_changes = ["entities", "relations"].iter().any(|field| {
        root.get(*field)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    });
    if has_graph_changes {
        if let Some(action) = context.selected_action.as_ref() {
            if action.kind == "NARRATIVE_CHOICE" {
                return vec!["未绑定具体行动的剧情选项只能原地叙述，不能变更人物、资源、物品或地图；请从当前可用行动中选择".into()];
            }
            if action.is_free_input_entry() {
                return vec!["自由输入只能表达行动意图，不能直接改写人物、物品或地图状态；需要改变状态时，请选择当前可用的具体行动".into()];
            }
        }
    }

    let proposed_entities = root
        .get("entities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let known_keys = context
        .entities
        .iter()
        .map(|entity| {
            format!(
                "{}:{}",
                entity.entity_type.trim().to_uppercase(),
                entity.entity_key.trim()
            )
        })
        .collect::<HashSet<_>>();
    let entity_by_id = context
        .entities
        .iter()
        .map(|entity| (entity.id, entity))
        .collect::<HashMap<_, _>>();
    let current_player_location_key = resolve_current_player_location_key(context, &entity_by_id);
    let proposed_keys = proposed_entities
        .iter()
        .filter_map(|entity| {
            let entity_type = entity
                .get("entityType")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())?
                .to_uppercase();
            let entity_key = entity
                .get("entityKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())?
                .to_string();
            Some(format!("{entity_type}:{entity_key}"))
        })
        .collect::<HashSet<_>>();

    let managed_tasks: HashSet<&str> = context
        .entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "TASK" && entity.payload.get("progression").is_some()
        })
        .map(|entity| entity.entity_key.as_str())
        .collect();
    let managed_locations: HashSet<&str> = context
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK")
        .filter_map(|entity| {
            entity
                .payload
                .pointer("/progression/unlockLocationKeys")
                .and_then(Value::as_array)
        })
        .flatten()
        .filter_map(Value::as_str)
        .collect();

    for entity in &proposed_entities {
        let entity_type = entity
            .get("entityType")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_uppercase();
        let entity_key = entity
            .get("entityKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let status = entity
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("ACTIVE")
            .to_uppercase();
        let payload = entity.get("payload").unwrap_or(&Value::Null);
        if payload.get("authoredKnowledge").is_some() {
            errors.push(
                "世界知识只能通过创作入口编辑，叙事提案不能写入或删除 authoredKnowledge".into(),
            );
        }
        if entity_type == "WORLD" {
            if entity.get("payload").is_some() && !payload.is_object() {
                errors.push("世界提案 payload 必须为对象，不能替换作者知识".into());
            }
            if !known_keys.contains(&format!("WORLD:{entity_key}")) {
                errors.push("叙事提案不能新建世界状态节点".into());
            }
        }
        if entity_type == "ITEM"
            && context.entities.iter().any(|current| {
                current.entity_type == "ITEM"
                    && current.entity_key == entity_key
                    && current.status == "CONSUMED"
            })
            && (status != "CONSUMED"
                || payload
                    .get("quantity")
                    .is_some_and(|quantity| quantity.as_i64() != Some(0)))
        {
            errors.push(format!(
                "已经消耗的物品不能由叙事提案重新变为可用：{entity_key}"
            ));
        }
        if entity_type == "TASK"
            && (managed_tasks.contains(entity_key)
                || payload.get("progression").is_some()
                || matches!(status.as_str(), "COMPLETED" | "RESOLVED")
                || derive_event_lifecycle(Some(payload)).status == "RESOLVED")
        {
            errors.push(format!(
                "任务目标、进度与完成状态只能由本地规则推进：{entity_key}"
            ));
        }
        if entity_type == "LOCATION" && managed_locations.contains(entity_key) {
            errors.push(format!(
                "受任务规则管理的地点只能由本地规则解锁或变更：{entity_key}"
            ));
        }
        if entity_type == "ACTOR"
            && entity_key != context.player_entity_key
            && known_keys.contains(&format!("ACTOR:{entity_key}"))
        {
            let fields = crate::services::npc_state::protected_npc_fields(payload, false);
            if !fields.is_empty() {
                errors.push(format!(
                    "叙事提案不能修改 NPC 本地托管字段：{}",
                    fields.join("、")
                ));
            }
        }
        let lifecycle = derive_event_lifecycle(Some(payload));
        if !matches!(
            lifecycle.status.as_str(),
            "IDLE" | "ACTIVE" | "RESOLVED" | "FAILED" | "COOLDOWN"
        ) {
            errors.push(format!("事件生命周期状态不合法：{}", lifecycle.status));
        }

        let visibility = payload
            .get("visibility")
            .and_then(Value::as_str)
            .map(str::trim)
            .map(str::to_uppercase);
        if let Some(visibility) = visibility {
            if !matches!(
                visibility.as_str(),
                "VISIBLE" | "PUBLIC" | "LOCAL_HIDDEN" | "HIDDEN" | "SECRET"
            ) {
                errors.push(format!("可见性状态不合法：{visibility}"));
            }
        }

        if entity_type == "TASK" && !is_valid_task_status(status.as_str()) {
            errors.push(format!("任务状态不合法：{entity_key}.{status}"));
        }

        if entity_type == "ACTOR" && entity_key == context.player_entity_key {
            errors.extend(validate_playable_actor_identity_patch(
                &context.playable_actor_identity,
                payload,
            ));
        }
    }

    if let Some(relations) = root.get("relations").and_then(Value::as_array) {
        for relation in relations {
            let relation_type = relation
                .get("relationType")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_uppercase();
            if relation_type == "ACTOR_RELATION" {
                let fields = crate::services::npc_state::protected_npc_fields(
                    relation.get("payload").unwrap_or(&Value::Null),
                    true,
                );
                if !fields.is_empty() {
                    errors.push(format!(
                        "叙事提案不能修改 NPC 关系数值：{}",
                        fields.join("、")
                    ));
                }
            }
            let from_entity_type = relation
                .get("fromEntityType")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_uppercase();
            let from_entity_key = relation
                .get("fromEntityKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            let to_entity_type = relation
                .get("toEntityType")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_uppercase();
            let to_entity_key = relation
                .get("toEntityKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();

            if (relation_type == "ACTOR_FOCUS_ON"
                && from_entity_key == context.player_entity_key
                && !managed_tasks.is_empty())
                || (relation_type == "LOCATION_HOSTS_TASK" && managed_tasks.contains(to_entity_key))
                || (relation_type == "LOCATION_CONNECTS"
                    && (managed_locations.contains(from_entity_key)
                        || managed_locations.contains(to_entity_key)))
            {
                errors.push("受任务规则管理的任务焦点和解锁路线不能由模型提案修改".into());
            }

            if !entity_reference_exists(
                &known_keys,
                &proposed_keys,
                from_entity_type.as_str(),
                from_entity_key,
            ) {
                errors.push(format!(
                    "状态 patch 引用了不存在的关系起点：{from_entity_type}:{from_entity_key}"
                ));
            }
            if !entity_reference_exists(
                &known_keys,
                &proposed_keys,
                to_entity_type.as_str(),
                to_entity_key,
            ) {
                errors.push(format!(
                    "状态 patch 引用了不存在的关系终点：{to_entity_type}:{to_entity_key}"
                ));
            }

            if relation_type == "ACTOR_AT"
                && from_entity_type == "ACTOR"
                && from_entity_key == context.player_entity_key
                && to_entity_type == "LOCATION"
            {
                if current_player_location_key.as_deref() != Some(to_entity_key) {
                    let authorized = context.selected_action.as_ref().is_some_and(|selected| {
                        selected.availability.available
                            && selected.allows_location_change()
                            && selected.target_location_key.as_deref() == Some(to_entity_key)
                            && context.allowed_actions.iter().any(|allowed| {
                                allowed.id == selected.id
                                    && allowed.availability.available
                                    && allowed.target_location_key.as_deref() == Some(to_entity_key)
                            })
                    });
                    if !authorized {
                        errors.push(format!("当前行动未授权玩家移动到地点：{to_entity_key}"));
                    }
                }

                let destination_status = context
                    .entities
                    .iter()
                    .find(|entity| {
                        entity.entity_type == "LOCATION" && entity.entity_key == to_entity_key
                    })
                    .map(|entity| entity.status.clone())
                    .or_else(|| {
                        proposed_entities.iter().find_map(|entity| {
                            let entity_type = entity
                                .get("entityType")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or_default()
                                .to_uppercase();
                            let entity_key = entity
                                .get("entityKey")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .unwrap_or_default();
                            if entity_type == "LOCATION" && entity_key == to_entity_key {
                                entity
                                    .get("status")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .map(str::to_uppercase)
                            } else {
                                None
                            }
                        })
                    })
                    .unwrap_or_else(|| "ACTIVE".to_string());

                if destination_status == "LOCKED"
                    && context
                        .selected_action
                        .as_ref()
                        .map(|action| !matches!(action.intent.as_str(), "risk" | "force_travel"))
                        .unwrap_or(true)
                {
                    errors.push(format!("未以高风险行动进入锁定地点：{to_entity_key}"));
                }

                let destination_declared = context.entities.iter().any(|entity| {
                    entity.entity_type == "LOCATION" && entity.entity_key == to_entity_key
                }) || proposed_keys
                    .contains(format!("LOCATION:{to_entity_key}").as_str());
                if !destination_declared {
                    errors.push(format!(
                        "状态 patch 引用了不存在的地点实体：{to_entity_key}"
                    ));
                }
            }
        }
    }

    errors
}

fn resolve_current_player_location_key(
    context: &NarrativePatchValidationContext,
    entity_by_id: &HashMap<i64, &InteractiveEntitySummaryDto>,
) -> Option<String> {
    let player = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == context.player_entity_key)?;
    context
        .relations
        .iter()
        .find(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        })
        .and_then(|relation| entity_by_id.get(&relation.to_entity_id))
        .filter(|entity| entity.entity_type == "LOCATION")
        .map(|entity| entity.entity_key.clone())
}

fn is_valid_task_status(status: &str) -> bool {
    matches!(
        status,
        "OPEN"
            | "ACTIVE"
            | "FOCUSED"
            | "BLOCKED"
            | "IN_PROGRESS"
            | "SUSPENDED"
            | "RESOLVED"
            | "COMPLETED"
            | "FAILED"
    )
}

fn entity_reference_exists(
    known_keys: &HashSet<String>,
    proposed_keys: &HashSet<String>,
    entity_type: &str,
    entity_key: &str,
) -> bool {
    if entity_type.trim().is_empty() || entity_key.trim().is_empty() {
        return false;
    }
    let key = format!(
        "{}:{}",
        entity_type.trim().to_uppercase(),
        entity_key.trim()
    );
    known_keys.contains(&key) || proposed_keys.contains(&key)
}

fn validate_playable_actor_identity_patch(identity: &Value, payload: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(payload_object) = payload.as_object() else {
        return errors;
    };

    let protected_fields = [
        "species",
        "bodyForm",
        "currentForm",
        "desiredForm",
        "selfConcept",
        "identity",
    ];

    for field in protected_fields {
        let Some(incoming) = payload_object.get(field) else {
            continue;
        };
        let Some(original) = identity.get(field) else {
            continue;
        };
        if original.is_null() || original == incoming {
            continue;
        }
        if let (Some(original_text), Some(incoming_text)) = (original.as_str(), incoming.as_str()) {
            if original_text.trim().is_empty() || original_text.eq_ignore_ascii_case(incoming_text)
            {
                continue;
            }
        }
        errors.push(format!(
            "状态 patch 试图改写主控角色身份字段 {field}，必须通过明确剧情事件和专门状态转换处理"
        ));
    }

    if let Some(tags) = identity.get("tags").and_then(Value::as_array) {
        let has_non_human_hint = tags.iter().filter_map(Value::as_str).any(|tag| {
            let normalized = tag.to_lowercase();
            normalized.contains("非人")
                || normalized.contains("动物")
                || normalized.contains("dog")
                || normalized.contains("pet")
                || normalized.contains("妖")
                || normalized.contains("ai")
        });
        if has_non_human_hint {
            let incoming_species = payload_object
                .get("species")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase();
            if matches!(
                incoming_species.as_str(),
                "human" | "人" | "人类" | "普通人类"
            ) {
                errors.push("状态 patch 不能把非人类/拟态主控角色重置为普通人类".to_string());
            }
        }
    }

    errors
}

// ─── 辅助函数 ───

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct ResolvedLocation {
    key: String,
    name: String,
    unlocked: bool,
    connected: bool,
}

fn resolve_current_location(
    context: &RuntimeActionResolverContext,
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    player: Option<&InteractiveEntitySummaryDto>,
) -> Option<InteractiveEntitySummaryDto> {
    if let Some(player) = player {
        if let Some(relation) = context.relations.iter().find(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        }) {
            if let Some(target) = entity_by_id.get(&relation.to_entity_id) {
                if target.entity_type == "LOCATION" {
                    return Some(target.clone());
                }
            }
        }
    }

    context
        .entities
        .iter()
        .find(|entity| {
            entity.entity_type == "LOCATION" && entity.name.trim() == context.current_scene.trim()
        })
        .cloned()
}

fn resolve_current_task_entity(
    context: &RuntimeActionResolverContext,
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    player: Option<&InteractiveEntitySummaryDto>,
) -> Option<InteractiveEntitySummaryDto> {
    if let Some(player) = player {
        if let Some(relation) = context.relations.iter().find(|relation| {
            relation.relation_type == "ACTOR_FOCUS_ON"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        }) {
            if let Some(target) = entity_by_id.get(&relation.to_entity_id) {
                if target.entity_type == "TASK"
                    && !matches!(
                        target.status.as_str(),
                        "COMPLETED" | "RESOLVED" | "FAILED" | "CANCELLED"
                    )
                {
                    return Some(target.clone());
                }
            }
        }
    }

    context
        .entities
        .iter()
        .find(|entity| {
            entity.entity_type == "TASK"
                && entity.name.trim() == context.current_task.trim()
                && !matches!(
                    entity.status.as_str(),
                    "COMPLETED" | "RESOLVED" | "FAILED" | "CANCELLED"
                )
        })
        .cloned()
}

fn resolve_visible_actor_keys(
    context: &RuntimeActionResolverContext,
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    current_location: Option<&InteractiveEntitySummaryDto>,
) -> HashSet<String> {
    let mut visible = HashSet::new();
    visible.insert(context.player_entity_key.clone());

    for entity in &context.entities {
        if entity.entity_type != "ACTOR" || entity.entity_key == context.player_entity_key {
            continue;
        }
        if !is_actor_visible(entity) {
            continue;
        }
        let same_location = current_location.map(|location| {
            context.relations.iter().any(|relation| {
                relation.relation_type == "ACTOR_AT"
                    && relation.status == "ACTIVE"
                    && relation.from_entity_id == entity.id
                    && entity_by_id
                        .get(&relation.to_entity_id)
                        .map(|target| target.entity_key.as_str())
                        == Some(location.entity_key.as_str())
            })
        });
        if same_location.unwrap_or(false) {
            visible.insert(entity.entity_key.clone());
        }
    }

    visible
}

fn resolve_connected_locations(
    context: &RuntimeActionResolverContext,
    current_location: Option<&InteractiveEntitySummaryDto>,
) -> Vec<ResolvedLocation> {
    let mut resolved = HashMap::new();
    let location_entities = context
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "LOCATION")
        .cloned()
        .collect::<Vec<_>>();
    let locations_by_id = location_entities
        .iter()
        .map(|entity| (entity.id, entity.clone()))
        .collect::<HashMap<_, _>>();

    if let Some(location) = current_location {
        resolved.insert(
            location.entity_key.clone(),
            ResolvedLocation {
                key: location.entity_key.clone(),
                name: location.name.clone(),
                unlocked: is_location_unlocked(location),
                connected: true,
            },
        );
    }

    if let Some(location) = current_location {
        for relation in &context.relations {
            if relation.relation_type != "LOCATION_CONNECTS"
                || relation.status != "ACTIVE"
                || relation.from_entity_id != location.id
            {
                continue;
            }
            if let Some(target) = locations_by_id.get(&relation.to_entity_id) {
                resolved.insert(
                    target.entity_key.clone(),
                    ResolvedLocation {
                        key: target.entity_key.clone(),
                        name: target.name.clone(),
                        unlocked: is_location_unlocked(target),
                        connected: true,
                    },
                );
            }
        }

        if let Some(keys) = location.payload.get("connectedLocationKeys") {
            for key in read_string_array_from_value(keys) {
                let target = location_entities
                    .iter()
                    .find(|entity| entity.entity_key == key);
                resolved.insert(
                    key.clone(),
                    ResolvedLocation {
                        key: key.clone(),
                        name: target
                            .map(|entity| entity.name.clone())
                            .unwrap_or_else(|| key.clone()),
                        unlocked: target.map(is_location_unlocked).unwrap_or(true),
                        connected: true,
                    },
                );
            }
        }

        let connection_names = location
            .payload
            .get("connectedLocationNames")
            .or_else(|| location.payload.get("connections"));
        if let Some(names) = connection_names {
            for name in read_string_array_from_value(names) {
                let target = location_entities.iter().find(|entity| entity.name == name);
                let key = target
                    .map(|entity| entity.entity_key.clone())
                    .unwrap_or_else(|| stable_text_key("location", name.as_str()));
                resolved.insert(
                    key.clone(),
                    ResolvedLocation {
                        key,
                        name: name.clone(),
                        unlocked: target.map(is_location_unlocked).unwrap_or(true),
                        connected: true,
                    },
                );
            }
        }
    }

    // Legacy worlds without a route graph can still use their declared region
    // list. Once an authored graph exists, missing edges must stay missing.
    if resolved.len() <= 1
        && !context
            .relations
            .iter()
            .any(|relation| relation.relation_type == "LOCATION_CONNECTS")
    {
        for region in &context.known_regions {
            let trimmed = region.trim();
            if trimmed.is_empty() || trimmed == context.current_scene.trim() {
                continue;
            }
            let target = location_entities
                .iter()
                .find(|entity| entity.name == trimmed);
            let key = target
                .map(|entity| entity.entity_key.clone())
                .unwrap_or_else(|| stable_text_key("location", trimmed));
            resolved.insert(
                key.clone(),
                ResolvedLocation {
                    key,
                    name: trimmed.to_string(),
                    unlocked: target.map(is_location_unlocked).unwrap_or(true),
                    connected: true,
                },
            );
        }
    }

    resolved.into_values().collect()
}

fn is_actor_visible(entity: &InteractiveEntitySummaryDto) -> bool {
    if matches!(entity.status.as_str(), "HIDDEN" | "DEAD" | "ABSENT") {
        return false;
    }
    if entity
        .payload
        .get("isVisible")
        .and_then(Value::as_bool)
        .is_some_and(|visible| !visible)
    {
        return false;
    }
    let visibility = entity
        .payload
        .get("visibility")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("VISIBLE")
        .to_uppercase();
    !matches!(visibility.as_str(), "HIDDEN" | "SECRET")
}

fn is_location_unlocked(entity: &InteractiveEntitySummaryDto) -> bool {
    if matches!(entity.status.as_str(), "LOCKED" | "HIDDEN" | "DESTROYED") {
        return false;
    }
    if entity
        .payload
        .get("isUnlocked")
        .and_then(Value::as_bool)
        .is_some_and(|unlocked| !unlocked)
    {
        return false;
    }
    if entity.payload.get("unlocked").and_then(Value::as_bool) == Some(false) {
        return false;
    }
    let visibility = entity
        .payload
        .get("visibility")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("VISIBLE")
        .to_uppercase();
    visibility != "HIDDEN"
}

fn read_string_array_from_value(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => {
                    let trimmed = text.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                }
                Value::Object(record) => record
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(ToOwned::to_owned),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn stable_text_key(prefix: &str, value: &str) -> String {
    let normalized = value.trim().to_lowercase();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    normalized.hash(&mut hasher);
    format!("{prefix}-{:x}", hasher.finish())
}

#[cfg(test)]
#[path = "free_input_patch_tests.rs"]
mod free_input_patch_tests;

#[cfg(test)]
mod action_selection_tests {
    use super::*;

    #[test]
    fn same_location_interactions_only_enumerate_the_current_site() {
        let mut context = resolver_context(&[]);
        for (id, kind, key, name, status) in [
            (1, "ACTOR", "actor-1", "主角", "ACTIVE"),
            (2, "LOCATION", "tea", "茶馆", "ACTIVE"),
            (3, "LOCATION", "remote", "远处街道", "ACTIVE"),
            (4, "LOCATION", "hidden", "未发现的密室", "HIDDEN"),
        ] {
            let mut entity = context.entities[0].clone();
            entity.id = id;
            entity.entity_type = kind.into();
            entity.entity_key = key.into();
            entity.name = name.into();
            entity.status = status.into();
            entity.payload = json!({});
            context.entities.push(entity);
        }
        context.relations.push(InteractiveRelationDto {
            id: 1,
            from_entity_id: 1,
            to_entity_id: 2,
            relation_type: "ACTOR_AT".into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        });
        let mut inspection = context
            .transition_rules
            .action_templates
            .iter()
            .find(|action| action.intent == "inspect_location")
            .unwrap()
            .clone();
        inspection.id = "authored_site_check_{targetKey}".into();
        context.transition_rules.action_templates = vec![inspection];
        let actions = resolve_dynamic_actions(&context);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].target_location_key.as_deref(), Some("tea"));
        assert_eq!(actions[0].kind, "INTERACT");
        assert!(actions[0].availability.available);
        assert!(actions[0].target_actor_key.is_none());
        assert!(actions[0].target_task_key.is_none());

        // Real current-site actions remain visible when their other conditions
        // fail; this is a binding restriction, not an availability filter.
        context.transition_rules.action_templates[0]
            .preconditions
            .push(
                serde_json::from_value(json!({"type":"TARGET_STATUS_IS","status":"OPEN"})).unwrap(),
            );
        let blocked = resolve_dynamic_actions(&context);
        assert_eq!(blocked.len(), 1);
        assert_eq!(blocked[0].target_location_key.as_deref(), Some("tea"));
        assert!(!blocked[0].availability.available);

        context.relations.clear();
        context.current_scene = "不存在的地点".into();
        assert!(resolve_dynamic_actions(&context).is_empty());
    }

    #[test]
    fn typed_runtime_properties_control_actions_without_default_refill() {
        let mut context = resolver_context(&[]);
        let mut player = context.entities[0].clone();
        player.entity_type = "ACTOR".into();
        player.entity_key = "actor-1".into();
        player.payload = json!({"isPlayable":true,"attributes":{"qi":0,"awake":false},"profile":{"stats":{"qi":9}}});
        context.entities.push(player);
        context.property_schemas.insert(
            "ACTOR".into(),
            crate::services::world_properties::parse_property_schema(&json!({"attributes":[
                {"key":"qi","name":"灵力","type":"number","default":10,"min":0,"max":20},
                {"key":"awake","name":"清醒","type":"boolean","default":true}
            ]}))
            .unwrap(),
        );
        context.transition_rules.action_templates=vec![serde_json::from_value(json!({"id":"meditate","name":"静坐","intent":"rest","kind":"SELF","labelTemplate":"静坐","preconditions":[{"type":"PLAYER_ATTRIBUTE_IS","attribute":"qi","value":0},{"type":"PLAYER_ATTRIBUTE_IS","attribute":"awake","status":"false"}],"effects":[]})).unwrap()];
        assert!(
            resolve_dynamic_actions(&context)
                .iter()
                .find(|action| action.id == "meditate")
                .unwrap()
                .availability
                .available
        );
        context.entities[1].payload["attributes"] = json!({});
        assert!(
            !resolve_dynamic_actions(&context)
                .iter()
                .find(|action| action.id == "meditate")
                .unwrap()
                .availability
                .available
        );
    }

    fn resolver_context(locked_ids: &[&str]) -> RuntimeActionResolverContext {
        RuntimeActionResolverContext {
            property_schemas: Default::default(),
            entities: vec![InteractiveEntitySummaryDto {
                id: 10,
                worldbook_id: 1,
                branch_id: 1,
                entity_type: "TASK".to_string(),
                entity_key: "task-1".to_string(),
                name: "钟声".to_string(),
                summary: None,
                status: "ACTIVE".to_string(),
                payload: json!({"eventLifecycle": {"lockedActionIds": locked_ids}}),
                last_state_kind: None,
                last_state_label: None,
                updated_at: None,
            }],
            relations: vec![],
            player_entity_key: "actor-1".to_string(),
            current_scene: "茶馆".to_string(),
            current_task: "钟声".to_string(),
            known_regions: vec![],
            transition_rules: crate::commands::state_machine::schema::default_transition_rules(),
        }
    }

    fn two_owned_item_context() -> RuntimeActionResolverContext {
        let mut context = resolver_context(&[]);
        for (id, entity_type, key, name) in [
            (1, "ACTOR", "actor-1", "主角"),
            (2, "ITEM", "tea", "温茶"),
            (3, "ITEM", "rope", "绳索"),
        ] {
            let mut entity = context.entities[0].clone();
            entity.id = id;
            entity.entity_type = entity_type.into();
            entity.entity_key = key.into();
            entity.name = name.into();
            entity.status = "ACTIVE".into();
            entity.payload = json!({"quantity":1});
            context.entities.push(entity);
        }
        context.relations = [2, 3]
            .into_iter()
            .map(|item_id| InteractiveRelationDto {
                id: item_id,
                from_entity_id: 1,
                to_entity_id: item_id,
                relation_type: "ACTOR_OWNS_ITEM".into(),
                status: "ACTIVE".into(),
                payload: json!({}),
                updated_at: None,
            })
            .collect();
        context.transition_rules.action_templates = vec![serde_json::from_value(json!({
            "id":"drink:{itemKey}","name":"喝茶","intent":"use","kind":"ITEM",
            "labelTemplate":"饮用{itemName}","preconditions":[
                {"type":"PLAYER_HAS_ITEM","itemKey":"tea"},
                {"type":"TARGET_ITEM_IS","itemKey":"tea"}
            ],"effects":[]
        }))
        .unwrap()];
        context
    }

    #[test]
    fn target_item_is_scopes_an_action_to_the_selected_item_not_any_owned_tool() {
        let mut context = two_owned_item_context();
        let actions = resolve_dynamic_actions(&context);
        assert_eq!(actions.len(), 1);
        let tea = actions
            .iter()
            .find(|action| action.target_item_key.as_deref() == Some("tea"))
            .unwrap();
        assert!(tea.availability.available);
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            None,
            Some("使用绳索"),
            Some("drink:rope"),
            Some("ITEM"),
            Some("rope"),
            &actions,
        )
        .is_err());

        // PLAYER_HAS_ITEM still means possessing a tool; it must not acquire
        // target restrictions that would break actions performed on other objects.
        context.transition_rules.action_templates[0]
            .preconditions
            .pop();
        let unrestricted = resolve_dynamic_actions(&context);
        assert_eq!(unrestricted.len(), 2);
        assert!(unrestricted
            .iter()
            .all(|action| action.availability.available));
    }

    #[test]
    fn target_item_is_rejects_missing_empty_and_inexact_item_keys() {
        for item_key in [None, Some(""), Some("  "), Some(" tea "), Some("TEA")] {
            let mut context = two_owned_item_context();
            context.transition_rules.action_templates[0].preconditions[1].item_key =
                item_key.map(str::to_string);
            let actions = resolve_dynamic_actions(&context);
            assert!(actions.is_empty(), "{item_key:?}");
        }
    }

    #[test]
    fn item_target_selectors_keep_only_their_matching_item_actions() {
        let mut context = two_owned_item_context();
        for (key, tag) in [("tea", "drink"), ("rope", "tool")] {
            context
                .entities
                .iter_mut()
                .find(|entity| entity.entity_key == key)
                .unwrap()
                .payload["tags"] = json!([tag]);
        }
        context.transition_rules.action_templates[0]
            .preconditions
            .push(serde_json::from_value(json!({"type":"TARGET_HAS_TAG","tag":"DRINK"})).unwrap());
        context.transition_rules.action_templates.push(
            serde_json::from_value(json!({
                "id":"tie:{itemKey}","name":"打结","intent":"use","kind":"ITEM",
                "labelTemplate":"使用{itemName}打结","preconditions":[
                    {"type":"TARGET_HAS_TAG","tag":"tool"},
                    {"type":"PLAYER_HAS_ITEM","itemKey":"tea"}
                ],"effects":[]
            }))
            .unwrap(),
        );
        let actions = resolve_dynamic_actions(&context);
        assert_eq!(
            actions
                .iter()
                .map(|action| action.id.as_str())
                .collect::<Vec<_>>(),
            ["drink:tea", "tie:rope"]
        );
        assert!(actions.iter().all(|action| action.availability.available));

        // Both explicit selectors must match. A matching item key cannot bypass
        // a required tag, and neither action is copied onto the unrelated item.
        context.transition_rules.action_templates[0].preconditions[2].tag = Some("tool".into());
        let actions = resolve_dynamic_actions(&context);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].id, "tie:rope");
        for invalid_tag in [None, Some(""), Some("  ")] {
            context.transition_rules.action_templates[1].preconditions[0].tag =
                invalid_tag.map(str::to_string);
            assert!(resolve_dynamic_actions(&context).is_empty());
        }
    }

    #[test]
    fn matching_item_actions_remain_disabled_when_resources_or_quantity_are_insufficient() {
        let mut context = two_owned_item_context();
        context
            .entities
            .iter_mut()
            .find(|entity| entity.entity_key == "actor-1")
            .unwrap()
            .payload = json!({"stamina":0});
        context.transition_rules.action_templates[0]
            .preconditions
            .push(
                serde_json::from_value(
                    json!({"type":"PLAYER_RESOURCE_GTE","resource":"stamina","value":5}),
                )
                .unwrap(),
            );
        context.transition_rules.action_templates.push(serde_json::from_value(json!({
            "id":"tie:{itemKey}","name":"打结","intent":"use","kind":"ITEM",
            "labelTemplate":"使用{itemName}打结","preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"rope"}],
            "effects":[{"type":"CONSUME_ITEM","amount":2}]
        })).unwrap());
        let actions = resolve_dynamic_actions(&context);
        assert_eq!(actions.len(), 2);
        let tea = actions
            .iter()
            .find(|action| action.id == "drink:tea")
            .unwrap();
        let rope = actions
            .iter()
            .find(|action| action.id == "tie:rope")
            .unwrap();
        assert!(!tea.availability.available);
        assert!(tea
            .availability
            .reasons
            .iter()
            .any(|reason| reason.contains("资源不足")));
        assert!(!rope.availability.available);
        assert!(rope
            .availability
            .reasons
            .iter()
            .any(|reason| reason.contains("数量不足")));
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            None,
            Some("使用绳索"),
            Some("tie:rope"),
            Some("ITEM"),
            Some("rope"),
            &actions
        )
        .is_err());
    }

    #[test]
    fn target_item_is_rejects_other_entity_types_and_no_target_even_with_matching_key() {
        let context = two_owned_item_context();
        let mut template = context.transition_rules.action_templates[0].clone();
        template.preconditions.remove(0);
        let mut target = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == "tea")
            .unwrap()
            .clone();
        fn available(
            template: &ActionTemplate,
            target: Option<&InteractiveEntitySummaryDto>,
        ) -> bool {
            evaluate_preconditions(
                template,
                None,
                target,
                None,
                &[],
                &[],
                &HashMap::new(),
                &HashSet::new(),
                &[],
                &HashMap::new(),
            )
            .available
        }
        assert!(available(&template, Some(&target)));
        assert!(!available(&template, None));
        for entity_type in ["ACTOR", "LOCATION", "TASK"] {
            target.entity_type = entity_type.into();
            assert!(!available(&template, Some(&target)), "{entity_type}");
        }
    }

    #[test]
    fn malformed_patch_containers_and_unsupported_work_are_rejected() {
        let resolver = resolver_context(&[]);
        let context = NarrativePatchValidationContext {
            entities: resolver.entities,
            relations: vec![],
            player_entity_key: "actor-1".into(),
            playable_actor_identity: json!({}),
            allowed_actions: vec![],
            selected_action: None,
        };
        for field in ["entities", "relations", "transitions"] {
            for value in [
                Value::Null,
                json!({}),
                json!("[]"),
                json!([null]),
                json!([1]),
                json!(["entity"]),
                json!([[]]),
            ] {
                let mut patch = json!({});
                patch[field] = value;
                assert!(
                    !validate_narrative_state_patch(&context, &patch).is_empty(),
                    "{patch}"
                );
            }
        }
        for patch in [
            json!({"entites":[]}),
            json!({"transitions":[{"entityKey":"task-1","to":"COMPLETED"}]}),
            json!({"flags":{"taskCompleted":true}}),
            json!({"flags":null}),
        ] {
            assert!(
                !validate_narrative_state_patch(&context, &patch).is_empty(),
                "{patch}"
            );
        }
        for patch in [
            json!({}),
            json!({"entities":[],"relations":[]}),
            json!({"entities":[],"relations":[],"transitions":[],"flags":{}}),
        ] {
            assert!(
                validate_narrative_state_patch(&context, &patch).is_empty(),
                "{patch}"
            );
        }
    }

    #[test]
    fn later_model_patch_cannot_resurrect_consumed_inventory() {
        let mut resolver = resolver_context(&[]);
        let mut item = resolver.entities[0].clone();
        item.entity_type = "ITEM".into();
        item.entity_key = "tea".into();
        item.status = "CONSUMED".into();
        item.payload = json!({"quantity":0});
        resolver.entities.push(item);
        let context = NarrativePatchValidationContext {
            entities: resolver.entities,
            relations: vec![],
            player_entity_key: "actor-1".into(),
            playable_actor_identity: json!({}),
            allowed_actions: vec![],
            selected_action: None,
        };
        for (status, payload) in [
            ("AVAILABLE", json!({"quantity":1})),
            ("CONSUMED", json!({"quantity":1})),
            ("ACTIVE", json!({})),
            ("CONSUMED", json!({"quantity":null})),
        ] {
            let errors = validate_narrative_state_patch(
                &context,
                &json!({"entities":[{"entityType":"ITEM","entityKey":"tea","name":"温茶","status":status,"payload":payload}]}),
            );
            assert!(
                errors.iter().any(|error| error.contains("已经消耗")),
                "{errors:?}"
            );
        }
        assert!(validate_narrative_state_patch(&context,&json!({"entities":[{"entityType":"ITEM","entityKey":"tea","name":"温茶","status":"CONSUMED","payload":{"description":"已喝完","quantity":0}}]})).is_empty());
    }

    fn choice(id: &str, label: &str, intent: &str) -> NarrativeChoiceDto {
        NarrativeChoiceDto {
            id: id.to_string(),
            label: label.to_string(),
            intent: intent.to_string(),
            difficulty: "低".to_string(),
            available: true,
            reasons: vec![],
        }
    }

    fn action(id: &str, target: Option<&str>, available: bool) -> RuntimeResolvedAction {
        RuntimeResolvedAction {
            id: id.to_string(),
            label: id.to_string(),
            intent: if target.is_some() { "talk" } else { "dialogue" }.to_string(),
            difficulty: "normal".to_string(),
            kind: if target.is_some() { "INTERACT" } else { "SELF" }.to_string(),
            target_location_key: None,
            target_location_name: None,
            target_actor_key: target.map(ToOwned::to_owned),
            target_actor_name: target.map(ToOwned::to_owned),
            target_item_key: None,
            target_item_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: target.is_none(),
            availability: RuntimeActionAvailability {
                available,
                reasons: if available {
                    vec![]
                } else {
                    vec!["事件锁定".to_string()]
                },
            },
        }
    }

    fn generated_probe(intent: &str, label: &str) -> ActionTemplate {
        serde_json::from_value(json!({
            "id": "probe", "name": "打听", "intent": intent, "kind": "INTERACT",
            "labelTemplate": label, "difficulty": "中", "isDialogueAction": false,
            "preconditions": [{"type": "SAME_LOCATION"}, {"type": "TARGET_VISIBLE"}], "effects": [],
        }))
        .unwrap()
    }

    fn probe_target() -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id: 4,
            worldbook_id: 2,
            branch_id: 3,
            entity_type: "ACTOR".into(),
            entity_key: "actor-4".into(),
            name: "陈广年".into(),
            summary: None,
            status: "ACTIVE".into(),
            payload: json!({}),
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }

    #[test]
    fn generated_probe_reaches_dialogue_intent_without_changing_target_or_availability() {
        let template = generated_probe("engage", "向{targetName}打听一件事");
        let target = probe_target();
        let resolved = build_dynamic_action(
            &template,
            Some(&target),
            RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        );
        assert_eq!(resolved.id, "probe");
        assert_eq!(resolved.label, "向陈广年打听一件事");
        assert_eq!(resolved.intent, "talk");
        assert_eq!(resolved.kind, "INTERACT");
        assert_eq!(resolved.target_actor_key.as_deref(), Some("actor-4"));
        assert!(
            !resolved.is_dialogue_action,
            "targeted conversation must not become the free-input action"
        );
        let selected = ensure_selected_action_allowed(
            "CHOICE",
            None,
            Some("陈广年，对不起"),
            Some("probe"),
            Some("ACTOR"),
            Some("actor-4"),
            &[resolved.clone()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.intent, "talk");
        assert_eq!(build_choice_set_from_actions(&[resolved]).len(), 1);
        let locked = build_dynamic_action(
            &template,
            Some(&target),
            RuntimeActionAvailability {
                available: false,
                reasons: vec!["事件锁定".into()],
            },
        );
        assert_eq!(locked.intent, "talk");
        assert_eq!(locked.availability.reasons, ["事件锁定"]);
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            None,
            Some("对不起"),
            Some("probe"),
            Some("ACTOR"),
            Some("actor-4"),
            &[locked]
        )
        .is_err());
    }

    #[test]
    fn generated_speak_label_uses_implicit_actor_target_and_preserves_effect_guard() {
        let mut template = generated_probe("engage", "和{targetName}说话");
        template.target_entity_type = None;
        let resolved = build_dynamic_action(
            &template,
            Some(&probe_target()),
            RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        );
        assert_eq!(resolved.intent, "talk");
        assert_eq!(resolved.target_actor_key.as_deref(), Some("actor-4"));
        assert!(!resolved.is_dialogue_action);
        template.effects.push(
            serde_json::from_value(json!({
                "type":"CONSUME_RESOURCE", "resource":"现金", "amount":10,
            }))
            .unwrap(),
        );
        assert_eq!(canonical_runtime_intent(&template), "engage");
    }

    #[test]
    fn physical_and_mixed_actor_actions_do_not_become_npc_dialogue() {
        for (intent, label) in [
            ("attack", "向{targetName}发出威胁"),
            ("trade", "与{targetName}交谈后买东西"),
            ("engage", "攻击{targetName}"),
            ("engage", "与{targetName}交易"),
            ("engage", "抓住{targetName}询问"),
            ("engage", "抓住{targetName}追问"),
            ("engage", "抓住{targetName}强迫他说话"),
            ("engage", "和{targetName}说话并交易"),
            ("attack", "追问{targetName}"),
            ("interact", "向{targetName}递交物品并交谈"),
            ("probe", "搜身后向{targetName}打听"),
            ("engage", "接近{targetName}"),
            ("engage", "talk to {targetName} and give a gift"),
        ] {
            assert_eq!(
                canonical_runtime_intent(&generated_probe(intent, label)),
                intent,
                "{label}"
            );
        }
        let mut target = probe_target();
        target.name = "打听先生".into();
        let action = build_dynamic_action(
            &generated_probe("engage", "靠近{targetName}"),
            Some(&target),
            RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        );
        assert_eq!(action.intent, "engage");
        for entity_type in ["TASK", "ITEM", "LOCATION"] {
            let mut template = generated_probe("engage", "打听{targetName}");
            template.target_entity_type = Some(entity_type.into());
            assert_eq!(canonical_runtime_intent(&template), "engage");
        }
        let mut costs_resources = generated_probe("engage", "向{targetName}打听");
        costs_resources.effects.push(
            serde_json::from_value(json!({
                "type": "CONSUME_RESOURCE", "resource": "现金", "amount": 10,
            }))
            .unwrap(),
        );
        assert_eq!(canonical_runtime_intent(&costs_resources), "engage");
    }

    #[test]
    fn unavailable_actions_explain_requirements_and_keep_custom_descriptions() {
        let mut template = generated_probe("engage", "追问{targetName}");
        let availability = |template: &ActionTemplate| {
            evaluate_preconditions(
                template,
                None,
                None,
                None,
                &[],
                &[],
                &HashMap::new(),
                &HashSet::new(),
                &[],
                &HashMap::new(),
            )
        };
        assert_eq!(
            availability(&template).reasons,
            ["需要先到达目标所在地点", "当前场景看不到该对象"]
        );
        template.preconditions[0].desc = Some("先去灯塔值班室找叶岚".into());
        assert_eq!(
            availability(&template).reasons,
            ["先去灯塔值班室找叶岚", "当前场景看不到该对象"]
        );
    }

    #[test]
    fn explicit_unmatched_action_never_falls_back_to_free_input() {
        let actions = [action("free_input", None, true)];
        let result = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("询问老陈"),
            Some("talk:actor-2"),
            Some("ACTOR"),
            Some("actor-2"),
            &actions,
        );
        assert!(result.is_err());
        assert!(ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("任意输入"),
            Some("stale-action"),
            None,
            None,
            &actions,
        )
        .is_err());
    }

    #[test]
    fn explicit_action_requires_the_exact_target_type_and_key() {
        let actions = [
            action("talk:actor-2", Some("actor-2"), true),
            action("free_input", None, true),
        ];
        for (target_type, target_key) in [
            (Some("ACTOR"), Some("actor-3")),
            (Some("LOCATION"), Some("actor-2")),
            (Some("UNKNOWN"), Some("actor-2")),
            (Some("ACTOR"), None),
            (None, Some("actor-2")),
        ] {
            assert!(ensure_selected_action_allowed(
                "DIALOGUE",
                None,
                Some("问他昨晚的钟声"),
                Some("talk:actor-2"),
                target_type,
                target_key,
                &actions,
            )
            .is_err());
        }
        assert!(ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("问他昨晚的钟声"),
            None,
            Some("ACTOR"),
            Some("actor-2"),
            &actions,
        )
        .is_err());
        let selected = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("问他昨晚的钟声"),
            Some("talk:actor-2"),
            Some("actor"),
            Some("actor-2"),
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.id, "talk:actor-2");
    }

    #[test]
    fn all_selection_paths_reject_locked_actions() {
        let actions = [
            action("talk:actor-2", Some("actor-2"), false),
            action("free_input", None, false),
        ];
        let explicit = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("问他昨晚的钟声"),
            Some("talk:actor-2"),
            Some("ACTOR"),
            Some("actor-2"),
            &actions,
        );
        let choice = ensure_selected_action_allowed(
            "CHOICE",
            Some("talk:actor-2"),
            None,
            None,
            None,
            None,
            &actions,
        );
        let free_input = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("继续说话"),
            None,
            None,
            None,
            &actions,
        );
        for result in [explicit, choice, free_input] {
            assert!(result.unwrap_err().contains("事件锁定"));
        }
    }

    #[test]
    fn untargeted_free_input_and_legacy_choices_still_work() {
        let actions = [
            action("talk:actor-2", Some("actor-2"), true),
            action("free_input", None, true),
        ];
        let free_input = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("看看周围"),
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(free_input.id, "free_input");
        let choice = ensure_selected_action_allowed(
            "CHOICE",
            Some("talk:actor-2"),
            None,
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(choice.id, "talk:actor-2");
    }

    #[test]
    fn self_action_id_needs_no_target_but_cannot_claim_an_unrelated_target() {
        let actions = [action("observe_current_scene", None, true)];
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            Some("观察当前地点"),
            None,
            Some("observe_current_scene"),
            None,
            None,
            &actions,
        )
        .is_ok());
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            Some("观察当前地点"),
            None,
            Some("observe_current_scene"),
            Some("ACTOR"),
            Some("actor-2"),
            &actions,
        )
        .is_err());
    }

    #[test]
    fn default_rules_allow_free_input_for_worlds_without_a_schema() {
        let actions = resolve_dynamic_actions(&resolver_context(&[]));
        let selected = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("听听钟声"),
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.id, "free_dialogue");
    }

    #[test]
    fn a_later_available_dialogue_template_is_not_shadowed_by_a_disabled_one() {
        let actions = [
            action("disabled_dialogue", None, false),
            action("allowed_dialogue", None, true),
        ];
        let selected = ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("继续说话"),
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.id, "allowed_dialogue");
    }

    #[test]
    fn old_choices_cannot_revive_locked_dynamic_actions_by_id_or_label() {
        let context = resolver_context(&["observe_current_scene"]);
        let mut actions = resolve_dynamic_actions(&context);
        let count = actions.len();
        merge_narrative_choice_actions(
            &mut actions,
            &[
                choice("observe_current_scene", "旧的观察选项", "observe"),
                choice("old_choice", "观察当前地点", "observe"),
            ],
            &context,
        );
        assert_eq!(actions.len(), count);
        for selection in ["observe_current_scene", "观察当前地点"] {
            assert!(ensure_selected_action_allowed(
                "CHOICE",
                Some(selection),
                None,
                None,
                None,
                None,
                &actions,
            )
            .unwrap_err()
            .contains("锁定"));
        }
        assert!(ensure_selected_action_allowed(
            "DIALOGUE",
            None,
            Some("再观察一下"),
            Some("observe_current_scene"),
            None,
            None,
            &actions,
        )
        .unwrap_err()
        .contains("锁定"));
    }

    #[test]
    fn an_old_template_choice_cannot_restore_a_missing_target() {
        let context = resolver_context(&[]);
        let mut actions = resolve_dynamic_actions(&context);
        merge_narrative_choice_actions(
            &mut actions,
            &[choice(
                "travel_location-gone",
                "前往已经消失的码头",
                "travel",
            )],
            &context,
        );
        assert!(actions
            .iter()
            .all(|action| action.id != "travel_location-gone"));
        assert!(ensure_selected_action_allowed(
            "CHOICE",
            Some("前往已经消失的码头"),
            None,
            None,
            None,
            None,
            &actions,
        )
        .is_err());
    }

    #[test]
    fn authored_choices_obey_current_id_intent_and_kind_locks() {
        for lock in ["story_choice", "travel", "LOCATION", "NARRATIVE_CHOICE"] {
            let context = resolver_context(&[lock]);
            let mut actions = resolve_dynamic_actions(&context);
            merge_narrative_choice_actions(
                &mut actions,
                &[choice("story_choice", "循着钟声离开茶馆", "travel")],
                &context,
            );
            assert!(ensure_selected_action_allowed(
                "CHOICE",
                Some("story_choice"),
                None,
                None,
                None,
                None,
                &actions,
            )
            .unwrap_err()
            .contains("锁定"));
        }
    }

    #[test]
    fn an_unlocked_authored_story_choice_remains_selectable() {
        let context = resolver_context(&[]);
        let mut actions = resolve_dynamic_actions(&context);
        merge_narrative_choice_actions(
            &mut actions,
            &[choice("story_choice", "追问钟声背后的故事", "investigate")],
            &context,
        );
        let selected = ensure_selected_action_allowed(
            "CHOICE",
            Some("story_choice"),
            None,
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(selected.kind, "NARRATIVE_CHOICE");
    }

    #[test]
    fn playable_recommendations_exclude_unbound_intents_without_reviving_disabled_actions() {
        let context = resolver_context(&["observe_current_scene"]);
        let mut actions = resolve_dynamic_actions(&context);
        let expected = build_choice_set_from_actions(&actions);
        let raw_choices = vec![
            choice("find_38head", "去维修间找38专用头", "找专用头并充电"),
            choice("free_recharge", "补满所有电量", "recharge"),
            choice("observe_current_scene", "观察当前地点", "observe"),
        ];
        let original = serde_json::to_value(&raw_choices).unwrap();
        merge_narrative_choice_actions(&mut actions, &raw_choices, &context);
        let recommendations = build_choice_set_from_actions(&actions);
        assert_eq!(
            serde_json::to_value(&recommendations).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        let observe = recommendations
            .iter()
            .find(|choice| choice.id == "observe_current_scene")
            .unwrap();
        assert!(!observe.available);
        assert!(!observe.reasons.is_empty());
        assert!(!recommendations
            .iter()
            .any(|choice| matches!(choice.id.as_str(), "find_38head" | "free_recharge")));
        // Old stored choices and raw responses are not rewritten. Direct legacy
        // selection remains compatible with the separate no-state-change guard.
        assert_eq!(serde_json::to_value(&raw_choices).unwrap(), original);
        let legacy = ensure_selected_action_allowed(
            "CHOICE",
            Some("find_38head"),
            None,
            None,
            None,
            None,
            &actions,
        )
        .unwrap()
        .unwrap();
        assert_eq!(legacy.kind, "NARRATIVE_CHOICE");
        assert!(!legacy.allows_location_change());
    }
}
