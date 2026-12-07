-- ============================================================
-- 阶段 A-98 · 回滚预案
-- 原则：新增的东西可以整体丢弃，不伤原有数据
--
-- 分级：
--   L1 轻量回滚：只停用，不删（推荐，随时可再前进）
--   L2 完整回滚：删新增表与列（需确认无代码依赖）
--   L3 数据回滚：从备份恢复 LlmCallLog
-- ============================================================


-- ════════════════════════════════════════════════════════════
-- L1 轻量回滚：不删任何东西，只让代码走旧路径
-- ════════════════════════════════════════════════════════════

BEGIN;

-- 把 schemaVersion 置回 0，运行时按老路径处理
UPDATE WorldModel SET schemaVersion = 0;

-- 记一笔回滚
INSERT OR REPLACE INTO SchemaVersion(version, note)
VALUES (-1, 'A-98 轻量回滚：schemaVersion 置 0，新表保留但不使用');

COMMIT;

-- ★ L1 特点：
--   - 新表还在，数据不丢
--   - 代码可随时切回新路径（把 schemaVersion 改回 2）
--   - 适合"发现问题先止血，再排查"


-- ════════════════════════════════════════════════════════════
-- L2 完整回滚：删除本阶段新增的表
-- ★ 只在确认代码已完全回退后执行
-- ════════════════════════════════════════════════════════════

BEGIN;

-- 世界定义域（A-01）
DROP TABLE IF EXISTS WorldConditionIndex;
DROP TABLE IF EXISTS WorldInitialItem;
DROP TABLE IF EXISTS WorldSecret;
DROP TABLE IF EXISTS WorldStatementDef;
DROP TABLE IF EXISTS WorldMaterialDef;
DROP TABLE IF EXISTS WorldActionEffect;
DROP TABLE IF EXISTS WorldActionDef;
DROP TABLE IF EXISTS WorldRouteDef;
DROP TABLE IF EXISTS WorldSlotDef;
DROP TABLE IF EXISTS WorldEntityDef;

-- 审计域（A-02）
DROP TABLE IF EXISTS LlmCallLogRedacted;

-- 索引随表自动消失，无需单独处理

-- 记一笔
INSERT OR REPLACE INTO SchemaVersion(version, note)
VALUES (-2, 'A-98 完整回滚：删除 A-01/A-02 新增表');

COMMIT;

-- ★ 注意：ALTER TABLE ADD COLUMN 加的那些列不会随之删除。
--   它们有默认值，留着无害。若必须删（SQLite 3.35+）：
--
--   ALTER TABLE LlmCallLog DROP COLUMN promptSystem;
--   ALTER TABLE LlmCallLog DROP COLUMN promptUser;
--   ...（逐列，且需 SQLite >= 3.35）
--
--   更稳的做法：不删。多几列空值比重建表安全。


-- ════════════════════════════════════════════════════════════
-- L3 数据回滚：从 A-03 的备份恢复 LlmCallLog
-- ★ 只在 A-03 数据搬移出错时使用
-- ════════════════════════════════════════════════════════════

BEGIN;

DELETE FROM LlmCallLog;

INSERT INTO LlmCallLog
SELECT * FROM LlmCallLog_backup_A03;

COMMIT;

-- 校验
SELECT
  (SELECT COUNT(*) FROM LlmCallLog)            AS restored,
  (SELECT COUNT(*) FROM LlmCallLog_backup_A03) AS expected;
-- 期望：两者相等

-- ★ 前提：LlmCallLog 的列在备份之后没有增加过。
--   若已加列，需要显式写列名：
--   INSERT INTO LlmCallLog(col1,col2,...) SELECT col1,col2,... FROM LlmCallLog_backup_A03;


-- ════════════════════════════════════════════════════════════
-- 回滚决策表
-- ════════════════════════════════════════════════════════════
--
--  现象                              →  用哪级
--  ──────────────────────────────────────────────────────
--  新代码有小问题，想先停     →  L1
--  新表数据迁移有误           →  L1 + 修数据
--  A-03 搬移覆盖错了行        →  L3
--  决定放弃整个阶段 A         →  L2
--  改坏了 schema 想重来       →  L2 + 重新跑 A-01/A-02
--
-- ★ 永远先做 L1。L1 不够再往下走。
