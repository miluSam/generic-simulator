-- ============================================================
-- 阶段 B-03 · 世界局势（模块 15）
-- 对应规格：spec/15-世界局势.md
-- 核心：补齐 Worldbook.factions 这个从未被读取的死字段
-- ============================================================

BEGIN;

-- ════════════════════════════════════════════════════════════
-- 一、世界级变量
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS WorldSituation (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  situationKey TEXT NOT NULL,          -- 不用 key（避免歧义）
  valueText   TEXT NOT NULL DEFAULT '',
  valueType   TEXT NOT NULL DEFAULT 'TEXT'
              CHECK (valueType IN ('TEXT','INT','BOOL')),
  intValue    INTEGER,
  updatedAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, branchId, situationKey),
  -- ★ INT/BOOL 必须有 intValue
  CHECK (valueType = 'TEXT' OR intValue IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_situation ON WorldSituation(worldbookId, branchId, situationKey);

-- ════════════════════════════════════════════════════════════
-- 二、势力（替代 Worldbook.factions 的字符串数组）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS Faction (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  factionKey    TEXT NOT NULL,
  name          TEXT NOT NULL,
  description   TEXT,

  stance        TEXT NOT NULL DEFAULT 'NEUTRAL'
                CHECK (stance IN ('HOSTILE','UNFRIENDLY','NEUTRAL','FRIENDLY','ALLIED')),
  influence     INTEGER NOT NULL DEFAULT 50,
  wealth        INTEGER NOT NULL DEFAULT 50,

  updatedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, factionKey),
  CHECK (influence BETWEEN 0 AND 100),
  CHECK (wealth BETWEEN 0 AND 100),
  CHECK (length(name) > 0)
);
CREATE INDEX IF NOT EXISTS idx_faction ON Faction(worldbookId, branchId, factionKey);

CREATE TABLE IF NOT EXISTS FactionMember (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  factionKey  TEXT NOT NULL,
  actorKey    TEXT NOT NULL,
  rank        TEXT,

  PRIMARY KEY (worldbookId, branchId, factionKey, actorKey)
);
CREATE INDEX IF NOT EXISTS idx_fmember_actor ON FactionMember(worldbookId, branchId, actorKey);

-- ════════════════════════════════════════════════════════════
-- 三、玩家声望（三层：全局 / 势力 / 地区）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS PlayerReputation (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  scopeType   TEXT NOT NULL DEFAULT 'GLOBAL'
              CHECK (scopeType IN ('GLOBAL','FACTION','LOCATION')),
  scope       TEXT NOT NULL,           -- 'GLOBAL' / factionKey / locationKey
  currentValue INTEGER NOT NULL DEFAULT 0,

  PRIMARY KEY (worldbookId, branchId, scopeType, scope),
  CHECK (currentValue BETWEEN -100 AND 100),
  -- ★ GLOBAL 的 scope 必须是字面量 'GLOBAL'
  CHECK (scopeType <> 'GLOBAL' OR scope = 'GLOBAL')
);
CREATE INDEX IF NOT EXISTS idx_reputation ON PlayerReputation(worldbookId, branchId, scopeType);

-- ════════════════════════════════════════════════════════════
-- 四、传闻（会失真）
-- ════════════════════════════════════════════════════════════

CREATE TABLE IF NOT EXISTS Rumor (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  rumorKey      TEXT NOT NULL,
  content       TEXT NOT NULL,
  sourceFactKey TEXT,                  -- NULL = 纯谣言
  distortion    INTEGER NOT NULL DEFAULT 0,
  isTrue        INTEGER NOT NULL DEFAULT 0,
  createdRevision INTEGER NOT NULL,
  spreadCount   INTEGER NOT NULL DEFAULT 0,

  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, rumorKey),
  CHECK (distortion BETWEEN 0 AND 5),
  CHECK (isTrue IN (0,1)),
  CHECK (spreadCount >= 0),
  CHECK (length(content) > 0)
);
CREATE INDEX IF NOT EXISTS idx_rumor ON Rumor(worldbookId, branchId, createdRevision DESC);

CREATE TABLE IF NOT EXISTS RumorHearing (
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  rumorKey      TEXT NOT NULL,
  actorKey      TEXT NOT NULL,
  heardRevision INTEGER NOT NULL,
  believed      INTEGER NOT NULL DEFAULT 1,

  PRIMARY KEY (worldbookId, branchId, rumorKey, actorKey),
  CHECK (believed IN (0,1))
);
CREATE INDEX IF NOT EXISTS idx_hearing_actor ON RumorHearing(worldbookId, branchId, actorKey);

-- ════════════════════════════════════════════════════════════
-- 五、传闻变体（避免做 NLP 失真）
-- ════════════════════════════════════════════════════════════
-- 作者直接写 3-5 个版本，按 distortion 选。比自动 NLP 可靠得多。

CREATE TABLE IF NOT EXISTS RumorVariant (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  rumorKey    TEXT NOT NULL,
  distortion  INTEGER NOT NULL,
  content     TEXT NOT NULL,

  UNIQUE(worldbookId, rumorKey, distortion),
  CHECK (distortion BETWEEN 0 AND 5)
);
CREATE INDEX IF NOT EXISTS idx_rumorvar ON RumorVariant(worldbookId, rumorKey, distortion);

COMMIT;

INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (12, 'B-03 世界局势');
