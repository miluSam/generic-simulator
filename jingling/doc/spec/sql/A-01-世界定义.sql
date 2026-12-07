-- ============================================================
-- 阶段 A-01 · 世界定义域迁移
-- 对应规格：spec/01-世界定义与共创.md
-- 目标：把 WorldModel.definition 一个大 JSON 拆成 canonical 表
-- 安全性：只新增表与列，不删不改现有数据
-- 回滚：见 A-98-回滚.sql
-- ============================================================

BEGIN;

-- ------------------------------------------------------------
-- 1. 主表改造：只保留指针与元信息
-- ------------------------------------------------------------
ALTER TABLE WorldModel ADD COLUMN schemaVersion INTEGER NOT NULL DEFAULT 1;
ALTER TABLE WorldModel ADD COLUMN modelVersion  INTEGER NOT NULL DEFAULT 2;
ALTER TABLE WorldModel ADD COLUMN genre         TEXT;
ALTER TABLE WorldModel ADD COLUMN language      TEXT NOT NULL DEFAULT 'zh-CN';
ALTER TABLE WorldModel ADD COLUMN name          TEXT;
ALTER TABLE WorldModel ADD COLUMN summary       TEXT;
ALTER TABLE WorldModel ADD COLUMN tone          TEXT;
ALTER TABLE WorldModel ADD COLUMN background    TEXT;
ALTER TABLE WorldModel ADD COLUMN playerKey     TEXT;
ALTER TABLE WorldModel ADD COLUMN initialLocation TEXT;
ALTER TABLE WorldModel ADD COLUMN timeDef       TEXT;
ALTER TABLE WorldModel ADD COLUMN revision      INTEGER NOT NULL DEFAULT 1;
-- ★ SQLite 限制：ALTER TABLE ADD COLUMN 不接受非恒定默认值，
--   所以 updatedAt 只能先可空，再回填。不能写 DEFAULT CURRENT_TIMESTAMP。
ALTER TABLE WorldModel ADD COLUMN updatedAt     TEXT;

UPDATE WorldModel SET updatedAt = COALESCE(updatedAt, CURRENT_TIMESTAMP);

-- ------------------------------------------------------------
-- 2. 实体定义
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldEntityDef (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId  INTEGER NOT NULL,
  entityKey    TEXT NOT NULL,
  kind         TEXT NOT NULL
               CHECK (kind IN ('LOCATION','ACTOR','ITEM','FIXTURE')),
  name         TEXT NOT NULL,
  aliases      TEXT NOT NULL DEFAULT '[]',
  locationKey  TEXT,
  description  TEXT NOT NULL DEFAULT '',
  privateNote  TEXT,
  profile      TEXT,
  createdAt    TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, entityKey),
  CHECK (kind <> 'LOCATION' OR locationKey IS NULL),
  CHECK (kind NOT IN ('ACTOR','FIXTURE') OR locationKey IS NOT NULL),
  CHECK (kind <> 'ITEM' OR locationKey IS NULL)
);

CREATE INDEX IF NOT EXISTS idx_entity_kind ON WorldEntityDef(worldbookId, kind);
CREATE INDEX IF NOT EXISTS idx_entity_loc  ON WorldEntityDef(worldbookId, locationKey);

-- ------------------------------------------------------------
-- 3. 状态槽定义
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldSlotDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  entityKey     TEXT NOT NULL,
  slotKey       TEXT NOT NULL,
  slotValues    TEXT NOT NULL,
  initialValue  TEXT NOT NULL,
  visibility    TEXT NOT NULL DEFAULT 'VISIBLE'
                CHECK (visibility IN ('VISIBLE','ON_LOOK','HIDDEN')),
  visual        TEXT,

  UNIQUE(worldbookId, entityKey, slotKey)
);

CREATE INDEX IF NOT EXISTS idx_slot_vis ON WorldSlotDef(worldbookId, visibility);

-- ------------------------------------------------------------
-- 4. 路线
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldRouteDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  fromKey       TEXT NOT NULL,
  toKey         TEXT NOT NULL,
  locked        INTEGER NOT NULL DEFAULT 0,
  timeSegments  INTEGER NOT NULL DEFAULT 0,

  UNIQUE(worldbookId, fromKey, toKey),
  CHECK (timeSegments >= 0),
  CHECK (locked IN (0,1))
);

CREATE INDEX IF NOT EXISTS idx_route_from ON WorldRouteDef(worldbookId, fromKey);

-- ------------------------------------------------------------
-- 5. 动作
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldActionDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  actionId      TEXT NOT NULL,
  verb          TEXT NOT NULL
                CHECK (verb IN ('GO','LOOK','SEARCH','READ','TALK',
                                'USE','OPERATE','TAKE','PUT','GIVE','REST','WAIT')),
  targetKey     TEXT,
  objectKey     TEXT,
  label         TEXT NOT NULL,
  preconditions TEXT NOT NULL DEFAULT '[]',
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(worldbookId, actionId),
  CHECK (length(label) > 0)
);

CREATE INDEX IF NOT EXISTS idx_action_verb   ON WorldActionDef(worldbookId, verb);
CREATE INDEX IF NOT EXISTS idx_action_target ON WorldActionDef(worldbookId, targetKey);

-- ------------------------------------------------------------
-- 6. 效果
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldActionEffect (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  actionId      TEXT NOT NULL,
  ordinal       INTEGER NOT NULL,
  effectKind    TEXT NOT NULL
                CHECK (effectKind IN ('SET_SLOT','MOVE_ITEM','REVEAL','UNLOCK',
                                      'CONSUME_RESOURCE','RESTORE_RESOURCE',
                                      'CONSUME_ITEM','ADVANCE_TIME','ADJUST_RELATION',
                                      'MOVE_ACTOR')),
  payload       TEXT NOT NULL DEFAULT '{}',
  whenConditions TEXT NOT NULL DEFAULT '[]',

  UNIQUE(worldbookId, actionId, ordinal)
);

CREATE INDEX IF NOT EXISTS idx_effect_action ON WorldActionEffect(worldbookId, actionId, ordinal);
CREATE INDEX IF NOT EXISTS idx_effect_kind   ON WorldActionEffect(worldbookId, effectKind);

-- ------------------------------------------------------------
-- 7. 材料
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldMaterialDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  materialId    TEXT NOT NULL,
  title         TEXT NOT NULL,
  content       TEXT NOT NULL,
  teaserText    TEXT,
  holderKey     TEXT NOT NULL,
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(worldbookId, materialId)
);

CREATE INDEX IF NOT EXISTS idx_material_holder ON WorldMaterialDef(worldbookId, holderKey);

-- ------------------------------------------------------------
-- 8. 陈述
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldStatementDef (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  statementId   TEXT NOT NULL,
  actorKey      TEXT NOT NULL,
  text          TEXT NOT NULL,
  whenConditions TEXT NOT NULL DEFAULT '[]',
  ordinal       INTEGER NOT NULL DEFAULT 0,

  UNIQUE(worldbookId, statementId)
);

CREATE INDEX IF NOT EXISTS idx_statement_actor ON WorldStatementDef(worldbookId, actorKey);

-- ------------------------------------------------------------
-- 9. 作者秘密
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldSecret (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  secretId      TEXT NOT NULL,
  content       TEXT NOT NULL,
  revealWhen    TEXT NOT NULL DEFAULT '[]',
  audience      TEXT NOT NULL DEFAULT 'AUTHOR'
                CHECK (audience IN ('AUTHOR','NARRATOR_ONLY','NPC_SPECIFIC')),
  npcKey        TEXT,

  UNIQUE(worldbookId, secretId)
);

-- ------------------------------------------------------------
-- 10. 初始物品位置（一物一位由 UNIQUE 保证）
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldInitialItem (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  itemKey       TEXT NOT NULL,
  placeType     TEXT NOT NULL
                CHECK (placeType IN ('HELD_BY','AT','IN','GONE')),
  placeKey      TEXT,

  UNIQUE(worldbookId, itemKey),
  CHECK (placeType = 'GONE' OR placeKey IS NOT NULL)
);

-- ------------------------------------------------------------
-- 11. 条件引用投影（删除实体前查引用点）
-- ------------------------------------------------------------
CREATE TABLE IF NOT EXISTS WorldConditionIndex (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  ownerType     TEXT NOT NULL
                CHECK (ownerType IN ('ACTION_PRE','EFFECT_WHEN','STATEMENT_WHEN','STEP_GOAL','MATERIAL_WHEN')),
  ownerId       TEXT NOT NULL,
  conditionKind TEXT NOT NULL,
  refKey        TEXT,
  ordinal       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_cond_ref  ON WorldConditionIndex(worldbookId, refKey);
CREATE INDEX IF NOT EXISTS idx_cond_own  ON WorldConditionIndex(worldbookId, ownerType, ownerId);

COMMIT;

-- ============================================================
-- 迁移状态记录
-- ============================================================
INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (1, 'A-01 世界定义域建表');
