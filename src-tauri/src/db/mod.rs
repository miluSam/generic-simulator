use std::{fs, path::Path};

use rusqlite::{params, Connection, OptionalExtension};

const CORE_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS ModelConfig (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  provider TEXT,
  apiUrl TEXT,
  apiKey TEXT,
  accessKeyId TEXT,
  secretAccessKey TEXT,
  authType TEXT,
  callMethod TEXT,
  modelVersion TEXT,
  region TEXT,
  modelType TEXT NOT NULL DEFAULT 'CHAT',
  isActive BOOLEAN NOT NULL DEFAULT 1,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS SkillTemplate (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  key TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  scope TEXT NOT NULL,
  description TEXT,
  category TEXT,
  activeVersion INTEGER,
  selectedModelId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS SkillVersion (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  templateId INTEGER NOT NULL,
  version INTEGER NOT NULL,
  systemPrompt TEXT,
  userPrompt TEXT NOT NULL,
  inputParams TEXT,
  params TEXT,
  outputSchema TEXT,
  enableThinking BOOLEAN NOT NULL DEFAULT 0,
  enableSearch BOOLEAN NOT NULL DEFAULT 0,
  streaming BOOLEAN NOT NULL DEFAULT 0,
  topP REAL,
  isPublished BOOLEAN NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(templateId, version)
);

CREATE TABLE IF NOT EXISTS SimulationProject (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  slug TEXT NOT NULL UNIQUE,
  genre TEXT NOT NULL,
  description TEXT,
  status TEXT NOT NULL DEFAULT 'DRAFT',
  defaultMode TEXT NOT NULL DEFAULT 'MIXED',
  ownerId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS Worldbook (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  publishedVersionId INTEGER,
  name TEXT NOT NULL,
  sourceType TEXT NOT NULL,
  sourceTemplateId TEXT,
  summary TEXT,
  rules TEXT,
  regions TEXT,
  factions TEXT,
  economy TEXT,
  rawDefinition TEXT NOT NULL,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS WorldbookVersion (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  version INTEGER NOT NULL,
  isPublished BOOLEAN NOT NULL DEFAULT 1,
  name TEXT NOT NULL,
  sourceType TEXT NOT NULL,
  sourceTemplateId TEXT,
  summary TEXT,
  rules TEXT,
  regions TEXT,
  factions TEXT,
  economy TEXT,
  rawDefinition TEXT NOT NULL,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, version)
);

CREATE TABLE IF NOT EXISTS WorldSkillPack (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookVersionId INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'DRAFT',
  generatedFromBlueprintKey TEXT,
  generatedFromBlueprintVersion INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS WorldSkillModule (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  packId INTEGER NOT NULL,
  moduleKey TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'DRAFT',
  activeVersion INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(packId, moduleKey)
);

CREATE TABLE IF NOT EXISTS WorldSkillModuleVersion (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  moduleId INTEGER NOT NULL,
  version INTEGER NOT NULL,
  systemPrompt TEXT,
  userPrompt TEXT NOT NULL,
  inputParams TEXT,
  params TEXT,
  outputSchema TEXT,
  selectedModelId INTEGER,
  generatedFromMetaSkillKey TEXT,
  generatedFromMetaSkillVersion INTEGER,
  generationError TEXT,
  isPublished BOOLEAN NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(moduleId, version)
);

CREATE TABLE IF NOT EXISTS Actor (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  worldbookId INTEGER,
  name TEXT NOT NULL,
  role TEXT,
  biography TEXT,
  profile TEXT NOT NULL DEFAULT '{}',
  statusSnapshot TEXT,
  resources TEXT,
  isPlayable BOOLEAN NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS SimulationState (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  worldbookId INTEGER,
  worldbookVersionId INTEGER,
  currentScene TEXT,
  currentTask TEXT,
  currentTime TEXT,
  globalState TEXT,
  resourceState TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS NarrativeNode (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  worldbookVersionId INTEGER,
  parentId INTEGER,
  actorId INTEGER,
  nodeType TEXT NOT NULL,
  mode TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'PENDING',
  inputText TEXT,
  selectedChoice TEXT,
  choiceSet TEXT,
  planningData TEXT,
  stateDelta TEXT,
  idempotencyKey TEXT UNIQUE,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS NarrativeSegment (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  nodeId INTEGER NOT NULL UNIQUE,
  prose TEXT NOT NULL,
  structured TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS MemoryEntry (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  nodeId INTEGER,
  actorId INTEGER,
  type TEXT NOT NULL,
  memoryKey TEXT NOT NULL,
  content TEXT NOT NULL,
  importance INTEGER NOT NULL DEFAULT 0,
  isCompressed BOOLEAN NOT NULL DEFAULT 0,
  isPermanent BOOLEAN NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(projectId, type, memoryKey)
);

CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER,
  worldbookVersionId INTEGER,
  worldSkillPackId INTEGER,
  worldSkillModuleKey TEXT,
  worldSkillModuleVersionId INTEGER,
  generatedFromMetaSkillKey TEXT,
  generatedFromMetaSkillVersion INTEGER,
  skillKey TEXT,
  skillVersion INTEGER,
  modelName TEXT NOT NULL,
  providerName TEXT,
  skill TEXT NOT NULL,
  response TEXT,
  inputTokens INTEGER,
  outputTokens INTEGER,
  cost REAL,
  latencyMs INTEGER,
  errorType TEXT,
  errorMessage TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS NarrativeBranch (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  key TEXT NOT NULL,
  name TEXT NOT NULL,
  sourceSnapshotId INTEGER,
  headNodeId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(projectId, key)
);

CREATE TABLE IF NOT EXISTS SimulationEntity (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  entityType TEXT NOT NULL,
  entityKey TEXT NOT NULL,
  name TEXT NOT NULL,
  summary TEXT,
  status TEXT NOT NULL DEFAULT 'ACTIVE',
  payload TEXT NOT NULL DEFAULT '{}',
  sourceNodeId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(projectId, branchId, entityType, entityKey)
);

CREATE TABLE IF NOT EXISTS SimulationEntityState (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entityId INTEGER NOT NULL,
  projectId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  nodeId INTEGER,
  stateKind TEXT NOT NULL,
  stateLabel TEXT,
  payload TEXT NOT NULL DEFAULT '{}',
  causedBy TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS SimulationRelation (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  fromEntityId INTEGER NOT NULL,
  toEntityId INTEGER NOT NULL,
  relationType TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'ACTIVE',
  payload TEXT NOT NULL DEFAULT '{}',
  sourceNodeId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(projectId, branchId, fromEntityId, toEntityId, relationType)
);

CREATE TABLE IF NOT EXISTS ProjectSnapshot (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  projectId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  sourceNodeId INTEGER,
  sourceStateId INTEGER,
  title TEXT NOT NULL,
  description TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS EvalSuite (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  targetType TEXT NOT NULL,
  targetKey TEXT NOT NULL,
  description TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS EvalCase (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  suiteId INTEGER NOT NULL,
  name TEXT NOT NULL,
  inputPayload TEXT NOT NULL,
  expectedRules TEXT NOT NULL,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS EvalRun (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  suiteId INTEGER NOT NULL,
  targetType TEXT NOT NULL,
  targetKey TEXT NOT NULL,
  totalCases INTEGER NOT NULL DEFAULT 0,
  passedCases INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'PENDING',
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS EvalRunItem (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  runId INTEGER NOT NULL,
  caseId INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'PENDING',
  rawOutput TEXT,
  verdict TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS AsyncTask (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  taskType TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'PENDING',
  projectId INTEGER,
  branchId INTEGER,
  actorId INTEGER,
  worldbookVersionId INTEGER,
  dedupeKey TEXT NOT NULL,
  payload TEXT NOT NULL DEFAULT '{}',
  retryCount INTEGER NOT NULL DEFAULT 0,
  lastError TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  startedAt TEXT,
  finishedAt TEXT
);

CREATE TABLE IF NOT EXISTS WorldStateSchema (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookVersionId INTEGER NOT NULL,
  entityTypes TEXT NOT NULL DEFAULT '[]',
  relationTypes TEXT NOT NULL DEFAULT '[]',
  transitionRules TEXT NOT NULL DEFAULT '{}',
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookVersionId)
);

CREATE INDEX IF NOT EXISTS idx_skill_version_published ON SkillVersion(templateId, isPublished);
CREATE INDEX IF NOT EXISTS idx_world_skill_pack_status ON WorldSkillPack(worldbookVersionId, status);
CREATE INDEX IF NOT EXISTS idx_world_skill_module_status ON WorldSkillModule(packId, status);
CREATE INDEX IF NOT EXISTS idx_memory_project_type ON MemoryEntry(projectId, type, importance);
CREATE INDEX IF NOT EXISTS idx_runtime_project_time ON LlmCallLog(projectId, createdAt);
CREATE INDEX IF NOT EXISTS idx_runtime_skill_version ON LlmCallLog(skillKey, skillVersion);
CREATE INDEX IF NOT EXISTS idx_branch_project_key ON NarrativeBranch(projectId, key);
CREATE INDEX IF NOT EXISTS idx_state_entity_project_branch ON SimulationEntity(projectId, branchId, entityType);
CREATE INDEX IF NOT EXISTS idx_state_snapshot_entity ON SimulationEntityState(entityId, createdAt);
CREATE INDEX IF NOT EXISTS idx_state_relation_project_branch ON SimulationRelation(projectId, branchId, relationType);
CREATE INDEX IF NOT EXISTS idx_async_task_status ON AsyncTask(status, createdAt);
CREATE INDEX IF NOT EXISTS idx_world_state_schema_version ON WorldStateSchema(worldbookVersionId);
CREATE INDEX IF NOT EXISTS idx_memory_permanent ON MemoryEntry(projectId, isPermanent, branchId);
"#;

pub fn bootstrap_database(database_path: &Path) -> Result<(), String> {
    if let Some(parent) = database_path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建数据库目录失败：{error}"))?;
    }

    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开 SQLite 数据库失败：{error}"))?;

    connection
        .execute_batch(CORE_SCHEMA_SQL)
        .map_err(|error| format!("初始化桌面数据库结构失败：{error}"))?;

    ensure_column(
        &connection,
        "SimulationProject",
        "activeBranchId",
        "INTEGER",
    )?;
    ensure_column(&connection, "NarrativeNode", "branchId", "INTEGER")?;
    ensure_column(&connection, "SimulationState", "branchId", "INTEGER")?;
    ensure_column(&connection, "MemoryEntry", "branchId", "INTEGER")?;
    ensure_column(
        &connection,
        "MemoryEntry",
        "compressionGeneration",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(&connection, "LlmCallLog", "branchId", "INTEGER")?;

    seed_main_branches(&connection)?;
    seed_builtin_skills(&connection)?;

    Ok(())
}

fn ensure_column(
    connection: &Connection,
    table: &str,
    column: &str,
    sql_type: &str,
) -> Result<(), String> {
    if column_exists(connection, table, column)? {
        return Ok(());
    }

    connection
        .execute(
            &format!("ALTER TABLE \"{table}\" ADD COLUMN \"{column}\" {sql_type}"),
            [],
        )
        .map_err(|error| format!("为 {table} 添加 {column} 字段失败：{error}"))?;

    Ok(())
}

fn column_exists(connection: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut statement = connection
        .prepare(&format!(r#"PRAGMA table_info("{table}")"#))
        .map_err(|error| format!("读取 {table} 表结构失败：{error}"))?;
    let mut rows = statement
        .query([])
        .map_err(|error| format!("查询 {table} 字段失败：{error}"))?;

    while let Some(row) = rows
        .next()
        .map_err(|error| format!("遍历 {table} 字段失败：{error}"))?
    {
        let name: String = row
            .get(1)
            .map_err(|error| format!("读取 {table} 字段名失败：{error}"))?;
        if name == column {
            return Ok(true);
        }
    }

    Ok(false)
}

fn seed_main_branches(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare(r#"SELECT id FROM SimulationProject ORDER BY id ASC"#)
        .map_err(|error| format!("读取项目列表失败：{error}"))?;
    let project_ids = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("查询项目 ID 失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("收集项目 ID 失败：{error}"))?;

    for project_id in project_ids {
        let branch_id = connection
            .query_row(
                r#"SELECT id FROM NarrativeBranch WHERE projectId = ?1 AND key = 'main' LIMIT 1"#,
                [project_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("读取主分支失败：{error}"))?;

        let resolved_branch_id = match branch_id {
            Some(id) => id,
            None => {
                connection
                    .execute(
                        r#"INSERT INTO NarrativeBranch (projectId, key, name, createdAt, updatedAt)
               VALUES (?1, 'main', '主线分支', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)"#,
                        [project_id],
                    )
                    .map_err(|error| format!("创建主分支失败：{error}"))?;

                connection.last_insert_rowid()
            }
        };

        connection
            .execute(
                r#"UPDATE SimulationProject
           SET activeBranchId = COALESCE(activeBranchId, ?2)
           WHERE id = ?1"#,
                params![project_id, resolved_branch_id],
            )
            .map_err(|error| format!("回填项目活动分支失败：{error}"))?;

        update_branch_backfill(
            connection,
            "NarrativeNode",
            "projectId",
            project_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "SimulationState",
            "projectId",
            project_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "MemoryEntry",
            "projectId",
            project_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "LlmCallLog",
            "projectId",
            project_id,
            resolved_branch_id,
        )?;

        let head_node_id = connection
      .query_row(
        r#"SELECT id FROM NarrativeNode WHERE projectId = ?1 ORDER BY createdAt DESC, id DESC LIMIT 1"#,
        [project_id],
        |row| row.get::<_, i64>(0),
      )
      .optional()
      .map_err(|error| format!("读取分支头节点失败：{error}"))?;

        connection
            .execute(
                r#"UPDATE NarrativeBranch
           SET headNodeId = COALESCE(headNodeId, ?2), updatedAt = CURRENT_TIMESTAMP
           WHERE id = ?1"#,
                params![resolved_branch_id, head_node_id],
            )
            .map_err(|error| format!("回填主分支头节点失败：{error}"))?;
    }

    Ok(())
}

fn update_branch_backfill(
    connection: &Connection,
    table: &str,
    foreign_key: &str,
    project_id: i64,
    branch_id: i64,
) -> Result<(), String> {
    connection
        .execute(
            &format!(
                r#"UPDATE "{table}"
           SET branchId = COALESCE(branchId, ?2)
           WHERE "{foreign_key}" = ?1"#
            ),
            params![project_id, branch_id],
        )
        .map_err(|error| format!("回填 {table}.branchId 失败：{error}"))?;
    Ok(())
}

#[derive(Clone, Copy)]
struct BuiltinSkillSeed {
    key: &'static str,
    name: &'static str,
    scope: &'static str,
    description: &'static str,
    category: &'static str,
    system_prompt: &'static str,
    user_prompt: &'static str,
    output_schema: &'static str,
}

fn seed_builtin_skills(connection: &Connection) -> Result<(), String> {
    for seed in builtin_skill_seeds() {
        let template_id = if let Some(template_id) = connection
            .query_row(
                r#"SELECT id FROM SkillTemplate WHERE key = ?1 LIMIT 1"#,
                [seed.key],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("检查内置技能模板失败：{error}"))?
        {
            template_id
        } else {
            connection
                .execute(
                    r#"
                    INSERT INTO SkillTemplate (
                      key, name, scope, description, category, activeVersion, selectedModelId, createdAt, updatedAt
                    )
                    VALUES (?1, ?2, ?3, ?4, ?5, 1, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                    "#,
                    params![
                        seed.key,
                        seed.name,
                        seed.scope,
                        seed.description,
                        seed.category,
                    ],
                )
                .map_err(|error| format!("写入内置技能模板失败：{error}"))?;
            connection.last_insert_rowid()
        };

        let existing_version_id = connection
            .query_row(
                r#"
                SELECT id
                FROM SkillVersion
                WHERE templateId = ?1
                ORDER BY isPublished DESC, version DESC, id DESC
                LIMIT 1
                "#,
                [template_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("检查内置技能版本失败：{error}"))?
            ;

        if let Some(version_id) = existing_version_id {
            connection
                .execute(
                    r#"
                    UPDATE SkillVersion
                    SET
                      systemPrompt = CASE
                        WHEN TRIM(COALESCE(systemPrompt, '')) = '' THEN ?2
                        ELSE systemPrompt
                      END,
                      userPrompt = CASE
                        WHEN TRIM(COALESCE(userPrompt, '')) = '' THEN ?3
                        ELSE userPrompt
                      END,
                      outputSchema = CASE
                        WHEN TRIM(COALESCE(outputSchema, '')) = '' THEN ?4
                        ELSE outputSchema
                      END,
                      isPublished = 1,
                      updatedAt = CURRENT_TIMESTAMP
                    WHERE id = ?1
                    "#,
                    params![
                        version_id,
                        seed.system_prompt,
                        seed.user_prompt,
                        seed.output_schema,
                    ],
                )
                .map_err(|error| format!("修复内置技能版本失败：{error}"))?;
        } else {
            connection
                .execute(
                    r#"
                    INSERT INTO SkillVersion (
                      templateId, version, systemPrompt, userPrompt, inputParams, params, outputSchema,
                      enableThinking, enableSearch, streaming, topP, isPublished, createdAt, updatedAt
                    )
                    VALUES (?1, 1, ?2, ?3, NULL, NULL, ?4, 0, 0, 0, NULL, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                    "#,
                    params![template_id, seed.system_prompt, seed.user_prompt, seed.output_schema],
                )
                .map_err(|error| format!("写入内置技能版本失败：{error}"))?;
        }

        connection
            .execute(
                r#"
                UPDATE SkillTemplate
                SET activeVersion = COALESCE(activeVersion, 1),
                    updatedAt = CURRENT_TIMESTAMP
                WHERE id = ?1
                "#,
                [template_id],
            )
            .map_err(|error| format!("回填内置技能活动版本失败：{error}"))?;
    }

    Ok(())
}

fn builtin_skill_seeds() -> &'static [BuiltinSkillSeed] {
    &[
        BuiltinSkillSeed {
            key: "world_generation_dialogue",
            name: "世界观生成",
            scope: "WORLD_GENERATION",
            description: "首次安装随应用内置的世界观生成元技能。",
            category: "BUILTIN",
            system_prompt: "你是桌面模拟器的世界观生成器。输出必须是 JSON，不要输出额外说明。",
            user_prompt: r#"请基于给定输入生成一个结构化世界设定。输出 JSON，至少包含 world、initialState、playableActor 字段。"#,
            output_schema: r#"{"world":"object","initialState":"object","playableActor":"object"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.world_skill_blueprint",
            name: "世界技能蓝图",
            scope: "SYSTEM",
            description: "世界技能包的内置蓝图元技能。",
            category: "BUILTIN",
            system_prompt: "你负责为具体世界生成模块化技能蓝图。输出必须是 JSON。",
            user_prompt: r#"请根据世界设定，为世界技能包生成模块蓝图建议。输出 JSON，包含 modules 数组。"#,
            output_schema: r#"{"modules":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.world_context_normalizer",
            name: "世界上下文归一化元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责把世界事实整理成稳定上下文。输出 JSON。",
            user_prompt: r#"请输出适合运行期使用的稳定世界上下文。"#,
            output_schema: r#"{"context":"object"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.dialogue_intent_parser",
            name: "对话意图解析元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责解析玩家输入意图。输出 JSON。",
            user_prompt: r#"请解析输入的主要意图、风险和目标。"#,
            output_schema: r#"{"intent":"string","risk":"string","target":"string"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.narrative_planner",
            name: "叙事规划元技能",
            scope: "NARRATIVE_PLANNING",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责把当前状态和行动变成可执行叙事计划。输出 JSON。",
            user_prompt: r#"请输出下一轮叙事推进计划。"#,
            output_schema: r#"{"plan":"object"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.narrative_writer",
            name: "叙事生成元技能",
            scope: "NARRATIVE_WRITING",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责基于允许行动和当前状态生成叙事结果。输出 JSON。",
            user_prompt: r#"请输出 prose、summary、currentScene、currentTask、currentTime、choiceSet，并可选输出 stateProposal。"#,
            output_schema: r#"{"prose":"string","summary":"string","currentScene":"string","currentTask":"string","currentTime":"string","choiceSet":"array","stateProposal":"object|null"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.choice_generator",
            name: "选项生成元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责基于状态生成可行动作选项。输出 JSON。",
            user_prompt: r#"请输出与当前状态一致的动作建议。"#,
            output_schema: r#"{"choices":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.state_updater",
            name: "状态更新元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责把叙事结果转成结构化状态 patch。输出 JSON。",
            user_prompt: r#"请输出 entities 与 relations 两个数组组成的状态 patch。"#,
            output_schema: r#"{"entities":"array","relations":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.memory_extractor",
            name: "记忆提取元技能",
            scope: "MEMORY_EXTRACTION",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责从一轮叙事中抽取记忆。输出 JSON。",
            user_prompt: r#"请输出需要保留的关键记忆。"#,
            output_schema: r#"{"memories":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.memory_compressor",
            name: "记忆压缩元技能",
            scope: "MEMORY_COMPRESSION",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责压缩低优先级记忆。输出 JSON。",
            user_prompt: r#"请输出 summary 与 keyFacts。"#,
            output_schema: r#"{"summary":"string","keyFacts":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.retrieval_assembler",
            name: "检索组装元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责把向量检索结果整理成可供运行期消费的上下文。输出 JSON。",
            user_prompt: r#"请输出 retrievalContext。"#,
            output_schema: r#"{"retrievalContext":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.loop_guard",
            name: "重复循环守卫元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责识别剧情循环与重复动作风险。输出 JSON。",
            user_prompt: r#"请输出 loopRisk、repeatedPatterns 和建议限制。"#,
            output_schema: r#"{"loopRisk":"string","repeatedPatterns":"array","blockedPatterns":"array"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.style_guard",
            name: "文风守卫元技能",
            scope: "SYSTEM",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责约束输出文风与格式。输出 JSON。",
            user_prompt: r#"请输出 styleGuide 字段。"#,
            output_schema: r#"{"styleGuide":"string"}"#,
        },
        BuiltinSkillSeed {
            key: "meta.module.eval_judge",
            name: "评测裁判元技能",
            scope: "EVAL_JUDGE",
            description: "内置世界技能元技能。",
            category: "BUILTIN",
            system_prompt: "你负责对运行结果进行规则评估。输出 JSON。",
            user_prompt: r#"请输出 verdict、score、reason。"#,
            output_schema: r#"{"verdict":"string","score":"number","reason":"string"}"#,
        },
    ]
}
