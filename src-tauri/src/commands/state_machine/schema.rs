use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

use serde_json::Value;

use crate::{
    app_state::AppState,
    models::{
        ActionTemplate, ActionTemplateKind, EntityTypeDefinition, Precondition, PreconditionType,
        RelationTypeDefinition, TransitionRules, WorldStateSchemaDto, WorldStateSchemaInput,
    },
};

/// 默认实体类型，所有世界共享的基础五元组。
fn default_entity_types() -> Vec<EntityTypeDefinition> {
    vec![
        EntityTypeDefinition {
            key: "WORLD".to_string(),
            name: "世界".to_string(),
            description: Some("顶层世界实体，承载世界观和全局状态".to_string()),
            statuses: vec!["ACTIVE".to_string(), "DORMANT".to_string()],
            payload_schema: None,
        },
        EntityTypeDefinition {
            key: "ACTOR".to_string(),
            name: "角色".to_string(),
            description: Some("参与剧情的人物角色".to_string()),
            statuses: vec![
                "ACTIVE".to_string(),
                "INJURED".to_string(),
                "CAPTURED".to_string(),
                "DEAD".to_string(),
                "ABSENT".to_string(),
            ],
            payload_schema: None,
        },
        EntityTypeDefinition {
            key: "LOCATION".to_string(),
            name: "地点".to_string(),
            description: Some("可到达的场景地点".to_string()),
            statuses: vec![
                "ACTIVE".to_string(),
                "DESTROYED".to_string(),
                "LOCKED".to_string(),
                "HIDDEN".to_string(),
            ],
            payload_schema: None,
        },
        EntityTypeDefinition {
            key: "TASK".to_string(),
            name: "任务".to_string(),
            description: Some("可推进的任务或目标".to_string()),
            statuses: vec![
                "OPEN".to_string(),
                "ACTIVE".to_string(),
                "FOCUSED".to_string(),
                "BLOCKED".to_string(),
                "IN_PROGRESS".to_string(),
                "SUSPENDED".to_string(),
                "RESOLVED".to_string(),
                "FAILED".to_string(),
                "COMPLETED".to_string(),
            ],
            payload_schema: None,
        },
        EntityTypeDefinition {
            key: "FACTION".to_string(),
            name: "阵营".to_string(),
            description: Some("世界中的组织或势力".to_string()),
            statuses: vec![
                "ACTIVE".to_string(),
                "DISSOLVED".to_string(),
                "HOSTILE".to_string(),
            ],
            payload_schema: None,
        },
        EntityTypeDefinition {
            key: "ITEM".to_string(),
            name: "物品".to_string(),
            description: Some("可拥有、使用或交易的物品".to_string()),
            statuses: vec![
                "AVAILABLE".to_string(),
                "EQUIPPED".to_string(),
                "CONSUMED".to_string(),
                "BROKEN".to_string(),
            ],
            payload_schema: None,
        },
    ]
}

/// 默认关系类型，所有世界共享的基础关系。
pub fn default_relation_types() -> Vec<RelationTypeDefinition> {
    vec![
        RelationTypeDefinition {
            key: "WORLD_CONTAINS".to_string(),
            name: "世界包含".to_string(),
            description: Some("世界包含某个实体".to_string()),
            from_entity_type: Some("WORLD".to_string()),
            to_entity_type: None,
        },
        RelationTypeDefinition {
            key: "ACTOR_AT".to_string(),
            name: "角色位于".to_string(),
            description: Some("角色当前所在地点".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("LOCATION".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_FOCUS_ON".to_string(),
            name: "角色关注".to_string(),
            description: Some("角色当前关注的任务".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("TASK".to_string()),
        },
        RelationTypeDefinition {
            key: "LOCATION_HOSTS_TASK".to_string(),
            name: "地点承载任务".to_string(),
            description: Some("某地点当前承载的任务".to_string()),
            from_entity_type: Some("LOCATION".to_string()),
            to_entity_type: Some("TASK".to_string()),
        },
        RelationTypeDefinition {
            key: "LOCATION_CONNECTS".to_string(),
            name: "地点连通".to_string(),
            description: Some("两个地点之间存在可通行连接".to_string()),
            from_entity_type: Some("LOCATION".to_string()),
            to_entity_type: Some("LOCATION".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_BELONGS_TO".to_string(),
            name: "角色隶属".to_string(),
            description: Some("角色所属阵营".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("FACTION".to_string()),
        },
        RelationTypeDefinition {
            key: "FACTION_CONTROLS".to_string(),
            name: "阵营控制".to_string(),
            description: Some("阵营控制的地点".to_string()),
            from_entity_type: Some("FACTION".to_string()),
            to_entity_type: Some("LOCATION".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_RELATION".to_string(),
            name: "人物关系".to_string(),
            description: Some("角色之间的关系（盟友、敌对、从属等）".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("ACTOR".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_OWNS_ITEM".to_string(),
            name: "角色持有物品".to_string(),
            description: Some("角色背包中的物品".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("ITEM".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_SELLS_ITEM".to_string(),
            name: "角色售卖物品".to_string(),
            description: Some("NPC 可售卖的物品".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("ITEM".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_HOSTILE_TO".to_string(),
            name: "敌对关系".to_string(),
            description: Some("角色之间的敌对关系".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("ACTOR".to_string()),
        },
        RelationTypeDefinition {
            key: "ACTOR_ALLIED_WITH".to_string(),
            name: "盟友关系".to_string(),
            description: Some("角色之间的盟友关系".to_string()),
            from_entity_type: Some("ACTOR".to_string()),
            to_entity_type: Some("ACTOR".to_string()),
        },
    ]
}

/// 默认行动模板，保证世界草案没有 actionTemplates 时也具备最低可玩交互。
pub fn default_transition_rules() -> TransitionRules {
    TransitionRules {
        action_templates: vec![
            ActionTemplate {
                id: "observe_current_scene".to_string(),
                name: "观察当前地点".to_string(),
                intent: "observe".to_string(),
                kind: ActionTemplateKind::ActionSelf,
                preconditions: vec![player_free_precondition()],
                label_template: "观察当前地点".to_string(),
                difficulty: "低".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: None,
            },
            ActionTemplate {
                id: "free_dialogue".to_string(),
                name: "自由输入".to_string(),
                intent: "dialogue".to_string(),
                kind: ActionTemplateKind::ActionSelf,
                preconditions: vec![player_free_precondition()],
                label_template: "自由行动".to_string(),
                difficulty: "中".to_string(),
                effects: Vec::new(),
                is_dialogue_action: true,
                target_entity_type: None,
            },
            ActionTemplate {
                id: "inspect_location_{targetKey}".to_string(),
                name: "调查当前地点".to_string(),
                intent: "inspect_location".to_string(),
                kind: ActionTemplateKind::Interact,
                preconditions: vec![
                    player_free_precondition(),
                    Precondition {
                        condition_type: PreconditionType::SameLocation,
                        status: None,
                        tag: None,
                        resource: None,
                        value: None,
                        attribute: None,
                        item_key: None,
                        desc: Some("只能调查当前所在地点".to_string()),
                    },
                ],
                label_template: "检查{targetName}".to_string(),
                difficulty: "低".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: Some("LOCATION".to_string()),
            },
            ActionTemplate {
                id: "talk_{targetKey}".to_string(),
                name: "与人物交谈".to_string(),
                intent: "talk".to_string(),
                kind: ActionTemplateKind::Interact,
                preconditions: vec![
                    player_free_precondition(),
                    Precondition {
                        condition_type: PreconditionType::SameLocation,
                        status: None,
                        tag: None,
                        resource: None,
                        value: None,
                        attribute: None,
                        item_key: None,
                        desc: Some("目标人物不在当前地点".to_string()),
                    },
                    Precondition {
                        condition_type: PreconditionType::TargetVisible,
                        status: None,
                        tag: None,
                        resource: None,
                        value: None,
                        attribute: None,
                        item_key: None,
                        desc: Some("目标人物当前不可见".to_string()),
                    },
                ],
                label_template: "与{targetName}交谈".to_string(),
                difficulty: "低".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: Some("ACTOR".to_string()),
            },
            ActionTemplate {
                id: "inspect_{targetKey}".to_string(),
                name: "调查事件".to_string(),
                intent: "inspect_task".to_string(),
                kind: ActionTemplateKind::Interact,
                preconditions: vec![player_free_precondition()],
                label_template: "调查{targetName}".to_string(),
                difficulty: "中".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: Some("TASK".to_string()),
            },
            ActionTemplate {
                id: "travel_{targetKey}".to_string(),
                name: "前往地点".to_string(),
                intent: "travel".to_string(),
                kind: ActionTemplateKind::Location,
                preconditions: vec![
                    player_free_precondition(),
                    Precondition {
                        condition_type: PreconditionType::LocationReachable,
                        status: None,
                        tag: None,
                        resource: None,
                        value: None,
                        attribute: None,
                        item_key: None,
                        desc: Some("目标地点当前不可达".to_string()),
                    },
                    Precondition {
                        condition_type: PreconditionType::LocationStatusNot,
                        status: Some("LOCKED".to_string()),
                        tag: None,
                        resource: None,
                        value: None,
                        attribute: None,
                        item_key: None,
                        desc: Some("目标地点被锁定".to_string()),
                    },
                ],
                label_template: "前往{targetName}".to_string(),
                difficulty: "低".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: Some("LOCATION".to_string()),
            },
            ActionTemplate {
                id: "use_{itemKey}".to_string(),
                name: "使用物品".to_string(),
                intent: "use_item".to_string(),
                kind: ActionTemplateKind::Item,
                preconditions: vec![player_free_precondition()],
                label_template: "使用{itemName}".to_string(),
                difficulty: "中".to_string(),
                effects: Vec::new(),
                is_dialogue_action: false,
                target_entity_type: Some("ITEM".to_string()),
            },
        ],
    }
}

fn player_free_precondition() -> Precondition {
    Precondition {
        condition_type: PreconditionType::PlayerFree,
        status: None,
        tag: None,
        resource: None,
        value: None,
        attribute: None,
        item_key: None,
        desc: Some("主控角色当前无法自由行动".to_string()),
    }
}

/// 根据 LLM worldDraft 中的 payloadSchema 字段，为默认实体类型注入动态属性定义。
/// payloadSchema 格式: { "ACTOR": { "attributes": [...] }, "ITEM": { "attributes": [...] } }
pub fn default_entity_types_with_payload(
    raw_definition: &Value,
) -> Result<Vec<EntityTypeDefinition>, String> {
    let mut types = default_entity_types();
    if let Some(value) = raw_definition.get("payloadSchema") {
        let schema_obj = value.as_object().ok_or("payloadSchema 必须是对象")?;
        for key in schema_obj.keys() {
            if !types.iter().any(|entity_type| &entity_type.key == key) {
                return Err(format!("属性定义引用了未知实体类型：{key}"));
            }
        }
        for entity_type in types.iter_mut() {
            if let Some(type_schema) = schema_obj.get(&entity_type.key) {
                entity_type.payload_schema = Some(normalize_declared_payload_schema(
                    &entity_type.key,
                    type_schema,
                )?);
            }
        }
    }
    Ok(types)
}

pub(crate) fn normalize_declared_payload_schema(
    entity_type: &str,
    value: &Value,
) -> Result<Value, String> {
    let mut schema = crate::services::world_properties::parse_property_schema(value)
        .map_err(|error| format!("{entity_type} 属性定义：{error}"))?;
    // Quantity is inventory state, never a second mutable custom attribute.
    if entity_type == "ITEM" {
        schema
            .attributes
            .retain(|attribute| attribute.key != "quantity");
    }
    serde_json::to_value(schema)
        .map_err(|error| format!("序列化 {entity_type} 属性定义失败：{error}"))
}

#[tauri::command]
pub fn save_world_state_schema(
    state: State<'_, AppState>,
    input: WorldStateSchemaInput,
) -> Result<WorldStateSchemaDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    save_world_state_schema_in_database(&mut connection, input)
}

fn save_world_state_schema_in_database(
    connection: &mut Connection,
    mut input: WorldStateSchemaInput,
) -> Result<WorldStateSchemaDto, String> {
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| format!("开启运行规则保存事务失败：{error}"))?;
    let (world, source_type, raw): (i64, String, String) = transaction
        .query_row(
            "SELECT worldbookId,sourceType,rawDefinition FROM WorldbookVersion WHERE id=?1",
            [input.worldbook_version_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| format!("读取运行规则归属失败：{error}"))?
        .ok_or("世界版本不存在")?;
    crate::services::world_runtime_versions::assert_mutable(
        &transaction,
        world,
        input.worldbook_version_id,
    )?;
    if source_type == "RUNTIME_DRAFT" {
        let definition: Value = serde_json::from_str(&raw).map_err(|_| "运行草稿原稿格式无效")?;
        if definition.get("worldSkillBlueprint").is_some() {
            return Err("此阶段草稿使用玩法蓝图；请在阶段玩法蓝图中保存修改，以同时更新行动、属性与运行规则。".into());
        }
        crate::services::world_runtime_versions::validate_runtime_draft(
            &transaction,
            world,
            input.worldbook_version_id,
        )?;
    }
    for entity_type in &mut input.entity_types {
        if let Some(value) = &entity_type.payload_schema {
            entity_type.payload_schema =
                Some(normalize_declared_payload_schema(&entity_type.key, value)?);
        }
    }
    crate::services::world_properties::schema_map(&input.entity_types)?;
    let entity_types_json = serde_json::to_string_pretty(&input.entity_types)
        .map_err(|error| format!("序列化实体类型失败：{error}"))?;
    let relation_types_json = serde_json::to_string_pretty(&input.relation_types)
        .map_err(|error| format!("序列化关系类型失败：{error}"))?;
    let transition_rules_json = serde_json::to_string_pretty(&input.transition_rules)
        .map_err(|error| format!("序列化转换规则失败：{error}"))?;

    transaction
        .execute(
            r#"
            INSERT INTO WorldStateSchema (worldbookVersionId, entityTypes, relationTypes, transitionRules, createdAt, updatedAt)
            VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(worldbookVersionId) DO UPDATE SET
                entityTypes = excluded.entityTypes,
                relationTypes = excluded.relationTypes,
                transitionRules = excluded.transitionRules,
                updatedAt = CURRENT_TIMESTAMP
            "#,
            params![
                input.worldbook_version_id,
                entity_types_json,
                relation_types_json,
                transition_rules_json,
            ],
        )
        .map_err(|error| format!("写入世界状态 schema 失败：{error}"))?;

    crate::services::world_runtime_versions::refresh_runtime_draft_manifest(
        &transaction,
        world,
        input.worldbook_version_id,
    )?;
    let schema = get_world_state_schema(&transaction, input.worldbook_version_id)?;
    transaction
        .commit()
        .map_err(|error| format!("提交运行规则保存事务失败：{error}"))?;
    Ok(schema)
}

#[tauri::command]
pub fn get_world_state_schema_by_version(
    state: State<'_, AppState>,
    worldbook_version_id: i64,
) -> Result<WorldStateSchemaDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    get_world_state_schema(&connection, worldbook_version_id)
}

pub(crate) fn get_world_state_schema(
    connection: &Connection,
    worldbook_version_id: i64,
) -> Result<WorldStateSchemaDto, String> {
    let row = connection
        .query_row(
            r#"
            SELECT id, worldbookVersionId, entityTypes, relationTypes, transitionRules, createdAt
            FROM WorldStateSchema
            WHERE worldbookVersionId = ?1
            LIMIT 1
            "#,
            [worldbook_version_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取世界状态 schema 失败：{error}"))?;

    match row {
        Some((
            id,
            version_id,
            entity_types_text,
            relation_types_text,
            transition_rules_text,
            created_at,
        )) => {
            let entity_types: Vec<EntityTypeDefinition> =
                serde_json::from_str(&entity_types_text).unwrap_or_else(|_| default_entity_types());
            let relation_types: Vec<RelationTypeDefinition> =
                serde_json::from_str(&relation_types_text)
                    .unwrap_or_else(|_| default_relation_types());
            let transition_rules: TransitionRules =
                serde_json::from_str(&transition_rules_text).unwrap_or_default();

            Ok(WorldStateSchemaDto {
                id,
                worldbook_version_id: version_id,
                entity_types,
                relation_types,
                transition_rules,
                created_at,
            })
        }
        None => Ok(WorldStateSchemaDto {
            id: 0,
            worldbook_version_id,
            entity_types: default_entity_types(),
            relation_types: default_relation_types(),
            transition_rules: default_transition_rules(),
            created_at: None,
        }),
    }
}

/// 加载世界 schema 中允许的实体类型 key 列表。
pub(crate) fn load_allowed_entity_types(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
) -> Vec<String> {
    let Some(version_id) = worldbook_version_id else {
        return default_entity_types()
            .into_iter()
            .map(|entity| entity.key)
            .collect();
    };

    let schema = get_world_state_schema(connection, version_id).ok();
    schema
        .map(|s| s.entity_types.into_iter().map(|e| e.key).collect())
        .unwrap_or_else(|| {
            default_entity_types()
                .into_iter()
                .map(|entity| entity.key)
                .collect()
        })
}

/// 加载世界 schema 中允许的关系类型 key 列表。
pub(crate) fn load_allowed_relation_types(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
) -> Vec<String> {
    let Some(version_id) = worldbook_version_id else {
        return default_relation_types()
            .into_iter()
            .map(|relation| relation.key)
            .collect();
    };

    let schema = get_world_state_schema(connection, version_id).ok();
    schema
        .map(|s| s.relation_types.into_iter().map(|r| r.key).collect())
        .unwrap_or_else(|| {
            default_relation_types()
                .into_iter()
                .map(|relation| relation.key)
                .collect()
        })
}

/// 验证实体类型是否在 schema 中合法。
pub(crate) fn validate_entity_type(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    entity_type: &str,
) -> bool {
    let allowed = load_allowed_entity_types(connection, worldbook_version_id);
    allowed.iter().any(|key| key == entity_type)
}

/// 验证关系类型是否在 schema 中合法。
pub(crate) fn validate_relation_type(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    relation_type: &str,
) -> bool {
    let allowed = load_allowed_relation_types(connection, worldbook_version_id);
    allowed.iter().any(|key| key == relation_type)
}

/// 验证实体状态是否在 schema 中该实体类型允许的状态列表内。
pub(crate) fn validate_entity_status(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    entity_type: &str,
    status: &str,
) -> bool {
    let Some(version_id) = worldbook_version_id else {
        return true;
    };

    let schema = get_world_state_schema(connection, version_id).ok();
    let Some(schema) = schema else {
        return true;
    };

    let entity_def = schema.entity_types.iter().find(|e| e.key == entity_type);

    match entity_def {
        Some(def) => {
            if def.statuses.is_empty() {
                return true;
            }
            def.statuses.iter().any(|s| s == status)
        }
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guarded_schema_database() -> Connection {
        let db = crate::db::open_ephemeral_database().unwrap();
        db.execute_batch("INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'世界','CUSTOM','{}');
            INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'原版','CUSTOM','{}');").unwrap();
        db
    }

    fn schema_input(db: &Connection, version: i64) -> WorldStateSchemaInput {
        let schema = get_world_state_schema(db, version).unwrap();
        WorldStateSchemaInput {
            worldbook_version_id: version,
            entity_types: schema.entity_types,
            relation_types: schema.relation_types,
            transition_rules: schema.transition_rules,
        }
    }

    #[test]
    fn schema_save_rejects_all_historical_usage_without_any_write() {
        for reference in [
            "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
            "INSERT INTO NarrativeNode(worldbookId,worldbookVersionId,branchId,nodeType,mode,status) VALUES(1,10,99,'START','CHOICE','FAILED')",
            "INSERT INTO WorldbookSnapshot(worldbookId,branchId,title,stateSnapshot) VALUES(1,99,'旧存档','{\"worldbookVersionId\":10}')",
        ] {
            let mut db = guarded_schema_database();
            db.execute(reference, []).unwrap();
            let input = schema_input(&db, 10);
            let before = db.total_changes();
            let error = save_world_state_schema_in_database(&mut db, input).unwrap_err();
            assert!(error.contains("新的运行草稿"), "{error}");
            assert_eq!(db.total_changes(), before);
            assert_eq!(db.query_row("SELECT COUNT(*) FROM WorldStateSchema", [], |row| row.get::<_,i64>(0)).unwrap(), 0);
        }
    }

    #[test]
    fn schema_save_keeps_unused_legacy_and_cloned_draft_editable_then_seals_draft() {
        let mut db = guarded_schema_database();
        let input = schema_input(&db, 10);
        save_world_state_schema_in_database(&mut db, input).unwrap();
        db.execute(
            "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
            [],
        )
        .unwrap();
        let tx = db.transaction().unwrap();
        let draft =
            crate::services::world_runtime_versions::clone_runtime_draft(&tx, 1, 10).unwrap();
        tx.commit().unwrap();
        let mut input = schema_input(&db, draft.version_id);
        input.entity_types[0].name = "新阶段世界".into();
        let saved = save_world_state_schema_in_database(&mut db, input).unwrap();
        assert_eq!(saved.entity_types[0].name, "新阶段世界");
        assert_eq!(
            get_world_state_schema(&db, 10).unwrap().entity_types[0].name,
            "世界"
        );
        db.execute(
            "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,?1,99)",
            [draft.version_id],
        )
        .unwrap();
        let input = schema_input(&db, draft.version_id);
        let before = db.total_changes();
        assert!(save_world_state_schema_in_database(&mut db, input).is_err());
        assert_eq!(db.total_changes(), before);
    }

    #[test]
    fn schema_save_directs_blueprint_drafts_to_atomic_blueprint_editor() {
        let mut db = guarded_schema_database();
        let tx = db.transaction().unwrap();
        let draft =
            crate::services::world_runtime_versions::clone_runtime_draft(&tx, 1, 10).unwrap();
        tx.commit().unwrap();
        db.execute("UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.worldSkillBlueprint',json('{}')) WHERE id=?1",[draft.version_id]).unwrap();
        let input = schema_input(&db, draft.version_id);
        let before = db.total_changes();
        let error = save_world_state_schema_in_database(&mut db, input).unwrap_err();
        assert!(error.contains("玩法蓝图"), "{error}");
        assert_eq!(db.total_changes(), before);
    }

    #[test]
    fn declared_properties_preserve_inventory_metadata_and_normalize_builtin_quantity() {
        let types = default_entity_types_with_payload(&json!({"payloadSchema":{
            "ACTOR":{"tags":["人类"],"inventoryEnabled":true,"inventorySlots":8},
            "ITEM":{"attributes":[
                {"key":"quantity","name":"数量","type":"number","default":1},
                {"key":"quality","name":"品质","type":"enum","options":["普通","稀有"],"default":"普通"}
            ]}
        }})).unwrap();
        let actor = types
            .iter()
            .find(|item| item.key == "ACTOR")
            .unwrap()
            .payload_schema
            .as_ref()
            .unwrap();
        assert_eq!(actor["tags"], json!(["人类"]));
        assert_eq!(actor["inventoryEnabled"], true);
        assert_eq!(actor["inventorySlots"], 8);
        let item = types
            .iter()
            .find(|item| item.key == "ITEM")
            .unwrap()
            .payload_schema
            .as_ref()
            .unwrap();
        assert_eq!(item["attributes"].as_array().unwrap().len(), 1);
        assert_eq!(item["attributes"][0]["values"], json!(["普通", "稀有"]));
        assert!(item["attributes"][0].get("options").is_none());
    }

    #[test]
    fn declared_property_conflicts_and_unknown_entity_types_are_not_silently_dropped() {
        for schema in [
            json!({"ACTOR":{"attributes":[{"key":"quality","name":"品质","type":"enum","values":["普通"],"options":["稀有"]}]}}),
            json!({"TYPO":{"attributes":[]}}),
            json!({"ITEM":{"attributes":"invalid"}}),
        ] {
            assert!(default_entity_types_with_payload(&json!({"payloadSchema":schema})).is_err());
        }
    }

    #[test]
    fn default_transition_rules_cover_minimum_galgame_actions() {
        let rules = default_transition_rules();
        let ids = rules
            .action_templates
            .iter()
            .map(|template| template.id.as_str())
            .collect::<Vec<_>>();

        assert!(ids.contains(&"observe_current_scene"));
        assert!(ids.contains(&"free_dialogue"));
        assert!(ids.contains(&"talk_{targetKey}"));
        assert!(ids.contains(&"inspect_{targetKey}"));
        assert!(ids.contains(&"inspect_location_{targetKey}"));
        let site = rules
            .action_templates
            .iter()
            .find(|template| template.id == "inspect_location_{targetKey}")
            .unwrap();
        assert_eq!(site.target_entity_type.as_deref(), Some("LOCATION"));
        assert!(matches!(site.kind, ActionTemplateKind::Interact));
        assert!(site
            .preconditions
            .iter()
            .any(|condition| matches!(condition.condition_type, PreconditionType::SameLocation)));
        assert!(ids.contains(&"travel_{targetKey}"));
        assert!(ids.contains(&"use_{itemKey}"));
    }
}
