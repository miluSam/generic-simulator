use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use tauri::State;

use crate::{
    app_state::AppState,
    commands::state_machine::{
        graph::{load_entities, load_relations, resolve_branch_id},
        schema::{default_transition_rules, get_world_state_schema},
    },
    models::{
        InteractionActionDto, InteractionActionGroupDto, InteractionEntityDto,
        InteractiveEntitySummaryDto, InteractiveRelationDto, SceneInteractionModelDto,
        SceneInteractionsInput,
    },
    services::state_machine::{
        derive_event_lifecycle, resolve_dynamic_actions, RuntimeActionResolverContext,
        RuntimeResolvedAction,
    },
};

#[tauri::command]
pub fn get_scene_interactions(
    state: State<'_, AppState>,
    input: SceneInteractionsInput,
) -> Result<SceneInteractionModelDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    build_scene_interactions(&connection, input.worldbook_id, input.branch_id)
}

pub(crate) fn build_scene_interactions(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<SceneInteractionModelDto, String> {
    let branch_id = resolve_branch_id(connection, worldbook_id, branch_id)?;
    let latest_state = load_latest_state_brief(connection, worldbook_id, branch_id)?;
    let entities = load_entities(connection, worldbook_id, branch_id)?;
    let relations = load_relations(connection, worldbook_id, branch_id)?;
    let entity_by_id = entities
        .iter()
        .cloned()
        .map(|entity| (entity.id, entity))
        .collect::<HashMap<_, _>>();
    let player_key = load_player_entity_key(connection, worldbook_id)
        .unwrap_or_else(|| "actor-1".to_string());
    let player = entities
        .iter()
        .find(|entity| entity.entity_key == player_key)
        .cloned();
    let current_location =
        resolve_current_location(&entities, &relations, &entity_by_id, player.as_ref(), &latest_state.current_scene);
    let visible_actors = resolve_visible_actors(&entities, &relations, current_location.as_ref(), &player_key);
    let active_events = resolve_active_events(&entities, &relations, &entity_by_id, player.as_ref(), current_location.as_ref(), &latest_state.current_task);
    let exits = resolve_exits(&entities, &relations, current_location.as_ref());
    let usable_items = resolve_usable_items(&entities, &relations, &entity_by_id, player.as_ref());
    let world_schema = latest_state
        .worldbook_version_id
        .and_then(|version_id| get_world_state_schema(connection, version_id).ok());
    let transition_rules = world_schema.as_ref()
        .map(|schema| schema.transition_rules.clone())
        .unwrap_or_else(default_transition_rules);

    let actions = resolve_dynamic_actions(&RuntimeActionResolverContext {
        property_schemas: world_schema.as_ref().and_then(|schema| crate::services::world_properties::schema_map(&schema.entity_types).ok()).unwrap_or_default(),
        entities: entities.clone(),
        relations: relations.clone(),
        player_entity_key: player_key,
        current_scene: latest_state.current_scene.clone(),
        current_task: latest_state.current_task.clone(),
        known_regions: Vec::new(),
        transition_rules,
    });
    let action_groups = group_actions(&actions, current_location.as_ref());
    let lifecycle = active_events
        .first()
        .map(|event| derive_event_lifecycle(Some(&event.payload)))
        .unwrap_or_else(|| derive_event_lifecycle(None));
    let free_input_allowed = active_events
        .first()
        .and_then(|event| event.payload.get("lifecycle"))
        .and_then(|lifecycle| lifecycle.get("freeInputAllowed"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mode = active_events
        .first()
        .and_then(|event| event.payload.get("lifecycle"))
        .and_then(|lifecycle| lifecycle.get("interactionMode"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            if lifecycle.status == "LOCKED" || !lifecycle.locked_action_ids.is_empty() {
                "EVENT_LOCKED".to_string()
            } else {
                "FREE_ROAM".to_string()
            }
        });
    let locked_reason = if free_input_allowed {
        None
    } else {
        Some("当前事件暂时锁定自由输入".to_string())
    };

    let mut scene = SceneInteractionModelDto {
        worldbook_id,
        branch_id,
        mode,
        location: current_location.as_ref().map(to_interaction_entity),
        visible_actors: visible_actors.iter().map(to_interaction_entity).collect(),
        active_events: active_events.iter().map(to_interaction_entity).collect(),
        exits: exits.iter().map(to_interaction_entity).collect(),
        usable_items: usable_items.iter().map(to_interaction_entity).collect(),
        free_input_allowed,
        locked_reason,
        action_groups,
    };
    let has_item_record_actions = scene.action_groups.iter().flat_map(|group| &group.actions)
        .any(|action| crate::services::state_machine::is_item_record_action_id(&action.id));
    if has_item_record_actions {
        let has_narrative_node: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM NarrativeNode WHERE worldbookId = ?1 AND branchId = ?2)",
            params![worldbook_id, branch_id],
            |row| row.get(0),
        ).map_err(|error| format!("读取开场状态失败：{error}"))?;
        for action in scene.action_groups.iter_mut().flat_map(|group| &mut group.actions) {
            if let Err(reason) = crate::services::state_machine::validate_item_record_opening(
                Some(&action.id), has_narrative_node,
            ) {
                action.available = false;
                action.reasons.push(reason);
            }
        }
    }
    if crate::services::state_machine::has_local_turn_event_gate(&scene) {
        for action in scene.action_groups.iter_mut().flat_map(|group| &mut group.actions) {
            if crate::services::state_machine::is_item_record_action_id(&action.id) {
                action.available = false;
                action.reasons.push("当前事件暂时不允许查看物品资料".into());
            }
        }
    }
    Ok(scene)
}

#[derive(Debug, Clone)]
struct LatestStateBrief {
    worldbook_version_id: Option<i64>,
    current_scene: String,
    current_task: String,
}

fn load_latest_state_brief(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<LatestStateBrief, String> {
    connection
        .query_row(
            r#"
            SELECT worldbookVersionId, currentScene, currentTask
            FROM SimulationState
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY createdAt DESC, id DESC
            LIMIT 1
            "#,
            params![worldbook_id, branch_id],
            |row| {
                Ok(LatestStateBrief {
                    worldbook_version_id: row.get(0)?,
                    current_scene: row.get::<_, Option<String>>(1)?.unwrap_or_else(|| "主场景".to_string()),
                    current_task: row.get::<_, Option<String>>(2)?.unwrap_or_else(|| "自由活动".to_string()),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取最新世界状态失败：{error}"))?
        .ok_or_else(|| "当前世界还没有可用状态".to_string())
}

fn load_player_entity_key(connection: &Connection, worldbook_id: i64) -> Option<String> {
    connection
        .query_row(
            r#"SELECT 'actor-' || id FROM Actor WHERE worldbookId = ?1 AND isPlayable = 1 LIMIT 1"#,
            [worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .ok()
}

fn resolve_current_location(
    entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    player: Option<&InteractiveEntitySummaryDto>,
    current_scene: &str,
) -> Option<InteractiveEntitySummaryDto> {
    if let Some(player) = player {
        if let Some(relation) = relations.iter().find(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        }) {
            if let Some(location) = entity_by_id.get(&relation.to_entity_id) {
                if location.entity_type == "LOCATION" {
                    return Some(location.clone());
                }
            }
        }
    }
    entities
        .iter()
        .find(|entity| entity.entity_type == "LOCATION" && entity.name.trim() == current_scene.trim())
        .cloned()
}

fn resolve_visible_actors(
    entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    current_location: Option<&InteractiveEntitySummaryDto>,
    player_key: &str,
) -> Vec<InteractiveEntitySummaryDto> {
    let Some(location) = current_location else {
        return Vec::new();
    };
    let actor_ids = relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.to_entity_id == location.id
        })
        .map(|relation| relation.from_entity_id)
        .collect::<HashSet<_>>();

    entities
        .iter()
        .filter(|entity| {
            entity.entity_type == "ACTOR"
                && entity.entity_key != player_key
                && actor_ids.contains(&entity.id)
                && is_entity_visible(entity)
        })
        .cloned()
        .collect()
}

fn resolve_active_events(
    entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    player: Option<&InteractiveEntitySummaryDto>,
    current_location: Option<&InteractiveEntitySummaryDto>,
    current_task: &str,
) -> Vec<InteractiveEntitySummaryDto> {
    let mut task_ids = HashSet::new();
    if let Some(player) = player {
        for relation in relations {
            if relation.relation_type == "ACTOR_FOCUS_ON"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
            {
                task_ids.insert(relation.to_entity_id);
            }
        }
    }
    if let Some(location) = current_location {
        for relation in relations {
            if relation.relation_type == "LOCATION_HOSTS_TASK"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == location.id
            {
                task_ids.insert(relation.to_entity_id);
            }
        }
    }
    let mut tasks = task_ids
        .into_iter()
        .filter_map(|id| entity_by_id.get(&id).cloned())
        .filter(|entity| entity.entity_type == "TASK")
        .collect::<Vec<_>>();
    if tasks.is_empty() {
        if let Some(task) = entities
            .iter()
            .find(|entity| entity.entity_type == "TASK" && entity.name.trim() == current_task.trim())
        {
            tasks.push(task.clone());
        }
    }
    tasks
}

fn resolve_exits(
    entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    current_location: Option<&InteractiveEntitySummaryDto>,
) -> Vec<InteractiveEntitySummaryDto> {
    let Some(location) = current_location else {
        return Vec::new();
    };
    let location_by_id = entities
        .iter()
        .filter(|entity| entity.entity_type == "LOCATION")
        .map(|entity| (entity.id, entity.clone()))
        .collect::<HashMap<_, _>>();
    relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "LOCATION_CONNECTS"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == location.id
        })
        .filter_map(|relation| location_by_id.get(&relation.to_entity_id).cloned())
        .filter(is_location_unlocked)
        .collect()
}

fn resolve_usable_items(
    _entities: &[InteractiveEntitySummaryDto],
    relations: &[InteractiveRelationDto],
    entity_by_id: &HashMap<i64, InteractiveEntitySummaryDto>,
    player: Option<&InteractiveEntitySummaryDto>,
) -> Vec<InteractiveEntitySummaryDto> {
    let Some(player) = player else {
        return Vec::new();
    };
    relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_OWNS_ITEM"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == player.id
        })
        .filter_map(|relation| entity_by_id.get(&relation.to_entity_id))
        .filter(|entity| crate::services::state_machine::is_usable_item(entity))
        .cloned()
        .collect()
}

fn group_actions(
    actions: &[RuntimeResolvedAction],
    current_location: Option<&InteractiveEntitySummaryDto>,
) -> Vec<InteractionActionGroupDto> {
    let mut groups: HashMap<(String, Option<String>), InteractionActionGroupDto> = HashMap::new();
    for action in actions {
        let (target_type, target_key, target_name) =
            if let Some(key) = action.target_actor_key.clone() {
                ("ACTOR".to_string(), Some(key), action.target_actor_name.clone().unwrap_or_else(|| "人物".to_string()))
            } else if let Some(key) = action.target_location_key.clone() {
                ("LOCATION".to_string(), Some(key), action.target_location_name.clone().unwrap_or_else(|| "地点".to_string()))
            } else if let Some(key) = action.target_task_key.clone() {
                ("TASK".to_string(), Some(key), action.target_task_name.clone().unwrap_or_else(|| "事件".to_string()))
            } else if let Some(key) = action.target_item_key.clone() {
                ("ITEM".to_string(), Some(key), action.target_item_name.clone().unwrap_or_else(|| "物品".to_string()))
            } else {
                ("SELF".to_string(), current_location.map(|loc| loc.entity_key.clone()), current_location.map(|loc| loc.name.clone()).unwrap_or_else(|| "当前地点".to_string()))
            };

        let key = (target_type.clone(), target_key.clone());
        groups
            .entry(key)
            .or_insert_with(|| InteractionActionGroupDto {
                target_type,
                target_key,
                target_name,
                actions: Vec::new(),
            })
            .actions
            .push(InteractionActionDto {
                id: action.id.clone(),
                label: action.label.clone(),
                intent: action.intent.clone(),
                difficulty: action.difficulty.clone(),
                kind: action.kind.clone(),
                available: action.availability.available,
                reasons: action.availability.reasons.clone(),
            });
    }

    let mut values = groups.into_values().collect::<Vec<_>>();
    values.sort_by(|a, b| {
        target_rank(a.target_type.as_str())
            .cmp(&target_rank(b.target_type.as_str()))
            .then_with(|| a.target_name.cmp(&b.target_name))
    });
    values
}

fn target_rank(target_type: &str) -> u8 {
    match target_type {
        "SELF" => 0,
        "ACTOR" => 1,
        "TASK" => 2,
        "LOCATION" => 3,
        "ITEM" => 4,
        _ => 9,
    }
}

fn to_interaction_entity(entity: &InteractiveEntitySummaryDto) -> InteractionEntityDto {
    InteractionEntityDto {
        entity_type: entity.entity_type.clone(),
        entity_key: entity.entity_key.clone(),
        name: entity.name.clone(),
        summary: entity.summary.clone(),
        status: entity.status.clone(),
        payload: entity.payload.clone(),
    }
}

fn is_entity_visible(entity: &InteractiveEntitySummaryDto) -> bool {
    if matches!(entity.status.as_str(), "HIDDEN" | "ABSENT" | "DEAD") {
        return false;
    }
    entity
        .payload
        .get("visibility")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_uppercase() != "HIDDEN")
        .unwrap_or(true)
}

fn is_location_unlocked(entity: &InteractiveEntitySummaryDto) -> bool {
    if matches!(entity.status.as_str(), "LOCKED" | "HIDDEN" | "DESTROYED") {
        return false;
    }
    entity
        .payload
        .get("isUnlocked")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn builds_scene_interactions_from_current_location_graph() {
        let connection = Connection::open_in_memory().expect("打开内存数据库");
        create_test_schema(&connection);
        seed_scene_graph(&connection);

        let model = build_scene_interactions(&connection, 1, Some(1)).expect("生成地点交互模型");

        assert_eq!(model.location.as_ref().map(|loc| loc.name.as_str()), Some("堂屋"));
        assert_eq!(model.visible_actors.len(), 1);
        assert_eq!(model.visible_actors[0].name, "老陈");
        assert_eq!(model.exits.len(), 1);
        assert_eq!(model.exits[0].name, "院子");
        assert_eq!(model.active_events.len(), 1);
        assert_eq!(model.active_events[0].name, "奇怪气味");
        assert_eq!(model.usable_items.len(), 1);
        assert_eq!(model.usable_items[0].name, "旧手机");
        assert_eq!(model.mode, "FREE_ROAM");
        assert!(model.action_groups.iter().any(|group| group.target_type == "ACTOR"));
        assert!(model.action_groups.iter().any(|group| group.target_type == "LOCATION"));
        assert!(model.action_groups.iter().any(|group| group.target_type == "TASK"));
    }

    #[test]
    fn item_records_require_an_opening_in_the_same_world_and_branch() {
        let connection = Connection::open_in_memory().expect("打开内存数据库");
        create_test_schema(&connection);
        seed_scene_graph(&connection);
        let record_actions = |scene: SceneInteractionModelDto| scene.action_groups.into_iter()
            .flat_map(|group| group.actions)
            .filter(|action| crate::services::state_machine::is_item_record_action_id(&action.id))
            .collect::<Vec<_>>();
        let before = record_actions(build_scene_interactions(&connection, 1, Some(1)).unwrap());
        assert_eq!(before.len(), 2);
        assert!(before.iter().all(|action| !action.available
            && action.reasons.iter().any(|reason| reason.contains("先生成开场"))));
        connection.execute_batch(
            "INSERT INTO NarrativeNode (worldbookId, branchId) VALUES (2, 1), (1, 2);",
        ).unwrap();
        assert!(record_actions(build_scene_interactions(&connection, 1, Some(1)).unwrap())
            .iter().all(|action| !action.available));
        connection.execute(
            "INSERT INTO NarrativeNode (worldbookId, branchId) VALUES (1, 1)", [],
        ).unwrap();
        assert!(record_actions(build_scene_interactions(&connection, 1, Some(1)).unwrap())
            .iter().all(|action| action.available));
    }

    fn create_test_schema(connection: &Connection) {
        connection
            .execute_batch(
                r#"
                CREATE TABLE NarrativeNode (
                  id INTEGER PRIMARY KEY,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL
                );
                CREATE TABLE SimulationState (
                  id INTEGER PRIMARY KEY,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  worldbookVersionId INTEGER,
                  currentScene TEXT,
                  currentTask TEXT,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationEntity (
                  id INTEGER PRIMARY KEY,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  entityType TEXT NOT NULL,
                  entityKey TEXT NOT NULL,
                  name TEXT NOT NULL,
                  summary TEXT,
                  status TEXT NOT NULL DEFAULT 'ACTIVE',
                  payload TEXT NOT NULL DEFAULT '{}',
                  sourceNodeId INTEGER,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationEntityState (
                  id INTEGER PRIMARY KEY,
                  entityId INTEGER NOT NULL,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  nodeId INTEGER,
                  stateKind TEXT NOT NULL,
                  stateLabel TEXT,
                  payload TEXT NOT NULL DEFAULT '{}',
                  source TEXT,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationRelation (
                  id INTEGER PRIMARY KEY,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  fromEntityId INTEGER NOT NULL,
                  toEntityId INTEGER NOT NULL,
                  relationType TEXT NOT NULL,
                  status TEXT NOT NULL DEFAULT 'ACTIVE',
                  payload TEXT NOT NULL DEFAULT '{}',
                  sourceNodeId INTEGER,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                "#,
            )
            .expect("创建测试表");
    }

    fn seed_scene_graph(connection: &Connection) {
        connection
            .execute(
                "INSERT INTO SimulationState (worldbookId, branchId, worldbookVersionId, currentScene, currentTask) VALUES (1, 1, NULL, '堂屋', '奇怪气味')",
                [],
            )
            .expect("插入状态");
        let entities = [
            (1, "ACTOR", "actor-1", "布布", "ACTIVE", r#"{"isPlayable":true}"#),
            (2, "ACTOR", "actor-chen", "老陈", "ACTIVE", r#"{"visibility":"VISIBLE"}"#),
            (3, "ACTOR", "actor-hidden", "暗处的人", "ACTIVE", r#"{"visibility":"HIDDEN"}"#),
            (4, "LOCATION", "location-main", "堂屋", "ACTIVE", r#"{"isUnlocked":true}"#),
            (5, "LOCATION", "location-yard", "院子", "ACTIVE", r#"{"isUnlocked":true}"#),
            (6, "TASK", "task-smell", "奇怪气味", "ACTIVE", r#"{"lifecycle":{"interactionMode":"FREE_ROAM"}}"#),
            (7, "ITEM", "item-phone", "旧手机", "ACTIVE", r#"{}"#),
        ];
        for (id, entity_type, key, name, status, payload) in entities {
            connection
                .execute(
                    "INSERT INTO SimulationEntity (id, worldbookId, branchId, entityType, entityKey, name, status, payload) VALUES (?1, 1, 1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, entity_type, key, name, status, payload],
                )
                .expect("插入实体");
        }
        let relations = [
            (1, 1, 4, "ACTOR_AT"),
            (2, 2, 4, "ACTOR_AT"),
            (3, 3, 4, "ACTOR_AT"),
            (4, 4, 5, "LOCATION_CONNECTS"),
            (5, 1, 6, "ACTOR_FOCUS_ON"),
            (6, 1, 7, "ACTOR_OWNS_ITEM"),
        ];
        for (id, from_id, to_id, relation_type) in relations {
            connection
                .execute(
                    "INSERT INTO SimulationRelation (id, worldbookId, branchId, fromEntityId, toEntityId, relationType, status, payload) VALUES (?1, 1, 1, ?2, ?3, ?4, 'ACTIVE', '{}')",
                    params![id, from_id, to_id, relation_type],
                )
                .expect("插入关系");
        }
    }
}
