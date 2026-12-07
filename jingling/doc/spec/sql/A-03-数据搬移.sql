-- ============================================================
-- 阶段 A-03 · 数据搬移（★ 危险，必须先人工确认）
-- 目标：把塞进 skill 列的 prompt 搬到 promptUser
-- 风险：UPDATE 会覆盖，误判即丢数据
--
-- ★ 执行顺序不可颠倒：
--    第 1 步：只读盘点（不写）
--    第 2 步：人工核对输出
--    第 3 步：备份
--    第 4 步：执行搬移
--    第 5 步：校验
-- ============================================================


-- ════════════════════════════════════════════════════════════
-- 第 1 步：只读盘点（先跑这一段，看清楚再往下）
-- ════════════════════════════════════════════════════════════

-- ① 总量与污染规模
SELECT
  COUNT(*)                                                   AS total_calls,
  COUNT(*) FILTER (WHERE length(skill) > 200)                AS polluted,
  ROUND(COUNT(*) FILTER (WHERE length(skill) > 200) * 100.0
        / NULLIF(COUNT(*), 0), 1)                            AS polluted_pct,
  MAX(length(skill))                                         AS max_len
FROM LlmCallLog;

-- ② 污染行的样本（人工判断是否都是 messages JSON）
SELECT id, length(skill) AS len, substr(skill, 1, 120) AS head
FROM LlmCallLog
WHERE length(skill) > 200
ORDER BY len DESC
LIMIT 20;

-- ③ 关键判据：污染行是否都含 "role"（说明是 messages 数组）
SELECT
  COUNT(*) FILTER (WHERE skill LIKE '%"role"%')              AS looks_like_messages,
  COUNT(*) FILTER (WHERE skill NOT LIKE '%"role"%')          AS suspicious_other
FROM LlmCallLog
WHERE length(skill) > 200;

-- ★ 若 suspicious_other > 0，停下来：
--   说明有些超长 skill 并不是 prompt，不能一刀切


-- ════════════════════════════════════════════════════════════
-- 第 2 步：备份（必做）
-- ════════════════════════════════════════════════════════════

DROP TABLE IF EXISTS LlmCallLog_backup_A03;
CREATE TABLE LlmCallLog_backup_A03 AS SELECT * FROM LlmCallLog;

SELECT COUNT(*) AS backup_rows FROM LlmCallLog_backup_A03;


-- ════════════════════════════════════════════════════════════
-- 第 3 步：执行搬移
-- ════════════════════════════════════════════════════════════

BEGIN;

-- 3.1 把污染内容搬到 promptUser（仅限看起来像 messages 的）
UPDATE LlmCallLog
SET promptUser = skill,
    promptBytes = length(skill),
    attempt = 1
WHERE length(skill) > 200
  AND skill LIKE '%"role"%'
  AND promptUser IS NULL;

-- 3.2 把 skill 还原为技能名
UPDATE LlmCallLog
SET skill = COALESCE(skillKey, 'unknown')
WHERE length(skill) > 200
  AND skill LIKE '%"role"%';

-- 3.3 其余超长但不像 messages 的，标记待人工处理
UPDATE LlmCallLog
SET redactedFields = '["NEEDS_MANUAL_REVIEW"]'
WHERE length(skill) > 200;

COMMIT;


-- ════════════════════════════════════════════════════════════
-- 第 4 步：校验（必须全部通过）
-- ════════════════════════════════════════════════════════════

-- ① skill 不该再有超长的
SELECT COUNT(*) AS still_long FROM LlmCallLog WHERE length(skill) > 200;
-- 期望：0

-- ② skill 应等于 skillKey（技能名）
SELECT COUNT(*) AS mismatch
FROM LlmCallLog
WHERE skillKey IS NOT NULL AND skill <> skillKey
  AND redactedFields NOT LIKE '%NEEDS_MANUAL_REVIEW%';
-- 期望：0

-- ③ 搬移后 promptUser 应有值
SELECT COUNT(*) AS migrated
FROM LlmCallLog WHERE promptUser IS NOT NULL AND length(promptUser) > 200;
-- 期望：等于第 1 步的 polluted 数

-- ④ 数据不丢：备份与现表行数一致
SELECT
  (SELECT COUNT(*) FROM LlmCallLog)            AS now_rows,
  (SELECT COUNT(*) FROM LlmCallLog_backup_A03) AS bak_rows;
-- 期望：两者相等


-- ════════════════════════════════════════════════════════════
-- 第 5 步：确认无误后清理备份
-- ════════════════════════════════════════════════════════════

-- DROP TABLE LlmCallLog_backup_A03;
