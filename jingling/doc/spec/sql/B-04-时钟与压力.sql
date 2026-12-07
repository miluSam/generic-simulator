-- ============================================================
-- 阶段 B-04 · 世界时钟与压力（模块 20 + 21）
-- 对应规格：spec/20-世界时钟与压力机制.md、spec/21-压力模式与玩家权限.md
-- 参考：《为了吾王 2》的混沌计量与时间轴
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、世界时钟（模块 20）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS WorldClock (
  worldbookId    INTEGER NOT NULL,
  branchId       INTEGER NOT NULL,

  turn           INTEGER NOT NULL DEFAULT 0,
  day            INTEGER NOT NULL DEFAULT 1,
  phaseIndex     INTEGER NOT NULL DEFAULT 0,
  turnsInPhase   INTEGER NOT NULL DEFAULT 0,

  phasesJson     TEXT NOT NULL DEFAULT '["黎明","白天","黄昏","夜晚"]',
  turnsPerPhase  INTEGER NOT NULL DEFAULT 3,
  turnsPerDay    INTEGER NOT NULL DEFAULT 12,

  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, branchId),
  CHECK (turn >= 0),
  CHECK (day >= 1),
  CHECK (phaseIndex >= 0),
  CHECK (turnsInPhase >= 0),
  CHECK (turnsPerPhase > 0),
  CHECK (turnsPerDay > 0)
);

-- ════════════════════════════════════════════════════════════
-- 二、压力轨道
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PressureTrack (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,

  trackKey      TEXT NOT NULL,
  trackScope    TEXT NOT NULL DEFAULT 'WORLD'
                CHECK (trackScope IN ('WORLD','REGION','NPC','QUEST')),

  currentValue  INTEGER NOT NULL DEFAULT 0,
  maxValue      INTEGER NOT NULL DEFAULT 10,
  visible       INTEGER NOT NULL DEFAULT 1,

  ratePerTurn   INTEGER NOT NULL DEFAULT 0,
  ratePerPhase  INTEGER NOT NULL DEFAULT 0,

  updatedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, trackKey),
  CHECK (currentValue >= 0),
  CHECK (maxValue > 0),
  CHECK (currentValue <= maxValue),
  CHECK (visible IN (0,1)),
  CHECK (ratePerTurn >= 0),
  CHECK (ratePerPhase >= 0)
);
CREATE INDEX IF NOT EXISTS idx_pressure ON PressureTrack(worldbookId, branchId, trackScope);

-- ════════════════════════════════════════════════════════════
-- 三、阈值后果
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PressureThreshold (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  trackKey      TEXT NOT NULL,
  atValue       INTEGER NOT NULL,

  eventKey      TEXT,
  message       TEXT,
  oneShot       INTEGER NOT NULL DEFAULT 1,

  UNIQUE(worldbookId, trackKey, atValue),
  CHECK (atValue > 0),
  CHECK (oneShot IN (0,1)),
  -- ★ 至少要有一种后果
  CHECK (eventKey IS NOT NULL OR message IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_threshold ON PressureThreshold(worldbookId, trackKey, atValue);

-- ════════════════════════════════════════════════════════════
-- 四、压制方式
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PressureRelief (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  trackKey      TEXT NOT NULL,
  triggerKind   TEXT NOT NULL
                CHECK (triggerKind IN ('QUEST','EVENT','ACTION','DISCOVERY')),
  triggerKey    TEXT NOT NULL,
  delta         INTEGER NOT NULL,
  message       TEXT,

  UNIQUE(worldbookId, trackKey, triggerKind, triggerKey),
  -- ★ 压制必须是负数
  CHECK (delta < 0)
);

-- ════════════════════════════════════════════════════════════
-- 五、时间轴预告（★ 模块 20 的核心）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS TimelineForecast (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,

  dueTurn       INTEGER NOT NULL,
  kind          TEXT NOT NULL
                CHECK (kind IN ('PRESSURE','EVENT','CALAMITY','DEADLINE')),

  refKey        TEXT NOT NULL,
  title         TEXT NOT NULL,
  hint          TEXT,

  status        TEXT NOT NULL DEFAULT 'PENDING'
                CHECK (status IN ('PENDING','RESOLVED','AVOIDED','MISSED')),
  resolvedRevision INTEGER,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, dueTurn, kind, refKey),
  CHECK (dueTurn >= 0),
  CHECK (length(title) > 0)
);
CREATE INDEX IF NOT EXISTS idx_forecast_due ON TimelineForecast(worldbookId, branchId, dueTurn, status);

-- ════════════════════════════════════════════════════════════
-- 六、灾厄
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS Calamity (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  calamityKey   TEXT NOT NULL,
  locationKey   TEXT NOT NULL,
  title         TEXT NOT NULL,

  spawnTurn     INTEGER NOT NULL,
  expiryTurns   INTEGER NOT NULL DEFAULT 8,
  difficulty    INTEGER NOT NULL DEFAULT 1,
  status        TEXT NOT NULL DEFAULT 'ACTIVE'
                CHECK (status IN ('ACTIVE','CLEARED','EXPIRED')),

  onExpireEvent TEXT,
  onClearEvent  TEXT,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, calamityKey),
  CHECK (expiryTurns > 0),
  CHECK (difficulty >= 1)
);
CREATE INDEX IF NOT EXISTS idx_calamity ON Calamity(worldbookId, branchId, status);

-- ════════════════════════════════════════════════════════════
-- 七、玩家模式（模块 21）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PlayerMode (
  worldbookId    INTEGER NOT NULL,
  branchId       INTEGER NOT NULL,
  mode           TEXT NOT NULL DEFAULT 'BALANCED'
                 CHECK (mode IN ('IMMERSIVE','BALANCED','SANDBOX')),

  pressureAffectsNarrative INTEGER NOT NULL DEFAULT 1,
  pressureCanEndGame       INTEGER NOT NULL DEFAULT 0,
  allowDirectEdit          INTEGER NOT NULL DEFAULT 0,
  showMechanics            INTEGER NOT NULL DEFAULT 0,
  allowTimeTravel          INTEGER NOT NULL DEFAULT 0,

  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, branchId),
  CHECK (pressureAffectsNarrative IN (0,1)),
  CHECK (pressureCanEndGame IN (0,1)),
  CHECK (allowDirectEdit IN (0,1)),
  CHECK (showMechanics IN (0,1)),
  CHECK (allowTimeTravel IN (0,1)),
  -- ★ IMMERSIVE 才能开启结束游戏
  CHECK (pressureCanEndGame = 0 OR mode = 'IMMERSIVE')
);

-- ════════════════════════════════════════════════════════════
-- 八、局势召唤（模块 21：具名化）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PressureCall (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,

  trackKey      TEXT NOT NULL,
  atValue       INTEGER NOT NULL,

  callerKind    TEXT NOT NULL
                CHECK (callerKind IN ('NPC','CROWD','LETTER','RUMOR','OMEN','SELF')),
  callerKey     TEXT,
  callerText    TEXT NOT NULL,
  questKey      TEXT,
  askText       TEXT NOT NULL,
  dueInTurns    INTEGER,

  onDeclineJson TEXT NOT NULL DEFAULT '{}',
  onExpireJson  TEXT NOT NULL DEFAULT '{}',

  status        TEXT NOT NULL DEFAULT 'PENDING'
                CHECK (status IN ('PENDING','ACCEPTED','DECLINED','EXPIRED','RESOLVED')),

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, trackKey, atValue),
  -- ★ 具名：必须有叫法
  CHECK (length(callerText) > 0),
  CHECK (length(askText) > 0),
  CHECK (callerKind <> 'NPC' OR callerKey IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_call_status ON PressureCall(worldbookId, branchId, status);

-- ════════════════════════════════════════════════════════════
-- 九、坏结局（模块 21）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS BadEnding (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  trackKey      TEXT NOT NULL,
  atValue       INTEGER NOT NULL,
  title         TEXT NOT NULL,
  prose         TEXT NOT NULL,
  rewindTo      TEXT,
  keepOnRewind  TEXT NOT NULL DEFAULT '[]',

  UNIQUE(worldbookId, trackKey, atValue),
  CHECK (atValue > 0)
);

-- ════════════════════════════════════════════════════════════
-- 十、风险溢价（模块 21）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS RiskReward (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  trackKey      TEXT NOT NULL,
  minValue      INTEGER NOT NULL,
  maxValue      INTEGER NOT NULL,

  rewardKind    TEXT NOT NULL
                CHECK (rewardKind IN ('MATERIAL','STATEMENT','LOCATION','RELATION','KNOWLEDGE')),
  rewardKey     TEXT NOT NULL,
  description   TEXT NOT NULL,
  weight        INTEGER NOT NULL DEFAULT 100,

  UNIQUE(worldbookId, trackKey, minValue, rewardKind, rewardKey),
  CHECK (minValue >= 0),
  CHECK (minValue <= maxValue),
  CHECK (weight > 0)
);
CREATE INDEX IF NOT EXISTS idx_reward_tier ON RiskReward(worldbookId, trackKey, minValue, maxValue);

-- ════════════════════════════════════════════════════════════
-- 十一、上帝模式修改审计（模块 21）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS SandboxEdit (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  revision      INTEGER NOT NULL,

  editKind      TEXT NOT NULL
                CHECK (editKind IN ('SLOT','ITEM','PRESSURE','EVENT','TIME','ACTOR','QUEST')),
  target        TEXT NOT NULL,
  beforeValue   TEXT,
  afterValue    TEXT,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_sandbox ON SandboxEdit(worldbookId, branchId, id DESC);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (13, 'B-04 时钟与压力');
