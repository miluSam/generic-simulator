-- ============================================================
-- 阶段 A-02 · 审计域拆列（修 prompt 塞进 skill 列）
-- 对应规格：spec/09-审计与观测.md
-- 目标：给 LlmCallLog 补缺的列，让 prompt 有地方放
-- 注意：本脚本只加列与索引，不改任何现有行的值
--       数据搬移见 A-03-数据搬移.sql（需人工确认后执行）
-- 回滚：见 A-98-回滚.sql
-- ============================================================

BEGIN;

-- ------------------------------------------------------------
-- 1. 缺失的列
-- ------------------------------------------------------------

-- ★ 核心：prompt 从来没有独立的列
ALTER TABLE LlmCallLog ADD COLUMN promptSystem  TEXT;
ALTER TABLE LlmCallLog ADD COLUMN promptUser    TEXT;
ALTER TABLE LlmCallLog ADD COLUMN promptHash    TEXT;
ALTER TABLE LlmCallLog ADD COLUMN promptBytes   INTEGER;

-- 结构化与归因
ALTER TABLE LlmCallLog ADD COLUMN finishReason  TEXT;
ALTER TABLE LlmCallLog ADD COLUMN errorDetail   TEXT;
ALTER TABLE LlmCallLog ADD COLUMN attempt       INTEGER NOT NULL DEFAULT 1;
ALTER TABLE LlmCallLog ADD COLUMN retryOf       INTEGER;
ALTER TABLE LlmCallLog ADD COLUMN turnId        INTEGER;
ALTER TABLE LlmCallLog ADD COLUMN traceId       TEXT;
ALTER TABLE LlmCallLog ADD COLUMN promptRole    TEXT;
ALTER TABLE LlmCallLog ADD COLUMN redactedFields TEXT DEFAULT '[]';

-- ★ branchId 现状靠 ALTER 补，这里确保存在
-- （若已存在，SQLite 会报错，见脚本末尾的兼容处理说明）

-- ------------------------------------------------------------
-- 2. 对外脱敏副本
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS LlmCallLogRedacted (
  llmCallId      INTEGER PRIMARY KEY,
  promptSystem   TEXT,
  promptUser     TEXT,
  response       TEXT,
  redactedFields TEXT NOT NULL DEFAULT '[]',
  createdAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- ------------------------------------------------------------
-- 3. 索引（现有 13 个索引里，一条都没给 LlmCallLog 的角色/追踪）
-- ------------------------------------------------------------
CREATE INDEX IF NOT EXISTS idx_llm_trace  ON LlmCallLog(worldbookId, traceId);
CREATE INDEX IF NOT EXISTS idx_llm_role   ON LlmCallLog(worldbookId, promptRole, id DESC);
CREATE INDEX IF NOT EXISTS idx_llm_error  ON LlmCallLog(worldbookId, errorType, createdAt);
CREATE INDEX IF NOT EXISTS idx_llm_turn   ON LlmCallLog(worldbookId, turnId);
CREATE INDEX IF NOT EXISTS idx_llm_hash   ON LlmCallLog(worldbookId, promptHash);
CREATE INDEX IF NOT EXISTS idx_llm_attempt ON LlmCallLog(worldbookId, retryOf);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (2, 'A-02 审计域拆列');

-- ============================================================
-- 说明：branchId 的兼容处理
-- ============================================================
-- 现状：LlmCallLog 建表语句里没有 branchId，
--       靠 db/mod.rs:832 的泛化 ALTER 逻辑补上。
-- 若该列已存在，直接 ALTER 会报 "duplicate column name"。
-- 处理方式二选一：
--   a) 执行前先查：
--      SELECT COUNT(*) FROM pragma_table_info('LlmCallLog') WHERE name='branchId';
--      返回 0 才执行下面这句
--   b) 忽略该错误（SQLite 会中断当前语句，但前面的 ALTER 已生效）
-- ------------------------------------------------------------
-- ALTER TABLE LlmCallLog ADD COLUMN branchId INTEGER;
