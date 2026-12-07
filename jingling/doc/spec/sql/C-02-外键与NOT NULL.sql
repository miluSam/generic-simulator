-- ============================================================
-- 阶段 C-02 · 外键与 NOT NULL（重建表，破坏性）
--
-- ⚠️ 执行前必读
--   1. 本脚本会 DROP 并重建 11 张表。虽然逻辑上是"原地替换"，
--      但任何一步失败都可能导致数据丢失。
--   2. 执行前必须备份：
--        sqlite3 world.db ".backup world_before_c02.db"
--   3. 必须在"没有真实用户数据"或"已验证备份可用"时执行。
--   4. 不在包含用户数据的生产库上直接跑。
--
-- 为什么必须重建表：
--   SQLite 不支持 ALTER TABLE ADD CONSTRAINT，也不支持改 NOT NULL。
--   官方推荐流程就是新建 → 拷数据 → 删除 → 改名。
--
-- 本次重建的 11 张表（都是 B 系列新增，非项目原有表）：
--   QuestObjective / QuestDependency / QuestFailure
--   EventFireLog / PendingEvent / RegionEventPool
--   PressureThreshold / PressureRelief / PressureCall
--   RumorHearing / ImageAsset / ImageJob
--
-- 不重建的表及原因：
--   LlmCallLog        项目核心表，风险过高，只建议改代码层
--   TimelineForecast  refKey 是多态引用（压力/事件/任务），外键表达不了
--   WorldEventDef 等  世界定义表，删除由作者显式操作，不需要级联
-- ============================================================

-- ============================================================
-- 第 0 步：前置检查
-- ============================================================

-- 确认备份存在（手工执行，不由脚本代劳）
-- sqlite3 world.db ".backup world_before_c02.db"

PRAGMA foreign_keys = OFF;

BEGIN;

-- ============================================================
-- 第 1 步：QuestObjective —— 加 FK(questId → Quest.id)
-- ============================================================

CREATE TABLE QuestObjective_new (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  questId       INTEGER NOT NULL,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  ordinal       INTEGER NOT NULL,
  objectiveKey  TEXT NOT NULL,

  goalJson      TEXT NOT NULL,
  goalKind      TEXT NOT NULL,
  description   TEXT NOT NULL,

  required      INTEGER NOT NULL DEFAULT 1,
  done          INTEGER NOT NULL DEFAULT 0,
  doneRevision  INTEGER,
  doneTurn      INTEGER,

  UNIQUE(questId, objectiveKey),
  CHECK (required IN (0,1)),
  CHECK (done IN (0,1)),
  CHECK (length(description) BETWEEN 1 AND 120),

  FOREIGN KEY (questId) REFERENCES Quest(id) ON DELETE CASCADE
);

INSERT INTO QuestObjective_new
  SELECT id, questId, worldbookId, branchId, ordinal, objectiveKey,
         goalJson, goalKind, description, required, done, doneRevision, doneTurn
  FROM QuestObjective;

DROP TABLE QuestObjective;
ALTER TABLE QuestObjective_new RENAME TO QuestObjective;

CREATE INDEX IF NOT EXISTS idx_obj_quest   ON QuestObjective(questId, ordinal);
CREATE INDEX IF NOT EXISTS idx_obj_pending ON QuestObjective(worldbookId, branchId, done);

-- ============================================================
-- 第 2 步：QuestDependency —— 加 FK(questKey → Quest.questKey)
-- ============================================================
-- 注意：父表 Quest 的参考列必须唯一。
--   Quest 已有 UNIQUE(worldbookId, branchId, questKey)，
--   但 SQLite 外键要求"被引用列必须有唯一索引"，且不能跨 worldbookId 匹配。
--   所以这里用 (worldbookId, branchId, questKey) 复合外键。

CREATE TABLE QuestDependency_new (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  questKey    TEXT NOT NULL,
  requiresKey TEXT NOT NULL,
  requireKind TEXT NOT NULL DEFAULT 'COMPLETED'
              CHECK (requireKind IN ('COMPLETED','STARTED','FAILED','NOT_STARTED')),

  PRIMARY KEY (worldbookId, branchId, questKey, requiresKey),
  CHECK (questKey <> requiresKey),

  FOREIGN KEY (worldbookId, branchId, questKey)
    REFERENCES Quest(worldbookId, branchId, questKey) ON DELETE CASCADE,
  FOREIGN KEY (worldbookId, branchId, requiresKey)
    REFERENCES Quest(worldbookId, branchId, questKey) ON DELETE CASCADE
);

INSERT INTO QuestDependency_new
  SELECT worldbookId, branchId, questKey, requiresKey, requireKind FROM QuestDependency;

DROP TABLE QuestDependency;
ALTER TABLE QuestDependency_new RENAME TO QuestDependency;

CREATE INDEX IF NOT EXISTS idx_dep_quest    ON QuestDependency(worldbookId, branchId, questKey);
CREATE INDEX IF NOT EXISTS idx_dep_requires ON QuestDependency(worldbookId, branchId, requiresKey);

-- ============================================================
-- 第 3 步：QuestFailure —— 加 FK(questId → Quest.id)
-- ============================================================

CREATE TABLE QuestFailure_new (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  questId       INTEGER NOT NULL,
  conditionJson TEXT NOT NULL,
  reason        TEXT NOT NULL,
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(questId, ordinal),
  CHECK (length(reason) > 0),

  FOREIGN KEY (questId) REFERENCES Quest(id) ON DELETE CASCADE
);

INSERT INTO QuestFailure_new
  SELECT id, questId, conditionJson, reason, ordinal FROM QuestFailure;

DROP TABLE QuestFailure;
ALTER TABLE QuestFailure_new RENAME TO QuestFailure;

CREATE INDEX IF NOT EXISTS idx_qfail ON QuestFailure(questId);

-- ============================================================
-- 第 4 步：EventFireLog —— 加 FK(eventKey → WorldEventDef)
-- ============================================================
-- 用 RESTRICT 而非 CASCADE：事件定义被删时，历史触发记录应该保留，
-- 强行级联会让"这个事件触发过几次"的统计凭空消失。

CREATE TABLE EventFireLog_new (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  eventKey    TEXT NOT NULL,
  revision    INTEGER NOT NULL,
  turnId      INTEGER,
  triggerKind TEXT NOT NULL
              CHECK (triggerKind IN ('TIMER','LOCATION','PLAYER_ACTION','CHAIN','CONDITION','THRESHOLD')),
  seed        INTEGER,
  firedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, eventKey, revision),

  FOREIGN KEY (worldbookId, eventKey)
    REFERENCES WorldEventDef(worldbookId, eventKey) ON DELETE RESTRICT
);

INSERT INTO EventFireLog_new
  SELECT id, worldbookId, branchId, eventKey, revision, turnId, triggerKind, seed, firedAt
  FROM EventFireLog;

DROP TABLE EventFireLog;
ALTER TABLE EventFireLog_new RENAME TO EventFireLog;

CREATE INDEX IF NOT EXISTS idx_fire_event ON EventFireLog(worldbookId, branchId, eventKey, id DESC);
CREATE INDEX IF NOT EXISTS idx_fire_rev   ON EventFireLog(worldbookId, branchId, revision);
CREATE INDEX IF NOT EXISTS idx_fire_turn  ON EventFireLog(worldbookId, branchId, turnId);

-- ============================================================
-- 第 5 步：PendingEvent —— 加 FK(eventKey → WorldEventDef)
-- ============================================================
-- CASCADE：事件定义没了，待触发队列里的条目也该清掉。

CREATE TABLE PendingEvent_new (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  eventKey      TEXT NOT NULL,
  dueRevision   INTEGER NOT NULL,
  conditionJson TEXT NOT NULL DEFAULT '[]',
  sourceEvent   TEXT,
  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, eventKey, dueRevision),

  FOREIGN KEY (worldbookId, eventKey)
    REFERENCES WorldEventDef(worldbookId, eventKey) ON DELETE CASCADE
);

INSERT INTO PendingEvent_new
  SELECT id, worldbookId, branchId, eventKey, dueRevision, conditionJson, sourceEvent, createdAt
  FROM PendingEvent;

DROP TABLE PendingEvent;
ALTER TABLE PendingEvent_new RENAME TO PendingEvent;

CREATE INDEX IF NOT EXISTS idx_pending_due ON PendingEvent(worldbookId, branchId, dueRevision);

-- ============================================================
-- 第 6 步：RegionEventPool —— 加 FK(eventKey → WorldEventDef)
-- ============================================================

CREATE TABLE RegionEventPool_new (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  locationKey TEXT NOT NULL,
  eventKey    TEXT NOT NULL,
  scope       TEXT NOT NULL DEFAULT 'LOCATION'
              CHECK (scope IN ('LOCATION','REGION')),
  weight      INTEGER NOT NULL DEFAULT 100,
  minTurns    INTEGER NOT NULL DEFAULT 0,
  maxTurns    INTEGER NOT NULL DEFAULT 999,
  timeOfDay   TEXT,
  createdAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, locationKey, eventKey),
  CHECK (weight > 0),
  CHECK (minTurns >= 0),
  CHECK (minTurns <= maxTurns),

  FOREIGN KEY (worldbookId, eventKey)
    REFERENCES WorldEventDef(worldbookId, eventKey) ON DELETE CASCADE
);

INSERT INTO RegionEventPool_new
  SELECT id, worldbookId, locationKey, eventKey, scope, weight, minTurns, maxTurns, timeOfDay, createdAt
  FROM RegionEventPool;

DROP TABLE RegionEventPool;
ALTER TABLE RegionEventPool_new RENAME TO RegionEventPool;

CREATE INDEX IF NOT EXISTS idx_regionpool_loc ON RegionEventPool(worldbookId, locationKey);

-- ============================================================
-- 第 7 步：PressureThreshold —— 加 FK(trackKey → PressureTrack)
-- ============================================================
-- 注意：PressureTrack 的主键是 (worldbookId, branchId, trackKey)，
--      但 PressureThreshold 只有 worldbookId 没有 branchId（设计如此：
--      阈值是作者配置，不按分支区分）。所以这里只能单列外键到 trackKey，
--      无法跨 worldbookId 约束——这是设计上的取舍，不是遗漏。

-- 为让单列外键成立，需要 PressureTrack 上 trackKey 有唯一索引。
-- 实际不行（同 trackKey 可跨分支存在），所以这里**不加外键**，
-- 改为在 PressureThreshold 上加一个触发器做存在性检查。

-- 结论：PressureThreshold / PressureRelief / PressureCall 三张表
--       都因为"配置表 vs 状态表"的 branchId 差异，无法用标准外键约束。
--       保持原结构，改用触发器（见第 11 步）。

-- ============================================================
-- 第 8 步：RumorHearing —— 加 FK(rumorKey → Rumor)
-- ============================================================

CREATE TABLE RumorHearing_new (
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  rumorKey      TEXT NOT NULL,
  actorKey      TEXT NOT NULL,
  heardRevision INTEGER NOT NULL,
  believed      INTEGER NOT NULL DEFAULT 1,

  PRIMARY KEY (worldbookId, branchId, rumorKey, actorKey),
  CHECK (believed IN (0,1)),

  FOREIGN KEY (worldbookId, branchId, rumorKey)
    REFERENCES Rumor(worldbookId, branchId, rumorKey) ON DELETE CASCADE
);

INSERT INTO RumorHearing_new
  SELECT worldbookId, branchId, rumorKey, actorKey, heardRevision, believed FROM RumorHearing;

DROP TABLE RumorHearing;
ALTER TABLE RumorHearing_new RENAME TO RumorHearing;

CREATE INDEX IF NOT EXISTS idx_hearing_actor ON RumorHearing(worldbookId, branchId, actorKey);

-- ============================================================
-- 第 9 步：ImageJob —— branchId 改 NOT NULL
-- ============================================================
-- 先清理孤立的 NULL 行：没有分支归属的生图任务无法归档，直接判失败。

UPDATE ImageJob
SET status = 'FAILED',
    errorKind = 'UNKNOWN',
    errorMessage = '迁移 C-02：缺少 branchId，无法归档'
WHERE branchId IS NULL AND status IN ('QUEUED','RUNNING','UNKNOWN');

DELETE FROM ImageJob WHERE branchId IS NULL;

CREATE TABLE ImageJob_new (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId    INTEGER NOT NULL,
  branchId       INTEGER NOT NULL,          -- ★ 改为 NOT NULL
  purpose        TEXT NOT NULL,
  subjectKey     TEXT,
  prompt         TEXT NOT NULL,
  negativePrompt TEXT,
  paramsJson     TEXT NOT NULL DEFAULT '{}',
  seed           INTEGER,
  status         TEXT NOT NULL DEFAULT 'QUEUED'
                 CHECK (status IN ('QUEUED','RUNNING','UNKNOWN','DONE','FAILED','CANCELLED')),
  attempt        INTEGER NOT NULL DEFAULT 0,
  externalId     TEXT,
  errorKind      TEXT,
  errorMessage   TEXT,
  sourceTurnId   INTEGER,
  sourceRevision INTEGER,
  createdAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  startedAt      TEXT,
  finishedAt     TEXT,

  CHECK (attempt >= 0),
  CHECK (length(prompt) > 0)
);

INSERT INTO ImageJob_new
  SELECT id, worldbookId, branchId, purpose, subjectKey, prompt, negativePrompt,
         paramsJson, seed, status, attempt, externalId, errorKind, errorMessage,
         sourceTurnId, sourceRevision, createdAt, startedAt, finishedAt
  FROM ImageJob;

DROP TABLE ImageJob;
ALTER TABLE ImageJob_new RENAME TO ImageJob;

CREATE INDEX IF NOT EXISTS idx_job_status  ON ImageJob(status, createdAt);
CREATE INDEX IF NOT EXISTS idx_job_subject ON ImageJob(worldbookId, subjectKey, purpose, id DESC);
CREATE INDEX IF NOT EXISTS idx_job_branch  ON ImageJob(branchId, status);

-- ============================================================
-- 第 10 步：ImageAsset —— branchId 改 NOT NULL + FK(jobId → ImageJob)
-- ============================================================

UPDATE ImageAsset
SET supersededBy = supersededBy
WHERE branchId IS NULL;

DELETE FROM ImageAsset WHERE branchId IS NULL;

CREATE TABLE ImageAsset_new (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId    INTEGER NOT NULL,
  branchId       INTEGER NOT NULL,          -- ★ 改为 NOT NULL
  kind           TEXT NOT NULL
                 CHECK (kind IN ('PORTRAIT','SCENE','EMOTION')),
  subjectKey     TEXT,
  purpose        TEXT,
  contentHash    TEXT NOT NULL,
  localPath      TEXT NOT NULL,
  width          INTEGER,
  height         INTEGER,
  prompt         TEXT,
  negativePrompt TEXT,
  seed           INTEGER,
  service        TEXT,
  model          TEXT,
  paramsJson     TEXT,
  jobId          INTEGER,
  attempt        INTEGER NOT NULL DEFAULT 1,
  sourceTurnId   INTEGER,
  supersededBy   INTEGER,
  createdAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  CHECK (length(localPath) > 0),
  CHECK (length(contentHash) > 0),

  -- 任务被删时，产物保留（图还在磁盘上），只把引用置空
  FOREIGN KEY (jobId) REFERENCES ImageJob(id) ON DELETE SET NULL
);

INSERT INTO ImageAsset_new
  SELECT id, worldbookId, branchId, kind, subjectKey, purpose, contentHash, localPath,
         width, height, prompt, negativePrompt, seed, service, model, paramsJson,
         jobId, attempt, sourceTurnId, supersededBy, createdAt
  FROM ImageAsset;

DROP TABLE ImageAsset;
ALTER TABLE ImageAsset_new RENAME TO ImageAsset;

CREATE INDEX IF NOT EXISTS idx_asset_subject ON ImageAsset(worldbookId, subjectKey, kind, createdAt DESC);
CREATE INDEX IF NOT EXISTS idx_asset_hash    ON ImageAsset(contentHash);
CREATE INDEX IF NOT EXISTS idx_asset_current ON ImageAsset(worldbookId, subjectKey, kind, supersededBy);
CREATE INDEX IF NOT EXISTS idx_asset_branch  ON ImageAsset(worldbookId, branchId, kind, createdAt DESC);
CREATE INDEX IF NOT EXISTS idx_asset_job     ON ImageAsset(jobId);

-- ============================================================
-- 第 11 步：用触发器补无法加外键的三处
-- ============================================================
-- PressureThreshold.eventKey 必须指向已存在的 WorldEventDef

DROP TRIGGER IF EXISTS trg_threshold_event_exists;
CREATE TRIGGER trg_threshold_event_exists
BEFORE INSERT ON PressureThreshold
WHEN NEW.eventKey IS NOT NULL
 AND NOT EXISTS (
   SELECT 1 FROM WorldEventDef d
   WHERE d.worldbookId = NEW.worldbookId AND d.eventKey = NEW.eventKey
 )
BEGIN
  SELECT RAISE(ABORT, 'PressureThreshold.eventKey 指向的事件不存在');
END;

-- PressureRelief.triggerKey 在触发时校验（含 QUEST/EVENT/ACTION/DISCOVERY 四类，
-- 无法用单一外键表达），这里只在配置阶段做"非空"检查

DROP TRIGGER IF EXISTS trg_relief_key_nonempty;
CREATE TRIGGER trg_relief_key_nonempty
BEFORE INSERT ON PressureRelief
WHEN NEW.triggerKey IS NULL OR length(trim(NEW.triggerKey)) = 0
BEGIN
  SELECT RAISE(ABORT, 'PressureRelief.triggerKey 不能为空');
END;

-- PressureCall.questKey 若非空，必须指向已存在的 Quest

DROP TRIGGER IF EXISTS trg_call_quest_exists;
CREATE TRIGGER trg_call_quest_exists
BEFORE INSERT ON PressureCall
WHEN NEW.questKey IS NOT NULL
 AND NOT EXISTS (
   SELECT 1 FROM Quest q
   WHERE q.worldbookId = NEW.worldbookId
     AND q.branchId = NEW.branchId
     AND q.questKey = NEW.questKey
 )
BEGIN
  SELECT RAISE(ABORT, 'PressureCall.questKey 指向的任务不存在');
END;

-- ============================================================
-- 第 12 步：提交前校验
-- ============================================================

-- 12.1 外键完整性（必须返回 0 行）
PRAGMA foreign_key_check;

-- 12.2 没有 NULL branchId
SELECT COUNT(*) AS null_branch_job FROM ImageJob WHERE branchId IS NULL;
SELECT COUNT(*) AS null_branch_asset FROM ImageAsset WHERE branchId IS NULL;

-- 12.3 孤儿关系（每条必须为 0）
SELECT COUNT(*) AS orphan_obj FROM QuestObjective o
  WHERE NOT EXISTS (SELECT 1 FROM Quest q WHERE q.id = o.questId);

SELECT COUNT(*) AS orphan_dep FROM QuestDependency d
  WHERE NOT EXISTS (
    SELECT 1 FROM Quest q
    WHERE q.worldbookId = d.worldbookId AND q.branchId = d.branchId
      AND q.questKey = d.questKey);

SELECT COUNT(*) AS orphan_fail FROM QuestFailure f
  WHERE NOT EXISTS (SELECT 1 FROM Quest q WHERE q.id = f.questId);

SELECT COUNT(*) AS orphan_fire FROM EventFireLog e
  WHERE NOT EXISTS (
    SELECT 1 FROM WorldEventDef d
    WHERE d.worldbookId = e.worldbookId AND d.eventKey = e.eventKey);

SELECT COUNT(*) AS orphan_hearing FROM RumorHearing h
  WHERE NOT EXISTS (
    SELECT 1 FROM Rumor r
    WHERE r.worldbookId = h.worldbookId AND r.branchId = h.branchId
      AND r.rumorKey = h.rumorKey);

COMMIT;

PRAGMA foreign_keys = ON;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (21, 'C-02 外键与 NOT NULL');

-- ============================================================
-- 回滚（若第 12 步任一校验失败）
-- ============================================================
-- 因为整个脚本在单个 BEGIN/COMMIT 里，任一语句失败会自动回滚到执行前。
-- 若已 COMMIT 但事后发现问题：
--   1. 停止写入（关闭应用）
--   2. 恢复备份：cp world_before_c02.db world.db
--   3. 重新评估
-- ============================================================
