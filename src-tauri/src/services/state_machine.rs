use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use crate::models::{
    ActionTemplate, ActionTemplateKind, InteractiveEntitySummaryDto, InteractiveRelationDto,
    NarrativeChoiceDto, PreconditionType, TransitionRules,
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
        self.kind == "NARRATIVE_CHOICE"
            || matches!(self.intent.as_str(), "travel" | "force_travel" | "risk")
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
                    );
                    actions.push(build_dynamic_action(template, Some(entity), availability));
                }
            }
            ActionTemplateKind::Location => {
                for location in &connected_locations {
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
                    );
                    actions.push(build_dynamic_action(template, Some(item), availability));
                }
            }
        }
    }

    // Apply event lifecycle locks
    let locked_ids: HashSet<String> = event_lifecycle
        .locked_action_ids
        .iter()
        .map(|id| id.to_lowercase())
        .collect();

    actions
        .into_iter()
        .map(|mut action| {
            if !locked_ids.is_empty() {
                let id_lower = action.id.to_lowercase();
                let intent_lower = action.intent.to_lowercase();
                let kind_lower = action.kind.to_lowercase();
                if locked_ids.contains(&id_lower)
                    || locked_ids.contains(&intent_lower)
                    || locked_ids.contains(&kind_lower)
                {
                    action.availability.available = false;
                    action
                        .availability
                        .reasons
                        .push("当前事件暂时锁定了这类行动".to_string());
                }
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

pub fn build_choice_set_from_actions(actions: &[RuntimeResolvedAction]) -> Vec<NarrativeChoiceDto> {
    actions
        .iter()
        .filter(|action| !action.is_dialogue_action)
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
    if let Some(action) = find_explicit_action(actions, action_id, target_entity_type, target_entity_key) {
        if !action.availability.available {
            let reasons = if action.availability.reasons.is_empty() {
                "当前行动不可用".to_string()
            } else {
                action.availability.reasons.join("；")
            };
            return Err(format!("当前行动不可用：{}。{}", action.label, reasons));
        }
        return Ok(Some(action));
    }

    if !custom_text.is_empty() || normalized_mode == "DIALOGUE" {
        let dialogue_allowed = actions.iter().find(|action| action.is_dialogue_action);
        if custom_text.is_empty() {
            return Err("自由输入模式下至少需要一段输入".to_string());
        }
        return dialogue_allowed
            .cloned()
            .ok_or_else(|| "当前状态不允许进行自由输入".to_string())
            .map(Some);
    }

    let selected = selected_choice
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "选择行动模式下必须提供一个允许的动作".to_string())?;
    let selected_key = normalize_action_match_text(selected);
    actions
        .iter()
        .find(|action| action_matches_selection(action, selected, selected_key.as_str()))
        .cloned()
        .map(Some)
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
        })
}

fn find_explicit_action(
    actions: &[RuntimeResolvedAction],
    action_id: Option<&str>,
    target_entity_type: Option<&str>,
    target_entity_key: Option<&str>,
) -> Option<RuntimeResolvedAction> {
    let action_id = action_id.map(str::trim).filter(|value| !value.is_empty())?;
    let target_key = target_entity_key.map(str::trim).filter(|value| !value.is_empty());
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
                Some("TASK") | Some("EVENT") => action.target_task_key.as_deref() == Some(target_key),
                Some("ITEM") => action.target_item_key.as_deref() == Some(target_key),
                _ => {
                    action.target_actor_key.as_deref() == Some(target_key)
                        || action.target_location_key.as_deref() == Some(target_key)
                        || action.target_task_key.as_deref() == Some(target_key)
                        || action.target_item_key.as_deref() == Some(target_key)
                }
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
                    '🎯'
                        | '📍'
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
                let required_value = precondition
                    .value
                    .as_ref()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                let actual = player
                    .and_then(|p| p.payload.get(resource_key))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                actual < required_value
            }
            PreconditionType::PlayerAttributeIs => {
                let attr_key = precondition.attribute.as_deref().unwrap_or("");
                let required_val = precondition.status.as_deref().unwrap_or("");
                let actual = player
                    .and_then(|p| p.payload.get(attr_key))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                actual.to_uppercase() != required_val.to_uppercase()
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
                                        .map(|e| e.entity_key == item_key)
                                        .unwrap_or(false)
                            })
                        })
                        .unwrap_or(false);
                    !has
                } else {
                    false // ITEM kind auto-binds, no explicit check needed
                }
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
            PreconditionType::TargetHasTag => {
                let required_tag = precondition.tag.as_deref().unwrap_or("");
                target
                    .map(|t| {
                        let tags = t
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
            reasons.push(
                desc.unwrap_or_else(|| format!("{:?} 条件不满足", precondition.condition_type)),
            );
        }
    }

    RuntimeActionAvailability {
        available: reasons.is_empty(),
        reasons,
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

    let kind_str = match template.kind {
        ActionTemplateKind::ActionSelf => "SELF",
        ActionTemplateKind::Interact => "INTERACT",
        ActionTemplateKind::Location => "LOCATION",
        ActionTemplateKind::Item => "ITEM",
    };

    RuntimeResolvedAction {
        id,
        label,
        intent: template.intent.clone(),
        difficulty: template.difficulty.clone(),
        kind: kind_str.to_string(),
        target_location_key: if template.kind == ActionTemplateKind::Location {
            Some(target_key.clone())
        } else {
            None
        },
        target_location_name: if template.kind == ActionTemplateKind::Location {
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
        .filter(|e| e.entity_type == "ITEM" && item_ids.contains(&e.id))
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

    let locked_action_ids = nested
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
    let current_player_location_key =
        resolve_current_player_location_key(context, &entity_by_id);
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
                let allowed_targets = context
                    .allowed_actions
                    .iter()
                    .filter(|action| action.allows_location_change())
                    .filter_map(|action| action.target_location_key.clone())
                    .collect::<HashSet<_>>();

                if let Some(selected_action) = &context.selected_action {
                    if !selected_action.allows_location_change() {
                        let is_restating_current_location =
                            current_player_location_key.as_deref() == Some(to_entity_key);
                        if selected_action.target_location_key.as_deref() != Some(to_entity_key)
                            && !is_restating_current_location
                        {
                            errors.push(format!("当前行动不允许把玩家移动到 {to_entity_key}"));
                        }
                    }
                }

                if !allowed_targets.is_empty() && !allowed_targets.contains(to_entity_key) {
                    errors.push(format!(
                        "状态 patch 试图把玩家移动到未授权地点：{to_entity_key}"
                    ));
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
    let key = format!("{}:{}", entity_type.trim().to_uppercase(), entity_key.trim());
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
            if original_text.trim().is_empty() || original_text.eq_ignore_ascii_case(incoming_text) {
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
                if target.entity_type == "TASK" {
                    return Some(target.clone());
                }
            }
        }
    }

    context
        .entities
        .iter()
        .find(|entity| {
            entity.entity_type == "TASK" && entity.name.trim() == context.current_task.trim()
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

    if resolved.len() <= 1 {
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
