"""
阶段 B 自测：骰子 / 事件 / 局势 / 时钟压力 / 任务 / 生图
用法：python B-97-自测脚本.py
依赖：sqlite3（Python 内置）
"""
import sqlite3, os, sys, io

SPEC = os.path.dirname(os.path.abspath(__file__))
DB = os.path.join(SPEC, "_test_b.db")

if os.path.exists(DB):
    os.remove(DB)

con = sqlite3.connect(DB)
cur = con.cursor()
fails = []

def run(fname, required=True):
    path = os.path.join(SPEC, fname)
    if not os.path.exists(path):
        if required: print(f"  [MISS] {fname}"); fails.append(fname)
        return False
    sql = io.open(path, encoding="utf-8").read()
    try:
        cur.executescript(sql); con.commit(); return True
    except Exception as e:
        con.rollback(); print(f"  [FAIL] {fname}\n         {e}"); fails.append(fname); return False

print("=" * 64)
print("一、前置 + B 系列迁移")

# A-01 依赖 WorldModel / LlmCallLog 已存在，这里造最小版
cur.executescript("""
CREATE TABLE IF NOT EXISTS WorldModel (
  worldbookId INTEGER PRIMARY KEY, definition TEXT NOT NULL,
  reviewCallId INTEGER, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS LlmCallLog (
  id INTEGER PRIMARY KEY AUTOINCREMENT, worldbookId INTEGER, skill TEXT NOT NULL,
  modelName TEXT NOT NULL, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
""")
con.commit()

# A 阶段的部分表是 B 的依赖
for f in ["A-00-前置.sql", "A-01-世界定义.sql"]:
    ok = run(f)
    print(f"  {'[OK]  ' if ok else '[FAIL]'} {f}")

for f in ["B-01-骰子与地点.sql", "B-02-事件与随机.sql", "B-03-世界局势.sql",
          "B-04-时钟与压力.sql", "B-05-任务链.sql", "B-06-生图.sql"]:
    ok = run(f)
    print(f"  {'[OK]  ' if ok else '[FAIL]'} {f}")

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("二、建表结果")

EXPECT_TABLES = [
    "DiceConfig", "ActorAttribute", "ActorSkill", "RollLog",
    "Region", "LocationDetail", "LocationAccess",
    "WorldEventDef", "EventFireLog", "PendingEvent",
    "RegionEventPool", "TimedEventPool", "AmbientState",
    "WorldSituation", "Faction", "FactionMember", "PlayerReputation",
    "Rumor", "RumorHearing", "RumorVariant",
    "WorldClock", "PressureTrack", "PressureThreshold", "PressureRelief",
    "TimelineForecast", "Calamity",
    "PlayerMode", "PressureCall", "BadEnding", "RiskReward", "SandboxEdit",
    "Quest", "QuestObjective", "QuestDependency", "QuestFailure",
    "ActorVisualCard", "SceneVisualCard", "SlotVisual",
    "ImageService", "NegativePreset", "ImageJob", "ImageAsset",
]
existing = {r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='table'").fetchall()}
missing = [t for t in EXPECT_TABLES if t not in existing]
for t in EXPECT_TABLES:
    n = cur.execute(f"SELECT COUNT(*) FROM pragma_table_info('{t}')").fetchone()[0]
    mark = " " if t in existing else "✗"
    print(f"  {mark} {t:22} {n:2} 列")
print(f"\n  应建 {len(EXPECT_TABLES)} 张，缺 {len(missing)} 张")
if missing: fails.append("缺表:" + ",".join(missing))

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("三、CHECK 约束实测（应全部被拒）")

CHECK_TESTS = [
    ("DiceConfig 暴击=大失败",
     "INSERT INTO DiceConfig(worldbookId,system,criticalHit,criticalMiss) VALUES(901,'DND',20,20)"),
    ("DiceConfig 非法 system",
     "INSERT INTO DiceConfig(worldbookId,system) VALUES(902,'GURPS')"),
    ("ActorSkill 专精但未熟练",
     "INSERT INTO ActorSkill(worldbookId,branchId,actorKey,skillKey,currentValue,proficient,expertise) VALUES(1,1,'a','s',50,0,1)"),
    ("LocationDetail 容量为 0",
     "INSERT INTO LocationDetail(worldbookId,locationKey,capacity) VALUES(1,'loc',0)"),
    ("LocationDetail 非法 lit",
     "INSERT INTO LocationDetail(worldbookId,locationKey,lit) VALUES(1,'loc2','半亮')"),
    ("WorldEventDef 非法 category",
     "INSERT INTO WorldEventDef(worldbookId,eventKey,title,category) VALUES(1,'e1','t','BOSS')"),
    ("TimedEventPool 两者都填",
     "INSERT INTO TimedEventPool(worldbookId,eventKey,everyTurns,onPhase) VALUES(1,'e',5,'入夜')"),
    ("TimedEventPool 两者都不填",
     "INSERT INTO TimedEventPool(worldbookId,eventKey) VALUES(1,'e2')"),
    ("RegionEventPool min>max",
     "INSERT INTO RegionEventPool(worldbookId,locationKey,eventKey,minTurns,maxTurns) VALUES(1,'l','e',9,2)"),
    ("WorldSituation INT 但无 intValue",
     "INSERT INTO WorldSituation(worldbookId,branchId,situationKey,valueType) VALUES(1,1,'season','INT')"),
    ("Faction 非法 stance",
     "INSERT INTO Faction(worldbookId,branchId,factionKey,name,stance) VALUES(1,1,'f','F','NEUTRALISH')"),
    ("PlayerReputation GLOBAL 用错 scope",
     "INSERT INTO PlayerReputation(worldbookId,branchId,scopeType,scope,currentValue) VALUES(1,1,'GLOBAL','village',5)"),
    ("PlayerReputation 越界",
     "INSERT INTO PlayerReputation(worldbookId,branchId,scopeType,scope,currentValue) VALUES(1,1,'FACTION','f',200)"),
    ("Rumor 失真度越界",
     "INSERT INTO Rumor(worldbookId,branchId,rumorKey,content,distortion,createdRevision) VALUES(1,1,'r','c',9,1)"),
    ("PressureTrack currentValue>max",
     "INSERT INTO PressureTrack(worldbookId,branchId,trackKey,currentValue,maxValue) VALUES(1,1,'chaos',20,10)"),
    ("PressureRelief delta 为正",
     "INSERT INTO PressureRelief(worldbookId,trackKey,triggerKind,triggerKey,delta) VALUES(1,'chaos','QUEST','q1',+3)"),
    ("PressureThreshold 无任何后果",
     "INSERT INTO PressureThreshold(worldbookId,trackKey,atValue) VALUES(1,'chaos',3)"),
    ("PlayerMode 标准模式却允许结束",
     "INSERT INTO PlayerMode(worldbookId,branchId,mode,pressureCanEndGame) VALUES(1,1,'BALANCED',1)"),
    ("PressureCall 空 callerText",
     "INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,callerKind,callerText,askText) VALUES(1,1,'chaos',3,'NPC','','去')"),
    ("PressureCall NPC 无 callerKey",
     "INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,callerKind,callerText,askText) VALUES(1,1,'chaos',4,'NPC','你好','去')"),
    ("QuestDependency 依赖自己",
     "INSERT INTO QuestDependency(worldbookId,branchId,questKey,requiresKey) VALUES(1,1,'q1','q1')"),
    ("QuestObjective 描述为空",
     "INSERT INTO QuestObjective(questId,worldbookId,branchId,ordinal,objectiveKey,goalJson,goalKind,description) VALUES(1,1,1,0,'o1','{}','AT','')"),
    ("ImageService 尺寸非 8 倍数",
     "INSERT INTO ImageService(worldbookId,endpoint,width) VALUES(1,'http://x',833)"),
    ("ImageAsset 空路径",
     "INSERT INTO ImageAsset(worldbookId,kind,contentHash,localPath) VALUES(1,'PORTRAIT','h','')"),
    ("RollLog 非法 outcome",
     "INSERT INTO RollLog(worldbookId,branchId,revision,rollId,purpose,system,expression,diceJson,kept,total,outcome,seed) VALUES(1,1,1,'r1','SKILL','COC','1d100','[5]',5,5,'MEGA_SUCCESS',1)"),
]

for name, sql in CHECK_TESTS:
    try:
        cur.execute(sql); con.commit()
        print(f"  [FAIL] {name} —— 竟然通过")
        fails.append(name)
    except Exception:
        con.rollback()
        print(f"  [OK]   {name} —— 被拒")

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("四、UNIQUE 约束实测")

UNIQUE_TESTS = [
    ("RollLog 同 rollId 重复",
     "INSERT INTO RollLog(worldbookId,branchId,revision,rollId,purpose,system,expression,diceJson,kept,total,outcome,seed) VALUES(1,1,1,'dup','SKILL','COC','1d100','[5]',5,5,'SUCCESS',1)",
     "INSERT INTO RollLog(worldbookId,branchId,revision,rollId,purpose,system,expression,diceJson,kept,total,outcome,seed) VALUES(1,1,2,'dup','SKILL','COC','1d100','[6]',6,6,'SUCCESS',2)"),
    ("EventFireLog 同 revision 重复",
     "INSERT INTO EventFireLog(worldbookId,branchId,eventKey,revision,triggerKind) VALUES(1,1,'ek',5,'CONDITION')",
     "INSERT INTO EventFireLog(worldbookId,branchId,eventKey,revision,triggerKind) VALUES(1,1,'ek',5,'TIMER')"),
    ("PressureCall 同阈值重复",
     "INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,callerKind,callerText,askText) VALUES(1,1,'t1',5,'SELF','我该走了','走吧')",
     "INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,callerKind,callerText,askText) VALUES(1,1,'t1',5,'SELF','又','走')"),
]

for name, s1, s2 in UNIQUE_TESTS:
    try:
        cur.execute(s1); con.commit()
        try:
            cur.execute(s2); con.commit()
            print(f"  [FAIL] {name} —— 第二条竟然通过"); fails.append(name)
        except Exception:
            con.rollback(); print(f"  [OK]   {name} —— 第二条被拒")
    except Exception as e:
        con.rollback(); print(f"  [SKIP] {name} —— 第一条就失败: {e}")

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("五、正向写入（应成功）")

POSITIVE = [
    ("COC 检定记录",
     "INSERT INTO RollLog(worldbookId,branchId,revision,rollId,purpose,system,expression,diceJson,kept,total,targetValue,outcome,seed,actorKey,skillKey) VALUES(2,2,10,'t10:unlock:0','SKILL','COC','1d100','[34]',34,34,65,'REGULAR_SUCCESS',12345,'xiaoman','开锁')"),
    ("DND 优势检定",
     "INSERT INTO RollLog(worldbookId,branchId,revision,rollId,purpose,system,expression,diceJson,kept,modifier,total,targetValue,outcome,seed) VALUES(2,2,11,'t11:atk:0','ATTACK','DND','2d20','[7,18]',18,5,23,15,'SUCCESS',999)"),
    ("压力轨道",
     "INSERT INTO PressureTrack(worldbookId,branchId,trackKey,trackScope,currentValue,maxValue,ratePerTurn) VALUES(2,2,'chaos','WORLD',0,10,1)"),
    ("压力阈值",
     "INSERT INTO PressureThreshold(worldbookId,trackKey,atValue,eventKey,message) VALUES(2,'chaos',6,'guard-double','镇上加了岗哨')"),
    ("压制",
     "INSERT INTO PressureRelief(worldbookId,trackKey,triggerKind,triggerKey,delta,message) VALUES(2,'chaos','QUEST','ch1-main','-2','修好水轮')"),
    ("世界时钟",
     "INSERT INTO WorldClock(worldbookId,branchId,turn,day,phaseIndex,turnsInPhase) VALUES(2,2,0,1,0,0)"),
    ("时间轴预告",
     "INSERT INTO TimelineForecast(worldbookId,branchId,dueTurn,kind,refKey,title,hint) VALUES(2,2,11,'PRESSURE','chaos','路不好走了','有流民')"),
    ("玩家模式（沉浸）",
     "INSERT INTO PlayerMode(worldbookId,branchId,mode,pressureCanEndGame) VALUES(3,3,'IMMERSIVE',1)"),
    ("召唤",
     "INSERT INTO PressureCall(worldbookId,branchId,trackKey,atValue,callerKind,callerKey,callerText,askText,dueInTurns) VALUES(3,3,'chaos',6,'NPC','zhoubo','上游那边又不干净了','去闸口看看',4)"),
    ("坏结局",
     "INSERT INTO BadEnding(worldbookId,trackKey,atValue,title,prose,rewindTo,keepOnRewind) VALUES(3,'chaos',10,'磨坊荒了','那年冬天之后，再没人听见水轮的声响。','ch2','[\"knowledge:sluice\"]')"),
    ("任务",
     "INSERT INTO Quest(worldbookId,branchId,questKey,title,status,kind) VALUES(2,2,'ch1-main','修好水轮','ACTIVE','MAIN')"),
    ("任务依赖",
     "INSERT INTO QuestDependency(worldbookId,branchId,questKey,requiresKey) VALUES(2,2,'ch2-main','ch1-main')"),
    ("视觉卡",
     "INSERT INTO ActorVisualCard(worldbookId,actorKey,appearancePrompt,clothingPrompt,seedBase) VALUES(2,'zhoubo','elderly Chinese man, 60s, white hair','faded blue linen shirt',847291)"),
    ("负面预设",
     "INSERT INTO NegativePreset(worldbookId,presetKey,layer,text) VALUES(2,'technical','TECHNICAL','lowres, text, watermark')"),
    ("生图任务",
     "INSERT INTO ImageJob(worldbookId,purpose,prompt,seed,status) VALUES(2,'PORTRAIT','elderly man, warm light',847291,'QUEUED')"),
    ("灾厄",
     "INSERT INTO Calamity(worldbookId,branchId,calamityKey,locationKey,title,spawnTurn) VALUES(2,2,'black-water','mill-village','黑水涨潮',12)"),
]

for name, sql in POSITIVE:
    try:
        cur.execute(sql); con.commit()
        print(f"  [OK]   {name}")
    except Exception as e:
        con.rollback(); print(f"  [FAIL] {name}: {e}"); fails.append(name)

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("六、视图与索引")

views = [r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='view'").fetchall()]
print(f"  视图: {views if views else '(无)'}")

idx = [r[0] for r in cur.execute(
    "SELECT name FROM sqlite_master WHERE type='index' AND name LIKE 'idx_%'").fetchall()]
print(f"  索引: {len(idx)} 个")

# ---------------------------------------------------------------
print("\n" + "=" * 64)
print("七、版本记录")
for v, n in cur.execute("SELECT version, note FROM SchemaVersion ORDER BY version"):
    print(f"  v{v:<3} {n}")

con.close()
print("\n" + "=" * 64)
print("结论：" + ("全部通过 ✓" if not fails else f"{len(fails)} 项失败 ✗ → {fails[:5]}"))
