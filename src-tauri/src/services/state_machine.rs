use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use crate::models::{InteractiveEntitySummaryDto, InteractiveRelationDto, NarrativeChoiceDto};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeActionKind {
    Observe,
    Engage,
    Travel,
    Risk,
    Dialogue,
}

impl RuntimeActionKind {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Observe => "OBSERVE",
            Self::Engage => "ENGAGE",
            Self::Travel => "TRAVEL",
            Self::Risk => "RISK",
            Self::Dialogue => "DIALOGUE",
        }
    }
}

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
    pub kind: RuntimeActionKind,
    pub target_location_key: Option<String>,
    pub target_location_name: Option<String>,
    pub target_actor_key: Option<String>,
    pub target_actor_name: Option<String>,
    pub availability: RuntimeActionAvailability,
}

impl RuntimeResolvedAction {
    pub fn to_prompt_value(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "intent": self.intent,
            "difficulty": self.difficulty,
            "kind": self.kind.as_str(),
            "targetLocationKey": self.target_location_key,
            "targetLocationName": self.target_location_name,
            "targetActorKey": self.target_actor_key,
            "targetActorName": self.target_actor_name,
            "available": self.availability.available,
            "reasons": self.availability.reasons,
        })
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
}

#[derive(Debug, Clone)]
pub struct NarrativePatchValidationContext {
    pub entities: Vec<InteractiveEntitySummaryDto>,
    pub player_entity_key: String,
    pub allowed_actions: Vec<RuntimeResolvedAction>,
    pub selected_action: Option<RuntimeResolvedAction>,
}

pub fn resolve_action_catalog(context: &RuntimeActionResolverContext) -> Vec<RuntimeResolvedAction> {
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
    let event_lifecycle = derive_event_lifecycle(current_task_entity.as_ref().map(|entity| &entity.payload));
    let visible_actor_keys = resolve_visible_actor_keys(context, &entity_by_id, current_location.as_ref());
    let connected_locations = resolve_connected_locations(context, current_location.as_ref());

    let current_scene_label = current_location
        .as_ref()
        .map(|entity| entity.name.clone())
        .unwrap_or_else(|| context.current_scene.clone());
    let current_task_label = normalize_text(context.current_task.as_str(), "当前冲突");

    let mut actions = vec![
        RuntimeResolvedAction {
            id: "observe".to_string(),
            label: format!(
                "留在{}继续观察，拆解“{}”里的关键线索",
                current_scene_label,
                truncate_task(current_task_label.as_str())
            ),
            intent: "observe".to_string(),
            difficulty: "低".to_string(),
            kind: RuntimeActionKind::Observe,
            target_location_key: current_location.as_ref().map(|entity| entity.entity_key.clone()),
            target_location_name: Some(current_scene_label.clone()),
            target_actor_key: None,
            target_actor_name: None,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        },
        RuntimeResolvedAction {
            id: "dialogue.free-input".to_string(),
            label: format!(
                "围绕“{}”自由试探、提问或施压",
                truncate_task(current_task_label.as_str())
            ),
            intent: "dialogue".to_string(),
            difficulty: "中".to_string(),
            kind: RuntimeActionKind::Dialogue,
            target_location_key: current_location.as_ref().map(|entity| entity.entity_key.clone()),
            target_location_name: Some(current_scene_label.clone()),
            target_actor_key: None,
            target_actor_name: None,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        },
    ];

    for entity in &context.entities {
        if entity.entity_type != "ACTOR" || entity.entity_key == context.player_entity_key {
            continue;
        }
        if !visible_actor_keys.contains(entity.entity_key.as_str()) {
            continue;
        }
        actions.push(RuntimeResolvedAction {
            id: format!("engage:{}", entity.entity_key),
            label: format!(
                "主动接触{}，尝试为“{}”打开突破口",
                entity.name,
                truncate_task(current_task_label.as_str())
            ),
            intent: "engage".to_string(),
            difficulty: "中".to_string(),
            kind: RuntimeActionKind::Engage,
            target_location_key: None,
            target_location_name: None,
            target_actor_key: Some(entity.entity_key.clone()),
            target_actor_name: Some(entity.name.clone()),
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        });
    }

    for location in &connected_locations {
        if current_location
            .as_ref()
            .map(|entity| entity.entity_key.as_str())
            == Some(location.key.as_str())
        {
            continue;
        }
        let kind = if location.unlocked {
            RuntimeActionKind::Travel
        } else {
            RuntimeActionKind::Risk
        };
        actions.push(RuntimeResolvedAction {
            id: format!(
                "{}:{}",
                if kind == RuntimeActionKind::Travel {
                    "travel"
                } else {
                    "risk"
                },
                location.key
            ),
            label: if kind == RuntimeActionKind::Travel {
                format!(
                    "前往{}推进，主动改变位置以逼近“{}”",
                    location.name,
                    truncate_task(current_task_label.as_str())
                )
            } else {
                format!(
                    "冒险前往{}，顶着未知阻力逼近“{}”",
                    location.name,
                    truncate_task(current_task_label.as_str())
                )
            },
            intent: if kind == RuntimeActionKind::Travel {
                "travel".to_string()
            } else {
                "risk".to_string()
            },
            difficulty: if kind == RuntimeActionKind::Travel {
                "中".to_string()
            } else {
                "高".to_string()
            },
            kind,
            target_location_key: Some(location.key.clone()),
            target_location_name: Some(location.name.clone()),
            target_actor_key: None,
            target_actor_name: None,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        });
    }

    if !actions
        .iter()
        .any(|action| action.kind == RuntimeActionKind::Risk)
    {
        actions.push(RuntimeResolvedAction {
            id: "risk:frontier".to_string(),
            label: format!(
                "主动承担更高风险，强行逼近“{}”的核心真相",
                truncate_task(current_task_label.as_str())
            ),
            intent: "risk".to_string(),
            difficulty: "高".to_string(),
            kind: RuntimeActionKind::Risk,
            target_location_key: current_location.as_ref().map(|entity| entity.entity_key.clone()),
            target_location_name: Some(current_scene_label),
            target_actor_key: None,
            target_actor_name: None,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        });
    }

    actions
        .into_iter()
        .map(|action| {
            let mut reasons = Vec::new();
            let locked_action_ids: HashSet<String> =
                event_lifecycle.locked_action_ids.iter().cloned().collect();
            if locked_action_ids.contains(action.id.to_lowercase().as_str())
                || locked_action_ids.contains(action.intent.to_lowercase().as_str())
                || locked_action_ids.contains(action.kind.as_str().to_lowercase().as_str())
            {
                reasons.push("当前事件暂时锁定了这类行动".to_string());
            }

            if action.kind == RuntimeActionKind::Engage {
                if let Some(target_actor_key) = action.target_actor_key.as_deref() {
                    if !visible_actor_keys.contains(target_actor_key) {
                        reasons.push("目标角色当前不可见，无法直接接触".to_string());
                    }
                }
            }

            if action.kind == RuntimeActionKind::Travel || action.kind == RuntimeActionKind::Risk {
                if let Some(target_key) = action.target_location_key.as_deref() {
                    let target = connected_locations
                        .iter()
                        .find(|location| location.key == target_key);
                    if let Some(location) = target {
                        if !location.connected {
                            reasons.push("当前位置没有通往该地点的可用连接".to_string());
                        }
                        if action.kind == RuntimeActionKind::Travel && !location.unlocked {
                            reasons.push("该地点尚未解锁，只能以高风险方式接近".to_string());
                        }
                    } else {
                        reasons.push("目标地点当前不可达".to_string());
                    }
                }
            }

            if current_location.is_none() {
                reasons.push("当前无法确认玩家所处地点".to_string());
            }

            RuntimeResolvedAction {
                availability: RuntimeActionAvailability {
                    available: reasons.is_empty(),
                    reasons,
                },
                ..action
            }
        })
        .collect()
}

pub fn resolve_available_actions(
    context: &RuntimeActionResolverContext,
) -> Vec<RuntimeResolvedAction> {
    resolve_action_catalog(context)
        .into_iter()
        .filter(|action| action.availability.available)
        .collect()
}

pub fn build_choice_set_from_actions(
    actions: &[RuntimeResolvedAction],
) -> Vec<NarrativeChoiceDto> {
    actions
        .iter()
        .filter(|action| action.kind != RuntimeActionKind::Dialogue)
        .map(|action| NarrativeChoiceDto {
            id: action.id.clone(),
            label: action.label.clone(),
            intent: action.intent.clone(),
            difficulty: action.difficulty.clone(),
        })
        .collect()
}

pub fn ensure_selected_action_allowed(
    mode: &str,
    selected_choice: Option<&str>,
    custom_input: Option<&str>,
    actions: &[RuntimeResolvedAction],
) -> Result<Option<RuntimeResolvedAction>, String> {
    let normalized_mode = mode.trim().to_uppercase();
    if normalized_mode == "DIALOGUE" {
        let dialogue_allowed = actions
            .iter()
            .find(|action| action.id == "dialogue.free-input");
        if custom_input.map(str::trim).unwrap_or_default().is_empty() {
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
    actions
        .iter()
        .find(|action| action.id == selected || action.label == selected)
        .cloned()
        .ok_or_else(|| {
            let labels = actions
                .iter()
                .filter(|action| action.kind != RuntimeActionKind::Dialogue)
                .map(|action| action.label.clone())
                .collect::<Vec<_>>()
                .join(" / ");
            format!("当前动作不在允许列表中。可用行动：{labels}")
        })
        .map(Some)
}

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
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            root.and_then(|record| record.get("activeEventKey"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        });

    let phase = nested
        .and_then(|record| record.get("phase"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

    let cooldown_until = nested
        .and_then(|record| record.get("cooldownUntil"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);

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

            if relation_type == "ACTOR_AT"
                && from_entity_type == "ACTOR"
                && from_entity_key == context.player_entity_key
                && to_entity_type == "LOCATION"
            {
                let allowed_targets = context
                    .allowed_actions
                    .iter()
                    .filter(|action| {
                        action.kind == RuntimeActionKind::Travel
                            || action.kind == RuntimeActionKind::Risk
                    })
                    .filter_map(|action| action.target_location_key.clone())
                    .collect::<HashSet<_>>();

                if let Some(selected_action) = &context.selected_action {
                    if matches!(
                        selected_action.kind,
                        RuntimeActionKind::Observe
                            | RuntimeActionKind::Engage
                            | RuntimeActionKind::Dialogue
                    ) {
                        if selected_action.target_location_key.as_deref() != Some(to_entity_key) {
                            errors.push(format!("当前行动不允许把玩家移动到 {to_entity_key}"));
                        }
                    }
                }

                if !allowed_targets.is_empty() && !allowed_targets.contains(to_entity_key) {
                    errors.push(format!("状态 patch 试图把玩家移动到未授权地点：{to_entity_key}"));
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
                        .map(|action| action.kind != RuntimeActionKind::Risk)
                        .unwrap_or(true)
                {
                    errors.push(format!("未以高风险行动进入锁定地点：{to_entity_key}"));
                }

                let destination_declared = context.entities.iter().any(|entity| {
                    entity.entity_type == "LOCATION" && entity.entity_key == to_entity_key
                }) || proposed_keys.contains(format!("LOCATION:{to_entity_key}").as_str());
                if !destination_declared {
                    errors.push(format!("状态 patch 引用了不存在的地点实体：{to_entity_key}"));
                }
            }
        }
    }

    errors
}

#[derive(Debug, Clone)]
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
            entity.entity_type == "LOCATION"
                && entity.name.trim() == context.current_scene.trim()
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
                        name: target.map(|entity| entity.name.clone()).unwrap_or_else(|| key.clone()),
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
            let target = location_entities.iter().find(|entity| entity.name == trimmed);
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

fn truncate_task(task: &str) -> String {
    let chars = task.chars().collect::<Vec<_>>();
    if chars.len() > 28 {
        chars.into_iter().take(28).collect::<String>() + "..."
    } else {
        task.to_string()
    }
}

fn normalize_text(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}
