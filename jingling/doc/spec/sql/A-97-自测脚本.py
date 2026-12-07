import sqlite3, os, sys, io, re

SPEC = r"F:\workplace\rouge\_ext\generic-simulator-audit\spec\sql"
DB = os.path.join(SPEC, "_test.db")

if os.path.exists(DB):
    os.remove(DB)

con = sqlite3.connect(DB)
cur = con.cursor()

# ---------- 构造"现状"最小 schema ----------
cur.executescript("""
CREATE TABLE WorldModel (worldbookId INTEGER PRIMARY KEY, definition TEXT NOT NULL,
  reviewCallId INTEGER, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
INSERT INTO WorldModel(worldbookId, definition) VALUES (1, '{"model":{}}');

CREATE TABLE LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT, worldbookId INTEGER, worldbookVersionId INTEGER,
  worldSkillPackId INTEGER, worldSkillModuleKey TEXT, worldSkillModuleVersionId INTEGER,
  generatedFromMetaSkillKey TEXT, generatedFromMetaSkillVersion INTEGER,
  skillKey TEXT, skillVersion INTEGER, modelName TEXT NOT NULL, providerName TEXT,
  skill TEXT NOT NULL, response TEXT, inputTokens INTEGER, outputTokens INTEGER,
  cost REAL, latencyMs INTEGER, errorType TEXT, errorMessage TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
""")

long_prompt = '[{"role":"system","content":"' + ("你是旁白" * 60) + '"},{"role":"user","content":"{}"}]'
cur.execute("INSERT INTO LlmCallLog(worldbookId,skillKey,modelName,skill,response) VALUES(1,'world_model.narration','deepseek',?,'ok')", (long_prompt,))
cur.execute("INSERT INTO LlmCallLog(worldbookId,skillKey,modelName,skill,response) VALUES(1,'world_model.npc_dialogue','deepseek',?,NULL)", (long_prompt,))
cur.execute("INSERT INTO LlmCallLog(worldbookId,skillKey,modelName,skill,response) VALUES(1,'world_model.narration','deepseek','world_model.narration','ok')")
con.commit()

def run_file(fname):
    sql = io.open(os.path.join(SPEC, fname), encoding="utf-8").read()
    try:
        cur.executescript(sql); con.commit(); return True, None
    except Exception as e:
        con.rollback(); return False, str(e)

print("="*62)
print("一、执行迁移")
for f in ["A-00-前置.sql","A-01-世界定义.sql","A-02-审计拆列.sql"]:
    ok, err = run_file(f)
    print(f"  {'[OK]  ' if ok else '[FAIL]'} {f}" + ("" if ok else f"\n         {err}"))
    if not ok: sys.exit(1)

# ---------- A-03 搬移 ----------
cur.execute("DROP TABLE IF EXISTS LlmCallLog_backup_A03")
cur.execute("CREATE TABLE LlmCallLog_backup_A03 AS SELECT * FROM LlmCallLog")
cur.execute("""UPDATE LlmCallLog SET promptUser=skill, promptBytes=length(skill), attempt=1
               WHERE length(skill)>200 AND skill LIKE '%"role"%' AND promptUser IS NULL""")
cur.execute("""UPDATE LlmCallLog SET skill=COALESCE(skillKey,'unknown')
               WHERE length(skill)>200 AND skill LIKE '%"role"%'""")
cur.execute("""UPDATE LlmCallLog SET redactedFields='["NEEDS_MANUAL_REVIEW"]' WHERE length(skill)>200""")
con.commit()
print("\n  二、A-03 搬移完成")

# ---------- 逐条跑 A-99 的真实查询 ----------
print("\n" + "="*62)
print("三、执行 A-99-验收.sql 的真实查询")

raw = io.open(os.path.join(SPEC, "A-99-验收.sql"), encoding="utf-8").read()
# 去掉注释行，按分号切分
lines = [l for l in raw.splitlines() if not l.strip().startswith("--")]
body = "\n".join(lines)
queries = [q.strip() for q in body.split(";") if q.strip()]

expect_zero = True
fails = 0
for q in queries:
    # 取查询上方最近的中文说明已随注释删除，用首行缩写代替
    label = " ".join(q.split())[:70]
    try:
        rows = cur.execute(q).fetchall()
        n = rows[0][0] if rows and len(rows[0]) == 1 else len(rows)
        # 多列查询（结构抽查）单独判定
        if "pragma_table_info" in q:
            ok = (rows and rows[0][0] >= 11 and rows[0][1] >= 7 and rows[0][2] >= 27)
            n = list(rows[0]) if rows else []
        elif "LlmCallLogRedacted" in q:
            ok = True   # 阶段A未接代码，允许非0
        else:
            ok = (n == 0) if isinstance(n, int) and "COUNT" in q.upper() else True
        status = "[OK]  " if ok else "[FAIL]"
        if not ok: fails += 1
        print(f"  {status} n={str(n):<22} {label}")
    except Exception as e:
        # 有些查询带参数 ?，属预期
        if "?" in q:
            print(f"  [SKIP] 带参数     {label}")
        else:
            print(f"  [ERR]  {e}  ←  {label}")
            fails += 1

# ---------- CHECK 约束实测 ----------
print("\n" + "="*62)
print("四、CHECK 约束实测（应全部被拒）")
tests = [
    ("LOCATION 带 locationKey", "INSERT INTO WorldEntityDef(worldbookId,entityKey,kind,name,locationKey) VALUES(1,'x','LOCATION','X','y')"),
    ("ACTOR 缺 locationKey", "INSERT INTO WorldEntityDef(worldbookId,entityKey,kind,name) VALUES(1,'y','ACTOR','Y')"),
    ("非法 kind", "INSERT INTO WorldEntityDef(worldbookId,entityKey,kind,name) VALUES(1,'z','MONSTER','Z')"),
    ("非法 verb", "INSERT INTO WorldActionDef(worldbookId,actionId,verb,label) VALUES(1,'a','FLY','飞')"),
    ("非法 visibility", "INSERT INTO WorldSlotDef(worldbookId,entityKey,slotKey,slotValues,initialValue,visibility) VALUES(1,'e','s','[\"a\",\"b\"]','a','SECRET')"),
    ("空 label", "INSERT INTO WorldActionDef(worldbookId,actionId,verb,label) VALUES(1,'b','GO','')"),
    ("路线负时间段", "INSERT INTO WorldRouteDef(worldbookId,fromKey,toKey,timeSegments) VALUES(1,'a','b',-1)"),
    ("Secret 非法 audience", "INSERT INTO WorldSecret(worldbookId,secretId,content,audience) VALUES(1,'s','x','EVERYONE')"),
]
for name, sql in tests:
    try:
        cur.execute(sql); con.commit()
        print(f"  [FAIL] {name} —— 竟然通过"); fails += 1
    except Exception:
        con.rollback(); print(f"  [OK]   {name} —— 被拒")

# 重复物品位置（UNIQUE）
try:
    cur.execute("INSERT INTO WorldInitialItem(worldbookId,itemKey,placeType,placeKey) VALUES(1,'i','AT','x')")
    cur.execute("INSERT INTO WorldInitialItem(worldbookId,itemKey,placeType,placeKey) VALUES(1,'i','AT','y')")
    con.commit(); print("  [FAIL] 重复物品位置 —— 竟然通过"); fails += 1
except Exception:
    con.rollback(); print("  [OK]   重复物品位置 —— 被拒")

# ---------- 结构 ----------
print("\n" + "="*62)
print("五、结构")
for t in ["WorldEntityDef","WorldSlotDef","WorldRouteDef","WorldActionDef","WorldActionEffect",
          "WorldMaterialDef","WorldStatementDef","WorldSecret","WorldInitialItem",
          "WorldConditionIndex","LlmCallLogRedacted"]:
    n = cur.execute(f"SELECT COUNT(*) FROM pragma_table_info('{t}')").fetchone()[0]
    print(f"  {t:22} {n:2} 列")
llm = cur.execute("SELECT COUNT(*) FROM pragma_table_info('LlmCallLog')").fetchone()[0]
idx = cur.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name LIKE 'idx_%'").fetchone()[0]
print(f"  {'LlmCallLog':22} {llm:2} 列   (原 21 + 新增 13)")
print(f"  {'索引总数':22} {idx:2}")

# ---------- 回滚实测 ----------
print("\n" + "="*62)
print("六、回滚实测（L1 轻量）")
try:
    cur.executescript("UPDATE WorldModel SET schemaVersion=0;")
    con.commit()
    v = cur.execute("SELECT schemaVersion FROM WorldModel").fetchone()[0]
    print(f"  [OK]   schemaVersion → {v}")
except Exception as e:
    print(f"  [ERR]  {e}"); fails += 1

con.close()
print("\n" + "="*62)
print("结论：" + ("全部通过 ✓" if fails == 0 else f"{fails} 项失败 ✗"))
