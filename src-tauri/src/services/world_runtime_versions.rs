//! Host-owned runtime drafts and their immutable activation baselines.
//!
//! These do not change the current branch, publish an author draft, or replace
//! any public editing command. A caller must hold a write transaction, validate
//! its branch/head and proposed rules, and explicitly apply the returned version.
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::models::{EntityTypeDefinition, RelationTypeDefinition, TransitionRules};

// Also record absent overrides. They must not later become "use the newest
// publication". This selects the host builtin route, not a frozen executable
// or a frozen default model/provider configuration.
pub(crate) const MODULE_KEYS: [&str; 15] = [
    "WORLD_CONTEXT_NORMALIZER",
    "DIALOGUE_INTENT_PARSER",
    "NARRATIVE_PLANNER",
    "NARRATIVE_WRITER",
    "STORY_CONTINUATION",
    "NPC_STIMULUS",
    "NPC_DIALOGUE",
    "CHOICE_GENERATOR",
    "STATE_UPDATER",
    "MEMORY_EXTRACTOR",
    "MEMORY_COMPRESSOR",
    "RETRIEVAL_ASSEMBLER",
    "LOOP_GUARD",
    "STYLE_GUARD",
    "EVAL_JUDGE",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct VersionUsage {
    pub state_ids: Vec<i64>,
    pub node_ids: Vec<i64>,
    pub snapshot_ids: Vec<i64>,
    /// A damaged legacy snapshot cannot prove that this version is unused.
    pub unresolved_snapshot_ids: Vec<i64>,
}

impl VersionUsage {
    pub(crate) fn is_in_use(&self) -> bool {
        !self.state_ids.is_empty()
            || !self.node_ids.is_empty()
            || !self.snapshot_ids.is_empty()
            || !self.unresolved_snapshot_ids.is_empty()
    }
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct ClonedRuntimeDraft {
    pub worldbook_id: i64,
    pub source_version_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub pack_id: Option<i64>,
    pub manifest: Value,
}

fn check_owner(db: &Connection, world: i64, version: i64) -> Result<(), String> {
    if world <= 0
        || version <= 0
        || !db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2)",
                params![version, world],
                |r| r.get::<_, bool>(0),
            )
            .map_err(|_| "读取运行版本归属失败")?
    {
        return Err("运行版本不存在或不属于当前世界".into());
    }
    Ok(())
}

/// Historical and inactive references count too. Initial seeding already used
/// the schema, so an initial State seals it even before the first narrative node.
pub(crate) fn inspect_usage(
    db: &Connection,
    world: i64,
    version: i64,
) -> Result<VersionUsage, String> {
    check_owner(db, world, version)?;
    let ids = |table: &str| -> Result<Vec<i64>, String> {
        let mut s = db
            .prepare(&format!(
                "SELECT id FROM {table} WHERE worldbookVersionId=?1 ORDER BY id"
            ))
            .map_err(|_| "读取运行版本引用失败")?;
        let rows = s
            .query_map([version], |r| r.get(0))
            .map_err(|_| "读取运行版本引用失败")?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "读取运行版本引用失败".into())
    };
    let mut usage = VersionUsage {
        state_ids: ids("SimulationState")?,
        node_ids: ids("NarrativeNode")?,
        ..Default::default()
    };
    let mut statement = db.prepare(
        "SELECT p.id,p.stateSnapshot,p.narrativeSnapshot,s.worldbookVersionId,n.worldbookVersionId
         FROM WorldbookSnapshot p
         LEFT JOIN SimulationState s ON s.id=p.sourceStateId AND s.worldbookId=p.worldbookId
         LEFT JOIN NarrativeNode n ON n.id=p.sourceNodeId AND n.worldbookId=p.worldbookId
         WHERE p.worldbookId=?1 ORDER BY p.id"
    ).map_err(|_| "读取存档版本引用失败")?;
    let rows = statement
        .query_map([world], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|_| "读取存档版本引用失败")?;
    for row in rows {
        let (id, state, narrative, state_version, node_version) =
            row.map_err(|_| "读取存档版本引用失败")?;
        let mut known = state_version.is_some() || node_version.is_some();
        let mut matched = state_version == Some(version) || node_version == Some(version);
        let mut malformed = false;
        for (raw, pointer) in [
            (state, "/worldbookVersionId"),
            (narrative, "/node/worldbookVersionId"),
        ] {
            let Some(raw) = raw.filter(|v| !v.trim().is_empty()) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&raw) else {
                malformed = true;
                continue;
            };
            if value.is_null() {
                continue;
            }
            if !value.is_object() {
                malformed = true;
                continue;
            }
            match value.pointer(pointer) {
                Some(Value::Null) | None => {}
                Some(v) => match v.as_i64().filter(|v| *v > 0) {
                    Some(v) => {
                        known = true;
                        matched |= v == version;
                    }
                    None => malformed = true,
                },
            }
        }
        if matched {
            usage.snapshot_ids.push(id);
        }
        if malformed || !known {
            usage.unresolved_snapshot_ids.push(id);
        }
    }
    Ok(usage)
}

/// Recheck inside the same write transaction that would mutate the version.
pub(crate) fn assert_mutable(db: &Connection, world: i64, version: i64) -> Result<(), String> {
    if inspect_usage(db, world, version)?.is_in_use() {
        return Err(
            "此运行版本已被进度或存档使用；请保存为新的运行草稿，再明确应用到后续阶段。".into(),
        );
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EffectiveModule {
    pack_id: i64,
    module_id: i64,
    version_id: i64,
    version: i64,
    key: String,
    system: Option<String>,
    user: String,
    input: Option<String>,
    params: Option<String>,
    output: Option<String>,
    model: Option<i64>,
    meta_key: Option<String>,
    meta_version: Option<i64>,
    generation_error: Option<String>,
}

fn effective_modules(
    db: &Connection,
    version: i64,
) -> Result<BTreeMap<String, EffectiveModule>, String> {
    // Match prepare_world_runtime_skill's publication filter and priority.
    // In particular, module.activeVersion/status are NOT its selection rule.
    let mut s = db
        .prepare(
            "SELECT p.id,m.id,v.id,v.version,m.moduleKey,v.systemPrompt,v.userPrompt,v.inputParams,
                v.params,v.outputSchema,v.selectedModelId,v.generatedFromMetaSkillKey,
                v.generatedFromMetaSkillVersion,v.generationError
         FROM WorldSkillModule m JOIN WorldSkillPack p ON p.id=m.packId
         JOIN WorldSkillModuleVersion v ON v.moduleId=m.id AND v.isPublished=1
         WHERE p.worldbookVersionId=?1 AND p.status='PUBLISHED'
         ORDER BY m.updatedAt DESC,m.id DESC,v.version DESC",
        )
        .map_err(|_| "读取有效世界技能失败")?;
    let rows = s
        .query_map([version], |r| {
            Ok(EffectiveModule {
                pack_id: r.get(0)?,
                module_id: r.get(1)?,
                version_id: r.get(2)?,
                version: r.get(3)?,
                key: r.get(4)?,
                system: r.get(5)?,
                user: r.get(6)?,
                input: r.get(7)?,
                params: r.get(8)?,
                output: r.get(9)?,
                model: r.get(10)?,
                meta_key: r.get(11)?,
                meta_version: r.get(12)?,
                generation_error: r.get(13)?,
            })
        })
        .map_err(|_| "读取有效世界技能失败")?;
    let mut selected = BTreeMap::new();
    for row in rows {
        let module = row.map_err(|_| "读取有效世界技能失败")?;
        // Lowercase legacy keys are not selected by the actual uppercase lookup.
        if module.key.trim().to_uppercase() == module.key {
            selected.entry(module.key.clone()).or_insert(module);
        }
    }
    Ok(selected)
}

fn schema_copy(db: &Connection, version: i64) -> Result<([String; 3], &'static str), String> {
    let saved = db.query_row(
        "SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",
        [version], |r| Ok([r.get::<_,String>(0)?,r.get(1)?,r.get(2)?]),
    ).optional().map_err(|_| "读取运行规则失败")?;
    if let Some(saved) = saved {
        // Never silently turn a damaged saved rule into a different default.
        serde_json::from_str::<Vec<EntityTypeDefinition>>(&saved[0])
            .map_err(|_| "原运行实体规则无效，未创建副本")?;
        serde_json::from_str::<Vec<RelationTypeDefinition>>(&saved[1])
            .map_err(|_| "原运行关系规则无效，未创建副本")?;
        serde_json::from_str::<TransitionRules>(&saved[2])
            .map_err(|_| "原运行动作规则无效，未创建副本")?;
        return Ok((saved, "EXACT_SAVED_SCHEMA"));
    }
    let default = crate::commands::state_machine::schema::get_world_state_schema(db, version)?;
    let encode = |v: Value| -> Result<String, String> {
        serde_json::to_string(&v).map_err(|_| "固定默认运行规则失败".into())
    };
    Ok((
        [
            encode(json!(default.entity_types))?,
            encode(json!(default.relation_types))?,
            encode(json!(default.transition_rules))?,
        ],
        "MATERIALIZED_HOST_DEFAULT",
    ))
}

fn schema_manifest(schema: &[String; 3]) -> Value {
    json!({"entityTypes":schema[0],"relationTypes":schema[1],"transitionRules":schema[2]})
}

fn definition(db: &Connection, world: i64, version: i64) -> Result<(Value, String), String> {
    check_owner(db, world, version)?;
    let (raw, source): (String, String) = db
        .query_row(
            "SELECT rawDefinition,sourceType FROM WorldbookVersion WHERE id=?1",
            [version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| "读取运行草稿失败")?;
    let raw: Value = serde_json::from_str(&raw).map_err(|_| "运行原稿格式无效")?;
    if !raw.is_object() {
        return Err("运行原稿必须是完整对象".into());
    }
    Ok((raw, source))
}

fn unchanged_authored_content(raw: &Value) -> Value {
    let mut content = raw.clone();
    if let Some(object) = content.as_object_mut() {
        for field in [
            "runtimeRevision",
            "worldSkillBlueprint",
            "actionTemplates",
            "payloadSchema",
        ] {
            object.remove(field);
        }
    }
    content
}

/// Only the original authored inventory supplies stable item references. Never
/// re-seed old initial values under a later stage's property ranges or defaults.
fn original_author_definition(db: &Connection, world: i64, version: i64) -> Result<Value, String> {
    let mut current = version;
    let mut visited = BTreeSet::new();
    for _ in 0..64 {
        if !visited.insert(current) {
            return Err("运行草稿来源链循环".into());
        }
        let (raw, source) = definition(db, world, current)?;
        if source != "RUNTIME_DRAFT" {
            if raw.get("runtimeRevision").is_some() {
                return Err("作者原稿不能声明宿主运行映射".into());
            }
            return Ok(raw);
        }
        let parent = raw
            .pointer("/runtimeRevision/sourceWorldbookVersionId")
            .and_then(Value::as_i64)
            .filter(|id| *id > 0)
            .ok_or("运行草稿来源缺失")?;
        let (parent_raw, _) = definition(db, world, parent)?;
        if unchanged_authored_content(&raw) != unchanged_authored_content(&parent_raw) {
            return Err("运行草稿不能修改已有世界事实、人物或任务原稿".into());
        }
        current = parent;
    }
    Err("运行草稿来源链过长".into())
}

pub(crate) fn validated_blueprint_rules(
    db: &Connection,
    world: i64,
    version: i64,
    raw: &Value,
) -> Result<TransitionRules, String> {
    crate::services::world_blueprint::validate_world_binding(raw)?;
    let original = original_author_definition(db, world, version)?;
    let (_, items) = crate::services::world_seed::prepare_property_seeds(&original)?;
    let seed = crate::services::world_seed::WorldSeed {
        items,
        ..Default::default()
    };
    crate::commands::world_modeling::worldbook::extract_transition_rules_from_draft(raw, &seed)
}

fn validate_blueprint_schema(
    db: &Connection,
    world: i64,
    version: i64,
    raw: &Value,
) -> Result<(), String> {
    if raw.get("worldSkillBlueprint").is_none() {
        return Ok(());
    }
    let rules = validated_blueprint_rules(db, world, version, raw)?;
    let (schema, _) = schema_copy(db, version)?;
    let types: Vec<EntityTypeDefinition> =
        serde_json::from_str(&schema[0]).map_err(|_| "实体规则无效")?;
    let saved_rules: TransitionRules =
        serde_json::from_str(&schema[2]).map_err(|_| "动作规则无效")?;
    if json!(saved_rules) != json!(rules) {
        return Err("玩法蓝图与实际动作规则不一致".into());
    }
    for key in ["ACTOR", "ITEM"] {
        let expected = raw["payloadSchema"]
            .get(key)
            .map(|value| {
                crate::commands::state_machine::schema::normalize_declared_payload_schema(
                    key, value,
                )
            })
            .transpose()?;
        let actual = types
            .iter()
            .find(|entry| entry.key == key)
            .ok_or("运行规则缺少人物或物品类型")?;
        let actual = actual
            .payload_schema
            .as_ref()
            .map(|value| {
                crate::commands::state_machine::schema::normalize_declared_payload_schema(
                    key, value,
                )
            })
            .transpose()?;
        if actual != expected {
            return Err("玩法蓝图与实际属性规则不一致".into());
        }
    }
    Ok(())
}

/// Checks host provenance and the whole current mapping before a draft edit.
/// This deliberately does not require unused status so read-only inspection and
/// later cloning can inspect a version already used by historical progress.
pub(crate) fn validate_runtime_draft(
    db: &Connection,
    world: i64,
    version: i64,
) -> Result<(), String> {
    let (raw, source) = definition(db, world, version)?;
    if source != "RUNTIME_DRAFT" {
        return Err("只能编辑宿主创建的运行草稿".into());
    }
    if !db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM WorldStateSchema WHERE worldbookVersionId=?1)",
            [version],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| "读取运行规则失败")?
    {
        return Err("运行草稿缺少固定规则".into());
    }
    validate_parent_manifest(
        db,
        world,
        version,
        &source,
        &raw,
        &effective_modules(db, version)?,
    )?;
    original_author_definition(db, world, version)?;
    validate_blueprint_schema(db, world, version, &raw)
}

/// Call only after a validated edit in the same immediate transaction. Existing
/// source bindings are retained as provenance; current bindings are refreshed.
pub(crate) fn refresh_runtime_draft_manifest(
    tx: &Transaction<'_>,
    world: i64,
    version: i64,
) -> Result<(), String> {
    let (mut raw, source) = definition(tx, world, version)?;
    if source != "RUNTIME_DRAFT" {
        if raw.get("runtimeRevision").is_some() {
            return Err("作者原稿不能声明宿主运行映射".into());
        }
        return Ok(());
    }
    assert_mutable(tx, world, version)?;
    let manifest = &raw["runtimeRevision"];
    if manifest["version"] != 1
        || manifest["worldbookId"] != world
        || manifest["worldbookVersionId"] != version
        || manifest["unlistedModulePolicy"] != "BUILTIN"
    {
        return Err("运行草稿宿主映射无效".into());
    }
    original_author_definition(tx, world, version)?;
    let old = manifest["modules"]
        .as_array()
        .ok_or("运行草稿模块映射无效")?
        .clone();
    let modules = effective_modules(tx, version)?;
    let keys: BTreeSet<&str> = MODULE_KEYS
        .into_iter()
        .chain(modules.keys().map(String::as_str))
        .collect();
    let mut bindings = Vec::new();
    for key in keys {
        let mut binding = old
            .iter()
            .find(|item| item["moduleKey"] == key)
            .cloned()
            .unwrap_or_else(|| json!({"moduleKey":key}));
        let object = binding.as_object_mut().ok_or("运行草稿模块映射无效")?;
        if let Some(module) = modules.get(key) {
            object.insert("mode".into(), json!("WORLD_MODULE"));
            object.insert("moduleId".into(), json!(module.module_id));
            object.insert("moduleVersionId".into(), json!(module.version_id));
        } else {
            object.insert("mode".into(), json!("BUILTIN"));
            object.remove("moduleId");
            object.remove("moduleVersionId");
        }
        bindings.push(binding);
    }
    let (schema, _) = schema_copy(tx, version)?;
    if raw["runtimeRevision"]["schema"] != schema_manifest(&schema) {
        raw["runtimeRevision"]["schemaMode"] = json!("EDITED_SAVED_SCHEMA");
    }
    raw["runtimeRevision"]["schema"] = schema_manifest(&schema);
    raw["runtimeRevision"]["modules"] = json!(bindings);
    validate_blueprint_schema(tx, world, version, &raw)?;
    tx.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
        params![version, raw.to_string()],
    )
    .map_err(|_| "保存运行草稿映射失败")?;
    validate_runtime_draft(tx, world, version)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuntimeVersionBaseline {
    row: String,
    schema: [String; 3],
    has_saved_schema: bool,
    modules: BTreeMap<String, EffectiveModule>,
}

fn version_baseline(
    db: &Connection,
    world: i64,
    version: i64,
) -> Result<RuntimeVersionBaseline, String> {
    check_owner(db, world, version)?;
    let row = db.query_row("SELECT json_object('id',id,'worldbookId',worldbookId,'version',version,'isPublished',isPublished,'name',name,'sourceType',sourceType,'sourceTemplateId',sourceTemplateId,'summary',summary,'rules',rules,'regions',regions,'factions',factions,'economy',economy,'rawDefinition',rawDefinition) FROM WorldbookVersion WHERE id=?1",
        [version], |row| row.get(0)).map_err(|_| "读取运行版本基线失败")?;
    Ok(RuntimeVersionBaseline {
        row,
        schema: schema_copy(db, version)?.0,
        has_saved_schema: db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM WorldStateSchema WHERE worldbookVersionId=?1)",
                [version],
                |row| row.get(0),
            )
            .map_err(|_| "读取规则基线失败")?,
        modules: effective_modules(db, version)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuntimeActivationBaseline {
    pub target_version_id: i64,
    world: i64,
    source_version_id: i64,
    source: RuntimeVersionBaseline,
    target: RuntimeVersionBaseline,
}

impl RuntimeActivationBaseline {
    pub(crate) fn validate_baseline(&self, db: &Connection) -> Result<(), String> {
        if capture_activation(
            db,
            self.world,
            self.source_version_id,
            self.target_version_id,
        )? != *self
        {
            return Err("运行阶段草稿或原版本已变化，请重新发起续章".into());
        }
        Ok(())
    }
}

pub(crate) fn capture_activation(
    db: &Connection,
    world: i64,
    source_version: i64,
    target_version: i64,
) -> Result<RuntimeActivationBaseline, String> {
    let (source_raw, source_type) = definition(db, world, source_version)?;
    if source_type == "RUNTIME_DRAFT" {
        validate_runtime_draft(db, world, source_version)?;
    } else if source_raw.get("runtimeRevision").is_some() {
        return Err("作者原稿不能声明宿主运行映射".into());
    }
    validate_runtime_draft(db, world, target_version)?;
    assert_mutable(db, world, target_version)?;
    let (raw, _) = definition(db, world, target_version)?;
    if raw["runtimeRevision"]["sourceWorldbookVersionId"] != source_version
        || target_version == source_version
    {
        return Err("阶段草稿必须直接复制自当前进度使用的运行版本".into());
    }
    Ok(RuntimeActivationBaseline {
        target_version_id: target_version,
        world,
        source_version_id: source_version,
        source: version_baseline(db, world, source_version)?,
        target: version_baseline(db, world, target_version)?,
    })
}

/// Compatibility is read-only: defaults never initialize missing live values,
/// and removed/reranged properties cannot hide or rewrite current attributes.
pub(crate) fn validate_graph_compatibility(
    db: &Connection,
    world: i64,
    branch: i64,
    version: i64,
) -> Result<(), String> {
    check_owner(db, world, version)?;
    let (saved, _) = schema_copy(db, version)?;
    let types: Vec<EntityTypeDefinition> =
        serde_json::from_str(&saved[0]).map_err(|_| "实体规则无效")?;
    let relations: Vec<RelationTypeDefinition> =
        serde_json::from_str(&saved[1]).map_err(|_| "关系规则无效")?;
    let schemas = crate::services::world_properties::schema_map(&types)?;
    let (raw, _) = definition(db, world, version)?;
    let source = raw
        .pointer("/runtimeRevision/sourceWorldbookVersionId")
        .and_then(Value::as_i64)
        .unwrap_or(version);
    check_owner(db, world, source)?;
    let source_types: Vec<EntityTypeDefinition> =
        serde_json::from_str(&schema_copy(db, source)?.0[0]).map_err(|_| "原实体规则无效")?;
    let source_schemas = crate::services::world_properties::schema_map(&source_types)?;
    let mut statement = db.prepare("SELECT id,entityType,status,payload FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2")
        .map_err(|_| "读取当前实体失败")?;
    let rows = statement
        .query_map(params![world, branch], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|_| "读取当前实体失败")?;
    let mut entity_types = BTreeMap::new();
    for row in rows {
        let (id, kind, status, payload) = row.map_err(|_| "读取当前实体失败")?;
        let declared = types
            .iter()
            .find(|item| item.key == kind)
            .ok_or("阶段规则不支持已有实体类型")?;
        if !declared.statuses.contains(&status) {
            return Err("阶段规则不支持已有实体状态".into());
        }
        let payload: Value = serde_json::from_str(&payload).map_err(|_| "当前实体属性无效")?;
        if let Some(attributes) = payload.get("attributes") {
            let empty = crate::models::PayloadSchema {
                attributes: Vec::new(),
                tags: Vec::new(),
                inventory_enabled: false,
                inventory_slots: None,
            };
            crate::services::world_properties::validate_attributes_patch(
                schemas.get(&kind).unwrap_or(&empty),
                attributes,
            )
            .map_err(|error| format!("阶段规则与当前实体属性不兼容：{error}"))?;
        } else if matches!(kind.as_str(), "ACTOR" | "ITEM") {
            let empty = crate::models::PayloadSchema {
                attributes: Vec::new(),
                tags: Vec::new(),
                inventory_enabled: false,
                inventory_slots: None,
            };
            let current = crate::services::world_properties::project_current_attributes(
                source_schemas.get(&kind).unwrap_or(&empty),
                &payload,
            );
            let target_schema = schemas.get(&kind).unwrap_or(&empty);
            crate::services::world_properties::validate_attributes_patch(target_schema, &current)?;
            let target_current = crate::services::world_properties::project_current_attributes(
                target_schema,
                &payload,
            );
            if current != target_current {
                return Err(
                    "阶段规则会改变旧版当前属性的读取含义；请保留现有属性名称和映射".into(),
                );
            }
        }
        entity_types.insert(id, kind);
    }
    let mut statement = db.prepare("SELECT fromEntityId,toEntityId,relationType FROM SimulationRelation WHERE worldbookId=?1 AND branchId=?2")
        .map_err(|_| "读取当前关系失败")?;
    let rows = statement
        .query_map(params![world, branch], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|_| "读取当前关系失败")?;
    for row in rows {
        let (from, to, kind) = row.map_err(|_| "读取当前关系失败")?;
        let declared = relations
            .iter()
            .find(|item| item.key == kind)
            .ok_or("阶段规则不支持已有关系类型")?;
        let from = entity_types.get(&from).ok_or("当前关系来源不在本分支")?;
        let to = entity_types.get(&to).ok_or("当前关系目标不在本分支")?;
        if declared
            .from_entity_type
            .as_ref()
            .is_some_and(|kind| kind != from)
            || declared
                .to_entity_type
                .as_ref()
                .is_some_and(|kind| kind != to)
        {
            return Err("阶段规则与当前关系两端类型不兼容".into());
        }
    }
    Ok(())
}

fn validate_parent_manifest(
    db: &Connection,
    world: i64,
    version: i64,
    source_type: &str,
    definition: &Value,
    modules: &BTreeMap<String, EffectiveModule>,
) -> Result<(), String> {
    let Some(manifest) = definition.get("runtimeRevision") else {
        if source_type == "RUNTIME_DRAFT" {
            return Err("宿主运行草稿缺少完整版本映射".into());
        }
        return Ok(());
    };
    // User-authored JSON never establishes this host-owned mapping.
    if source_type != "RUNTIME_DRAFT"
        || manifest["version"] != 1
        || manifest["worldbookId"] != world
        || manifest["worldbookVersionId"] != version
        || manifest["unlistedModulePolicy"] != "BUILTIN"
    {
        return Err("原稿包含非宿主或不匹配的运行版本映射，未覆盖原稿".into());
    }
    let parent = manifest["sourceWorldbookVersionId"]
        .as_i64()
        .filter(|id| *id != version)
        .ok_or("运行草稿父版本无效")?;
    check_owner(db, world, parent)?;
    let (schema, _) = schema_copy(db, version)?;
    if manifest["schema"] != schema_manifest(&schema) {
        return Err("运行草稿属性或动作规则与宿主映射不一致".into());
    }
    let bindings = manifest["modules"]
        .as_array()
        .ok_or("运行草稿模块映射无效")?;
    let expected: BTreeSet<&str> = MODULE_KEYS
        .into_iter()
        .chain(modules.keys().map(String::as_str))
        .collect();
    let mut seen = BTreeSet::new();
    for binding in bindings {
        let key = binding["moduleKey"]
            .as_str()
            .ok_or("运行草稿模块映射无效")?;
        if !expected.contains(key) || !seen.insert(key) {
            return Err("运行草稿模块映射不完整或重复".into());
        }
        match modules.get(key) {
            Some(module)
                if binding["mode"] == "WORLD_MODULE"
                    && binding["moduleId"] == module.module_id
                    && binding["moduleVersionId"] == module.version_id => {}
            None if binding["mode"] == "BUILTIN" => {}
            _ => return Err("运行草稿模块与实际有效版本已不一致".into()),
        }
    }
    if seen != expected {
        return Err("运行草稿模块映射不完整".into());
    }
    Ok(())
}

/// Clone the effective runtime into an UNAPPLIED world version. No State, node,
/// actor, graph, audit, model config, source publication or global Worldbook is
/// modified. Roll back the caller's transaction on any error. Its eventual
/// activation must validate the original author-version and current head again.
pub(crate) fn clone_runtime_draft(
    tx: &Transaction<'_>,
    world: i64,
    source_version: i64,
) -> Result<ClonedRuntimeDraft, String> {
    check_owner(tx, world, source_version)?;
    let (raw, source_type): (String, String) = tx
        .query_row(
            "SELECT rawDefinition,sourceType FROM WorldbookVersion WHERE id=?1",
            [source_version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "读取作者版本原稿失败")?;
    let mut definition: Value = serde_json::from_str(&raw).map_err(|_| "作者版本原稿格式无效")?;
    if !definition.is_object() {
        return Err("作者版本原稿必须是完整对象".into());
    }
    let (schema, schema_mode) = schema_copy(tx, source_version)?;
    let modules = effective_modules(tx, source_version)?;
    validate_parent_manifest(
        tx,
        world,
        source_version,
        &source_type,
        &definition,
        &modules,
    )?;
    let version_number: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(version),0)+1 FROM WorldbookVersion WHERE worldbookId=?1",
            [world],
            |r| r.get(0),
        )
        .map_err(|_| "读取世界版本号失败")?;
    tx.execute(
        "INSERT INTO WorldbookVersion(worldbookId,version,isPublished,name,sourceType,sourceTemplateId,summary,rules,regions,factions,economy,rawDefinition)
         SELECT worldbookId,?2,0,name,'RUNTIME_DRAFT',sourceTemplateId,summary,rules,regions,factions,economy,rawDefinition FROM WorldbookVersion WHERE id=?1",
        params![source_version,version_number],
    ).map_err(|_| "创建运行草稿版本失败")?;
    let version_id = tx.last_insert_rowid();
    tx.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(?1,?2,?3,?4)",
        params![version_id,schema[0],schema[1],schema[2]]).map_err(|_| "复制运行规则失败")?;
    let pack_id = if modules.is_empty() {
        None
    } else {
        tx.execute(
            "INSERT INTO WorldSkillPack(worldbookVersionId,status) VALUES(?1,'PUBLISHED')",
            [version_id],
        )
        .map_err(|_| "创建运行草稿技能包失败")?;
        Some(tx.last_insert_rowid())
    };
    let keys: BTreeSet<&str> = MODULE_KEYS
        .into_iter()
        .chain(modules.keys().map(String::as_str))
        .collect();
    let mut bindings = Vec::new();
    for key in keys {
        let Some(module) = modules.get(key) else {
            bindings.push(json!({"moduleKey":key,"mode":"BUILTIN"}));
            continue;
        };
        tx.execute("INSERT INTO WorldSkillModule(packId,moduleKey,status,activeVersion) VALUES(?1,?2,'PUBLISHED',?3)",
            params![pack_id,key,module.version]).map_err(|_| "复制运行模块失败")?;
        let module_id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO WorldSkillModuleVersion(moduleId,version,systemPrompt,userPrompt,inputParams,params,outputSchema,selectedModelId,generatedFromMetaSkillKey,generatedFromMetaSkillVersion,generationError,isPublished)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,1)",
            params![module_id,module.version,module.system,module.user,module.input,module.params,module.output,module.model,module.meta_key,module.meta_version,module.generation_error],
        ).map_err(|_| "复制运行模块版本失败")?;
        bindings.push(
            json!({"moduleKey":key,"mode":"WORLD_MODULE","moduleId":module_id,
            "moduleVersionId":tx.last_insert_rowid(),"sourcePackId":module.pack_id,
            "sourceModuleId":module.module_id,"sourceModuleVersionId":module.version_id}),
        );
    }
    let manifest = json!({"version":1,"worldbookId":world,"worldbookVersionId":version_id,
        "sourceWorldbookVersionId":source_version,"schemaMode":schema_mode,"schema":schema_manifest(&schema),"modules":bindings,
        "unlistedModulePolicy":"BUILTIN"});
    // Only the child's host metadata changes. The complete parent rawDefinition
    // (including its own host manifest, if any) remains at source_version.
    definition["runtimeRevision"] = manifest.clone();
    tx.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
        params![
            version_id,
            serde_json::to_string(&definition).map_err(|_| "保存运行草稿来源失败")?
        ],
    )
    .map_err(|_| "保存运行草稿来源失败")?;
    Ok(ClonedRuntimeDraft {
        worldbook_id: world,
        source_version_id: source_version,
        version_id,
        version_number,
        pack_id,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let db = crate::db::open_ephemeral_database().unwrap();
        db.execute_batch("INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'旧世界','CUSTOM','{}'),(2,'别的世界','CUSTOM','{}');
            INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'旧版本','CUSTOM','{\"world\":{\"answerPlan\":\"unchanged\"}}'),(20,2,1,'别的版本','CUSTOM','{}');
            INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(10,'[]','[]','{}');").unwrap();
        db
    }

    #[test]
    fn initial_state_and_historical_nodes_seal_even_without_active_head() {
        let db = database();
        assert_mutable(&db, 1, 10).unwrap();
        db.execute("INSERT INTO SimulationState(id,worldbookId,worldbookVersionId,branchId) VALUES(1,1,10,99)",[]).unwrap();
        assert_eq!(inspect_usage(&db, 1, 10).unwrap().state_ids, vec![1]);
        assert!(assert_mutable(&db, 1, 10).is_err());
        db.execute("DELETE FROM SimulationState", []).unwrap();
        db.execute("INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,nodeType,mode,status) VALUES(2,1,10,99,'START','CHOICE','FAILED')",[]).unwrap();
        assert_eq!(inspect_usage(&db, 1, 10).unwrap().node_ids, vec![2]);
        assert!(assert_mutable(&db, 1, 10).is_err());
        assert!(inspect_usage(&db, 2, 10).is_err());
    }

    #[test]
    fn frozen_snapshot_seals_without_live_rows_and_bad_legacy_snapshot_is_not_mutable() {
        let db = database();
        db.execute("INSERT INTO WorldbookSnapshot(id,worldbookId,branchId,title,stateSnapshot,narrativeSnapshot) VALUES(1,1,99,'存档','{\"worldbookVersionId\":10}','{\"node\":{\"worldbookVersionId\":10}}')",[]).unwrap();
        assert_eq!(inspect_usage(&db, 1, 10).unwrap().snapshot_ids, vec![1]);
        db.execute(
            "UPDATE WorldbookSnapshot SET stateSnapshot='broken',narrativeSnapshot=NULL",
            [],
        )
        .unwrap();
        assert_eq!(
            inspect_usage(&db, 1, 10).unwrap().unresolved_snapshot_ids,
            vec![1]
        );
        assert!(assert_mutable(&db, 1, 10).is_err());
        assert_mutable(&db, 2, 20).unwrap();
    }

    fn add_modules(db: &Connection) {
        db.execute_batch("INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(1,10,'PUBLISHED'),(2,10,'PUBLISHED'),(3,10,'DRAFT');
            INSERT INTO WorldSkillModule(id,packId,moduleKey,status,activeVersion,updatedAt) VALUES
            (1,1,'NARRATIVE_WRITER','PUBLISHED',7,'2026-01-01'),
            (2,2,'NARRATIVE_WRITER','DRAFT',99,'2026-02-01'),
            (3,3,'NARRATIVE_WRITER','PUBLISHED',1,'2026-03-01'),
            (4,1,'CHOICE_GENERATOR','PUBLISHED',1,'2026-01-01');
            INSERT INTO WorldSkillModuleVersion(id,moduleId,version,userPrompt,isPublished,selectedModelId,params) VALUES
            (1,1,7,'old pack',1,NULL,'{}'),(2,2,2,'winner',1,44,'{\"temperature\":0.4}'),
            (3,2,99,'unpublished draft',0,55,NULL),(4,3,1,'unpublished pack',1,NULL,NULL),
            (5,4,1,'follow default',1,NULL,NULL);").unwrap();
    }

    #[test]
    fn clone_freezes_actual_publication_priority_preserves_bindings_and_leaves_old_world_untouched()
    {
        let mut db = database();
        add_modules(&db);
        db.execute(
            "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
            [],
        )
        .unwrap();
        let variables = std::collections::HashMap::new();
        let original = crate::services::world_runtime::prepare_world_runtime_skill(
            &db,
            10,
            "NARRATIVE_WRITER",
            &variables,
        )
        .unwrap()
        .unwrap();
        assert_eq!(original.world_skill_module_version_id, 2);
        let before = db.total_changes();
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let clone = clone_runtime_draft(&tx, 1, 10).unwrap();
        assert_eq!(
            (
                clone.worldbook_id,
                clone.source_version_id,
                clone.version_number
            ),
            (1, 10, 2)
        );
        assert_eq!(clone.manifest["schemaMode"], "EXACT_SAVED_SCHEMA");
        assert_eq!(clone.manifest["modules"].as_array().unwrap().len(), 15);
        let winner = &clone.manifest["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["moduleKey"] == "NARRATIVE_WRITER")
            .unwrap();
        assert_eq!(winner["sourceModuleVersionId"], 2);
        let selected = effective_modules(&tx, clone.version_id).unwrap();
        assert_eq!(selected["NARRATIVE_WRITER"].user, "winner");
        assert_eq!(selected["NARRATIVE_WRITER"].model, Some(44));
        assert_eq!(
            selected["NARRATIVE_WRITER"].params.as_deref(),
            Some("{\"temperature\":0.4}")
        );
        assert_eq!(selected["CHOICE_GENERATOR"].model, None);
        let copied = crate::services::world_runtime::prepare_world_runtime_skill(
            &tx,
            clone.version_id,
            "NARRATIVE_WRITER",
            &variables,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            copied.rendered_system_prompt,
            original.rendered_system_prompt
        );
        assert_eq!(copied.rendered_user_prompt, original.rendered_user_prompt);
        assert_eq!(copied.params, original.params);
        assert_eq!(
            json!(copied.world_skill_module_version_id),
            winner["moduleVersionId"]
        );
        assert!(clone.pack_id.is_some());
        assert_mutable(&tx, 1, clone.version_id).unwrap();
        tx.commit().unwrap();
        assert!(db.total_changes() > before);
        assert_eq!(
            db.query_row("SELECT worldbookVersionId FROM SimulationState", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            10
        );
        assert_eq!(
            db.query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=10",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "{\"world\":{\"answerPlan\":\"unchanged\"}}"
        );
        assert_eq!(
            db.query_row(
                "SELECT isPublished FROM WorldbookVersion WHERE id=?1",
                [clone.version_id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT sourceType FROM WorldbookVersion WHERE id=?1",
                [clone.version_id],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "RUNTIME_DRAFT"
        );
        assert_eq!(db.query_row("SELECT COUNT(*) FROM WorldSkillModuleVersion WHERE id IN(1,2,4,5) AND isPublished=1",[],|r|r.get::<_,i64>(0)).unwrap(),4);
        let new_raw: String = db
            .query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
                [clone.version_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&new_raw).unwrap()["world"]["answerPlan"],
            "unchanged"
        );
        for table in [
            "NarrativeNode",
            "LlmCallLog",
            "SimulationEntity",
            "SimulationRelation",
            "ModelConfig",
        ] {
            assert_eq!(
                db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0,
                "{table}"
            );
        }
    }

    #[test]
    fn clone_materializes_absent_schema_and_records_builtin_without_publishing_or_applying() {
        let mut db = database();
        let expected =
            crate::commands::state_machine::schema::get_world_state_schema(&db, 20).unwrap();
        let tx = db.transaction().unwrap();
        let clone = clone_runtime_draft(&tx, 2, 20).unwrap();
        assert_eq!(clone.manifest["schemaMode"], "MATERIALIZED_HOST_DEFAULT");
        assert!(clone.manifest["modules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["mode"] == "BUILTIN"));
        assert!(clone.pack_id.is_none());
        let copied =
            crate::commands::state_machine::schema::get_world_state_schema(&tx, clone.version_id)
                .unwrap();
        assert_eq!(json!(copied.entity_types), json!(expected.entity_types));
        assert_eq!(
            json!(copied.transition_rules),
            json!(expected.transition_rules)
        );
        tx.rollback().unwrap();
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM WorldbookVersion", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn invalid_source_never_partially_clones_or_borrows_another_world() {
        let mut db = database();
        db.execute("UPDATE WorldStateSchema SET transitionRules='broken'", [])
            .unwrap();
        let tx = db.transaction().unwrap();
        assert!(clone_runtime_draft(&tx, 2, 10).is_err());
        assert!(clone_runtime_draft(&tx, 1, 10).is_err());
        assert_eq!(
            tx.query_row("SELECT COUNT(*) FROM WorldbookVersion", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            2
        );
        tx.rollback().unwrap();
    }

    #[test]
    fn reserved_author_data_is_not_host_authority_and_later_clone_preserves_exact_parent() {
        let mut db = database();
        db.execute("UPDATE WorldbookVersion SET rawDefinition='{\"runtimeRevision\":{\"version\":1}}' WHERE id=20",[]).unwrap();
        let tx = db.transaction().unwrap();
        assert!(clone_runtime_draft(&tx, 2, 20).is_err());
        tx.rollback().unwrap();
        let tx = db.transaction().unwrap();
        let first = clone_runtime_draft(&tx, 1, 10).unwrap();
        let parent_before: String = tx
            .query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
                [first.version_id],
                |r| r.get(0),
            )
            .unwrap();
        let second = clone_runtime_draft(&tx, 1, first.version_id).unwrap();
        assert_eq!(
            second.manifest["sourceWorldbookVersionId"],
            first.version_id
        );
        let parent_after: String = tx
            .query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
                [first.version_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parent_before, parent_after);
        assert_eq!(second.version_number, 3);
        tx.execute(
            "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
            params![
                first.version_id,
                parent_before.replace("\"mode\":\"BUILTIN\"", "\"mode\":\"WORLD_MODULE\"")
            ],
        )
        .unwrap();
        assert!(clone_runtime_draft(&tx, 1, first.version_id).is_err());
        tx.rollback().unwrap();
    }
}
