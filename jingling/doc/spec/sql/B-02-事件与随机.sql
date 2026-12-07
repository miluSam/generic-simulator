-- ============================================================
-- 阶段 B-02 · 事件系统与随机事件（模块 13 + 14）
-- 对应规格：spec/13-事件系统与事件链.md、spec/14-随机事件.md
-- 依赖：B-01（地点）
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、事件定义（模块 13）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS WorldEventDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  eventKey      TEXT NOT NULL,
  title         TEXT NOT NULL,
  category      TEXT NOT NULL DEFAULT 'STORY'
                CHECK (category IN ('STORY','AMBIENT','HAZARD','ENCOUNTER','RUMOR','WORLD')),
  description   TEXT NOT NULL DEFAULT '',

  triggerJson   TEXT NOT NULL DEFAULT '{}',    -- TriggerSpec
  effects       TEXT NOT NULL DEFAULT '[]',
  memoryWrites  TEXT NOT NULL DEFAULT '[]',
  taskOps       TEXT NOT NULL DEFAULT '[]',
  nextEvents    TEXT NOT NULL DEFAULT '[]',
  rumorSpawn    TEXT NOT NULL DEFAULT '[]',

  onceOnly      INTEGER NOT NULL DEFAULT 0,
  cooldownTurns INTEGER NOT NULL DEFAULT 0,
  priority      INTEGER NOT NULL DEFAULT 50,
  enabled       INTEGER NOT NULL DEFAULT 1,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, eventKey),
  CHECK (onceOnly IN (0,1)),
  CHECK (enabled IN (0,1)),
  CHECK (cooldownTurns >= 0),
  CHECK (priority BETWEEN 0 AND 100),
  CHECK (length(title) > 0)
);
CREATE INDEX IF NOT EXISTS idx_eventdef_cat ON WorldEventDef(worldbookId, category, enabled);

-- ════════════════════════════════════════════════════════════
-- 二、触发历史（防重复的关键）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS EventFireLog (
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

  -- ★ 同一 revision 内同一事件只触发一次（幂等）
  UNIQUE(worldbookId, branchId, eventKey, revision)
);
CREATE INDEX IF NOT EXISTS idx_fire_event ON EventFireLog(worldbookId, branchId, eventKey, id DESC);
CREATE INDEX IF NOT EXISTS idx_fire_rev   ON EventFireLog(worldbookId, branchId, revision);

-- ════════════════════════════════════════════════════════════
-- 三、延迟触发队列（链式）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PendingEvent (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  eventKey    TEXT NOT NULL,
  dueRevision INTEGER NOT NULL,
  conditionJson TEXT NOT NULL DEFAULT '[]',
  sourceEvent TEXT,
  createdAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, eventKey, dueRevision)
);
CREATE INDEX IF NOT EXISTS idx_pending_due ON PendingEvent(worldbookId, branchId, dueRevision);

-- ════════════════════════════════════════════════════════════
-- 四、地区事件池（模块 14）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS RegionEventPool (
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
  CHECK (minTurns <= maxTurns)
);
CREATE INDEX IF NOT EXISTS idx_regionpool_loc ON RegionEventPool(worldbookId, locationKey);

-- ════════════════════════════════════════════════════════════
-- 五、时间事件池（模块 14）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS TimedEventPool (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  eventKey    TEXT NOT NULL,

  everyTurns  INTEGER,
  onPhase     TEXT,

  weight      INTEGER NOT NULL DEFAULT 100,
  requiresLocation TEXT,

  createdAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, eventKey, everyTurns, onPhase),
  CHECK (weight > 0),
  CHECK (everyTurns > 0),
  -- ★ 二选一：不能都不填，也不能都填
  CHECK ((everyTurns IS NULL) <> (onPhase IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_timed ON TimedEventPool(worldbookId, everyTurns);

-- ════════════════════════════════════════════════════════════
-- 六、环境状态跟踪（turnsHere 支撑 minTurns/maxTurns）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS AmbientState (
  worldbookId    INTEGER NOT NULL,
  branchId       INTEGER NOT NULL,
  locationKey    TEXT NOT NULL,
  turnsHere      INTEGER NOT NULL DEFAULT 0,
  lastEventTurn  INTEGER,
  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, branchId, locationKey),
  CHECK (turnsHere >= 0)
);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (11, 'B-02 事件与随机');
