use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::{app_state::AppState, models::EntityTypeDefinition, services::world_runtime_versions};

#[path = "runtime_blueprint_generation.rs"]
mod runtime_blueprint_generation;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldRuntimeDraftDto {
    pub worldbook_id: i64,
    pub worldbook_version_id: i64,
    pub version_number: i64,
    pub source_version_id: Option<i64>,
    pub is_runtime_draft: bool,
    pub is_mutable: bool,
    pub blueprint: Option<Value>,
}

pub(crate) fn get_runtime_draft(
    db: &Connection,
    world: i64,
    version: i64,
) -> Result<WorldRuntimeDraftDto, String> {
    let usage = world_runtime_versions::inspect_usage(db, world, version)?;
    let (number, source, raw): (i64,String,String) = db.query_row(
        "SELECT version,sourceType,rawDefinition FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
        params![version,world], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).map_err(|_| "读取运行版本失败")?;
    let raw: Value = serde_json::from_str(&raw).map_err(|_| "运行版本原稿格式无效")?;
    let is_runtime_draft = source == "RUNTIME_DRAFT";
    if is_runtime_draft {
        world_runtime_versions::validate_runtime_draft(db, world, version)?;
    } else if raw.get("runtimeRevision").is_some() {
        return Err("作者原稿不能声明宿主运行映射".into());
    }
    Ok(WorldRuntimeDraftDto {
        worldbook_id: world,
        worldbook_version_id: version,
        version_number: number,
        source_version_id: is_runtime_draft
            .then(|| {
                raw.pointer("/runtimeRevision/sourceWorldbookVersionId")
                    .and_then(Value::as_i64)
            })
            .flatten(),
        is_runtime_draft,
        is_mutable: !usage.is_in_use(),
        blueprint: raw.get("worldSkillBlueprint").cloned(),
    })
}

pub(crate) fn create_runtime_draft(
    db: &mut Connection,
    world: i64,
    source: i64,
) -> Result<WorldRuntimeDraftDto, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "创建运行草稿事务失败")?;
    let cloned = world_runtime_versions::clone_runtime_draft(&tx, world, source)?;
    initialize_legacy_draft_blueprint(&tx, world, cloned.version_id)?;
    let result = get_runtime_draft(&tx, world, cloned.version_id)?;
    tx.commit().map_err(|_| "提交运行草稿失败")?;
    Ok(result)
}

/// A legacy world's copied rules are the editable starting point. Derive no
/// actions or current values, and never rewrite its schema merely to open an
/// editor. Unsupported legacy rules fail explicitly instead of being dropped.
fn initialize_legacy_draft_blueprint(
    tx: &rusqlite::Transaction<'_>,
    world: i64,
    version: i64,
) -> Result<(), String> {
    let raw: String = tx.query_row("SELECT rawDefinition FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2 AND sourceType='RUNTIME_DRAFT'", params![version,world], |row|row.get(0))
        .map_err(|_| "读取阶段草稿失败")?;
    let mut raw: Value = serde_json::from_str(&raw).map_err(|_| "阶段草稿原稿格式无效")?;
    if raw.get("worldSkillBlueprint").is_some() {
        return Ok(());
    }
    let schema = crate::commands::state_machine::schema::get_world_state_schema(tx, version)?;
    let saved_rules: String = tx
        .query_row(
            "SELECT transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",
            [version],
            |row| row.get(0),
        )
        .map_err(|_| "读取旧版动作规则失败")?;
    let saved_rules: Value =
        serde_json::from_str(&saved_rules).map_err(|_| "旧版动作规则格式无效")?;
    if saved_rules
        .as_object()
        .is_none_or(|object| object.keys().any(|key| key != "actionTemplates"))
    {
        return Err("旧版动作规则含有未支持的字段，无法安全生成阶段蓝图；未丢弃原规则".into());
    }
    let mut payload = serde_json::Map::new();
    for key in ["ACTOR", "ITEM"] {
        let entity = schema
            .entity_types
            .iter()
            .find(|entity| entity.key == key)
            .ok_or("旧版规则缺少人物或物品类型，无法安全生成可编辑阶段蓝图")?;
        if let Some(value) = &entity.payload_schema {
            payload.insert(key.into(), value.clone());
        }
    }
    let blueprint = serde_json::json!({"version":1,"name":"后续阶段玩法",
        "experience":"沿用当前世界的行动与状态规则，在下一阶段继续推进现有剧情。",
        "narrativeGuidance":[],"npcGuidance":[],"progressionGuidance":[],"stageDirections":[],
        "actionTemplates":saved_rules.get("actionTemplates").cloned().unwrap_or_else(||Value::Array(Vec::new())),"payloadSchema":payload});
    let check = || -> Result<(), String> {
        crate::services::world_blueprint::validate(&blueprint)?;
        validate_mechanical_fields(&blueprint)
    };
    check()
        .map_err(|error| format!("旧版运行规则无法安全映射为阶段蓝图，未丢弃原规则：{error}"))?;
    raw["worldSkillBlueprint"] = blueprint.clone();
    raw["actionTemplates"] = blueprint["actionTemplates"].clone();
    raw["payloadSchema"] = blueprint["payloadSchema"].clone();
    tx.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
        params![version, raw.to_string()],
    )
    .map_err(|_| "保存旧版规则的阶段蓝图失败")?;
    world_runtime_versions::validate_runtime_draft(tx, world, version)
        .map_err(|error| format!("旧版运行规则无法完整保留为阶段蓝图，未修改原版本：{error}"))
}

fn validate_mechanical_fields(blueprint: &Value) -> Result<(), String> {
    for schema in blueprint["payloadSchema"]
        .as_object()
        .ok_or("玩法蓝图缺少属性定义")?
        .values()
    {
        let object = schema.as_object().ok_or("属性定义必须是对象")?;
        if object.keys().any(|key| {
            !["attributes", "tags", "inventoryEnabled", "inventorySlots"].contains(&key.as_str())
        }) {
            return Err("玩法蓝图属性定义包含未支持的字段".into());
        }
        if let Some(attributes) = schema.get("attributes") {
            for attribute in attributes.as_array().ok_or("属性定义必须是数组")? {
                let object = attribute.as_object().ok_or("属性定义必须是对象")?;
                if object.keys().any(|key| {
                    ![
                        "key", "name", "type", "min", "max", "default", "values", "options",
                    ]
                    .contains(&key.as_str())
                }) {
                    return Err("玩法蓝图属性包含未支持的字段".into());
                }
            }
        }
    }
    let fields = [
        "id",
        "name",
        "intent",
        "kind",
        "preconditions",
        "labelTemplate",
        "difficulty",
        "effects",
        "isDialogueAction",
        "targetEntityType",
    ];
    for action in blueprint["actionTemplates"]
        .as_array()
        .ok_or("玩法蓝图缺少动作定义")?
    {
        let object = action.as_object().ok_or("玩法蓝图动作必须是对象")?;
        if object.keys().any(|key| !fields.contains(&key.as_str())) {
            return Err("玩法蓝图动作包含未支持的字段".into());
        }
        for (key, fields) in [
            (
                "preconditions",
                &[
                    "type",
                    "status",
                    "tag",
                    "resource",
                    "value",
                    "attribute",
                    "itemKey",
                    "desc",
                ][..],
            ),
            ("effects", &["type", "resource", "amount"][..]),
        ] {
            if let Some(entries) = action.get(key) {
                for entry in entries.as_array().ok_or("动作条件和效果必须为数组")? {
                    let object = entry.as_object().ok_or("动作条件和效果必须为对象")?;
                    if object.keys().any(|field| !fields.contains(&field.as_str())) {
                        return Err("动作条件或效果包含未支持的字段".into());
                    }
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn save_runtime_blueprint(
    db: &mut Connection,
    world: i64,
    version: i64,
    blueprint: Value,
) -> Result<WorldRuntimeDraftDto, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "创建运行规则事务失败")?;
    let result = save_runtime_blueprint_in_transaction(&tx, world, version, blueprint)?;
    tx.commit().map_err(|_| "提交玩法蓝图失败")?;
    Ok(result)
}

fn save_runtime_blueprint_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    world: i64,
    version: i64,
    blueprint: Value,
) -> Result<WorldRuntimeDraftDto, String> {
    crate::services::world_blueprint::validate(&blueprint)?;
    validate_mechanical_fields(&blueprint)?;
    world_runtime_versions::assert_mutable(&tx, world, version)?;
    world_runtime_versions::validate_runtime_draft(&tx, world, version)?;
    let raw: String = tx
        .query_row(
            "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
            [version],
            |row| row.get(0),
        )
        .map_err(|_| "读取运行原稿失败")?;
    let mut raw: Value = serde_json::from_str(&raw).map_err(|_| "运行原稿格式无效")?;
    raw["worldSkillBlueprint"] = blueprint.clone();
    raw["actionTemplates"] = blueprint["actionTemplates"].clone();
    raw["payloadSchema"] = blueprint["payloadSchema"].clone();
    let rules = world_runtime_versions::validated_blueprint_rules(&tx, world, version, &raw)?;
    let entity_types: String = tx
        .query_row(
            "SELECT entityTypes FROM WorldStateSchema WHERE worldbookVersionId=?1",
            [version],
            |row| row.get(0),
        )
        .map_err(|_| "读取实体规则失败")?;
    let mut entity_types: Value =
        serde_json::from_str(&entity_types).map_err(|_| "实体规则格式无效")?;
    // Preserve all copied statuses, relation rules, custom types and metadata.
    // This editor owns only ACTOR/ITEM payload schemas and action templates.
    for key in ["ACTOR", "ITEM"] {
        let entry = entity_types
            .as_array_mut()
            .ok_or("实体规则必须是数组")?
            .iter_mut()
            .find(|entry| entry["key"] == key)
            .ok_or("运行规则缺少人物或物品类型")?;
        entry["payloadSchema"] = blueprint["payloadSchema"]
            .get(key)
            .map(|schema| {
                crate::commands::state_machine::schema::normalize_declared_payload_schema(
                    key, schema,
                )
            })
            .transpose()?
            .unwrap_or(Value::Null);
    }
    let parsed_types: Vec<EntityTypeDefinition> =
        serde_json::from_value(entity_types.clone()).map_err(|_| "实体规则格式无效")?;
    crate::services::world_properties::schema_map(&parsed_types)?;
    tx.execute("UPDATE WorldStateSchema SET entityTypes=?2,transitionRules=?3,updatedAt=CURRENT_TIMESTAMP WHERE worldbookVersionId=?1",
        params![version,serde_json::to_string(&entity_types).map_err(|_| "序列化实体规则失败")?,serde_json::to_string(&rules).map_err(|_| "序列化动作规则失败")?])
        .map_err(|_| "保存运行规则失败")?;
    tx.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
        params![version, raw.to_string()],
    )
    .map_err(|_| "保存玩法蓝图失败")?;
    world_runtime_versions::refresh_runtime_draft_manifest(&tx, world, version)?;
    get_runtime_draft(tx, world, version)
}

#[tauri::command]
pub fn get_world_runtime_draft(
    state: State<'_, AppState>,
    worldbook_id: i64,
    worldbook_version_id: i64,
) -> Result<WorldRuntimeDraftDto, String> {
    let paths = state.current_paths()?;
    let db = Connection::open(paths.database_path).map_err(|_| "打开数据库失败")?;
    get_runtime_draft(&db, worldbook_id, worldbook_version_id)
}

#[tauri::command]
pub fn create_world_runtime_draft(
    state: State<'_, AppState>,
    worldbook_id: i64,
    source_version_id: i64,
) -> Result<WorldRuntimeDraftDto, String> {
    let paths = state.current_paths()?;
    let mut db = Connection::open(paths.database_path).map_err(|_| "打开数据库失败")?;
    create_runtime_draft(&mut db, worldbook_id, source_version_id)
}

#[tauri::command]
pub fn save_world_runtime_blueprint(
    state: State<'_, AppState>,
    worldbook_id: i64,
    worldbook_version_id: i64,
    blueprint: Value,
) -> Result<WorldRuntimeDraftDto, String> {
    let paths = state.current_paths()?;
    let mut db = Connection::open(paths.database_path).map_err(|_| "打开数据库失败")?;
    save_runtime_blueprint(&mut db, worldbook_id, worldbook_version_id, blueprint)
}

#[tauri::command]
pub async fn generate_world_runtime_blueprint(
    state: State<'_, AppState>,
    worldbook_id: i64,
    worldbook_version_id: i64,
    direction: String,
    current_blueprint: Value,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    runtime_blueprint_generation::generate(
        &paths,
        worldbook_id,
        worldbook_version_id,
        direction,
        current_blueprint,
    )
    .await
}

#[cfg(test)]
#[path = "runtime_drafts_tests.rs"]
mod tests;
