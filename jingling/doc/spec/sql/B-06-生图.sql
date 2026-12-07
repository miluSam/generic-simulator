-- ============================================================
-- 阶段 B-06 · 生图接入（模块 19）
-- 对应规格：spec/19-生图接入与负面提示词.md
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、角色视觉卡（视觉一致性的基础）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS ActorVisualCard (
  worldbookId      INTEGER NOT NULL,
  actorKey         TEXT NOT NULL,
  appearancePrompt TEXT NOT NULL,
  clothingPrompt   TEXT,
  raceTags         TEXT NOT NULL DEFAULT '[]',
  negativePrompt   TEXT,
  stylePreset      TEXT,
  referenceAssetId INTEGER,

  -- ★ 种子按变体固定，不按回合（否则同角色每张图都不同）
  seedBase         INTEGER,
  loraName         TEXT,
  loraWeight       REAL NOT NULL DEFAULT 1.0,

  updatedAt        TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, actorKey),
  CHECK (length(appearancePrompt) > 0),
  CHECK (loraWeight BETWEEN 0.0 AND 2.0)
);

-- ════════════════════════════════════════════════════════════
-- 二、场景视觉卡
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS SceneVisualCard (
  worldbookId    INTEGER NOT NULL,
  locationKey    TEXT NOT NULL,
  settingPrompt  TEXT NOT NULL,
  timeVariants   TEXT NOT NULL DEFAULT '{}',
  atmosphere     TEXT,
  stylePreset    TEXT,
  seedBase       INTEGER,

  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, locationKey),
  CHECK (length(settingPrompt) > 0)
);

-- ════════════════════════════════════════════════════════════
-- 三、状态槽的视觉化（给生图用）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS SlotVisual (
  worldbookId  INTEGER NOT NULL,
  entityKey    TEXT NOT NULL,
  slotKey      TEXT NOT NULL,
  slotValue    TEXT NOT NULL,      -- 不用 value（避免歧义）
  visualPhrase TEXT NOT NULL,

  PRIMARY KEY (worldbookId, entityKey, slotKey, slotValue),
  CHECK (length(visualPhrase) > 0)
);

-- ════════════════════════════════════════════════════════════
-- 四、服务配置
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS ImageService (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER,                -- NULL = 全局
  purpose       TEXT NOT NULL DEFAULT 'PORTRAIT'
                CHECK (purpose IN ('PORTRAIT','SCENE','EMOTION')),
  service       TEXT NOT NULL
                CHECK (service IN ('OPENAI','NOVELAI','COMFYUI')),

  endpoint      TEXT NOT NULL,
  apiKey        TEXT,
  model         TEXT,

  width         INTEGER NOT NULL DEFAULT 832,
  height        INTEGER NOT NULL DEFAULT 1216,
  steps         INTEGER,
  cfg           REAL,
  sampler       TEXT,
  extraParams   TEXT NOT NULL DEFAULT '{}',

  enabled       INTEGER NOT NULL DEFAULT 1,
  lastCheckedAt TEXT,
  lastError     TEXT,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  CHECK (enabled IN (0,1)),
  CHECK (width > 0 AND height > 0),
  CHECK (width % 8 = 0 AND height % 8 = 0),   -- 多数模型要求 8 的倍数
  CHECK (length(endpoint) > 0)
);
CREATE INDEX IF NOT EXISTS idx_svc_purpose ON ImageService(worldbookId, purpose, enabled);

-- ════════════════════════════════════════════════════════════
-- 五、负面提示词预设（四层）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS NegativePreset (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER,                -- NULL = 内置
  presetKey     TEXT NOT NULL,
  layer         TEXT NOT NULL
                CHECK (layer IN ('TECHNICAL','ANATOMY','STYLE','CONTENT')),
  text          TEXT NOT NULL,
  service       TEXT,                   -- NULL = 通用
  enabled       INTEGER NOT NULL DEFAULT 1,
  weight        REAL NOT NULL DEFAULT 1.0,

  UNIQUE(worldbookId, presetKey, service),
  CHECK (enabled IN (0,1)),
  CHECK (length(text) > 0)
);
CREATE INDEX IF NOT EXISTS idx_neg_layer ON NegativePreset(worldbookId, layer, enabled);

-- ════════════════════════════════════════════════════════════
-- 六、任务队列
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS ImageJob (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER,
  purpose       TEXT NOT NULL,
  subjectKey    TEXT,

  -- ★ 冻结输入：重试时不变
  prompt        TEXT NOT NULL,
  negativePrompt TEXT,
  paramsJson    TEXT NOT NULL DEFAULT '{}',
  seed          INTEGER,

  status        TEXT NOT NULL DEFAULT 'QUEUED'
                CHECK (status IN ('QUEUED','RUNNING','UNKNOWN','DONE','FAILED','CANCELLED')),
  attempt       INTEGER NOT NULL DEFAULT 0,
  externalId    TEXT,
  errorKind     TEXT,
  errorMessage  TEXT,

  sourceTurnId  INTEGER,
  sourceRevision INTEGER,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  startedAt     TEXT,
  finishedAt    TEXT,

  CHECK (attempt >= 0),
  CHECK (length(prompt) > 0)
);
CREATE INDEX IF NOT EXISTS idx_job_status ON ImageJob(status, createdAt);
CREATE INDEX IF NOT EXISTS idx_job_subject ON ImageJob(worldbookId, subjectKey, purpose, id DESC);

-- ════════════════════════════════════════════════════════════
-- 七、产物
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS ImageAsset (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER,
  kind          TEXT NOT NULL
                CHECK (kind IN ('PORTRAIT','SCENE','EMOTION')),
  subjectKey    TEXT,
  purpose       TEXT,

  contentHash   TEXT NOT NULL,
  localPath     TEXT NOT NULL,
  width         INTEGER,
  height        INTEGER,

  prompt        TEXT,
  negativePrompt TEXT,
  seed          INTEGER,
  service       TEXT,
  model         TEXT,
  paramsJson    TEXT,

  jobId         INTEGER,
  attempt       INTEGER NOT NULL DEFAULT 1,

  sourceTurnId  INTEGER,
  supersededBy  INTEGER,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  CHECK (length(localPath) > 0),
  CHECK (length(contentHash) > 0)
);
CREATE INDEX IF NOT EXISTS idx_asset_subject ON ImageAsset(worldbookId, subjectKey, kind, createdAt DESC);
CREATE INDEX IF NOT EXISTS idx_asset_hash ON ImageAsset(contentHash);
CREATE INDEX IF NOT EXISTS idx_asset_current ON ImageAsset(worldbookId, subjectKey, kind, supersededBy);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (15, 'B-06 生图');
