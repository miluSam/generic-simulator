# 04 · NPC 状态机与动向

> 依赖：01, 02
> 被依赖：07（UNPC 对白）、10（生图）
> 失败影响：NPC 像失忆/瞎/木头人；生图场景锁死

---

## 0. 本模块在系统中的位置

NPC 是**有状态的独立主体**，不是对话终端。

当前状态（见 `../narrative/13`）：

| 维度 | 会变 |
|---|---|
| 情绪 / 关系 | ✅ |
| 记忆 | ✅ |
| 已说陈述 | ✅ 单向 |
| **位置** | ❌ 永不改变 |
| **感知** | ❌ 完全为零 |
| **意图** | ❌ 无 |

本模块补齐后三者。

---

## 1. 目标与非目标

### ✅ 目标

- **位置**：NPC 能被移动（效果驱动）
- **感知**：NPC 知道"眼前发生了什么"
- **意图**：NPC 有目标，可在特定条件下触发行为
- **知识预算**：一次对话不超过 N 条
- **一致性**：情绪/关系只由规则改，玩家只改描述字段

### ❌ 非目标

- 不做 NPC 自主寻路（只做"被移动到某地"）
- 不做 NPC 间的自由对话（只做预设的 statement 交换）
- 不做完整心理模型（项目明确"尚不等于完整心理模型"）
- 不做反讽/隐喻识别（依赖模型能力）

---

## 2. 功能控件清单

### 2.1 数据控件

#### 情绪与关系物化（见 `../database/03`）

```sql
CREATE TABLE NpcMoodCurrent (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  anger REAL NOT NULL DEFAULT 0.0,
  fear  REAL NOT NULL DEFAULT 0.0,
  warmth REAL NOT NULL DEFAULT 50.0,
  trust REAL NOT NULL DEFAULT 50.0,
  affinity REAL NOT NULL DEFAULT 50.0,
  apologyCount INTEGER NOT NULL DEFAULT 0,
  repairBudget REAL NOT NULL DEFAULT 0.0,
  moodWord TEXT,
  lastStimulus TEXT,
  revision INTEGER NOT NULL,
  updatedAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (worldbookId, branchId, actorKey),
  CHECK (anger BETWEEN 0.0 AND 100.0),
  CHECK (trust BETWEEN 0.0 AND 100.0),
  CHECK (repairBudget BETWEEN 0.0 AND 2.0)
);

CREATE TABLE NpcMoodEvent (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  seq         INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  stimulus    TEXT NOT NULL,
  ruleVersion INTEGER NOT NULL,
  deltaAnger REAL NOT NULL DEFAULT 0,
  deltaTrust REAL NOT NULL DEFAULT 0,
  deltaAffinity REAL NOT NULL DEFAULT 0,
  afterAnger REAL NOT NULL,
  afterTrust REAL NOT NULL,
  afterAffinity REAL NOT NULL,
  turnId   INTEGER,
  inputText TEXT,
  createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE(worldbookId, branchId, seq, actorKey)
);
```

#### 位置物化

```sql
CREATE TABLE ActorPositionCurrent (
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  locationKey TEXT,
  revision    INTEGER NOT NULL,
  updatedAt   TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (worldbookId, branchId, actorKey)
);
CREATE INDEX idx_actorloc ON ActorPositionCurrent(worldbookId, branchId, locationKey);
```

#### 知识（带预算）

```sql
CREATE TABLE NpcKnownFact (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  factId      TEXT NOT NULL,
  text        TEXT NOT NULL,
  sourceOrder INTEGER NOT NULL DEFAULT 0,
  disclosable INTEGER NOT NULL DEFAULT 0,
  UNIQUE(worldbookId, branchId, actorKey, factId)
);
```

#### 意图（新增）

```sql
CREATE TABLE NpcIntent (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId INTEGER NOT NULL,
  branchId    INTEGER NOT NULL,
  actorKey    TEXT NOT NULL,
  intentKey   TEXT NOT NULL,
  description TEXT NOT NULL,
  goal        TEXT NOT NULL,           -- Condition JSON
  actionId    TEXT,                    -- 达成时执行的动作
  priority    INTEGER NOT NULL DEFAULT 50,
  enabled     INTEGER NOT NULL DEFAULT 1,
  lastFiredRevision INTEGER,
  cooldownTurns INTEGER NOT NULL DEFAULT 1,
  UNIQUE(worldbookId, branchId, actorKey, intentKey)
);
```

#### 感知快照（派生，不存）

**不建表**。`scene.visibleState` 由 `SlotCurrent` + `KnownFact` 实时投影。

### 2.2 命令控件

| 命令 | 说明 |
|---|---|
| `get_npc_state` | 单个 NPC 的完整状态 |
| `list_present_npcs` | 当前地点的所有人 |
| `get_npc_mood_history` | 情绪变化历史 |
| `set_npc_intent` | 作者配置意图 |

### 2.3 逻辑控件

| 函数 | 职责 | 单一性 |
|---|---|---|
| `react()` | 刺激 → 情绪变化 | 已有，纯函数 |
| `fade()` | 时间 → 情绪衰减 | 已有，纯函数 |
| `move_actor()` | 位置变更 | **新增** |
| `perceive()` | 生成 `scene` 上下文 | **新增** |
| `evaluate_intents()` | 意图是否触发 | **新增** |
| `select_facts()` | 知识按预算选取 | **新增** |

### 2.4 UI 控件

| 组件 | 作用 |
|---|---|
| `NpcProfileEditor.tsx` | 已有，加意图配置 |
| `NpcIntentPanel` | **新增** |
| `NpcPerceptionDebug` | **新增**：开发者模式，看 NPC 眼中的场景 |

---

## 3. 数据契约

### 3.1 `MoveActor` 效果（新增第 10 种效果）

```rust
pub(crate) enum EffectKind {
    // ... 已有 9 种
    MoveActor { actor: String, to: String },
}
```

**校验**（`check_action`）：

```rust
EffectKind::MoveActor { actor, to } => {
    if self.kind_of(actor) != Some(EntityKind::Actor) || actor == &self.player {
        return Err(format!("「{actor}」不是玩家以外的人物"));
    }
    if self.kind_of(to) != Some(EntityKind::Location) {
        return Err(format!("「{to}」不是地点"));
    }
}
```

### 3.2 `ActorMoved` 事件（新增第 14 种事件）

```rust
Event::ActorMoved { actor: String, from: String, to: String }
```

**`apply` 效应**：

```rust
Event::ActorMoved { actor, to, .. } => {
    state.actors.insert(actor.clone(), to.clone());
}
```

**这是模块的核心改动**：`state.actors` 从"只写一次"变成"可更新"。

### 3.3 `scene` 的完整结构（感知）

```json
{
  "place": "磨房",
  "placeDescription": "石磨占了大半间屋子，墙外就是水轮。",
  "time": "晌午",
  "othersPresent": ["小满"],
  "visibleState": [
    {"thing": "灯座", "state": "亮"},
    {"thing": "水轮", "state": "转着"}
  ],
  "visibleItems": [
    {"name": "柴刀", "at": "你身上"}
  ],
  "recentHere": [
    "小满拉开了抽屉",
    "小满点亮了灯"
  ]
}
```

**字段来源**：

| 字段 | 来源 | 过滤 |
|---|---|---|
| `place` | `state.actors[actor]` | — |
| `placeDescription` | `WorldEntityDef.description` | — |
| `time` | `SlotCurrent(world, 时间)` | — |
| `othersPresent` | `ActorPositionCurrent` | 同地点，排除自己 |
| `visibleState` | `SlotCurrent` JOIN `WorldSlotDef` | **只 `VISIBLE`** |
| `visibleItems` | `ItemPlaceCurrent` | 同地点或 `HELD_BY` |
| `recentHere` | `SimulationEvent` | 最近 3 条，`targetKey == 当前地点` |

**关键红线**：`visibleState` **绝不含 `HIDDEN`**（G4）。

### 3.4 知识预算

```rust
pub struct FactBudget {
    pub max_facts: usize,        // 默认 8
    pub max_chars: usize,        // 默认 4000
    pub recent_reserve: usize,   // 默认 2（保证"最近"有位置）
}
```

**选取顺序**：

```
① 最近 2 条（按 sourceOrder DESC）
② 话题命中（FTS 或词法）
③ 按 sourceOrder 补足到 max_facts
④ 累计字数超 max_chars 则停
```

### 3.5 意图的触发条件

```json
{
  "intentKey": "zhoubo-leave",
  "description": "周伯想离开磨房",
  "goal": {"type": "SLOT", "entity": "wheel", "slot": "状态", "value": "转着"},
  "actionId": "move-to-yard",
  "priority": 50,
  "cooldownTurns": 10
}
```

**触发逻辑**：

```rust
fn evaluate_intents(world, state, actor, revision) -> Vec<Event> {
    intents.iter()
        .filter(|i| i.enabled == 1)
        .filter(|i| state.holds_condition(world, &i.goal))
        .filter(|i| cooldown_elapsed(i, revision))
        .max_by_key(|i| i.priority)      // 只触发最高优先级的一个
        .map(|i| execute_intent(i))
        .unwrap_or_default()
}
```

**只触发一个**：避免一次结算产生多个 NPC 行动。

---

## 4. 行为契约

### 4.1 情绪转移（保持不变）

见 `../database/03` 的完整转移表。本模块**不改规则**，只加物化与历史。

### 4.2 感知的一致性

**要求**：NPC 看到的 `visibleState` 必须与真实状态一致。

```rust
// ✅ 正确
let visible = load_visible_slots(conn, wb, br, place)?;
// WHERE visibility = 'VISIBLE'

// ❌ 错误：把所有槽都给
let all = load_all_slots(conn, wb, br, place)?;
```

### 4.3 NNPC 行动的顺序

```
回合开始
  ↓
① 玩家动作结算
  ↓
② 时间推进（如有）
  ↓
③ 情绪衰减
  ↓
④ 评估当前地点 NPC 的意图
      → 触发最多一个
      → 产生 ActorMoved 等事件
  ↓
⑤ 步骤推进
  ↓
⑥ 叙述生成
```

**为什么 NPC 行动在叙述之前**：这样旁白才能写到"周伯站起身往外走"。

### 4.4 记忆写入（指向模块 06）

本模块只负责**产生**记忆事件，不负责存储与检索。

```rust
Event::NpcRemembered {
    actor, player_said, npc_said, stimulus,
    origin: MemoryOrigin,   // ★ 新增：AUTHORED / GENERATED
}
```

---

## 5. 代码生成指导

### 5.1 目录与文件

```
src-tauri/src/services/world_model/
├── npc.rs          # 已有：Mood / react / fade / speaker_context
├── npc_move.rs     # ★新增：MoveActor 与 ActorMoved
├── npc_perceive.rs # ★新增：scene 装配
├── npc_intent.rs   # ★新增：意图评估
└── npc_facts.rs    # ★新增：知识预算
```

### 5.2 关键实现

#### 5.2.1 移动

```rust
pub(crate) fn move_actor(
    world: &WorldDef, state: &WorldState, actor: &str, to: &str,
) -> Result<Event, String> {
    let from = state.actors.get(actor)
        .ok_or_else(|| format!("「{actor}」不在世界里"))?;
    if from == to {
        return Err(format!("「{}」已经在{}", name(world, actor), name(world, to)));
    }
    Ok(Event::ActorMoved { actor: actor.into(), from: from.clone(), to: to.into() })
}
```

#### 5.2.2 感知装配

```rust
pub(crate) fn perceive(
    conn: &Connection, world: &WorldDef, wb: i64, br: i64, actor: &str,
) -> Result<Value, String> {
    let place = current_location(conn, wb, br, actor)?
        .ok_or("不知道这个人在哪")?;

    // 只取 VISIBLE 槽
    let visible = load_visible_slots(conn, wb, br, &place)?;

    // 在场其他人
    let others = load_actors_at(conn, wb, br, &place)?;

    // 最近发生的事（最多 3 条）
    let recent = load_recent_events_at(conn, wb, br, &place, 3)?;

    Ok(json!({
        "place": name(world, &place),
        "placeDescription": entity_description(world, &place),
        "time": current_time(conn, wb, br)?,
        "othersPresent": others,
        "visibleState": visible,
        "visibleItems": load_items_at(conn, wb, br, &place)?,
        "recentHere": recent,
    }))
}
```

**SQL 实现**：

```sql
-- visibleState 只取 VISIBLE
SELECT s.entityKey, s.slotKey, s.value
FROM SlotCurrent s
JOIN WorldSlotDef d ON d.worldbookId=s.worldbookId AND d.entityKey=s.entityKey AND d.slotKey=s.slotKey
WHERE s.worldbookId=?1 AND s.branchId=?2
  AND d.visibility='VISIBLE'
  AND s.entityKey IN (SELECT entityKey FROM WorldEntityDef
                       WHERE worldbookId=?1 AND locationKey=?3);
```

#### 5.2.3 知识预算

```rust
pub(crate) fn select_facts(
    conn: &Connection, wb: i64, br: i64, actor: &str, topic: &str, budget: FactBudget,
) -> Result<Vec<NpcKnownFact>, String> {
    let mut picked = Vec::new();
    let mut chars = 0usize;

    // ① 最近
    for fact in load_recent_facts(conn, wb, br, actor, budget.recent_reserve)? {
        chars += fact.text.chars().count();
        picked.push(fact);
    }

    // ② 话题命中
    if chars < budget.max_chars {
        for fact in search_facts(conn, wb, br, actor, topic, budget.max_facts - picked.len())? {
            let len = fact.text.chars().count();
            if chars + len > budget.max_chars { break; }
            chars += len;
            picked.push(fact);
        }
    }

    // ③ 补足
    if picked.len() < budget.max_facts {
        for fact in filler_facts(conn, wb, br, actor, budget.max_facts - picked.len())? {
            let len = fact.text.chars().count();
            if chars + len > budget.max_chars { break; }
            chars += len;
            picked.push(fact);
        }
    }

    Ok(picked)
}
```

#### 5.2.4 意图评估

```rust
pub(crate) fn evaluate_intents(
    conn: &Connection, world: &WorldDef, state: &WorldState,
    wb: i64, br: i64, revision: i64,
) -> Result<Vec<Event>, String> {
    let place = &state.location;
    let actors = load_actors_at(conn, wb, br, place)?;
    let mut events = Vec::new();

    for actor in actors {
        let intents = load_intents(conn, wb, br, &actor)?;
        let triggerable: Vec<_> = intents.iter()
            .filter(|i| i.enabled == 1 && state.holds_condition(world, &i.goal))
            .filter(|i| cooldown_ok(i, revision))
            .collect();

        if let Some(best) = triggerable.iter().max_by_key(|i| i.priority) {
            if let Some(action) = best.action_id.as_deref() {
                if let Ok(produced) = execute(world, state, action) {
                    events.extend(produced);
                    mark_fired(conn, best.id, revision)?;
                }
            }
        }
    }
    Ok(events)
}
```

### 5.3 参考实现对照

**ElondiaRPG `RELATIONSHIP_MEMORY.md §1`**（关系字段的修改权）：

| 欄位 | 誰可以改 |
|---|---|
| 親密度 | **只由遊戲規則變動**（战斗、事件、主动行动） |
| 外貌 / 關係 / 別名 / 性格 | 玩家编辑 |

**伊甸落地**：

```rust
// ✅ 情绪与关系只能由规则改
NpcMoodCurrent.anger/trust/affinity  ← 只由 react() / fade() / ADJUST_RELATION

// ✅ 描述类字段可以由作者/玩家改
ActorProfile.role/biography/agenda   ← 作者写
ActorProfile.description             ← 可编辑
```

**禁止**：让模型直接改 `NpcMoodCurrent`（`npc_state.rs:2` 已有此原则）。

**Omni-plane 的可借鉴**：`knownBy` 列表（谁能知道某事实）。

伊甸用 `NpcKnownFact` 的 `actorKey` 更简单，但**缺"NPC 之间传递"**。

建议加：

```sql
CREATE TABLE NpcFactShare (
  worldbookId INTEGER, branchId INTEGER,
  factId      TEXT,
  fromActor   TEXT,      -- 谁说的
  toActor     TEXT,      -- 谁听到
  revision    INTEGER,
  PRIMARY KEY (worldbookId, branchId, factId, fromActor, toActor)
);
```

---

## 6. 约定

### 6.1 情绪数值的可见性

| 场合 | 给什么 |
|---|---|
| 玩家 UI | `moodWord`（7 词） |
| NPC 自己的 prompt | 三档词（高/一般/低） |
| 作者/核验 | 完整浮点 |
| 日志 | 变化量（`deltaTrust`） |

**禁止**：向玩家 UI 输出原始浮点（审计 §7.11）。

### 6.2 `recentHere` 的文本化

```
原始事件：ItemMoved(sickle, IN(toolrack) → HELD_BY(xiaoman))
文本化：  "小满从工具架上取走了柴刀"
```

**需要一个事件 → 中文短语的映射函数**。

### 6.3 日志

```
[NPC] zhoubo move millroom→yard rev=17
[NPC] zhoubo mood INSULT anger 0→24 trust 50→38
[NPC] zhoubo perceive place=yard others=[小满] visible=2 recent=3
```

---

## 7. 约束

### 7.1 硬约束

| # | 约束 |
|---|---|
| H1 | `MoveActor` 的目标必须是 LOCATION |
| H2 | `MoveActor` 不能移动玩家 |
| H3 | `visibleState` 只含 `VISIBLE` |
| H4 | 情绪只由规则改，模型不改数值 |
| H5 | 知识选取有预算（条数 + 字数） |
| H6 | 意图一次最多触发一个 |

### 7.2 软约束

| # | 约束 |
|---|---|
| S1 | 单 NPC 同时启用的意图 ≤ 5 |
| S2 | 知识条数 ≤ 8，字数 ≤ 4000 |
| S3 | `recentHere` ≤ 3 条 |

---

## 8. 禁止事项

### ❌ 禁止 1：让 NPC 继续"瞎"

```rust
// ❌ 现状（npc.rs:426）
"scene": {"place": ..., "description": ..., "othersPresent": ..., "time": ...}
// 没有 visibleState
```

**为什么**：你在他面前撬抽屉，他不知道；你点亮灯，他不知道。作者写"你什么时候点的灯"，模型只能编，编了又被 `trim_self_claims` 删掉，玩家看到答非所问。

### ❌ 禁止 2：把 HIDDEN 槽放进感知

```rust
// ❌ 禁止
"visibleState": all_slots  // 包含 HIDDEN
```

**为什么**：G4 红线。HIDDEN 的设计意图是"只能通过材料或陈述得知"。

### ❌ 禁止 3：让模型决定情绪

```rust
// ❌ 禁止
let new_trust = model.suggest_trust_change(...);
```

**为什么**：`npc_state.rs:2` 明确"模型只判断玩家的话是什么，不给数值"。

### ❌ 禁止 4：意图无条件触发

```rust
// ❌ 禁止
for intent in all_intents { execute(intent) }   // 一次触发多个
```

**为什么**：一次结算多个 NPC 行动会让状态跳跃，玩家看不懂"刚才发生了什么"。

### ❌ 禁止 5：知识无上限

```rust
// ❌ 现状（play.rs:22）
let said = unheard.filter(条件成立);   // 全给，无 LIMIT
```

**为什么**：作者写 15 条陈述、条件全成立 → 模型要一次说完 15 条 → 崩格式或截断。

### ❌ 禁止 6：记忆当成世界事实

```rust
// ❌ 禁止
"fact": memory.text   // 记忆是"他说过"，不是"世界为真"
```

---

## 9. 验收标准

### 9.1 功能验收

| # | 项 | 通过条件 |
|---|---|---|
| F1 | NPC 能被移动 | `MoveActor` 后 `ActorPositionCurrent` 更新 |
| F2 | NPC 有感知 | `scene.visibleState` 非空且只含 VISIBLE |
| F3 | `recentHere` 生效 | 玩家撬抽屉后，NPC 的 scene 含"拉开抽屉" |
| F4 | 知识预算 | 20 条知识只选 8 条 |
| F5 | 意图触发 | 条件成立时 NPC 执行动作 |
| F6 | 意图冷却 | 连续两回合不重复触发 |
| F7 | 情绪落库 | `NpcMoodCurrent` 与最后一条事件一致 |

### 9.2 边界验收

| # | 构造 | 期望 |
|---|---|---|
| B1 | 移动到相同地点 | 拒绝 |
| B2 | 移动到不存在的地点 | 建世界时拒绝 |
| B3 | 移动玩家 | 拒绝 |
| B4 | 20 条知识 | 只选 8 条，字符数 ≤ 4000 |
| B5 | 5 个意图同时满足 | 只触发优先级最高的 |
| B6 | NPC 感知自己 | 排除 |
| B7 | HIDDEN 槽 | 不出现在 `visibleState` |

### 9.3 回归验收

| # | 项 |
|---|---|
| R1 | 现有情绪转移表 20 个测试全通过 |
| R2 | `fade()` 只在时间推进时触发 |
| R3 | 存档/读档后情绪与位置一致 |

### 9.4 性能验收

| # | 项 | 阈值 |
|---|---|---|
| P1 | `perceive()`（10 实体） | < 5 ms |
| P2 | `evaluate_intents()`（5 个 NPC） | < 10 ms |
| P3 | `select_facts()`（100 条知识） | < 10 ms |

### 9.5 可执行验证

```bash
cargo test --lib npc::move_actor
cargo test --lib npc::perceive_excludes_hidden
cargo test --lib npc::fact_budget
cargo test --lib npc::intent_priority
cargo test --lib npc_state   # 现有转移表
```

```sql
-- 知识超预算
SELECT actorKey, COUNT(*) FROM NpcKnownFact
WHERE worldbookId=? GROUP BY actorKey HAVING COUNT(*) > 20;

-- 情绪物化落后
SELECT actorKey FROM NpcMoodCurrent m
WHERE EXISTS (SELECT 1 FROM NpcMoodEvent e
  WHERE e.actorKey=m.actorKey AND e.afterTrust <> m.trust);
```

---

## 10. 迁移与参考

### 10.1 从现状怎么过来

```
第 1 步：加 ActorMoved 事件 + MoveActor 效果（不改现有）
第 2 步：state.actors 开始可更新
第 3 步：加 ActorPositionCurrent，从事件回填
第 4 步：加 perceive()，scene 增加字段
第 5 步：加 NpcKnownFact，从 statements 迁移
第 6 步：加 NpcIntent（可选，按世界启用）
```

**每步独立可回滚。**

### 10.2 参考项目做法

**Elondia 的关系记忆**：共同记忆六字段（时间/地点/参与人/简述/重要程度/钉选），伊甸可直接借用为 `NpcMemory` 的结构。

**Omni 的记忆可见性**：`playerKnown` 显式 + `discovery.evidence` 强制，伊甸应移植到模块 05。

---

*下一份：`05-知识可见性与防全知.md`*
