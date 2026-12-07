-- ============================================================
-- 阶段 A-00 · 前置：迁移版本表
-- 所有迁移脚本都依赖它，必须先执行
-- ============================================================

BEGIN;

CREATE TABLE IF NOT EXISTS SchemaVersion (
  version   INTEGER PRIMARY KEY,
  appliedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  note      TEXT
);

-- 记录当前基线（执行 A-01 之前）
INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (0, '基线：未开始迁移');

COMMIT;

-- ============================================================
-- 已应用的版本查询
-- ============================================================
-- SELECT version, appliedAt, note FROM SchemaVersion ORDER BY version;
