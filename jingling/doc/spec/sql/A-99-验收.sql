-- ============================================================
-- 阶段 A-99 · 验收查询全集
-- 对应规格：spec/01、spec/09 的 §9 验收标准
-- 用法：全部为只读 SELECT，可随时在副本库上跑
-- 判据：每条查询的注释里写了"期望"
-- ============================================================


-- ════════════════════════════════════════════════════════════
-- 一、世界定义域（01）
-- ════════════════════════════════════════════════════════════

-- ① 每个世界都应有 schemaVersion
SELECT worldbookId, schemaVersion
FROM WorldModel
WHERE schemaVersion IS NULL;
-- 期望：0 行


-- ② 物品位置唯一（数据库层强制）
SELECT worldbookId, itemKey, COUNT(*) AS n
FROM WorldInitialItem
GROUP BY worldbookId, itemKey
HAVING COUNT(*) > 1;
-- 期望：0 行


-- ③ 实体 key 唯一
SELECT worldbookId, entityKey, COUNT(*) AS n
FROM WorldEntityDef
GROUP BY worldbookId, entityKey
HAVING COUNT(*) > 1;
-- 期望：0 行


-- ④ 状态槽至少两个取值（应用层已校验，这里复核）
SELECT worldbookId, entityKey, slotKey, slotValues
FROM WorldSlotDef
WHERE json_array_length(slotValues) < 2;
-- 期望：0 行


-- ⑤ 初始值必须在取值集合里
SELECT s.worldbookId, s.entityKey, s.slotKey, s.initialValue, s.slotValues
FROM WorldSlotDef s
WHERE NOT EXISTS (
  SELECT 1 FROM json_each(s.slotValues) WHERE value = s.initialValue
);
-- 期望：0 行


-- ⑥ ACTOR / FIXTURE 必须有 locationKey（CHECK 已拦，这里复核）
SELECT worldbookId, entityKey, kind
FROM WorldEntityDef
WHERE kind IN ('ACTOR','FIXTURE') AND locationKey IS NULL;
-- 期望：0 行


-- ⑦ LOCATION 不能有 locationKey
SELECT worldbookId, entityKey
FROM WorldEntityDef
WHERE kind = 'LOCATION' AND locationKey IS NOT NULL;
-- 期望：0 行


-- ⑧ 悬空引用：条件引用了不存在的实体
SELECT ci.*
FROM WorldConditionIndex ci
WHERE ci.conditionKind IN ('SLOT','HOLDS','ITEM_AT')
  AND ci.refKey NOT IN (
    SELECT entityKey FROM WorldEntityDef
    WHERE worldbookId = ci.worldbookId
  );
-- 期望：空（或仅历史脏数据，需人工判断）


-- ⑨ 动作引用了不存在的目标
SELECT a.worldbookId, a.actionId, a.targetKey
FROM WorldActionDef a
WHERE a.targetKey IS NOT NULL
  AND a.targetKey NOT IN (
    SELECT entityKey FROM WorldEntityDef
    WHERE worldbookId = a.worldbookId
  );
-- 期望：0 行


-- ⑩ 陈述的 actorKey 必须是 ACTOR
SELECT s.worldbookId, s.statementId, s.actorKey
FROM WorldStatementDef s
WHERE NOT EXISTS (
  SELECT 1 FROM WorldEntityDef e
  WHERE e.worldbookId = s.worldbookId
    AND e.entityKey = s.actorKey
    AND e.kind = 'ACTOR'
);
-- 期望：0 行


-- ⑪ 材料挂在不存在的实体上
SELECT m.worldbookId, m.materialId, m.holderKey
FROM WorldMaterialDef m
WHERE NOT EXISTS (
  SELECT 1 FROM WorldEntityDef e
  WHERE e.worldbookId = m.worldbookId AND e.entityKey = m.holderKey
);
-- 期望：0 行


-- ⑫ 路线两端必须是 LOCATION
SELECT r.worldbookId, r.fromKey, r.toKey
FROM WorldRouteDef r
WHERE r.fromKey NOT IN (SELECT entityKey FROM WorldEntityDef
                        WHERE worldbookId=r.worldbookId AND kind='LOCATION')
   OR r.toKey   NOT IN (SELECT entityKey FROM WorldEntityDef
                        WHERE worldbookId=r.worldbookId AND kind='LOCATION');
-- 期望：0 行


-- ════════════════════════════════════════════════════════════
-- 二、审计域（09）
-- ════════════════════════════════════════════════════════════

-- ⑬ skill 列被 prompt 污染的残留（核心验收）
SELECT COUNT(*) AS polluted
FROM LlmCallLog
WHERE length(skill) > 200;
-- 期望：0


-- ⑭ 脱敏副本完整性
SELECT COUNT(*) AS missing_redacted
FROM LlmCallLog c
LEFT JOIN LlmCallLogRedacted r ON r.llmCallId = c.id
WHERE c.response IS NOT NULL
  AND r.llmCallId IS NULL;
-- 期望：0（★ 代码接入脱敏写入之后）
-- 阶段 A 只建表、未接代码，此项允许非 0；接代码后必须为 0


-- ⑮ 失败调用必须有 turnId 才能对账
SELECT COUNT(*) AS orphan_failures
FROM LlmCallLog
WHERE errorType IS NOT NULL
  AND turnId IS NULL
  AND createdAt > datetime('now', '-7 days');
-- 期望：0（新数据必须带 turnId）


-- ⑯ 同一回合的调用链能否拉全
SELECT traceId, COUNT(*) AS calls,
       GROUP_CONCAT(promptRole, ' → ') AS chain
FROM LlmCallLog
WHERE worldbookId = ?
GROUP BY traceId
ORDER BY MAX(id) DESC
LIMIT 10;
-- 期望：能看到 1-4 次调用串成链


-- ⑰ 越界率（防剧透机制是否在生效）
SELECT
  COUNT(*) FILTER (WHERE errorType = 'NARRATION_BOUNDARY') AS boundary_hits,
  COUNT(*)                                                 AS total_calls,
  ROUND(COUNT(*) FILTER (WHERE errorType = 'NARRATION_BOUNDARY') * 100.0
        / NULLIF(COUNT(*), 0), 1)                          AS rate_pct
FROM LlmCallLog
WHERE worldbookId = ?
  AND promptRole = 'NARRATOR'
  AND createdAt > datetime('now', '-7 days');
-- 判据：rate_pct 在 5%–30% 之间算健康
--   < 5%  → 检查可能过松（或模型太保守）
--   > 30% → 提示词需改，不应靠反复重写


-- ⑱ 越界问题类型分布（结构化后的价值）
SELECT
  json_extract(p.value, '$.kind') AS kind,
  COUNT(*) AS n
FROM LlmCallLog c,
     json_each(COALESCE(c.errorDetail, '[]')) p
WHERE c.worldbookId = ?
  AND c.errorType = 'NARRATION_BOUNDARY'
GROUP BY kind
ORDER BY n DESC;
-- 期望：能看到 MATERIAL_LEAK / SLOT_CONTRADICTION 等分类


-- ⑲ 重写次数分布
SELECT attempt, COUNT(*) AS n
FROM LlmCallLog
WHERE worldbookId = ? AND errorType = 'NARRATION_BOUNDARY'
GROUP BY attempt;
-- 判据：attempt=2 占比过高说明提示词有问题


-- ════════════════════════════════════════════════════════════
-- 三、迁移健康度
-- ════════════════════════════════════════════════════════════

-- ⑳ 已应用版本
SELECT version, appliedAt, note
FROM SchemaVersion
ORDER BY version;
-- 期望：0, 1, 2


-- ㉑ 迁移后结构抽查
SELECT
  (SELECT COUNT(*) FROM pragma_table_info('WorldEntityDef'))  AS entity_cols,
  (SELECT COUNT(*) FROM pragma_table_info('WorldSlotDef'))    AS slot_cols,
  (SELECT COUNT(*) FROM pragma_table_info('LlmCallLog'))      AS llm_cols;
-- 期望：entity_cols >= 11, slot_cols >= 7, llm_cols >= 27
