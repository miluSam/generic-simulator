-- ============================================================
-- 阶段 B-05 · 任务链（模块 17）
-- 对应规格：spec/17-任务链与剧情推进.md
-- 注意：记忆表（NpcMemory）属于阶段 C（spec/06），此处只做任务
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、任务
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS Quest (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  questKey      TEXT NOT NULL,
  title         TEXT NOT NULL,
  description   TEXT NOT NULL DEFAULT '',

  status        TEXT NOT NULL DEFAULT 'LOCKED'
                CHECK (status IN ('LOCKED','ACTIVE','COMPLETED','FAILED','ABANDONED')),

  kind          TEXT NOT NULL DEFAULT 'MAIN'
                CHECK (kind IN ('MAIN','SIDE','HIDDEN')),
  giver         TEXT,

  deadlineTurn  INTEGER,
  deadlineCondition TEXT,          -- Condition JSON（二选一，可都为空）

  chapterSeq    INTEGER,
  priority      INTEGER NOT NULL DEFAULT 50,

  startedTurn   INTEGER,
  finishedTurn  INTEGER,
  failedReason  TEXT,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, questKey),
  CHECK (priority BETWEEN 0 AND 100),
  CHECK (deadlineTurn IS NULL OR deadlineTurn >= 0),
  CHECK (length(title) > 0)
);
CREATE INDEX IF NOT EXISTS idx_quest_status ON Quest(worldbookId, branchId, status, priority DESC);
CREATE INDEX IF NOT EXISTS idx_quest_chapter ON Quest(worldbookId, branchId, chapterSeq);

-- ════════════════════════════════════════════════════════════
-- 二、任务目标
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS QuestObjective (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  questId       INTEGER NOT NULL,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  ordinal       INTEGER NOT NULL,
  objectiveKey  TEXT NOT NULL,

  goalJson      TEXT NOT NULL,     -- Condition JSON
  goalKind      TEXT NOT NULL,
  description   TEXT NOT NULL,

  required      INTEGER NOT NULL DEFAULT 1,

  done          INTEGER NOT NULL DEFAULT 0,
  doneRevision  INTEGER,
  doneTurn      INTEGER,

  UNIQUE(questId, objectiveKey),
  CHECK (required IN (0,1)),
  CHECK (done IN (0,1)),
  CHECK (length(description) BETWEEN 1 AND 120)
);
CREATE INDEX IF NOT EXISTS idx_obj_quest ON QuestObjective(questId, ordinal);
CREATE INDEX IF NOT EXISTS idx_obj_pending ON QuestObjective(worldbookId, branchId, done);

-- ════════════════════════════════════════════════════════════
-- 三、任务依赖（链）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS QuestDependency (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  questKey    TEXT NOT NULL,
  requiresKey TEXT NOT NULL,
  requireKind TEXT NOT NULL DEFAULT 'COMPLETED'
              CHECK (requireKind IN ('COMPLETED','STARTED','FAILED','NOT_STARTED')),

  PRIMARY KEY (worldbookId, branchId, questKey, requiresKey),
  -- ★ 不能依赖自己
  CHECK (questKey <> requiresKey)
);
CREATE INDEX IF NOT EXISTS idx_dep_quest ON QuestDependency(worldbookId, branchId, questKey);
CREATE INDEX IF NOT EXISTS idx_dep_requires ON QuestDependency(worldbookId, branchId, requiresKey);

-- ════════════════════════════════════════════════════════════
-- 四、失败条件
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS QuestFailure (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  questId       INTEGER NOT NULL,
  conditionJson TEXT NOT NULL,
  reason        TEXT NOT NULL,
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(questId, ordinal),
  CHECK (length(reason) > 0)
);
CREATE INDEX IF NOT EXISTS idx_qfail ON QuestFailure(questId);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (14, 'B-05 任务链');

-- ════════════════════════════════════════════════════════════
-- 附：记忆写入策略（模块 18）的扩展列
-- ════════════════════════════════════════════════════════════
-- 依赖阶段 C 的 NpcMemory 表（spec/06）。若该表尚未建立，
-- 先执行阶段 C 的建表，再回来执行下面两句：
--
--   ALTER TABLE NpcMemory ADD COLUMN sourceKind TEXT NOT NULL DEFAULT 'DIALOGUE';
--   ALTER TABLE NpcMemory ADD COLUMN sourceId   TEXT;
--   CREATE INDEX IF NOT EXISTS idx_mem_source
--     ON NpcMemory(worldbookId, branchId, sourceKind, sourceId);
--
-- ★ SQLite 不支持 ADD COLUMN IF NOT EXISTS，
--   重复执行会报 "duplicate column name"，属正常，忽略即可。
