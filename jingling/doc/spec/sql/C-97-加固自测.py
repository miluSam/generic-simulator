"""
C-01 数据库加固自测
验证：索引建成 / 备份表移除 / 三个触发器生效
"""
import sqlite3, os, io

SQL = os.path.dirname(os.path.abspath(__file__))
DB = os.path.join(SQL, "_test_c.db")
if os.path.exists(DB):
    os.remove(DB)

con = sqlite3.connect(DB)
cur = con.cursor()
fails = []

def sec(t):
    print("\n" + "=" * 64 + "\n" + t)

def ok(name, cond, detail=""):
    if cond:
        print(f"  [OK]   {name}")
    else:
        fails.append(name)
        print(f"  [FAIL] {name}" + (f" —— {detail}" if detail else ""))

# A-01 依赖的最小表（与真实 schema 对齐）
# ★ 不能包含 A-01 会 ALTER 添加的列，否则报 duplicate column
#   （这是体检脚本踩过的同一个坑，第三次了）
cur.executescript("""
CREATE TABLE IF NOT EXISTS WorldModel (
  worldbookId INTEGER PRIMARY KEY, definition TEXT NOT NULL,
  reviewCallId INTEGER,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER, branchId INTEGER,
  skillKey TEXT, skillVersion INTEGER,
  generatedFromMetaSkillKey TEXT, generatedFromMetaSkillVersion INTEGER,
  skill TEXT NOT NULL, modelName TEXT NOT NULL, providerName TEXT,
  response TEXT, cost REAL, latencyMs INTEGER,
  errorType TEXT, errorMessage TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
""")
con.commit()

order = ["A-00-前置.sql","A-01-世界定义.sql","A-02-审计拆列.sql","A-03-数据搬移.sql",
         "B-01-骰子与地点.sql","B-02-事件与随机.sql","B-03-世界局势.sql",
         "B-04-时钟与压力.sql","B-05-任务链.sql","B-06-生图.sql","C-01-数据库加固.sql"]
applied = []
for f in order:
    p = os.path.join(SQL, f)
    if not os.path.exists(p):
        continue
    try:
        cur.executescript(io.open(p, encoding="utf-8").read())
        con.commit()
        applied.append(f)
    except Exception as e:
        con.rollback()
        print(f"[FAIL] {f}: {e}")
        fails.append(f)

sec("一、迁移应用")
print(f"  {len(applied)}/{len(order)} 个脚本成功")
ok("C-01 应用成功", "C-01-数据库加固.sql" in applied)

sec("二、索引补齐")

EXPECT_IDX = [
    "idx_fire_turn","idx_roll_turn","idx_roll_skill",
    "idx_call_quest","idx_threshold_event","idx_call_caller",
    "idx_asset_branch","idx_asset_job","idx_job_branch","idx_vcard_ref",
    "idx_calamity_loc","idx_rumor_fact","idx_secret_npc",
    "idx_inititem_place","idx_action_object","idx_wm_player","idx_wm_review",
]
existing = {r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='index'").fetchall()}
missing = [n for n in EXPECT_IDX if n not in existing]
ok(f"应建 {len(EXPECT_IDX)} 个索引", len(missing) == 0, f"缺 {missing}")

# 验证索引真的被查询计划使用（不是只建了个空壳）
plan = cur.execute(
    "EXPLAIN QUERY PLAN SELECT * FROM EventFireLog WHERE worldbookId=1 AND branchId=1 AND turnId=5"
).fetchall()
plan_text = " ".join(str(p) for p in plan)
ok("idx_fire_turn 被查询计划采用", "idx_fire_turn" in plan_text, plan_text)

plan2 = cur.execute(
    "EXPLAIN QUERY PLAN SELECT * FROM RollLog WHERE worldbookId=1 AND branchId=1 AND turnId=5"
).fetchall()
ok("idx_roll_turn 被采用", "idx_roll_turn" in " ".join(str(p) for p in plan2))

sec("三、备份表移除")
tables = {r[0] for r in cur.execute("SELECT name FROM sqlite_master WHERE type='table'")}
ok("LlmCallLog_backup_A03 已删除", "LlmCallLog_backup_A03" not in tables)
ok("LlmCallLog 本体仍在", "LlmCallLog" in tables)
ok("LlmCallLogRedacted 仍在", "LlmCallLogRedacted" in tables)

sec("四、触发器：errorType 枚举")

# 合法值
try:
    cur.execute("""INSERT INTO LlmCallLog(worldbookId,skill,modelName,errorType)
                   VALUES(1,'narrator','gpt-4','TIMEOUT')""")
    con.commit()
    ok("合法 errorType 可插入", True)
except Exception as e:
    con.rollback()
    ok("合法 errorType 可插入", False, str(e))

# 非法值
try:
    cur.execute("""INSERT INTO LlmCallLog(worldbookId,skill,modelName,errorType)
                   VALUES(1,'narrator','gpt-4','SOMETHING_WEIRD')""")
    con.commit()
    ok("非法 errorType 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("非法 errorType 被拒", "errorType 必须是" in str(e), str(e))

# NULL 允许
try:
    cur.execute("""INSERT INTO LlmCallLog(worldbookId,skill,modelName,errorType)
                   VALUES(1,'narrator','gpt-4',NULL)""")
    con.commit()
    ok("NULL errorType 允许（成功调用无错误）", True)
except Exception as e:
    con.rollback()
    ok("NULL errorType 允许", False, str(e))

# UPDATE 也拦
try:
    cur.execute("UPDATE LlmCallLog SET errorType='BAD' WHERE id=1")
    con.commit()
    ok("UPDATE 非法值被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("UPDATE 非法值被拒", "errorType 必须是" in str(e), str(e))

sec("五、触发器：压力越界")

cur.execute("""INSERT INTO PressureTrack(worldbookId,branchId,trackKey,currentValue,maxValue)
               VALUES(9,9,'chaos',5,10)""")
con.commit()

# 合法更新
try:
    cur.execute("UPDATE PressureTrack SET currentValue=8 WHERE trackKey='chaos' AND worldbookId=9")
    con.commit()
    ok("合法压力更新通过", True)
except Exception as e:
    con.rollback()
    ok("合法压力更新通过", False, str(e))

# 越界：表 CHECK 与触发器都会拦，任一拦住即算通过
try:
    cur.execute("UPDATE PressureTrack SET currentValue=15 WHERE trackKey='chaos' AND worldbookId=9")
    con.commit()
    ok("超出 maxValue 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    msg = str(e)
    ok("超出 maxValue 被拒", ("压力值必须" in msg) or ("CHECK constraint" in msg), msg)

# 负数
try:
    cur.execute("UPDATE PressureTrack SET currentValue=-1 WHERE trackKey='chaos' AND worldbookId=9")
    con.commit()
    ok("负数被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    msg = str(e)
    ok("负数被拒", ("压力值必须" in msg) or ("CHECK constraint" in msg), msg)

sec("六、触发器：任务终态不可逆")

cur.execute("""INSERT INTO Quest(worldbookId,branchId,questKey,title,status)
               VALUES(7,7,'q1','任务一','ACTIVE')""")
con.commit()

# ACTIVE → COMPLETED 允许
try:
    cur.execute("UPDATE Quest SET status='COMPLETED' WHERE questKey='q1' AND worldbookId=7")
    con.commit()
    ok("ACTIVE → COMPLETED 允许", True)
except Exception as e:
    con.rollback()
    ok("ACTIVE → COMPLETED 允许", False, str(e))

# COMPLETED → ACTIVE 拒绝
try:
    cur.execute("UPDATE Quest SET status='ACTIVE' WHERE questKey='q1' AND worldbookId=7")
    con.commit()
    ok("COMPLETED → ACTIVE 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("COMPLETED → ACTIVE 被拒", "终态后不可再改" in str(e), str(e))

# COMPLETED → FAILED 也拒绝
try:
    cur.execute("UPDATE Quest SET status='FAILED' WHERE questKey='q1' AND worldbookId=7")
    con.commit()
    ok("COMPLETED → FAILED 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("COMPLETED → FAILED 被拒", "终态后不可再改" in str(e), str(e))

# 同值更新允许（幂等写入）
try:
    cur.execute("UPDATE Quest SET status='COMPLETED' WHERE questKey='q1' AND worldbookId=7")
    con.commit()
    ok("同值更新允许（幂等）", True)
except Exception as e:
    con.rollback()
    ok("同值更新允许（幂等）", False, str(e))

sec("七、可重复执行")

# C-01 再跑一遍不应报错
try:
    cur.executescript(io.open(os.path.join(SQL, "C-01-数据库加固.sql"), encoding="utf-8").read())
    con.commit()
    ok("C-01 可重复执行", True)
except Exception as e:
    con.rollback()
    ok("C-01 可重复执行", False, str(e))

sec("八、结构总览")
tcount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
icount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
gcount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='trigger'").fetchone()[0]
print(f"  表 {tcount} / 索引 {icount} / 触发器 {gcount}")
ok("触发器至少 4 个", gcount >= 4, f"{gcount}")

for v, n in cur.execute("SELECT version, note FROM SchemaVersion ORDER BY version"):
    print(f"  v{v:<3} {n}")

con.close()
os.remove(DB)

print("\n" + "=" * 64)
print("结论：" + ("全部通过 ✓" if not fails else f"{len(fails)} 项失败 ✗ → {fails[:5]}"))
