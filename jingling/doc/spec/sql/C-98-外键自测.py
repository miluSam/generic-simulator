"""
C-02 外键与 NOT NULL 自测
验证：重建成功 / 外键生效 / NOT NULL 生效 / 触发器补位
"""
import sqlite3, os, io

SQL = os.path.dirname(os.path.abspath(__file__))
DB = os.path.join(SQL, "_test_c02.db")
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

# 与真实 schema 对齐的最小表（不含 A-01 会 ADD 的列）
cur.executescript("""
CREATE TABLE IF NOT EXISTS WorldModel (
  worldbookId INTEGER PRIMARY KEY, definition TEXT NOT NULL,
  reviewCallId INTEGER, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT, worldbookId INTEGER, branchId INTEGER,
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
         "B-04-时钟与压力.sql","B-05-任务链.sql","B-06-生图.sql",
         "C-01-数据库加固.sql","C-02-外键与NOT NULL.sql"]

sec("一、迁移应用")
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
        print(f"  [FAIL] {f}: {e}")
        fails.append(f)
print(f"  {len(applied)}/{len(order)} 个脚本成功")
ok("C-02 应用成功", "C-02-外键与NOT NULL.sql" in applied)

# 必须显式开启外键约束，SQLite 默认关闭
cur.execute("PRAGMA foreign_keys = ON")

sec("二、外键声明")

# ★ pragma foreign_key_list 对复合外键按"列"返回多行（同一 id，不同 seq），
#   要按 id 去重才是"外键约束个数"。这是本脚本第一版误判的原因。
def fk_constraint_count(table):
    rows = list(cur.execute(f"pragma foreign_key_list('{table}')"))
    return len({r[0] for r in rows})

EXPECT_FK = {
    "QuestObjective": 1,      # FK(questId)
    "QuestDependency": 2,     # FK(questKey) + FK(requiresKey)
    "QuestFailure": 1,
    "EventFireLog": 1,        # FK(worldbookId, eventKey)
    "PendingEvent": 1,
    "RegionEventPool": 1,
    "RumorHearing": 1,        # FK(worldbookId, branchId, rumorKey)
    "ImageAsset": 1,          # FK(jobId)
}
for table, count in EXPECT_FK.items():
    actual = fk_constraint_count(table)
    ok(f"{table} 有 {count} 个外键约束", actual == count, f"实际 {actual}")

sec("三、外键行为验证")

# 建一条 Quest
cur.execute("""INSERT INTO Quest(worldbookId,branchId,questKey,title,status)
               VALUES(1,1,'q1','任务一','ACTIVE')""")
qid = cur.lastrowid
con.commit()

# 指向不存在的 questId 应被拒
try:
    cur.execute("""INSERT INTO QuestObjective(questId,worldbookId,branchId,ordinal,
                   objectiveKey,goalJson,goalKind,description)
                   VALUES(99999,1,1,0,'o1','{}','AT','目标')""")
    con.commit()
    ok("孤儿 QuestObjective 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("孤儿 QuestObjective 被拒", "FOREIGN KEY" in str(e), str(e)[:80])

# 指向存在的 questId 应通过
try:
    cur.execute("""INSERT INTO QuestObjective(questId,worldbookId,branchId,ordinal,
                   objectiveKey,goalJson,goalKind,description)
                   VALUES(?,1,1,0,'o1','{}','AT','目标')""", (qid,))
    con.commit()
    ok("合法 QuestObjective 可插入", True)
except Exception as e:
    con.rollback()
    ok("合法 QuestObjective 可插入", False, str(e)[:80])

# 级联删除
before = cur.execute("SELECT COUNT(*) FROM QuestObjective").fetchone()[0]
cur.execute("DELETE FROM Quest WHERE id=?", (qid,))
con.commit()
after = cur.execute("SELECT COUNT(*) FROM QuestObjective").fetchone()[0]
ok("删 Quest 级联删 Objective", after == before - 1, f"{before} → {after}")

sec("四、NOT NULL 生效")

# ImageJob 缺 branchId 应被拒
try:
    cur.execute("""INSERT INTO ImageJob(worldbookId,purpose,prompt,status)
                   VALUES(1,'PORTRAIT','test','QUEUED')""")
    con.commit()
    ok("ImageJob 缺 branchId 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("ImageJob 缺 branchId 被拒", "NOT NULL" in str(e).upper(), str(e)[:80])

# 带 branchId 应通过
try:
    cur.execute("""INSERT INTO ImageJob(worldbookId,branchId,purpose,prompt,status)
                   VALUES(1,1,'PORTRAIT','test','QUEUED')""")
    con.commit()
    ok("ImageJob 带 branchId 通过", True)
except Exception as e:
    con.rollback()
    ok("ImageJob 带 branchId 通过", False, str(e)[:80])

# ImageAsset 缺 branchId 应被拒
try:
    cur.execute("""INSERT INTO ImageAsset(worldbookId,kind,contentHash,localPath)
                   VALUES(1,'PORTRAIT','h1','/tmp/a.png')""")
    con.commit()
    ok("ImageAsset 缺 branchId 被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("ImageAsset 缺 branchId 被拒", "NOT NULL" in str(e).upper(), str(e)[:80])

sec("五、ImageAsset → ImageJob 的 SET NULL")

job_id = cur.execute("SELECT id FROM ImageJob LIMIT 1").fetchone()[0]
cur.execute("""INSERT INTO ImageAsset(worldbookId,branchId,kind,contentHash,localPath,jobId)
               VALUES(1,1,'PORTRAIT','h2','/tmp/b.png',?)""", (job_id,))
con.commit()

cur.execute("DELETE FROM ImageJob WHERE id=?", (job_id,))
con.commit()
asset = cur.execute("SELECT jobId FROM ImageAsset WHERE contentHash='h2'").fetchone()
ok("删任务后产物保留", asset is not None)
ok("产物 jobId 被置 NULL", asset is not None and asset[0] is None, str(asset))

sec("六、触发器补位")

# PressureThreshold.eventKey 指向不存在的事件
try:
    cur.execute("""INSERT INTO PressureThreshold(worldbookId,trackKey,atValue,eventKey,message)
                   VALUES(1,'chaos',5,'no-such-event','x')""")
    con.commit()
    ok("阈值指向不存在事件被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("阈值指向不存在事件被拒", "不存在" in str(e), str(e)[:80])

# PressureRelief.triggerKey 为空
try:
    cur.execute("""INSERT INTO PressureRelief(worldbookId,trackKey,triggerKind,triggerKey,delta)
                   VALUES(1,'chaos','QUEST','',-1)""")
    con.commit()
    ok("压制 triggerKey 为空被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("压制 triggerKey 为空被拒", "不能为空" in str(e), str(e)[:80])

# PressureCall.questKey 指向不存在的任务
try:
    cur.execute("""INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,
                   callerKind,callerText,askText,questKey)
                   VALUES(1,1,'chaos',7,'SELF','我该走了','走吧','no-such-quest')""")
    con.commit()
    ok("召唤指向不存在任务被拒", False, "竟然通过了")
except Exception as e:
    con.rollback()
    ok("召唤指向不存在任务被拒", "不存在" in str(e), str(e)[:80])

sec("七、结构总览")
tcount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
icount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
gcount = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='trigger'").fetchone()[0]
fk_total = 0
for t in [r[0] for r in cur.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")]:
    fk_total += fk_constraint_count(t)

print(f"  表 {tcount} / 索引 {icount} / 触发器 {gcount} / 外键约束 {fk_total}")
ok("外键约束 ≥ 9", fk_total >= 9, f"{fk_total}")
ok("触发器 ≥ 7", gcount >= 7, f"{gcount}")

# 外键完整性
check = list(cur.execute("PRAGMA foreign_key_check"))
ok("foreign_key_check 无违规", len(check) == 0, f"{check[:3]}")

for v, n in cur.execute("SELECT version, note FROM SchemaVersion ORDER BY version"):
    print(f"  v{v:<3} {n}")

con.close()
os.remove(DB)

print("\n" + "=" * 64)
print("结论：" + ("全部通过 ✓" if not fails else f"{len(fails)} 项失败 ✗ → {fails[:5]}"))
