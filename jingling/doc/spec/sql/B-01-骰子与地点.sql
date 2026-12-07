-- ============================================================
-- 阶段 B-01 · 骰子与地点（模块 12 + 16）
-- 对应规格：spec/12-骰子与检定内核.md、spec/16-地点系统.md
-- 安全性：只新增表，不改现有表
-- 回滚：见 B-98-回滚.sql
--
-- ★ 已知 SQLite 限制（阶段 A 踩过）：
--   1. ALTER TABLE ADD COLUMN 不接受 DEFAULT CURRENT_TIMESTAMP
--   2. values 是保留字，列名用 slotValues
--   3. order/group/when 等也是保留字，用 ordinal/whenConditions
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、骰子配置（模块 12）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS DiceConfig (
  worldbookId    INTEGER PRIMARY KEY,
  system         TEXT NOT NULL DEFAULT 'NONE'
                 CHECK (system IN ('DND','COC','NONE')),
  variant        TEXT,
  criticalHit    INTEGER NOT NULL DEFAULT 20,
  criticalMiss   INTEGER NOT NULL DEFAULT 1,
  advantageMode  TEXT NOT NULL DEFAULT 'NORMAL'
                 CHECK (advantageMode IN ('NORMAL','ADVANTAGE','DISADVANTAGE')),
  seedSalt       TEXT NOT NULL DEFAULT '',
  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  CHECK (criticalHit BETWEEN 1 AND 100),
  CHECK (criticalMiss BETWEEN 1 AND 100),
  CHECK (criticalHit <> criticalMiss)
);

-- ════════════════════════════════════════════════════════════
-- 二、角色属性与技能（模块 12）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS ActorAttribute (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  attrKey     TEXT NOT NULL,
  currentValue INTEGER NOT NULL,

  PRIMARY KEY (worldbookId, branchId, actorKey, attrKey),
  CHECK (currentValue BETWEEN 0 AND 999)
);
CREATE INDEX IF NOT EXISTS idx_attr_actor ON ActorAttribute(worldbookId, branchId, actorKey);

CREATE TABLE IF NOT EXISTS ActorSkill (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  skillKey    TEXT NOT NULL,
  currentValue INTEGER NOT NULL,
  proficient  INTEGER NOT NULL DEFAULT 0,
  expertise   INTEGER NOT NULL DEFAULT 0,

  PRIMARY KEY (worldbookId, branchId, actorKey, skillKey),
  CHECK (currentValue BETWEEN 0 AND 999),
  CHECK (proficient IN (0,1)),
  CHECK (expertise IN (0,1)),
  CHECK (expertise = 0 OR proficient = 1)   -- 专精必须先是熟练
);
CREATE INDEX IF NOT EXISTS idx_skill_key ON ActorSkill(worldbookId, branchId, skillKey);

-- ════════════════════════════════════════════════════════════
-- 三、检定历史（模块 12 的核心投影）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS RollLog (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  revision    INTEGER NOT NULL,
  turnId      INTEGER,
  rollId      TEXT NOT NULL,

  purpose     TEXT NOT NULL
              CHECK (purpose IN ('SKILL','ATTACK','SANITY','SAVE','LUCK','TRAVEL','OTHER')),
  system      TEXT NOT NULL CHECK (system IN ('DND','COC')),

  expression  TEXT NOT NULL,
  diceJson    TEXT NOT NULL,       -- [17] 或 [45,82]
  kept        INTEGER NOT NULL,
  modifier    INTEGER NOT NULL DEFAULT 0,
  total       INTEGER NOT NULL,
  targetValue INTEGER,

  outcome     TEXT NOT NULL
              CHECK (outcome IN ('CRITICAL_SUCCESS','EXTREME_SUCCESS','HARD_SUCCESS',
                                 'REGULAR_SUCCESS','SUCCESS','FAILURE',
                                 'CRITICAL_FAILURE','FUMBLE')),
  seed        INTEGER NOT NULL,
  actorKey    TEXT,
  skillKey    TEXT,

  createdAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, rollId)
);
CREATE INDEX IF NOT EXISTS idx_roll_actor ON RollLog(worldbookId, branchId, actorKey, id DESC);
CREATE INDEX IF NOT EXISTS idx_roll_out   ON RollLog(worldbookId, branchId, outcome);
CREATE INDEX IF NOT EXISTS idx_roll_rev   ON RollLog(worldbookId, branchId, revision);

-- ════════════════════════════════════════════════════════════
-- 四、区域（模块 16）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS Region (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  regionKey     TEXT NOT NULL,
  name          TEXT NOT NULL,
  description   TEXT,

  danger        INTEGER NOT NULL DEFAULT 30,
  wealth        INTEGER NOT NULL DEFAULT 50,
  population    TEXT NOT NULL DEFAULT '稀疏'
                CHECK (population IN ('无人','稀疏','寻常','稠密')),
  controllingFaction TEXT,

  climate       TEXT,
  ambientAudio  TEXT,         -- ★ 给旁白的感官素材
  ambientSmell  TEXT,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, regionKey),
  CHECK (danger BETWEEN 0 AND 100),
  CHECK (wealth BETWEEN 0 AND 100)
);
CREATE INDEX IF NOT EXISTS idx_region ON Region(worldbookId, regionKey);

-- ════════════════════════════════════════════════════════════
-- 五、地点扩展（模块 16）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS LocationDetail (
  worldbookId   INTEGER NOT NULL,
  locationKey   TEXT NOT NULL,
  regionKey     TEXT,

  indoor        INTEGER NOT NULL DEFAULT 0,
  lit           TEXT NOT NULL DEFAULT '自然光'
                CHECK (lit IN ('自然光','昏暗','漆黑','常明')),
  size          TEXT NOT NULL DEFAULT '中等'
                CHECK (size IN ('狭小','中等','宽敞','开阔')),

  ambientAudio  TEXT,
  ambientSmell  TEXT,
  ambientTemp   TEXT,

  capacity      INTEGER NOT NULL DEFAULT 10,
  itemCapacity  INTEGER NOT NULL DEFAULT 20,

  danger        INTEGER NOT NULL DEFAULT 0,
  safeZone      INTEGER NOT NULL DEFAULT 0,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, locationKey),
  CHECK (danger BETWEEN 0 AND 100),
  CHECK (capacity > 0),
  CHECK (itemCapacity > 0),
  CHECK (indoor IN (0,1)),
  CHECK (safeZone IN (0,1))
);
CREATE INDEX IF NOT EXISTS idx_loc_region ON LocationDetail(worldbookId, regionKey);

-- ════════════════════════════════════════════════════════════
-- 六、地点进入条件（模块 16）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS LocationAccess (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  locationKey   TEXT NOT NULL,
  conditionJson TEXT NOT NULL,     -- Condition JSON
  denyMessage   TEXT NOT NULL,
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(worldbookId, locationKey, ordinal),
  CHECK (length(denyMessage) > 0)
);
CREATE INDEX IF NOT EXISTS idx_access_loc ON LocationAccess(worldbookId, locationKey);

-- ════════════════════════════════════════════════════════════
-- 七、地点状态槽（复用 WorldSlotDef / SlotCurrent）
-- ════════════════════════════════════════════════════════════
-- 不建新表。地点状态通过 WorldSlotDef(entityKey=locationKey) 表达。
-- 这里只加一个便利视图，便于查询"地点的当前状态"
--
-- ★ 修正：原写法 SELECT d.locationKey 是错的，
--   WorldSlotDef 的列名是 entityKey，没有 locationKey。
--   CREATE VIEW 不校验列名，所以建的时候不报错，
--   但一旦发生 DDL（如 DROP TABLE）触发视图重解析，就会报
--   "error in view LocationStateView: no such column: d.locationKey"。
--   这里用别名把 entityKey 映射成 locationKey。

CREATE VIEW IF NOT EXISTS LocationStateView AS
SELECT
  d.worldbookId            AS worldbookId,
  d.entityKey              AS locationKey,
  d.slotKey                AS slotKey,
  d.initialValue           AS initialValue,
  d.visibility             AS visibility
FROM WorldSlotDef d
JOIN WorldEntityDef e
  ON  e.worldbookId = d.worldbookId
 AND  e.entityKey    = d.entityKey
WHERE e.kind = 'LOCATION';

COMMIT;

-- ════════════════════════════════════════════════════════════
-- 版本记录
-- ════════════════════════════════════════════════════════════
INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (10, 'B-01 骰子与地点');
