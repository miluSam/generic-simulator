"""
数据库体检
把 A + B 两套迁移全跑一遍，然后逐项检查设计问题。
"""
import sqlite3, os, io, re, json

SQL_DIR = os.path.dirname(os.path.abspath(__file__))
DB = os.path.join(SQL_DIR, "_healthcheck.db")
if os.path.exists(DB):
    os.remove(DB)

con = sqlite3.connect(DB)
cur = con.cursor()

# 先造 A-01 依赖的最小表。
# ★ 必须与真实 schema 逐列对齐（见 db/mod.rs 与 A-97 的建表），
#   否则会误判"缺列"——本脚本第一版和第二版都踩过这个坑：
#   第一次漏 skillKey，第二次漏 errorType，导致误改本来正确的迁移脚本。
cur.executescript("""
CREATE TABLE IF NOT EXISTS WorldModel (
  worldbookId INTEGER PRIMARY KEY, definition TEXT NOT NULL,
  reviewCallId INTEGER, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER, branchId INTEGER,
  skillKey TEXT, skillVersion INTEGER,
  generatedFromMetaSkillKey TEXT, generatedFromMetaSkillVersion INTEGER,
  skill TEXT NOT NULL,
  modelName TEXT NOT NULL, providerName TEXT,
  response TEXT,
  cost REAL, latencyMs INTEGER,
  errorType TEXT, errorMessage TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
""")
con.commit()

order = ["A-00-前置.sql", "A-01-世界定义.sql", "A-02-审计拆列.sql", "A-03-数据搬移.sql",
         "B-01-骰子与地点.sql", "B-02-事件与随机.sql", "B-03-世界局势.sql",
         "B-04-时钟与压力.sql", "B-05-任务链.sql", "B-06-生图.sql"]
applied = []
for f in order:
    p = os.path.join(SQL_DIR, f)
    if not os.path.exists(p):
        continue
    try:
        cur.executescript(io.open(p, encoding="utf-8").read())
        con.commit()
        applied.append(f)
    except Exception as e:
        con.rollback()
        print(f"[FAIL] {f}: {e}")

print("=" * 70)
print(f"已应用 {len(applied)} 个迁移")

tables = [r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")]
views = [r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='view' ORDER BY name")]
indexes = [r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='index' AND name NOT LIKE 'sqlite_%' ORDER BY name")]
print(f"表 {len(tables)} / 视图 {len(views)} / 索引 {len(indexes)}")

# ── 收集每列信息 ────────────────────────────────────────────
cols = {}   # table -> [(name, type, notnull, dflt, pk)]
for t in tables:
    cols[t] = [(r[1], r[2], r[3], r[4], r[5]) for r in cur.execute(f"pragma table_info('{t}')")]

# 索引覆盖的列
# ★ 陷阱：不能在遍历 cur 的同时用同一个 cursor 执行新查询，
#   外层迭代器会被内层查询覆盖，只读到第一条。
#   实测现象：Quest 有 3 个索引，旧写法只拿到 1 个，
#   导致"58 处无索引"的误报。必须先 fetchall()。
idx_cols = {}   # table -> set(column)
auto_idx_cols = {}   # table -> set(column)，只统计 UNIQUE/PK 自动索引
for t in tables:
    for r in cur.execute(f"pragma index_list('{t}')").fetchall():
        idx_name = r[1]
        origin = r[3] if len(r) > 3 else 'c'
        # ★ 变量名不能叫 cols，会覆盖上面的列字典
        indexed_names = [c[2] for c in cur.execute(f"pragma index_info('{idx_name}')").fetchall()]
        for col in indexed_names:
            if col is None:
                continue
            idx_cols.setdefault(t, set()).add(col)
            if origin in ('u', 'pk'):
                auto_idx_cols.setdefault(t, set()).add(col)

print("\n" + "=" * 70)
print("一、命名一致性")

# 所有以 Key 结尾的列
key_cols = {}
for t, cs in cols.items():
    for name, *_ in cs:
        if name.endswith("Key"):
            key_cols.setdefault(name, []).append(t)

print(f"  以 Key 结尾的列共 {len(key_cols)} 种：")
for name in sorted(key_cols):
    print(f"    {name:22} 出现于 {len(key_cols[name]):2} 张表")

# 裸 key / id 命名
bare = []
for t, cs in cols.items():
    for name, *_ in cs:
        if name in ("key", "values", "order", "type", "value", "index", "group"):
            bare.append((t, name))
print(f"\n  裸保留字/歧义列名：{len(bare)} 处")
for t, n in bare:
    print(f"    {t}.{n}")

print("\n" + "=" * 70)
print("二、索引覆盖")

# 像外键的列（xxxKey / xxxId）是否都有索引
missing_idx = []
for t, cs in cols.items():
    for name, typ, notnull, dflt, pk in cs:
        if pk:
            continue
        looks_fk = name.endswith("Key") or name.endswith("Id") or name in ("worldbookId", "branchId")
        if not looks_fk:
            continue
        if name in idx_cols.get(t, set()):
            continue
        missing_idx.append((t, name))

print(f"  像外键但无索引的列：{len(missing_idx)} 处")
for t, n in missing_idx[:40]:
    has_auto = n in auto_idx_cols.get(t, set())
    mark = "  (有自动索引)" if has_auto else ""
    print(f"    {t}.{n}{mark}")
if len(missing_idx) > 40:
    print(f"    ... 另有 {len(missing_idx) - 40} 处")

# 只统计"真正无索引"的（排除自动索引列，那些本来就不缺）
real_missing = [(t, n) for t, n in missing_idx if n not in auto_idx_cols.get(t, set())]
print(f"\n  扣除 UNIQUE/PK 自动索引后，真正缺索引：{len(real_missing)} 处")
for t, n in real_missing[:25]:
    print(f"    {t}.{n}")

print("\n" + "=" * 70)
print("三、NOT NULL 与默认值")

nullable_key = []
for t, cs in cols.items():
    for name, typ, notnull, dflt, pk in cs:
        if pk:
            continue
        if notnull:
            continue
        # 关键字段不该可空
        if name in ("worldbookId", "branchId", "revision", "eventKey", "questKey",
                    "trackKey", "actorKey", "locationKey", "situationKey"):
            nullable_key.append((t, name))
print(f"  关键列可空：{len(nullable_key)} 处")
for t, n in nullable_key[:20]:
    print(f"    {t}.{n}")

print("\n" + "=" * 70)
print("四、外键声明")

fk_count = 0
fk_tables = []
for t in tables:
    fks = list(cur.execute(f"pragma foreign_key_list('{t}')"))
    if fks:
        fk_count += len(fks)
        fk_tables.append((t, len(fks)))
print(f"  外键声明共 {fk_count} 个，涉及 {len(fk_tables)} 张表")
if fk_tables:
    for t, n in fk_tables:
        print(f"    {t}: {n}")
else:
    print("    （一张表都没有外键声明）")

print("\n" + "=" * 70)
print("五、时间字段")

time_cols = []
for t, cs in cols.items():
    for name, typ, notnull, dflt, pk in cs:
        if re.search(r"(At|Time|time|at)$", name) and typ.upper() in ("TEXT", "INTEGER", ""):
            time_cols.append((t, name, typ, dflt))
print(f"  时间型列共 {len(time_cols)} 个")
defaults = {}
for t, n, typ, dflt in time_cols:
    key = str(dflt)
    defaults.setdefault(key, []).append(f"{t}.{n}")
for key in sorted(defaults, key=lambda k: -len(defaults[k])):
    print(f"    默认值 {key:32} × {len(defaults[key])}")

print("\n" + "=" * 70)
print("六、枚举列是否有 CHECK")

enum_like = []
for t, cs in cols.items():
    sql_row = cur.execute(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name=?", (t,)).fetchone()
    sql = sql_row[0] if sql_row else ""
    for name, typ, notnull, dflt, pk in cs:
        if not name.endswith(("Kind", "Type", "Status", "Category", "Scope", "State", "Mode", "Via", "Layer")):
            continue
        has_check = f"CHECK" in sql and name in sql
        if not has_check:
            enum_like.append((t, name))
print(f"  像枚举但表里可能没 CHECK 的列：{len(enum_like)} 处")
for t, n in enum_like[:20]:
    print(f"    {t}.{n}")

print("\n" + "=" * 70)
print("七、表行数与体积")
for t in tables:
    n = cur.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
    print(f"    {t:28} {n:4} 行")

size = os.path.getsize(DB)
print(f"\n  数据库文件 {size/1024:.1f} KB")

con.close()
