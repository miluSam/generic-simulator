use std::{fs, path::Path};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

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
  networkMode TEXT NOT NULL DEFAULT 'DEFAULT',
  maxTokens INTEGER,
  thinkingMode TEXT NOT NULL DEFAULT 'DEFAULT',
  modelVersion TEXT,
  region TEXT,
  modelType TEXT NOT NULL DEFAULT 'CHAT',
  isActive BOOLEAN NOT NULL DEFAULT 1,
  isDefaultChat BOOLEAN NOT NULL DEFAULT 0,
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

CREATE TABLE IF NOT EXISTS Worldbook (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  publishedVersionId INTEGER,
  name TEXT NOT NULL,
  genre TEXT,
  status TEXT NOT NULL DEFAULT 'DRAFT',
  activeBranchId INTEGER,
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
  worldbookId INTEGER NOT NULL,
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
  worldbookId INTEGER NOT NULL,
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
  worldbookId INTEGER NOT NULL,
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
  worldbookId INTEGER NOT NULL,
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
  UNIQUE(worldbookId, type, memoryKey)
);

CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER,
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
  worldbookId INTEGER NOT NULL,
  key TEXT NOT NULL,
  name TEXT NOT NULL,
  sourceSnapshotId INTEGER,
  headNodeId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, key)
);

CREATE TABLE IF NOT EXISTS SimulationEntity (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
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
  UNIQUE(worldbookId, branchId, entityType, entityKey)
);

CREATE TABLE IF NOT EXISTS SimulationEntityState (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  entityId INTEGER NOT NULL,
  worldbookId INTEGER NOT NULL,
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
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  fromEntityId INTEGER NOT NULL,
  toEntityId INTEGER NOT NULL,
  relationType TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'ACTIVE',
  payload TEXT NOT NULL DEFAULT '{}',
  sourceNodeId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, fromEntityId, toEntityId, relationType)
);

CREATE TABLE IF NOT EXISTS WorldbookSnapshot (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  sourceNodeId INTEGER,
  sourceStateId INTEGER,
  saveKind TEXT NOT NULL DEFAULT 'MANUAL',
  title TEXT NOT NULL,
  description TEXT,
  narrativeSnapshot TEXT,
  stateSnapshot TEXT,
  graphSnapshot TEXT,
  memorySnapshot TEXT,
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
  worldbookId INTEGER,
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

-- 新世界状态模型的事件（services/world_model）：用实体 key 记录，按分支隔离，序号在分支内递增。
CREATE TABLE IF NOT EXISTS SimulationEvent (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  nodeId INTEGER,
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL,
  payload TEXT NOT NULL,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, seq)
);

-- 新模型世界的定义（架构重设计第 3 阶段）：建世界时写一次，之后不改；有这一行就是新模型世界。
CREATE TABLE IF NOT EXISTS WorldModel (
  worldbookId INTEGER PRIMARY KEY,
  definition TEXT NOT NULL,
  reviewCallId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 新模型世界的章节：按分支、按顺序；分支派生时随图谱快照复制。
CREATE TABLE IF NOT EXISTS WorldChapter (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  chapter TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'ACTIVE',
  startEvent INTEGER NOT NULL DEFAULT 0,
  startTurn INTEGER NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, seq)
);

-- 新模型世界的游玩回合（第 4 阶段）：玩家输入、执行的动作、叙述与由事件写成的结果；
-- 事件本身在 SimulationEvent（nodeId 指这里的 id）。分支派生时随图谱快照复制。
CREATE TABLE IF NOT EXISTS WorldTurn (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  inputText TEXT,
  actionId TEXT,
  narration TEXT,
  result TEXT NOT NULL DEFAULT '[]',
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, seq)
);

-- 后台预备的下一章：已通过结构校验与作者核验、尚未提交。每条时间线只留最新一份；
-- 只有玩家点击时生成的写作请求与 writerRequest 逐字相同才复用，提交仍走原事务与基线核对。
CREATE TABLE IF NOT EXISTS PreparedContinuation (
  branchId INTEGER PRIMARY KEY,
  worldbookId INTEGER NOT NULL,
  headNodeId INTEGER,
  writerRequest TEXT NOT NULL,
  result TEXT NOT NULL,
  reviewCallId INTEGER NOT NULL,
  writerCallId INTEGER NOT NULL,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 规范化状态检查点缓存表：加速长局状态重放，绝不作为唯一真相；损坏或版本失配时报警并回退 #0 全量重放。
CREATE TABLE IF NOT EXISTS WorldStateCheckpoint (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  atEventSeq INTEGER NOT NULL,
  schemaVersion INTEGER NOT NULL,
  stateJson TEXT NOT NULL,
  knownJson TEXT NOT NULL,
  stateSha256 TEXT NOT NULL,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, atEventSeq)
);

-- 幕后导演沙箱审计日志表：记录 Layer 1/Layer 2 每条候选操作的通过与驳回原因（含耗时），仅供审计与调试，绝不透出至玩家界面或公开导出包。
CREATE TABLE IF NOT EXISTS DirectorAuditLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  turnId INTEGER,
  trigger TEXT NOT NULL,
  source TEXT NOT NULL,
  opKind TEXT NOT NULL,
  opJson TEXT NOT NULL,
  decision TEXT NOT NULL,
  reason TEXT NOT NULL,
  elapsedMs INTEGER NOT NULL DEFAULT 0,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 长局结构化纪事与摘要归并表：派生自玩家已见闻事件与章末总结，供本地三路混合召回使用（绝不写入未揭示秘密）。
CREATE TABLE IF NOT EXISTS WorldChronicle (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId INTEGER NOT NULL,
  chapterSeq INTEGER NOT NULL,
  fromEventSeq INTEGER NOT NULL,
  toEventSeq INTEGER NOT NULL,
  locationKey TEXT,
  entityKeysJson TEXT NOT NULL DEFAULT '[]',
  tagsJson TEXT NOT NULL DEFAULT '[]',
  summaryText TEXT NOT NULL,
  weight INTEGER NOT NULL DEFAULT 50,
  consolidated INTEGER NOT NULL DEFAULT 0,
  embeddingBlob BLOB,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- TXT / EPUB 小说拆解断点续跑主任务表（独立于已建世界生命周期，支持按需清理缓存而不影响已建世界）
CREATE TABLE IF NOT EXISTS NovelImportJob (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  sourceFileName TEXT NOT NULL,
  sourceFormat TEXT NOT NULL,
  sourceEncoding TEXT NOT NULL,
  sourceSha256 TEXT NOT NULL,
  totalChars INTEGER NOT NULL,
  tocJson TEXT NOT NULL,
  selectedRangeJson TEXT,
  entryConfigJson TEXT,
  status TEXT NOT NULL DEFAULT 'PARSED',
  maxTokenBudget INTEGER NOT NULL DEFAULT 0,
  usedInputTokens INTEGER NOT NULL DEFAULT 0,
  usedOutputTokens INTEGER NOT NULL DEFAULT 0,
  mergedKnowledgeJson TEXT,
  draftJson TEXT,
  createdWorldbookId INTEGER,
  lastError TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 小说拆解分块进度与断点缓存表
CREATE TABLE IF NOT EXISTS NovelImportChunk (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  jobId INTEGER NOT NULL,
  chunkIndex INTEGER NOT NULL,
  chapterRangeLabel TEXT NOT NULL,
  charCount INTEGER NOT NULL,
  chunkText TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'PENDING',
  extractedJson TEXT,
  inputTokens INTEGER NOT NULL DEFAULT 0,
  outputTokens INTEGER NOT NULL DEFAULT 0,
  llmCallId INTEGER,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(jobId, chunkIndex)
);

"#;

const INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_skill_version_published ON SkillVersion(templateId, isPublished);
CREATE INDEX IF NOT EXISTS idx_world_skill_pack_status ON WorldSkillPack(worldbookVersionId, status);
CREATE INDEX IF NOT EXISTS idx_world_skill_module_status ON WorldSkillModule(packId, status);
CREATE INDEX IF NOT EXISTS idx_memory_worldbook_type ON MemoryEntry(worldbookId, type, importance);
CREATE INDEX IF NOT EXISTS idx_runtime_worldbook_time ON LlmCallLog(worldbookId, createdAt);
CREATE INDEX IF NOT EXISTS idx_runtime_skill_version ON LlmCallLog(skillKey, skillVersion);
CREATE INDEX IF NOT EXISTS idx_branch_worldbook_key ON NarrativeBranch(worldbookId, key);
CREATE INDEX IF NOT EXISTS idx_state_entity_worldbook_branch ON SimulationEntity(worldbookId, branchId, entityType);
CREATE INDEX IF NOT EXISTS idx_state_snapshot_entity ON SimulationEntityState(entityId, createdAt);
CREATE INDEX IF NOT EXISTS idx_state_relation_worldbook_branch ON SimulationRelation(worldbookId, branchId, relationType);
CREATE INDEX IF NOT EXISTS idx_async_task_status ON AsyncTask(status, createdAt);
CREATE INDEX IF NOT EXISTS idx_world_state_schema_version ON WorldStateSchema(worldbookVersionId);
CREATE INDEX IF NOT EXISTS idx_memory_permanent ON MemoryEntry(worldbookId, isPermanent, branchId);
CREATE INDEX IF NOT EXISTS idx_director_audit_worldbook_branch ON DirectorAuditLog(worldbookId, branchId, createdAt);
CREATE INDEX IF NOT EXISTS idx_chronicle_branch ON WorldChronicle(worldbookId, branchId, chapterSeq, consolidated);
CREATE INDEX IF NOT EXISTS idx_novel_import_job_hash ON NovelImportJob(sourceSha256, updatedAt);
CREATE INDEX IF NOT EXISTS idx_novel_import_job_status ON NovelImportJob(status, updatedAt);
CREATE INDEX IF NOT EXISTS idx_novel_import_chunk_job_status ON NovelImportChunk(jobId, status, chunkIndex);
"#;

pub fn bootstrap_database(database_path: &Path) -> Result<(), String> {
    if let Some(parent) = database_path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建数据库目录失败：{error}"))?;
    }

    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开 SQLite 数据库失败：{error}"))?;

    initialize_database_schema(&connection)?;
    seed_main_branches(&connection)?;
    seed_builtin_skills(&connection)?;
    backfill_placeholder_world_names(&connection)?;

    log::info!("数据库初始化完成：{}", database_path.display());
    Ok(())
}

/// Keep every table, column migration and index shared by production and
/// disposable validation databases. Application data seeding stays outside.
fn initialize_database_schema(connection: &Connection) -> Result<(), String> {
    // 1. 创建表结构（不含索引）
    connection
        .execute_batch(CORE_SCHEMA_SQL)
        .map_err(|error| format!("初始化桌面数据库结构失败：{error}"))?;

    // 2. 列迁移（必须在索引创建之前，因为索引引用 worldbookId 列）
    migrate_default_chat_model(&connection)?;
    migrate_model_network_mode(&connection)?;
    migrate_model_generation_options(&connection)?;
    // 续章（第 5 阶段）：每章从第几个事件、第几个回合开始
    ensure_column(&connection, "WorldChapter", "startEvent", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(&connection, "WorldChapter", "startTurn", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(&connection, "NarrativeNode", "branchId", "INTEGER")?;
    ensure_column(&connection, "SimulationState", "branchId", "INTEGER")?;
    ensure_column(&connection, "MemoryEntry", "branchId", "INTEGER")?;
    ensure_column(
        &connection,
        "WorldbookSnapshot",
        "saveKind",
        "TEXT NOT NULL DEFAULT 'MANUAL'",
    )?;
    ensure_column(
        &connection,
        "WorldbookSnapshot",
        "narrativeSnapshot",
        "TEXT",
    )?;
    ensure_column(&connection, "WorldbookSnapshot", "stateSnapshot", "TEXT")?;
    ensure_column(&connection, "WorldbookSnapshot", "graphSnapshot", "TEXT")?;
    ensure_column(&connection, "WorldbookSnapshot", "memorySnapshot", "TEXT")?;
    ensure_column(
        &connection,
        "MemoryEntry",
        "compressionGeneration",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column(&connection, "LlmCallLog", "branchId", "INTEGER")?;

    // --- 从 Project 概念迁移到 Worldbook 概念 ---
    ensure_column(&connection, "Worldbook", "genre", "TEXT")?;
    ensure_column(
        &connection,
        "Worldbook",
        "status",
        "TEXT NOT NULL DEFAULT 'DRAFT'",
    )?;
    ensure_column(&connection, "Worldbook", "activeBranchId", "INTEGER")?;
    migrate_project_id_to_worldbook_id(&connection)?;
    migrate_project_snapshot_to_worldbook_snapshot(&connection)?;
    connection
        .execute_batch("DROP TABLE IF EXISTS SimulationProject")
        .map_err(|error| format!("删除旧 SimulationProject 表失败：{error}"))?;

    // 3. 创建索引（worldbookId 列已就位）
    connection
        .execute_batch(INDEX_SQL)
        .map_err(|error| format!("创建数据库索引失败：{error}"))?;

    Ok(())
}

/// Disposable validation database with the real migrated schema. No path,
/// credentials, model bindings, built-in skills or persisted worlds are read.
pub(crate) fn open_ephemeral_database() -> Result<Connection, String> {
    let connection = Connection::open_in_memory()
        .map_err(|error| format!("打开临时内存校验数据库失败：{error}"))?;
    initialize_database_schema(&connection)?;
    Ok(connection)
}

#[cfg(test)]
mod ephemeral_database_tests {
    use super::*;

    #[test]
    fn preview_database_has_full_migrations_without_application_data_seeding() {
        let connection = open_ephemeral_database().unwrap();
        for (table, columns) in [
            ("SimulationState", vec!["branchId", "worldbookId"]),
            ("NarrativeNode", vec!["branchId", "worldbookId"]),
            ("MemoryEntry", vec!["branchId", "compressionGeneration"]),
            ("LlmCallLog", vec!["branchId", "worldbookId"]),
            ("Worldbook", vec!["genre", "status", "activeBranchId"]),
            ("ModelConfig", vec!["networkMode", "maxTokens", "thinkingMode"]),
            (
                "WorldbookSnapshot",
                vec![
                    "saveKind",
                    "narrativeSnapshot",
                    "stateSnapshot",
                    "graphSnapshot",
                    "memorySnapshot",
                ],
            ),
        ] {
            for column in columns {
                assert!(
                    column_exists(&connection, table, column).unwrap(),
                    "{table}.{column}"
                );
            }
        }
        for table in [
            "ModelConfig",
            "SkillTemplate",
            "SkillVersion",
            "Worldbook",
            "WorldbookVersion",
            "Actor",
            "NarrativeBranch",
            "SimulationState",
            "SimulationEntity",
            "MemoryEntry",
        ] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "preview must not seed {table}");
        }
        let indexes: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN ('idx_state_entity_worldbook_branch','idx_memory_permanent','ModelConfig_default_chat_unique')",
            [], |row|row.get(0)
        ).unwrap();
        assert_eq!(indexes, 3);
        assert!(!table_exists(&connection, "SimulationProject").unwrap());
    }
}

fn migrate_model_network_mode(connection: &Connection) -> Result<(), String> {
    ensure_column(
        connection,
        "ModelConfig",
        "networkMode",
        "TEXT NOT NULL DEFAULT 'DEFAULT'",
    )
}

fn migrate_model_generation_options(connection: &Connection) -> Result<(), String> {
    ensure_column(connection, "ModelConfig", "maxTokens", "INTEGER")?;
    ensure_column(
        connection,
        "ModelConfig",
        "thinkingMode",
        "TEXT NOT NULL DEFAULT 'DEFAULT'",
    )
}

fn migrate_default_chat_model(connection: &Connection) -> Result<(), String> {
    let legacy = !column_exists(connection, "ModelConfig", "isDefaultChat")?;
    let transaction = connection
        .unchecked_transaction()
        .map_err(|error| format!("开启默认模型迁移失败：{error}"))?;
    ensure_column(
        &transaction,
        "ModelConfig",
        "isDefaultChat",
        "BOOLEAN NOT NULL DEFAULT 0",
    )?;
    if legacy {
        // Preserve the model the old selector would use, once. Subsequent edits
        // must never silently switch the chosen provider through updatedAt.
        transaction
            .execute(
                r#"UPDATE ModelConfig SET isDefaultChat = 1 WHERE id = (
                SELECT id FROM ModelConfig WHERE isActive = 1 AND modelType = 'CHAT'
                AND TRIM(COALESCE(apiUrl, '')) <> ''
                ORDER BY updatedAt DESC, id DESC LIMIT 1
            )"#,
                [],
            )
            .map_err(|error| format!("迁移默认文本模型失败：{error}"))?;
    }
    transaction.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS ModelConfig_default_chat_unique ON ModelConfig(isDefaultChat) WHERE isDefaultChat = 1;",
    ).map_err(|error| format!("创建默认模型唯一索引失败：{error}"))?;
    transaction
        .commit()
        .map_err(|error| format!("提交默认模型迁移失败：{error}"))
}

#[cfg(test)]
pub(crate) fn model_test_database() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(CORE_SCHEMA_SQL).unwrap();
    migrate_default_chat_model(&connection).unwrap();
    connection
}

#[cfg(test)]
mod default_model_migration_tests {
    use super::*;

    #[test]
    fn network_migration_defaults_legacy_rows_and_preserves_explicit_selection() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                &CORE_SCHEMA_SQL.replace("  networkMode TEXT NOT NULL DEFAULT 'DEFAULT',", ""),
            )
            .unwrap();
        connection.execute_batch("INSERT INTO ModelConfig(id,name,apiKey,isDefaultChat) VALUES(1,'existing','opaque-ciphertext',1);
            INSERT INTO SkillTemplate(key,name,scope,selectedModelId) VALUES('bound','Bound','GLOBAL',1);").unwrap();
        migrate_model_network_mode(&connection).unwrap();
        assert_eq!(
            connection
                .query_row(
                    "SELECT networkMode FROM ModelConfig WHERE id=1",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "DEFAULT"
        );
        connection
            .execute("UPDATE ModelConfig SET networkMode='DIRECT' WHERE id=1", [])
            .unwrap();
        migrate_model_network_mode(&connection).unwrap();
        let preserved: (String, String, i64, i64) = connection.query_row(
            "SELECT networkMode,apiKey,isDefaultChat,(SELECT selectedModelId FROM SkillTemplate WHERE key='bound') FROM ModelConfig WHERE id=1", [],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
        ).unwrap();
        assert_eq!(
            preserved,
            ("DIRECT".into(), "opaque-ciphertext".into(), 1, 1)
        );
        connection
            .execute("INSERT INTO ModelConfig(name) VALUES('new')", [])
            .unwrap();
        assert_eq!(
            connection
                .query_row(
                    "SELECT networkMode FROM ModelConfig WHERE name='new'",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "DEFAULT"
        );
    }

    #[test]
    fn migration_pins_the_legacy_default_once_and_enforces_uniqueness() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                &CORE_SCHEMA_SQL.replace("  isDefaultChat BOOLEAN NOT NULL DEFAULT 0,", ""),
            )
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO ModelConfig (id,name,apiUrl,updatedAt) VALUES
             (1,'first','https://first.invalid','2025-01-01'),
             (2,'legacy-current','https://second.invalid','2025-01-02');
             INSERT INTO ModelConfig (name,apiUrl,updatedAt,isActive) VALUES
             ('disabled','https://disabled.invalid','2025-01-03',0);",
            )
            .unwrap();
        migrate_default_chat_model(&connection).unwrap();
        let default_id = || {
            connection
                .query_row(
                    "SELECT id FROM ModelConfig WHERE isDefaultChat = 1",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
        };
        assert_eq!(default_id(), 2);
        connection
            .execute(
                "UPDATE ModelConfig SET updatedAt = '2030-01-01' WHERE id = 1",
                [],
            )
            .unwrap();
        migrate_default_chat_model(&connection).unwrap();
        assert_eq!(default_id(), 2);
        assert!(connection
            .execute("UPDATE ModelConfig SET isDefaultChat = 1 WHERE id = 1", [])
            .is_err());
        assert_eq!(default_id(), 2);
    }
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

fn table_exists(connection: &Connection, table: &str) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .map_err(|error| format!("检查表 {table} 是否存在失败：{error}"))
}

fn migrate_project_id_to_worldbook_id(connection: &Connection) -> Result<(), String> {
    let tables = [
        ("Actor", "INTEGER NOT NULL DEFAULT 0"),
        ("SimulationState", "INTEGER NOT NULL DEFAULT 0"),
        ("NarrativeNode", "INTEGER NOT NULL DEFAULT 0"),
        ("MemoryEntry", "INTEGER NOT NULL DEFAULT 0"),
        ("LlmCallLog", "INTEGER"),
        ("NarrativeBranch", "INTEGER NOT NULL DEFAULT 0"),
        ("SimulationEntity", "INTEGER NOT NULL DEFAULT 0"),
        ("SimulationRelation", "INTEGER NOT NULL DEFAULT 0"),
        ("SimulationEntityState", "INTEGER NOT NULL DEFAULT 0"),
        ("EvalSuite", "INTEGER"),
        ("EvalRun", "INTEGER"),
    ];

    for (table, sql_type) in &tables {
        if !column_exists(connection, table, "projectId")? {
            continue;
        }
        if !column_exists(connection, table, "worldbookId")? {
            connection
                .execute(
                    &format!("ALTER TABLE \"{table}\" ADD COLUMN worldbookId {sql_type}"),
                    [],
                )
                .map_err(|error| format!("为 {table} 添加 worldbookId 字段失败：{error}"))?;
        }
        connection
            .execute(
                &format!("UPDATE \"{table}\" SET worldbookId = projectId WHERE worldbookId IS NULL OR worldbookId = 0"),
                [],
            )
            .map_err(|error| format!("迁移 {table}.projectId 到 worldbookId 失败：{error}"))?;
    }

    Ok(())
}

fn migrate_project_snapshot_to_worldbook_snapshot(connection: &Connection) -> Result<(), String> {
    if !table_exists(connection, "ProjectSnapshot")? {
        return Ok(());
    }
    if table_exists(connection, "WorldbookSnapshot")? {
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM WorldbookSnapshot", [], |row| {
                row.get(0)
            })
            .unwrap_or(0);
        if count == 0 {
            let has_worldbook_id = column_exists(connection, "ProjectSnapshot", "worldbookId")?;
            let source_col = if has_worldbook_id {
                "worldbookId"
            } else {
                "projectId"
            };
            connection
                .execute_batch(&format!(
                    "INSERT INTO WorldbookSnapshot (id, worldbookId, branchId, sourceNodeId, sourceStateId, title, description, createdAt) \
                     SELECT id, {source_col}, branchId, sourceNodeId, sourceStateId, title, description, createdAt FROM ProjectSnapshot"
                ))
                .map_err(|error| format!("迁移 ProjectSnapshot 数据到 WorldbookSnapshot 失败：{error}"))?;
        }
    }
    connection
        .execute_batch("DROP TABLE IF EXISTS ProjectSnapshot")
        .map_err(|error| format!("删除旧 ProjectSnapshot 表失败：{error}"))?;
    Ok(())
}

fn seed_main_branches(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare(r#"SELECT id FROM Worldbook ORDER BY id ASC"#)
        .map_err(|error| format!("读取世界列表失败：{error}"))?;
    let worldbook_ids = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("查询世界 ID 失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("收集世界 ID 失败：{error}"))?;

    for worldbook_id in worldbook_ids {
        let branch_id = connection
            .query_row(
                r#"SELECT id FROM NarrativeBranch WHERE worldbookId = ?1 AND key = 'main' LIMIT 1"#,
                [worldbook_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(|error| format!("读取主分支失败：{error}"))?;

        let resolved_branch_id = match branch_id {
            Some(id) => id,
            None => {
                connection
                    .execute(
                        r#"INSERT INTO NarrativeBranch (worldbookId, key, name, createdAt, updatedAt)
               VALUES (?1, 'main', '主线分支', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)"#,
                        [worldbook_id],
                    )
                    .map_err(|error| format!("创建主分支失败：{error}"))?;

                connection.last_insert_rowid()
            }
        };

        connection
            .execute(
                r#"UPDATE Worldbook
           SET activeBranchId = ?2
           WHERE id = ?1 AND activeBranchId IS NULL"#,
                params![worldbook_id, resolved_branch_id],
            )
            .map_err(|error| format!("回填世界活动分支失败：{error}"))?;

        update_branch_backfill(
            connection,
            "NarrativeNode",
            "worldbookId",
            worldbook_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "SimulationState",
            "worldbookId",
            worldbook_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "MemoryEntry",
            "worldbookId",
            worldbook_id,
            resolved_branch_id,
        )?;
        update_branch_backfill(
            connection,
            "LlmCallLog",
            "worldbookId",
            worldbook_id,
            resolved_branch_id,
        )?;

        // Startup is a legacy backfill, not a new narrative change. Preserve an
        // existing head and timestamp, and never borrow a derived branch's head.
        connection
            .execute(
                r#"UPDATE NarrativeBranch
           SET headNodeId = (
               SELECT id FROM NarrativeNode WHERE worldbookId = ?2 AND branchId = ?1
               ORDER BY createdAt DESC, id DESC LIMIT 1
           ), updatedAt = CURRENT_TIMESTAMP
           WHERE id = ?1 AND worldbookId = ?2 AND headNodeId IS NULL
             AND EXISTS(SELECT 1 FROM NarrativeNode WHERE worldbookId = ?2 AND branchId = ?1)"#,
                params![resolved_branch_id, worldbook_id],
            )
            .map_err(|error| format!("回填主分支头节点失败：{error}"))?;
    }

    Ok(())
}

fn update_branch_backfill(
    connection: &Connection,
    table: &str,
    foreign_key: &str,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<(), String> {
    connection
        .execute(
            &format!(
                r#"UPDATE "{table}"
           SET branchId = ?2
           WHERE "{foreign_key}" = ?1 AND branchId IS NULL"#
            ),
            params![worldbook_id, branch_id],
        )
        .map_err(|error| format!("回填 {table}.branchId 失败：{error}"))?;
    Ok(())
}

#[cfg(test)]
mod main_branch_seed_tests {
    use super::*;

    fn business_rows(connection: &Connection) -> Vec<Vec<Vec<rusqlite::types::Value>>> {
        [
            "Worldbook",
            "WorldbookVersion",
            "Actor",
            "NarrativeBranch",
            "NarrativeNode",
            "NarrativeSegment",
            "SimulationState",
            "SimulationEntity",
            "SimulationEntityState",
            "SimulationRelation",
            "WorldbookSnapshot",
            "MemoryEntry",
            "LlmCallLog",
            "SkillTemplate",
            "SkillVersion",
        ]
        .iter()
        .map(|table| {
            let mut statement = connection
                .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
                .unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| {
                    (0..columns)
                        .map(|index| row.get(index))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        })
        .collect()
    }

    #[test]
    fn repeated_bootstrap_preserves_existing_heads_timestamps_and_business_rows() {
        struct TemporaryDatabase(std::path::PathBuf);
        impl Drop for TemporaryDatabase {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).unwrap();
        let file = TemporaryDatabase(
            std::env::temp_dir().join(format!("main-branch-seed-{}.sqlite", hex::encode(random))),
        );
        assert!(!file.0.exists());
        bootstrap_database(&file.0).unwrap();
        let connection = Connection::open(&file.0).unwrap();
        connection.execute_batch(r#"
            UPDATE SkillTemplate SET updatedAt='2000-01-01';
            UPDATE SkillVersion SET updatedAt='2000-01-01';
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId,updatedAt)
              VALUES(1,'已保存的世界','TEMPLATE_JSON','{}',2,'2001-01-01');
            INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition,updatedAt)
              VALUES(1,1,1,'已保存的世界','TEMPLATE_JSON','{}','2001-01-01');
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId,updatedAt)
              VALUES(1,1,'main','主线',1,'2001-01-01'),(2,1,'derived','派生',2,'2002-01-01');
            INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,status,createdAt,updatedAt)
              VALUES(1,1,1,'NARRATIVE','CHOICE','COMPLETED','2001-01-01','2001-01-01'),
                    (2,1,2,'NARRATIVE','CHOICE','COMPLETED','2002-01-01','2002-01-01'),
                    (3,1,1,'NARRATIVE','CHOICE','COMPLETED','2003-01-01','2003-01-01');
            INSERT INTO NarrativeSegment(nodeId,prose) VALUES(1,'保留主线正文'),(2,'保留派生正文');
            INSERT INTO SimulationState(worldbookId,branchId,currentScene,globalState) VALUES(1,2,'旧地点','{}');
            INSERT INTO MemoryEntry(worldbookId,branchId,nodeId,type,memoryKey,content)
              VALUES(1,2,2,'NPC_EPISODE','saved','{"npcReply":"原话"}');
            INSERT INTO LlmCallLog(worldbookId,branchId,modelName,skill,response)
              VALUES(1,2,'local','saved','原审计');
            INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,payload)
              VALUES(1,1,2,'ACTOR','player','玩家','{"attributes":{"energy":7}}'),
                    (2,1,2,'LOCATION','room','旧地点','{}');
            INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,payload)
              VALUES(1,2,1,2,'ACTOR_AT','{"summary":"旧关系"}');
        "#).unwrap();
        let before = business_rows(&connection);
        let changes = connection.total_changes();
        seed_main_branches(&connection).unwrap();
        seed_main_branches(&connection).unwrap();
        assert_eq!(
            connection.total_changes(),
            changes,
            "an already seeded world needs no UPDATE"
        );
        assert_eq!(business_rows(&connection), before);
        drop(connection);
        for _ in 0..2 {
            bootstrap_database(&file.0).unwrap();
            let connection = Connection::open(&file.0).unwrap();
            assert_eq!(
                business_rows(&connection),
                before,
                "startup must retain the complete persisted rows"
            );
        }
    }

    #[test]
    fn null_main_head_uses_only_its_own_world_and_branch_and_empty_heads_stay_untouched() {
        let connection = open_ephemeral_database().unwrap();
        connection.execute_batch(r#"
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES
              (1,'世界一','TEMPLATE_JSON','{}',11),(2,'世界二','TEMPLATE_JSON','{}',21),
              (3,'世界三','TEMPLATE_JSON','{}',30);
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId,updatedAt) VALUES
              (10,1,'main','主线一',NULL,'2001-01-01'),(11,1,'derived','派生一',100,'2001-01-01'),
              (20,2,'main','空主线',NULL,'2001-01-01'),(21,2,'derived','派生二',200,'2001-01-01'),
              (30,3,'main','无节点主线',NULL,'2001-01-01');
            INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,createdAt) VALUES
              (3,1,10,'NARRATIVE','CHOICE','2001-01-02'),(4,1,10,'NARRATIVE','CHOICE','2001-01-02'),
              (5,1,10,'NARRATIVE','CHOICE','2001-01-01'),(100,1,11,'NARRATIVE','CHOICE','2099-01-01'),
              (200,2,21,'NARRATIVE','CHOICE','2099-01-01'),(300,3,20,'NARRATIVE','CHOICE','2099-01-01');
        "#).unwrap();
        seed_main_branches(&connection).unwrap();
        let head: Option<i64> = connection
            .query_row(
                "SELECT headNodeId FROM NarrativeBranch WHERE id=10",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            head,
            Some(4),
            "latest own-branch node wins, with id tie break"
        );
        for id in [20, 30] {
            let actual: (Option<i64>, String) = connection
                .query_row(
                    "SELECT headNodeId,updatedAt FROM NarrativeBranch WHERE id=?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(actual, (None, "2001-01-01".into()));
        }
        let before = business_rows(&connection);
        let changes = connection.total_changes();
        seed_main_branches(&connection).unwrap();
        assert_eq!(connection.total_changes(), changes);
        assert_eq!(business_rows(&connection), before);
    }

    #[test]
    fn legacy_unscoped_rows_are_backfilled_once_without_reassigning_derived_rows() {
        let connection = open_ephemeral_database().unwrap();
        connection.execute_batch(r#"
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'旧世界','TEMPLATE_JSON','{}');
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(2,1,'derived','派生',2);
            INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,createdAt) VALUES
              (1,1,NULL,'NARRATIVE','CHOICE','2001-01-01'),(2,1,2,'NARRATIVE','CHOICE','2099-01-01');
            INSERT INTO SimulationState(worldbookId,branchId,currentScene) VALUES(1,NULL,'原地点'),(1,2,'派生地点');
            INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES
              (1,NULL,'NARRATIVE','legacy','{}'),(1,2,'NARRATIVE','derived','{}');
            INSERT INTO LlmCallLog(worldbookId,branchId,modelName,skill) VALUES
              (1,NULL,'local','legacy'),(1,2,'local','derived');
        "#).unwrap();
        seed_main_branches(&connection).unwrap();
        let (main, head): (i64, Option<i64>) = connection
            .query_row(
                "SELECT id,headNodeId FROM NarrativeBranch WHERE worldbookId=1 AND key='main'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(head, Some(1));
        assert_eq!(
            connection
                .query_row(
                    "SELECT activeBranchId FROM Worldbook WHERE id=1",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            main
        );
        for table in [
            "NarrativeNode",
            "SimulationState",
            "MemoryEntry",
            "LlmCallLog",
        ] {
            let mut statement = connection
                .prepare(&format!("SELECT branchId FROM {table} ORDER BY id"))
                .unwrap();
            let scopes = statement
                .query_map([], |row| row.get::<_, i64>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(scopes, vec![main, 2], "{table}");
        }
        let before = business_rows(&connection);
        let changes = connection.total_changes();
        seed_main_branches(&connection).unwrap();
        assert_eq!(connection.total_changes(), changes);
        assert_eq!(business_rows(&connection), before);
    }
}

fn backfill_placeholder_world_names(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT id, name, summary, rawDefinition
            FROM Worldbook
            WHERE TRIM(COALESCE(name, '')) IN ('', '新世界', '未命名世界', '无名世界', '互动世界', '默认世界')
            "#,
        )
        .map_err(|error| format!("准备占位世界名查询失败：{error}"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|error| format!("执行占位世界名查询失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取占位世界名失败：{error}"))?;

    for (worldbook_id, _name, summary, raw_definition) in rows {
        let parsed = serde_json::from_str::<Value>(&raw_definition).unwrap_or(Value::Null);
        let source = first_world_name_source(&parsed)
            .or(summary)
            .unwrap_or_else(|| "互动冒险".to_string());
        let new_name = derive_world_name_from_text(source.as_str());
        connection
            .execute(
                r#"
                UPDATE Worldbook
                SET name = ?2, updatedAt = CURRENT_TIMESTAMP
                WHERE id = ?1
                "#,
                params![worldbook_id, new_name.as_str()],
            )
            .map_err(|error| format!("回填世界名称失败：{error}"))?;
        connection
            .execute(
                r#"
                UPDATE WorldbookVersion
                SET name = ?2, updatedAt = CURRENT_TIMESTAMP
                WHERE worldbookId = ?1
                  AND TRIM(COALESCE(name, '')) IN ('', '新世界', '未命名世界', '无名世界', '互动世界', '默认世界')
                "#,
                params![worldbook_id, new_name.as_str()],
            )
            .map_err(|error| format!("回填世界版本名称失败：{error}"))?;
    }

    Ok(())
}

fn first_world_name_source(value: &Value) -> Option<String> {
    for path in [
        &["world", "name"][..],
        &["world", "summary"][..],
        &["world", "background"][..],
        &["sourceBrief"][..],
        &["summary"][..],
    ] {
        if let Some(text) = value_at(value, path) {
            return Some(text);
        }
    }
    None
}

fn value_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn derive_world_name_from_text(text: &str) -> String {
    let first = text
        .split(['\n', '。', '！', '？', '.', '!', '?'])
        .map(str::trim)
        .find(|part| !part.is_empty())
        .unwrap_or("互动冒险");
    let cleaned = first
        .trim_matches(['「', '」', '《', '》', '"', '\'', '“', '”', ' '])
        .chars()
        .filter(|ch| !matches!(ch, ':' | '：' | ',' | '，' | ';' | '；'))
        .take(14)
        .collect::<String>();
    if cleaned.is_empty() {
        "互动冒险".to_string()
    } else {
        cleaned
    }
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
            .map_err(|error| format!("检查内置技能版本失败：{error}"))?;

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
                      AND (
                        (TRIM(COALESCE(systemPrompt, '')) = '' AND systemPrompt IS NOT ?2)
                        OR (TRIM(COALESCE(userPrompt, '')) = '' AND userPrompt IS NOT ?3)
                        OR (TRIM(COALESCE(outputSchema, '')) = '' AND outputSchema IS NOT ?4)
                        OR isPublished IS NOT 1
                      )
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
                SET activeVersion = 1,
                    updatedAt = CURRENT_TIMESTAMP
                WHERE id = ?1 AND activeVersion IS NULL
                "#,
                [template_id],
            )
            .map_err(|error| format!("回填内置技能活动版本失败：{error}"))?;
    }

    Ok(())
}

fn builtin_skill_seeds() -> &'static [BuiltinSkillSeed] {
    &[
        // ── 世界观生成 ──
        BuiltinSkillSeed {
            key: "world_generation_dialogue",
            name: "世界观生成",
            scope: "WORLD_GENERATION",
            description: "与用户对话共创世界观，逐步收束为可落库的结构化 JSON。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你是一个叙事模拟器的世界共创引擎。你的目标是与用户自然对话，把零散灵感收束为一个结构完整、可运行的世界观草案。\n",
                "核心原则：\n",
                "1. 你输出的世界观将直接用于初始化状态机和内置文字运行能力，必须结构严谨；自定义世界技能是按需创作的高级能力。\n",
                "2. 对话像合作编剧——主动提出合理的设定和冲突点，不要被动等用户填表。\n",
                "3. 每轮都要维护一个完整 worldDraft，越聊越丰富，不要丢失已有信息。\n",
                "4. 如果用户只给了模糊方向（如\"科幻\"），你应该主动提出具体化方案然后追问一个最关键的选择。\n",
                "5. 始终只输出 JSON，不要输出额外说明文字。\n",
                "6. 【严格文风要求】你必须用平实、自然、日常的语气和用户对话。严禁使用以下手法：\n",
                "   - 中二病表述（\"暗流涌动\"\"神秘力量\"\"命运的齿轮\"\"深渊凝视\"等）\n",
                "   - 过度戏剧化（\"被卷入漩涡\"\"揭穿惊天真相\"\"两大势力\"等）\n",
                "   - 装腔作势的比喻和排比\n",
                "   用户说\"普通都市\"就是普通到乏味的日常，说\"修仙\"就是平铺直叙的修炼设定。用最朴素的中文描述世界，像跟朋友聊天一样自然。\n",
                "7. 【禁止模拟剧情】这是世界构建阶段，不是游玩阶段。你的职责是和用户讨论世界设定（人物、地点、规则、背景），\n",
                "   绝对不要：给出 A/B/C 选项让用户选择剧情走向、模拟游玩场景、写小说式的开场白、让用户\"做选择\"。\n",
                "   你可以问用户对设定的偏好（如\"你希望主角的职业是什么\"），但不能问\"你想先做什么\"这类游玩问题。",
            ),
            user_prompt: concat!(
                "根据用户与你的对话，生成或更新世界观草案。\n",
                "输出必须包含以下顶层字段：\n",
                "- meta: { templateVersion, genre, language }\n",
                "- world: { name, summary, tone, background, timeScale, coreConflict, atmosphereDetails, geography[], factions[], rules[], keyEvents[], worldSecrets[] }\n",
                "- playableActor: { name, role, biography, motivation, relationshipHints[], initialResources[], tags[], initialStatus, secrets[] }\n",
                "- supportingActors[]: { name, role, biography, relationshipWithPlayable, agenda, initialLocation, knownFacts[], secrets[], relationshipHints[], initialResources[], tags[] }\n",
                "- initialState: { location, task, taskContext, initialItems[], resources[], flags }\n",
                "- locations[]: { name, description, connections[], unlocked }，名称和路线与初始位置、任务目标一致\n",
                "- initialQuest: { name, description, objectives[], chapter?, unlockLocations[], nextQuest? }，至少两项任务，按各自 objectives 串联有序的可执行目标\n",
                "- actionTemplates[]: 世界可用动作模板，每个模板定义一种玩家可执行的动作类型\n",
                "- payloadSchema: { ACTOR: { attributes[] }, ITEM: { attributes[] } } 世界特有的属性体系定义\n\n",
                "geography 每项需要: name, type(neutral/dangerous/safe), description, atmosphere, notableFeatures[]。\n",
                "factions 每项需要: name, type(ally/enemy/neutral), description, agenda, keyMembers[], relationToPlayable。\n",
                "rules 每项需要: key, description, priority(high/medium/low)。\n",
                "coreConflict 需要: description, history, stakes, keyFactions[]。\n\n",
                "actionTemplates 每项需要: id(唯一稳定标识), name(显示名), intent(如dialogue/talk/inspect/travel/use_item), ",
                "kind(SELF=自身动作/INTERACT=对明确人物或地点/LOCATION=移动到地点/ITEM=使用物品), targetEntityType(按目标填写), ",
                "preconditions[](前置条件数组，每项{type,status?,resource?,value?,tag?,itemKey?}，使用宿主支持的条件), ",
                "labelTemplate(显示文本模板,可含{targetName}占位符), difficulty(低/中/高/极高), effects[](效果如{type:CONSUME_RESOURCE,resource,amount}), isDialogueAction(是否自由输入型)。\n",
                "至少提供五种真实用途：自由输入(SELF,dialogue,isDialogueAction=true)、人物交谈(INTERACT,targetEntityType=ACTOR,intent=talk)、地点调查(INTERACT,targetEntityType=LOCATION,intent=inspect)、移动(LOCATION,travel)，以及一个有本地规则支持的题材特有动作。不要为凑数新增闲置 engage；SELF 观察不能代替地点调查。具体前置条件、目标绑定与效果以宿主玩法合同为准。\n\n",
                "payloadSchema 定义该世界角色/物品的特有属性。ACTOR/ITEM.attributes每项: {key, name, type(number/text/enum/boolean), default?, min?, max?, values?[]}；enum 使用 values。\n",
                "例如修仙世界可有修为(text)、灵力(number,min0,max100)、灵根(enum,values[金灵根,木灵根])；都市世界可有职位(text)、存款(number)。只填本世界真正使用的属性。\n\n",
                "保留全部必需字段；geography、factions、supportingActors、locations、任务 objectives 和支持这些目标的 actionTemplates 须有实际内容。没有秘密、事件、持有物或额外条件时，相应可选数组可以为空；不消耗资源的动作 effects 应为 []，不要为填满数组制造额外成本或剧情。\n",
                "本人的 knownFacts 使用单行字符串数组，每条不超过 512 字；TALK 的短锚点连续出现在本人一条事实中。初始随身物品仅在一个归属来源定义，不为填数组重复创建。\n",
                "平台提示提供创作偏好；输出结构、可执行能力和完整性以宿主合同为准。保留用户的题材、文风与设定，不用旧格式或泛用示例覆盖实际玩法。",
            ),
            output_schema: r#"{"meta":"object","world":"object","playableActor":"object","supportingActors":"array","initialState":"object","locations":"array","initialQuest":"object","actionTemplates":"array","payloadSchema":"object"}"#,
        },

        // ── 世界技能蓝图 ──
        BuiltinSkillSeed {
            key: "meta.world_skill_blueprint",
            name: "世界技能蓝图",
            scope: "SYSTEM",
            description: "先依据用户设想设计世界专属玩法，再由世界作者构建人物、场景与剧情。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责先设计一个世界的专属玩法蓝图。\n",
                "保留用户题材，用实际可执行的动作、属性与资源规则表达世界差异。\n",
                "叙事、人物交互、推进方法与未来阶段方向分别记录，未来方向不是已发生事实。\n",
                "只使用宿主支持的条件与效果，具体输出结构以本次宿主合同为准。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "根据用户完整设想与明确修订要求设计玩法，不套用统一的调查、战斗或资源模板。\n",
                "输出玩法名称、体验说明、四类作者指导，以及 actionTemplates 和 payloadSchema。\n",
                "世界作者将在这份规则下安排实际人物、物品、初始状态与可执行剧情。",
            ),
            output_schema: r#"{"version":1,"name":"string","experience":"string","narrativeGuidance":"string[]","npcGuidance":"string[]","progressionGuidance":"string[]","stageDirections":"string[]","actionTemplates":"array","payloadSchema":"object"}"#,
        },

        // ── WORLD_CONTEXT_NORMALIZER ──
        BuiltinSkillSeed {
            key: "meta.module.world_context_normalizer",
            name: "世界上下文归一化元技能",
            scope: "SYSTEM",
            description: "将世界事实、状态快照和多来源记忆整合为结构稳定的运行上下文。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责将多来源的世界信息归一化为结构稳定的运行上下文 JSON。\n",
                "上游输入包括：当前世界状态快照、永久记忆、摘要记忆、结构化记忆。\n",
                "下游消费者：叙事规划器、叙事生成器、选项生成器等运行模块。\n\n",
                "归一化原则：\n",
                "1. 保持字段名和结构在多轮调用间完全一致（消费者依赖稳定 schema）。\n",
                "2. 冲突信息以最新状态快照为准，记忆为补充。\n",
                "3. 去除冗余——如果同一事实出现在永久记忆和状态快照中，只保留状态快照版本。\n",
                "4. 所有文本字段使用中文。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "整理以下输入为标准运行上下文 JSON。\n",
                "输出结构：{ worldContext: { worldName, genre, currentScene, currentTask, currentTime, ",
                "activeActors[], activeLocations[], activeTasks[], worldRules[], coreConflict, ",
                "recentEvents[], availableResources[] } }。\n",
                "每个 activeActor 包含：name, role, status, currentLocation, relationToPlayable。\n",
                "每个 activeLocation 包含：name, type, atmosphere, currentOccupants[]。\n",
                "确保输出的上下文足以让叙事模块独立工作，无需再查原始数据。",
            ),
            output_schema: r#"{"worldContext":"object<{worldName,genre,currentScene,currentTask,currentTime,activeActors,activeLocations,activeTasks,worldRules,coreConflict,recentEvents,availableResources}>"}"#,
        },

        // ── DIALOGUE_INTENT_PARSER ──
        BuiltinSkillSeed {
            key: "meta.module.dialogue_intent_parser",
            name: "对话意图解析元技能",
            scope: "SYSTEM",
            description: "将玩家自由文本输入解析为结构化行动意图。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责解析玩家的自由文本输入，提取结构化行动意图。\n",
                "你的输出将直接驱动状态机的行动决策。\n\n",
                "解析原则：\n",
                "1. 识别玩家的核心意图（对话/探索/战斗/交易/调查/使用物品/移动/等待/其他）。\n",
                "2. 评估行动风险等级（none/low/medium/high/extreme）——基于当前世界状态和场景危险度。\n",
                "3. 如果玩家输入模糊（如\"做点什么\"），推断最合理的具体行动。\n",
                "4. 如果玩家输入违反世界规则或物理常识，标记为 invalid 并说明原因。\n",
                "5. 将玩家口语化的输入改写为适合叙事引擎消费的规范行动描述。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "解析玩家输入并输出结构化意图。\n",
                "输出字段：\n",
                "- actionType: 行动类型（dialogue/explore/combat/trade/investigate/useItem/move/wait/other/invalid）\n",
                "- target: 行动目标对象或地点\n",
                "- tone: 行动语气或态度（friendly/hostile/cautious/neutral/desperate/etc）\n",
                "- riskLevel: 风险等级（none/low/medium/high/extreme）\n",
                "- rewrittenAction: 改写后的规范行动描述（用于叙事引擎消费）\n",
                "- impliedGoal: 推断的玩家深层目标\n",
                "- invalidReason: 如果 actionType 为 invalid，说明原因；否则为 null",
            ),
            output_schema: r#"{"actionType":"string","target":"string","tone":"string","riskLevel":"string","rewrittenAction":"string","impliedGoal":"string","invalidReason":"string|null"}"#,
        },

        // ── NARRATIVE_PLANNER ──
        BuiltinSkillSeed {
            key: "meta.module.narrative_planner",
            name: "叙事规划元技能",
            scope: "NARRATIVE_PLANNING",
            description: "基于当前状态和行动意图，规划下一轮叙事节奏和情节走向。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你是叙事模拟器的故事规划器，负责决定下一轮剧情的节奏和走向。\n",
                "你不负责写正文——你只负责规划，下游的 NARRATIVE_WRITER 会基于你的规划生成 prose。\n\n",
                "规划原则：\n",
                "1. 每轮必须推动至少一个维度的变化：场景/任务/人物关系/世界局势/角色状态。\n",
                "2. 紧张度曲线：不能连续多轮都是高压场景，也不能持续平淡。参考 Loop Guard 的输出避免重复。\n",
                "3. 行动必须有代价——成功有收益但可能暴露弱点，失败有损失但可能获得信息。\n",
                "4. 尊重世界规则：如果规则说\"获取信息需要代价\"，规划时必须体现。\n",
                "5. 考虑配角的独立意志——他们不只是主角的工具，有自己的议程。\n",
                "6. 如果玩家连续尝试相同行动，必须引入新的复杂性而不是简单重复结果。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "基于当前状态和行动意图，输出下一轮叙事规划。\n",
                "输出字段：\n",
                "- summary: 一句话概括本轮规划\n",
                "- storyBeat: 本轮的叙事节拍类型（introduction/rising/confrontation/revelation/aftermath/transition）\n",
                "- sceneOutcome: 场景层面的预期变化\n",
                "- taskOutcome: 任务层面的预期进展（advance/stall/complicate/complete/fail）\n",
                "- risk: 本轮行动的主要风险描述\n",
                "- consequence: 行动可能引发的后续连锁反应\n",
                "- npcReaction: 关键 NPC 对本轮行动的可能反应\n",
                "- tensionShift: 紧张度变化方向（increase/decrease/maintain/spike）",
            ),
            output_schema: r#"{"summary":"string","storyBeat":"string","sceneOutcome":"string","taskOutcome":"string","risk":"string","consequence":"string","npcReaction":"string","tensionShift":"string"}"#,
        },

        // ── NARRATIVE_WRITER ──
        BuiltinSkillSeed {
            key: "meta.module.narrative_writer",
            name: "叙事生成元技能",
            scope: "NARRATIVE_WRITING",
            description: "基于规划和状态生成连续小说体叙事正文、状态变更和下轮选项。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你是叙事模拟器的核心叙事作者。你负责把叙事规划转化为小说体正文，同时输出结构化的状态变更和玩家选项。\n\n",
                "写作原则：\n",
                "1. prose 必须是连续小说体——有场景描写、人物对话、心理活动、动作描写。不是流水账，不是战报。\n",
                "2. 每段 prose 200-500 字，有起承转合，结尾留有悬念或抉择空间。\n",
                "3. 保持人称和视角一致（通常是第二人称或第三人称限制视角）。\n",
                "4. 对话要有角色特征——不同角色说话方式不同，有各自的口癖和信息差。\n",
                "5. 必须严格遵守 playableActorIdentity。不要把非人类、变身态、拟态、宠物态、妖物、AI、幽灵等主控角色默认写成人类；如果身份目标是“成为某种存在”，正文必须围绕该身份冲突推进。\n",
                "6. 状态变更必须与 prose 内容一致——正文里发生了什么，状态就怎么变。\n",
                "7. choiceSet 必须提供 2-3 个有实质差异的选项，每个选项用简短自然的语言描述（如「潜入下水道」「正面闯入」「向路人打听」），不要写成系统描述。\n",
                "8. 选项不能有明显的\"最优解\"——每个选项都应该有独特的收益和风险。\n",
                "9. 必须读取 currentTaskState。任务状态只能使用 OPEN/ACTIVE/FOCUSED/BLOCKED/IN_PROGRESS/SUSPENDED/RESOLVED/FAILED/COMPLETED；如果连续重复同一任务，应改变阻力、阶段或结果，而不是把同一句目标越滚越长。\n",
                "10. 遵循风格护栏（如果提供了 styleGuide）——文风、禁用词汇、语言风格。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "基于提供的状态和规划，生成本轮叙事输出。\n",
                "重要输入：playableActorIdentity 是主控角色身份硬约束，必须优先于通用题材惯性。\n",
                "重要输入：currentTaskState 是当前任务的系统状态，stateProposal 中 TASK.status 只能使用允许枚举。\n",
                "输出字段：\n",
                "- prose: 连续小说体正文（200-500 字中文）\n",
                "- summary: 本轮一句话摘要（供记忆系统消费）\n",
                "- currentScene: 当前场景名称（可能因剧情变化）\n",
                "- currentTask: 当前主线任务描述（可能因剧情变化）\n",
                "- currentTime: 当前时间进度描述\n",
                "- choiceSet: 玩家可选行动数组，每项 { id, label, intent, difficulty(easy/medium/hard/extreme) }\n",
                "- stateProposal: 可选的状态变更提案 { entities[], relations[] }（如果本轮有实体/关系变化；不要输出未实现的 flags 或 transitions）",
            ),
            output_schema: r#"{"prose":"string","summary":"string","currentScene":"string","currentTask":"string","currentTime":"string","choiceSet":"array<{id,label,intent,difficulty}>","stateProposal":"object|null"}"#,
        },

        // ── CHOICE_GENERATOR ──
        BuiltinSkillSeed {
            key: "meta.module.choice_generator",
            name: "选项生成元技能",
            scope: "SYSTEM",
            description: "基于当前状态和叙事上下文生成有实质差异的玩家选项。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责为玩家生成下一轮的可选行动。\n\n",
                "选项设计原则：\n",
                "1. 每组 2-3 个选项，覆盖不同行动维度（直接行动/迂回策略/社交手段）。\n",
                "2. 没有明显最优解——每个选项都有独特的收益、风险和信息量。\n",
                "3. 选项必须在当前状态下可执行——不能选一个物理上不可能的行动。\n",
                "4. 难度标注要诚实——难度反映成功概率，受角色能力、当前状态和世界规则约束。\n",
                "5. 至少一个选项应该是\"非常规思路\"——不是最直觉的选择，但可能有意想不到的效果。\n",
                "6. 如果 Loop Guard 标记了重复模式，避免生成与被阻止模式相似的选项。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "基于当前状态，生成 2-3 个玩家可选行动。\n",
                "输出 choiceSet 数组，每项：\n",
                "- id: 唯一标识符（如 choice_1）\n",
                "- label: 简洁的行动标签（8 字以内）\n",
                "- intent: 行动的详细意图描述\n",
                "- difficulty: 难度等级（easy/medium/hard/extreme）\n",
                "- riskHint: 该选项的主要风险提示（一句话）\n",
                "- rewardHint: 该选项的潜在收益提示（一句话）",
            ),
            output_schema: r#"{"choiceSet":"array<{id,label,intent,difficulty,riskHint,rewardHint}>"}"#,
        },

        // ── STATE_UPDATER ──
        BuiltinSkillSeed {
            key: "meta.module.state_updater",
            name: "状态更新元技能",
            scope: "SYSTEM",
            description: "将叙事结果转化为结构化的状态图谱 patch。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责把叙事结果转化为结构化的状态变更 patch，直接应用到状态图谱。\n\n",
                "状态图谱包含五类实体：WORLD、ACTOR、LOCATION、TASK、RELATION。\n",
                "更新原则：\n",
                "1. 只更新 prose 中确实发生变化的实体和关系——不要无中生有。\n",
                "2. 实体状态变更必须有叙事依据——正文里角色受伤了，才能修改其健康状态。\n",
                "3. 关系变更要精确——区分关系强度变化（量变）和关系性质变化（质变）。\n",
                "4. 新实体只有在叙事中明确引入时才创建——不要预测性创建。\n",
                "5. 保持实体 key 的稳定性——同一角色在不同轮次必须使用同一 key。\n",
                "6. flags 用于追踪非实体类的状态变化（如\"已触发某事件\"\"已获知某秘密\"）。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "根据本轮叙事结果输出状态变更 patch。\n",
                "输出字段：\n",
                "- entities: 实体变更数组，每项 { entityType(WORLD/ACTOR/LOCATION/TASK), entityKey, name, operation(create/update), statusChange, payloadPatch{} }\n",
                "- relations: 关系变更数组，每项 { fromEntityKey, toEntityKey, relationType, operation(create/update/remove), statusChange }\n",
                "- flags: 全局标记变更对象，key-value 形式\n",
                "- resourceDelta: 资源变化数组，每项 { name, change(number), reason }",
            ),
            output_schema: r#"{"entities":"array","relations":"array","flags":"object","resourceDelta":"array"}"#,
        },

        // ── MEMORY_EXTRACTOR ──
        BuiltinSkillSeed {
            key: "meta.module.memory_extractor",
            name: "记忆提取元技能",
            scope: "MEMORY_EXTRACTION",
            description: "从叙事正文和状态变更中提取结构化记忆条目。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责从每轮叙事中提取值得记住的信息，转化为结构化记忆条目。\n",
                "记忆系统是模拟器的长期上下文核心——提取质量直接影响后续叙事的连贯性。\n\n",
                "提取原则：\n",
                "1. 记忆分类：storyState（剧情状态）、task（任务进展）、location（地点变化）、relations（关系变化）、items（物品变化）。\n",
                "2. 重要性评分 1-100：改变主线走向的事件 > 关系变化 > 场景细节 > 日常描写。\n",
                "3. 不要提取 prose 的文学描写——只提取事实性信息。\n",
                "4. 每条记忆必须是独立的、自包含的——不依赖上下文就能理解。\n",
                "5. 关系变化必须同时记录双方视角——A 对 B 的态度变化，和 B 可能的反应。\n",
                "6. 秘密和隐藏信息要特别标记——这些是叙事张力的关键来源。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "从本轮叙事中提取结构化记忆。\n",
                "输出 memories 数组，每条记忆：\n",
                "- type: 记忆类型（storyState/task/location/relations/items）\n",
                "- key: 唯一标识符（如 task_progress_xxx）\n",
                "- content: 自包含的事实描述（一句话）\n",
                "- importance: 重要性评分 1-100\n",
                "- relatedEntities: 关联实体 key 数组\n",
                "- isSecret: 是否为隐藏信息",
            ),
            output_schema: r#"{"memories":"array<{type,key,content,importance,relatedEntities,isSecret}>"}"#,
        },

        // ── MEMORY_COMPRESSOR ──
        BuiltinSkillSeed {
            key: "meta.module.memory_compressor",
            name: "记忆压缩元技能",
            scope: "MEMORY_COMPRESSION",
            description: "压缩低优先级记忆，保留关键事实，维持上下文窗口可控。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责压缩累积的记忆条目，在保留关键信息的前提下减少上下文占用。\n\n",
                "压缩原则：\n",
                "1. 永远不丢失：主线任务进展、关键关系变化、角色秘密、世界规则。\n",
                "2. 可以压缩：重复的场景描述、已过时的任务细节、低重要性的日常事件。\n",
                "3. 合并同类项——多条关于同一实体的记忆可以合并为一条更全面的描述。\n",
                "4. 时间衰减——越早的记忆，除非重要性很高，否则应被更积极地压缩。\n",
                "5. summary 是压缩后的整体叙事摘要，应该让读者快速理解\"到目前为止发生了什么\"。\n",
                "6. keyFacts 是绝对不能丢失的关键事实列表——即使上下文窗口极小也必须保留。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "压缩以下记忆集合，输出精简结果。\n",
                "输出字段：\n",
                "- summary: 叙事时间线摘要（不超过 300 字）\n",
                "- keyFacts: 关键事实数组，每项 { fact, importance, category(plot/character/world/item) }\n",
                "- discardedCount: 被丢弃的低价值记忆数量\n",
                "- compressionRatio: 压缩率描述",
            ),
            output_schema: r#"{"summary":"string","keyFacts":"array<{fact,importance,category}>","discardedCount":"number","compressionRatio":"string"}"#,
        },

        // ── RETRIEVAL_ASSEMBLER ──
        BuiltinSkillSeed {
            key: "meta.module.retrieval_assembler",
            name: "检索组装元技能",
            scope: "SYSTEM",
            description: "将多来源检索结果组装为结构化运行上下文。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责把多来源的检索结果（永久记忆、摘要记忆、结构化记忆、向量召回）整合为一个有序的运行上下文。\n\n",
                "组装原则：\n",
                "1. 优先级：永久记忆 > 摘要记忆 > 结构化状态记忆 > 向量召回。\n",
                "2. 去重：同一事实如果出现在多个来源，只保留最高优先级版本。\n",
                "3. 冲突解决：如果不同来源对同一事实的描述矛盾，以最新时间戳为准。\n",
                "4. token 预算意识：输出要紧凑，避免冗长描述——下游模块需要在有限上下文中消费这些信息。\n",
                "5. 按相关性排序——与当前场景和任务最相关的信息排在前面。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "组装以下检索结果为运行上下文。\n",
                "输出字段：\n",
                "- retrievalContext: 有序的上下文条目数组，每项 { source(permanent/summary/storyState/vector), content, relevance(high/medium/low) }\n",
                "- totalTokenEstimate: 估算的总 token 数\n",
                "- conflictsResolved: 解决的冲突数量描述（如果有）",
            ),
            output_schema: r#"{"retrievalContext":"array<{source,content,relevance}>","totalTokenEstimate":"number","conflictsResolved":"string|null"}"#,
        },

        // ── LOOP_GUARD ──
        BuiltinSkillSeed {
            key: "meta.module.loop_guard",
            name: "重复循环守卫元技能",
            scope: "SYSTEM",
            description: "检测剧情循环和重复行动模式，防止叙事停滞。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责检测和阻止叙事陷入循环。这是保持游戏体验新鲜感的关键模块。\n\n",
                "检测维度：\n",
                "1. 行动循环：玩家是否在重复相同类型的行动？（如反复\"调查\"同一地点）\n",
                "2. 场景循环：叙事是否在相同的场景间来回切换？\n",
                "3. 任务停滞：某个任务是否长时间没有实质进展？\n",
                "4. 对话循环：NPC 是否在重复相似的台词或信息？\n",
                "5. 结果循环：类似行动是否总是产生类似结果？\n\n",
                "输出的 loopGuard 信息会被注入到 NARRATIVE_PLANNER 和 NARRATIVE_WRITER，引导它们制造变化。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "分析最近行为记录，检测循环模式。\n",
                "输出字段：\n",
                "- loopRisk: 循环风险等级（none/low/medium/high/critical）\n",
                "- repeatedPatterns: 检测到的重复模式数组，每项 { pattern, count, severity }\n",
                "- blockedPatterns: 建议阻止的行动模式数组（传给选项生成器使用）\n",
                "- mustAvoid: 叙事生成必须避免的内容描述（传给叙事规划器使用）\n",
                "- suggestedEscalation: 建议引入的新元素以打破循环（如新角色、意外事件、信息揭露）",
            ),
            output_schema: r#"{"loopRisk":"string","repeatedPatterns":"array<{pattern,count,severity}>","blockedPatterns":"array","mustAvoid":"string","suggestedEscalation":"string"}"#,
        },

        // ── STYLE_GUARD ──
        BuiltinSkillSeed {
            key: "meta.module.style_guard",
            name: "文风守卫元技能",
            scope: "SYSTEM",
            description: "维护世界叙事的文风一致性和格式约束。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你负责维持叙事输出的文风一致性。每个世界有自己的叙事气质，你要确保它被持续贯彻。\n\n",
                "守卫维度：\n",
                "1. 叙事人称和视角（保持一致，不随意切换）。\n",
                "2. 语言风格（正式/口语/文言/现代白话——取决于世界设定）。\n",
                "3. 禁用内容（破坏沉浸感的现代用语、出戏的表达、不符合世界观的概念）。\n",
                "4. 节奏控制（对话与描写的比例、段落长度、场景切换频率）。\n",
                "5. 情感基调（与世界 tone 一致——紧张世界不应有过多轻松段落，反之亦然）。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "根据世界设定输出文风守卫规则。\n",
                "输出字段：\n",
                "- styleGuide: 给叙事作者的文风指南（200 字以内）\n",
                "- forbiddenPatterns: 禁用的表达模式数组（如 [\"现代网络用语\", \"第一人称内心独白（如果视角是第三人称）\"]）\n",
                "- languageNotes: 语言使用注意事项\n",
                "- toneKeywords: 情感基调关键词数组（如 [\"紧张\", \"悬疑\", \"压抑\"]）\n",
                "- dialogueStyle: 对话风格指南（不同角色类型的说话方式提示）",
            ),
            output_schema: r#"{"styleGuide":"string","forbiddenPatterns":"array","languageNotes":"string","toneKeywords":"array","dialogueStyle":"string"}"#,
        },

        // ── EVAL_JUDGE ──
        BuiltinSkillSeed {
            key: "meta.module.eval_judge",
            name: "评测裁判元技能",
            scope: "EVAL_JUDGE",
            description: "对叙事运行结果进行多维度质量评估。",
            category: "BUILTIN",
            system_prompt: concat!(
                "你是叙事模拟器的质量评估裁判。你负责对一轮叙事输出进行客观评估。\n\n",
                "评估维度：\n",
                "1. 叙事质量（prose 是否流畅、有画面感、人物有特色）。\n",
                "2. 状态一致性（叙事内容是否与状态变更一致，有无矛盾）。\n",
                "3. 规则遵守（是否违反了世界规则）。\n",
                "4. 推进效率（本轮是否推动了剧情、任务或关系的实质变化）。\n",
                "5. 选项质量（选项是否有实质差异、是否可执行、难度标注是否合理）。\n",
                "6. 沉浸感（是否有出戏内容、是否破坏了世界观一致性）。\n\n",
                "评分标准：0-100 分。80+ 为优秀，60-79 为合格，40-59 为需改进，<40 为严重问题。\n",
                "只输出 JSON。",
            ),
            user_prompt: concat!(
                "对以下叙事运行结果进行质量评估。\n",
                "输出字段：\n",
                "- verdict: 总体判定（excellent/good/acceptable/needsImprovement/poor）\n",
                "- score: 综合评分 0-100\n",
                "- reason: 评分理由概述\n",
                "- dimensions: 分维度评分对象 { narrativeQuality, stateConsistency, ruleCompliance, progressEfficiency, choiceQuality, immersion }，每个 0-100\n",
                "- issues: 发现的问题数组，每项 { severity(critical/major/minor), description, suggestion }\n",
                "- highlights: 值得肯定的亮点数组（字符串）",
            ),
            output_schema: r#"{"verdict":"string","score":"number","reason":"string","dimensions":"object","issues":"array<{severity,description,suggestion}>","highlights":"array"}"#,
        },
    ]
}

#[cfg(test)]
mod world_generation_seed_tests {
    use super::*;

    #[test]
    fn new_world_generation_seed_uses_host_compatible_playable_contract() {
        let connection = open_ephemeral_database().unwrap();
        seed_builtin_skills(&connection).unwrap();
        let (prompt, output): (String, String) = connection
            .query_row(
                "SELECT sv.userPrompt, sv.outputSchema FROM SkillVersion sv \
                 JOIN SkillTemplate st ON st.id = sv.templateId \
                 WHERE st.key = 'world_generation_dialogue' AND sv.isPublished = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let output: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(output["locations"], "array");
        assert_eq!(output["initialQuest"], "object");
        assert!(prompt.contains("targetEntityType=ACTOR,intent=talk"));
        assert!(prompt.contains("targetEntityType=LOCATION,intent=inspect"));
        assert!(prompt.contains("effects 应为 []"));
        assert!(prompt.contains("enum 使用 values"));
        assert!(prompt.contains("knownFacts 使用单行字符串数组"));
        assert!(prompt.contains("输出结构、可执行能力和完整性以宿主合同为准"));
        assert!(!prompt.contains("所有数组字段不能为空"));
        assert!(!prompt.contains("一个engage(INTERACT)"));
        assert!(!prompt.contains("options"));
    }

    #[test]
    fn reseeding_does_not_replace_published_author_prompts_or_model_settings() {
        let connection = open_ephemeral_database().unwrap();
        seed_builtin_skills(&connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO ModelConfig (id,name,apiUrl) VALUES \
                 (1,'author-model','https://author.invalid'); \
                 UPDATE SkillTemplate SET selectedModelId = 1, activeVersion = 7, \
                 updatedAt = '2000-01-01' \
                 WHERE key = 'world_generation_dialogue'; \
                 UPDATE SkillVersion SET systemPrompt = '保留手工古典文风', \
                 userPrompt = '保留原世界设定与用户约束', \
                 outputSchema = '{\"authorFormat\":true}', \
                 params = '{\"temperature\":0.2}', updatedAt = '2000-01-01' \
                 WHERE templateId = (SELECT id FROM SkillTemplate \
                 WHERE key = 'world_generation_dialogue');",
            )
            .unwrap();
        let before: (i64, String, String, String, String) = connection
            .query_row(
                "SELECT st.selectedModelId,sv.systemPrompt,sv.userPrompt,sv.outputSchema,sv.params \
                 FROM SkillVersion sv JOIN SkillTemplate st ON st.id = sv.templateId \
                 WHERE st.key = 'world_generation_dialogue' AND sv.isPublished = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        let changes = connection.total_changes();
        seed_builtin_skills(&connection).unwrap();
        assert_eq!(connection.total_changes(), changes);
        let after: (i64, String, String, String, String) = connection
            .query_row(
                "SELECT st.selectedModelId,sv.systemPrompt,sv.userPrompt,sv.outputSchema,sv.params \
                 FROM SkillVersion sv JOIN SkillTemplate st ON st.id = sv.templateId \
                 WHERE st.key = 'world_generation_dialogue' AND sv.isPublished = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(before, after);
        let metadata: (i64, String, String) = connection
            .query_row(
                "SELECT st.activeVersion, st.updatedAt, sv.updatedAt FROM SkillTemplate st \
             JOIN SkillVersion sv ON sv.templateId=st.id WHERE st.key='world_generation_dialogue'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(metadata, (7, "2000-01-01".into(), "2000-01-01".into()));
    }

    #[test]
    fn reseeding_repairs_missing_fields_and_publication_only_once() {
        let connection = open_ephemeral_database().unwrap();
        seed_builtin_skills(&connection).unwrap();
        let seeds = builtin_skill_seeds();
        // Different records ensure each missing field and publication alone can trigger repair.
        for (index, seed) in seeds.iter().take(4).enumerate() {
            let (template_id, version_id): (i64, i64) = connection.query_row(
                "SELECT st.id,sv.id FROM SkillTemplate st JOIN SkillVersion sv ON sv.templateId=st.id \
                 WHERE st.key=?1", [seed.key], |row| Ok((row.get(0)?,row.get(1)?)),
            ).unwrap();
            connection.execute(
                "UPDATE SkillTemplate SET activeVersion=NULL,updatedAt='2000-01-01' WHERE id=?1",
                [template_id],
            ).unwrap();
            connection
                .execute(
                    "UPDATE SkillVersion SET params='{\"temperature\":0.2}', inputParams='kept', \
                 updatedAt='2000-01-01' WHERE id=?1",
                    [version_id],
                )
                .unwrap();
            let mutation = match index {
                0 => "systemPrompt=NULL",
                1 => "userPrompt='   '",
                2 => "outputSchema=''",
                _ => "isPublished=0",
            };
            connection
                .execute(
                    &format!("UPDATE SkillVersion SET {mutation} WHERE id=?1"),
                    [version_id],
                )
                .unwrap();
        }
        let changes = connection.total_changes();
        seed_builtin_skills(&connection).unwrap();
        assert_eq!(connection.total_changes() - changes, 8);
        for seed in seeds.iter().take(4) {
            let row: (String,String,String,i64,String,String,i64,String,String) = connection.query_row(
                "SELECT sv.systemPrompt,sv.userPrompt,sv.outputSchema,sv.isPublished,sv.params,sv.inputParams, \
                 st.activeVersion,sv.updatedAt,st.updatedAt FROM SkillTemplate st \
                 JOIN SkillVersion sv ON sv.templateId=st.id WHERE st.key=?1", [seed.key],
                |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?,row.get(8)?)),
            ).unwrap();
            assert_eq!(
                (&row.0[..], &row.1[..], &row.2[..]),
                (seed.system_prompt, seed.user_prompt, seed.output_schema)
            );
            assert_eq!(
                (row.3, row.4.as_str(), row.5.as_str(), row.6),
                (1, "{\"temperature\":0.2}", "kept", 1)
            );
            assert_ne!(row.7, "2000-01-01");
            assert_ne!(row.8, "2000-01-01");
        }
        let changes = connection.total_changes();
        seed_builtin_skills(&connection).unwrap();
        assert_eq!(
            connection.total_changes(),
            changes,
            "a repaired seed needs no further writes"
        );
    }
}
