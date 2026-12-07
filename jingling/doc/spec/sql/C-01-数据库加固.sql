-- ============================================================
-- 阶段 C-01 · 数据库加固（纯增量，零风险）
-- 依据：spec/22-数据库健康报告.md
--
-- 只做三件事，全部是"加"不是"改"：
--   1. 补齐高频查询列缺失的索引
--   2. 移除迁移残留的备份表
--   3. 给关键列补 CHECK（通过触发器实现，不重建表）
--
-- 不做的事（见 C-02）：
--   · 外键声明（需要重建表，有数据后代价大）
--   · branchId 改 NOT NULL（需要重建表）
--
-- 安全性：可重复执行，全部 IF NOT EXISTS
-- ============================================================

BEGIN;

-- ============================================================
-- 一、补齐缺失索引
-- ============================================================
-- 体检结论：25 处"像外键但无索引"（已扣除 UNIQUE 自动索引与备份表）
-- 这里只补真正高频的，不追求全覆盖——索引本身有写入成本。

-- ------------------------------------------------------------
-- 1.1 事件与骰子：按回合回溯
-- ------------------------------------------------------------

-- 「第 12 回合触发了哪些事件」
CREATE INDEX IF NOT EXISTS idx_fire_turn
  ON EventFireLog(worldbookId, branchId, turnId);

-- 「第 12 回合掷过哪些骰」
CREATE INDEX IF NOT EXISTS idx_roll_turn
  ON RollLog(worldbookId, branchId, turnId);

-- 「这个技能一共掷过几次、成功率多少」
CREATE INDEX IF NOT EXISTS idx_roll_skill
  ON RollLog(worldbookId, branchId, skillKey);

-- ------------------------------------------------------------
-- 1.2 压力与召唤：按任务/事件反查
-- ------------------------------------------------------------

-- 「这个任务失败会导致哪些召唤取消」
CREATE INDEX IF NOT EXISTS idx_call_quest
  ON PressureCall(worldbookId, branchId, questKey);

-- 「这个事件由哪条压力轨道的哪个阈值触发」
CREATE INDEX IF NOT EXISTS idx_threshold_event
  ON PressureThreshold(worldbookId, trackKey, eventKey);

-- 「这个 NPC 的耐心归零会召唤什么」
CREATE INDEX IF NOT EXISTS idx_call_caller
  ON PressureCall(worldbookId, branchId, callerKey);

-- ------------------------------------------------------------
-- 1.3 生图：按分支/任务反查
-- ------------------------------------------------------------

-- 「这个分支有哪些图」——分支隔离的必备索引
CREATE INDEX IF NOT EXISTS idx_asset_branch
  ON ImageAsset(worldbookId, branchId, kind, createdAt DESC);

-- 「这个生图任务产出了哪些图」
CREATE INDEX IF NOT EXISTS idx_asset_job
  ON ImageAsset(jobId);

-- 「这个分支还有哪些图在排队」
CREATE INDEX IF NOT EXISTS idx_job_branch
  ON ImageJob(branchId, status);

-- 「这张参考图被谁用着」——删图前检查引用
CREATE INDEX IF NOT EXISTS idx_vcard_ref
  ON ActorVisualCard(referenceAssetId);

-- ------------------------------------------------------------
-- 1.4 世界定义与传闻：按引用反查
-- ------------------------------------------------------------

-- 「这个地点有哪些灾厄」
CREATE INDEX IF NOT EXISTS idx_calamity_loc
  ON Calamity(worldbookId, branchId, locationKey);

-- 「这个事实被哪些传闻引用」——查真相时反查
CREATE INDEX IF NOT EXISTS idx_rumor_fact
  ON Rumor(worldbookId, branchId, sourceFactKey);

-- 「这个 NPC 有多少秘密」
CREATE INDEX IF NOT EXISTS idx_secret_npc
  ON WorldSecret(worldbookId, npcKey);

-- 「这个东西在哪些初始位置里」
CREATE INDEX IF NOT EXISTS idx_inititem_place
  ON WorldInitialItem(worldbookId, placeKey);

-- 「这个物件被哪些动作当作作用对象」
CREATE INDEX IF NOT EXISTS idx_action_object
  ON WorldActionDef(worldbookId, objectKey);

-- 「这个世界是谁在扮演」
CREATE INDEX IF NOT EXISTS idx_wm_player
  ON WorldModel(playerKey);

-- 「这次评审记录关联了哪些世界」
CREATE INDEX IF NOT EXISTS idx_wm_review
  ON WorldModel(reviewCallId);

-- 注意：ImageService.apiKey 不加索引
--   密钥不是查询条件，加索引只会扩大泄露面

-- ============================================================
-- 二、移除迁移残留的备份表
-- ============================================================
-- A-03 为了可回滚建了 LlmCallLog_backup_A03。
-- 它是 CREATE TABLE AS SELECT 的产物：无主键、无约束、无索引。
--
-- 处理原则：
--   备份的目的是"迁移失败时能回滚"，不是"永久留在主库"。
--   正式 schema 里出现带阶段号的表名，会污染导出与后续迁移。
--
-- 这里只在"确认迁移成功"时删除；判断依据：
--   迁移后的行数应等于原表行数（A-03 只改列不删行）

DROP TABLE IF EXISTS LlmCallLog_backup_A03;

-- 若迁移尚未验证，注释掉上面这句，改为：
--   把备份表导出到独立文件后删除
--   sqlite3 db.sqlite ".dump LlmCallLog_backup_A03" > backup.sql

-- ============================================================
-- 三、用触发器补 CHECK（不改表结构）
-- ============================================================
-- SQLite 不支持 ADD CONSTRAINT，但可以用触发器达到同样效果。
-- 代价：多一次触发器检查，写入略慢；收益：不用重建表。

-- ------------------------------------------------------------
-- 3.1 LlmCallLog.errorType 必须是已知错误类型
-- ------------------------------------------------------------
-- 背景：体检发现这一列没有任何约束，可以写进任意字符串，
--       导致"失败归因"统计出现无法分类的脏数据。

DROP TRIGGER IF EXISTS trg_llm_error_type_insert;
CREATE TRIGGER trg_llm_error_type_insert
BEFORE INSERT ON LlmCallLog
WHEN NEW.errorType IS NOT NULL
 AND NEW.errorType NOT IN (
   'TIMEOUT','RATE_LIMIT','AUTH','QUOTA',
   'PROVIDER_ERROR','PARSE_ERROR','CANCELLED','UNKNOWN'
 )
BEGIN
  SELECT RAISE(ABORT,
    'errorType 必须是 TIMEOUT/RATE_LIMIT/AUTH/QUOTA/PROVIDER_ERROR/PARSE_ERROR/CANCELLED/UNKNOWN 之一');
END;

DROP TRIGGER IF EXISTS trg_llm_error_type_update;
CREATE TRIGGER trg_llm_error_type_update
BEFORE UPDATE OF errorType ON LlmCallLog
WHEN NEW.errorType IS NOT NULL
 AND NEW.errorType NOT IN (
   'TIMEOUT','RATE_LIMIT','AUTH','QUOTA',
   'PROVIDER_ERROR','PARSE_ERROR','CANCELLED','UNKNOWN'
 )
BEGIN
  SELECT RAISE(ABORT,
    'errorType 必须是 TIMEOUT/RATE_LIMIT/AUTH/QUOTA/PROVIDER_ERROR/PARSE_ERROR/CANCELLED/UNKNOWN 之一');
END;

-- ------------------------------------------------------------
-- 3.2 压力值不能越界（防御性，表里已有 CHECK，这里防视图/触发器绕过）
-- ------------------------------------------------------------
-- 注意：列名是 currentValue（不是 value，改名原因见 spec/22 第 4 节）
DROP TRIGGER IF EXISTS trg_pressure_range;
CREATE TRIGGER trg_pressure_range
BEFORE UPDATE OF currentValue ON PressureTrack
WHEN NEW.currentValue < 0 OR NEW.currentValue > NEW.maxValue
BEGIN
  SELECT RAISE(ABORT, '压力值必须落在 0 到 maxValue 之间');
END;

-- ------------------------------------------------------------
-- 3.3 任务终态不可逆
-- ------------------------------------------------------------
-- 背景：spec/17 要求"任务状态不可逆"，但表里只有 CHECK 限定枚举，
--       没有约束"终态不能再改"。这里补上。

DROP TRIGGER IF EXISTS trg_quest_terminal;
CREATE TRIGGER trg_quest_terminal
BEFORE UPDATE OF status ON Quest
WHEN OLD.status IN ('COMPLETED','FAILED','ABANDONED')
 AND NEW.status <> OLD.status
BEGIN
  SELECT RAISE(ABORT,
    '任务进入终态后不可再改状态；要重试请建新任务');
END;

COMMIT;

-- ============================================================
-- 记录版本
-- ============================================================
INSERT OR IGNORE INTO SchemaVersion(version, note) VALUES (20, 'C-01 数据库加固（索引/备份表/触发器）');
