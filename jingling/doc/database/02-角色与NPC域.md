# 02 · 角色与 NPC 域

> `Actor` 的单表结构如何导致「知识后门」与「身份双写」
> 情绪与好感度另见 `03-情绪与好感度专章.md`

---

## 1. 现状

```sql
-- db/mod.rs:137
CREATE TABLE Actor (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId    INTEGER NOT NULL,
  name           TEXT NOT NULL,
  role           TEXT,
  biography      TEXT,
  profile        TEXT NOT NULL DEFAULT '{}',   -- ★大杂烩
  statusSnapshot TEXT,
  resources      TEXT,
  isPlayable     BOOLEAN NOT NULL DEFAULT 0,
  createdAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
```

一个 `profile` 列里塞了什么（`commands/narrative/npc_runtime.rs` 与 `npc_dialogue.rs` 实际读取的键）：

```json
{
  "role":         "磨坊主",
  "biography":    "守着这座磨坊三十年…",
  "agenda":       "让学徒自己学会照看水渠。",
  "motivation":   "赶在晌午前把今天的麦子磨完。",
  "knownFacts":   ["雨后闸口常被树枝堵住", "…"],       // ★知识
  "npcTraits":    {"reactivity": 0.5, "forgiveness": 0.5},
  "secrets":      ["…"],                                // ★秘密
  "currentForm":  "…", "bodyForm": "…", "appearance": "…",
  "pronouns":     "…", "tags": ["…"],
  "relationshipHints": ["…"],
  "emotion":      {"anger": 0, "fear": 0, "warmth": 50} // ★状态
}
```

**身份、知识、秘密、性情、外观、情绪——八类语义挤在一个 TEXT 里。**

---

## 2. 问题

### 2.1 知识后门：`profile.knownFacts`

这是旧路径里被专门防过的一个点。`npc_dialogue.rs:350-355`：

```rust
// Knowledge has one canonical, budgeted source. A nested copy must not bypass
// retrieval or override a branch's newer root knownFacts; all other traits stay.
let mut profile = npc.payload.get("profile").cloned().unwrap_or(Value::Null);
if let Some(profile) = profile.as_object_mut() {
    profile.remove("knownFacts");     // ★必须手动剥掉
}
```

为什么要手动剥？

因为 `knownFacts` 有**两个可能的存放位置**（`npc_runtime.rs:39-48`）：

```rust
let (source, path) = if let Some(source) = npc.payload.get("knownFacts") {
    (source, "/knownFacts")                    // 根级优先
} else {
    (npc.payload.pointer("/profile/knownFacts").unwrap_or(&Value::Null),
     "/profile/knownFacts")                    // 否则读 profile 里的
};
```

**同一个概念两个位置，就得靠代码记得剥。** 一旦某条路径忘了剥，`profile` 整块进 prompt，全部知识无预算、无检索、无披露控制地泄露。

这是"字段定义不清 → 代码承担纪律 → 纪律必然失守"。

### 2.2 身份双写

`role` 与 `biography` **同时**有独立列和 `profile` 里的键。

`npc_dialogue.rs:356-366` 装配时：

```rust
strip_authored_knowledge(&json!({
    "entityKey": npc.entity_key, "name": npc.name,
    "role": npc.payload.get("role"),                    // ← 从 payload 取
    "biography": npc.payload.get("biography"),          // ← 从 payload 取
    "profile": profile,                                  // ← 又有 profile
    ...
}))
```

而 `Actor` 表的 `role` / `biography` 列在别处也被读（`generation.rs:2685-2686`）：

```rust
playable_actor_name: actor.name.clone(),
playable_actor_role: actor.role.clone(),
playable_actor_biography: actor.biography.clone(),
```

**列值来自哪一份？取决于读的地方。** 两处不一致时没有机制发现。

### 2.3 没有 NPC 位置

NPC 在哪，旧路径存在 `SimulationRelation`（`ACTOR_AT`），新路径存在 `WorldState.actors`（由 `WorldEvent` 推导）。

两套都不在 `Actor` 表里。于是"列出在灯室的所有人"必须：

- 旧：JOIN `SimulationRelation` + `SimulationEntity`
- 新：全量重放事件

而 `view()` 每次都要做（`model_play.rs:282`）。

### 2.4 情绪状态无处安放

`Profile.emotion` 是遗留位置。现在的 `Mood` 通过 `NpcMoodChanged` 事件推导，**没有任何当前值表**。

详见 `03-情绪与好感度专章.md`。

### 2.5 `statusSnapshot` / `resources` 语义不明

两列都没有注释，实际用途：

- `statusSnapshot`：旧路径写"玩家可见状态"
- `resources`：玩家资源（体力等）

一个叫 snapshot 却是主表列，一个叫 resources 却在 Actor 而不是世界。

---

## 3. 优化设计

### 3.1 拆成四张表

```
Actor            身份（谁）
  ├─ ActorProfile    资料（是什么人）
  ├─ NpcTrait        性情（反应多大）
  └─ ActorPosition   位置（在哪）        ← 当前值，物化
       └─ 真相源仍是 SimulationEvent
```

### 3.2 主表

```sql
CREATE TABLE Actor (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  actorKey      TEXT NOT NULL,                -- 稳定 key，与事件对齐
  name          TEXT NOT NULL,
  isPlayable    INTEGER NOT NULL DEFAULT 0,
  appearance    TEXT,                          -- JSON: {currentForm, bodyForm, pronouns, ...}
  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, actorKey),
  CHECK (isPlayable IN (0,1))
);

CREATE INDEX idx_actor_playable ON Actor(worldbookId, isPlayable);
```

**删掉的列**：`role` / `biography`（进 `ActorProfile`）、`profile`（拆分）、`statusSnapshot`（废弃）、`resources`（进玩家状态表）。

**保留的**：`name`、`actorKey`、`isPlayable`、`appearance`。

`appearance` 是唯一留在主表的 JSON——它天然是"一组外观字段"，且**旧路径只放行这 4 个键**（`npc_dialogue.rs:345`）：

```rust
// Explicit appearance only. Player biography, secrets, resources and narrator summaries stay out.
for key in ["currentForm", "bodyForm", "appearance", "pronouns"] { ... }
```

既然规则就是"只给外观"，那把它独立成一列，**白名单变成结构本身**，不再需要代码记得只取 4 个键。

### 3.3 资料表

```sql
CREATE TABLE ActorProfile (
  actorId       INTEGER PRIMARY KEY,           -- → Actor.id
  worldbookId   INTEGER NOT NULL,
  role          TEXT,
  biography     TEXT,
  agenda        TEXT,       -- ★私下的打算，只在本人视角出现
  motivation    TEXT,       -- 玩家的动机，只给玩家
  description   TEXT,       -- 公开描述（与 WorldEntityDef.description 保持一致）
  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updatedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
```

**关键：`agenda` 与 `motivation` 分成两列。**

| 列 | 谁看 |
|---|---|
| `agenda` | **只有这个 NPC 自己**（`npc.rs:428` 的 `privateAgenda`） |
| `motivation` | **只有玩家**（`model_play.rs:246` 的 `playerDetail.motivation`） |
| `role` / `biography` / `description` | 公开 |

现在它们都在一个 `profile` JSON 里，靠代码挑选。拆成列后，"谁能看"由**列的选择**决定，不靠记忆。

### 3.4 性情表

```sql
CREATE TABLE NpcTrait (
  actorId       INTEGER PRIMARY KEY,           -- → Actor.id
  worldbookId   INTEGER NOT NULL,
  reactivity    REAL NOT NULL DEFAULT 0.5,     -- 反应多大
  forgiveness   REAL NOT NULL DEFAULT 0.5,     -- 多容易消气

  CHECK (reactivity  BETWEEN 0.0 AND 1.0),
  CHECK (forgiveness BETWEEN 0.0 AND 1.0)
);
```

对应 `npc.rs:51-58`：

```rust
pub(crate) struct Traits {
    #[serde(default = "half")] pub reactivity: f64,
    #[serde(default = "half")] pub forgiveness: f64,
}
```

**`CHECK` 约束**替代 `bounded_number()` 的运行时 clamp：

```rust
fn bounded_number(value: &Value, key: &str, default: f64, min: f64, max: f64) -> f64 {
    value.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
        .unwrap_or(default).clamp(min, max)
}
```

运行时 clamp 只能"纠正"，不能"拒绝"。数据库 `CHECK` 直接拒绝写入越界值——如果世界定义里有 `reactivity: 5.0`，建世界时就报错，而不是运行时静默变成 1.0。

> `npc.rs:242` 注释：「Read only explicit numeric traits; never infer stable personality from the latest dialogue.」
> 独立成表正好强化这条：**性情是定义，不是从对话推出来的**。

### 3.5 知识表（防后门的关键）

```sql
CREATE TABLE NpcKnownFact (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  actorKey      TEXT NOT NULL,
  factId        TEXT NOT NULL,                 -- 稳定 id
  text          TEXT NOT NULL,                 -- 条目原文（保持否定/条件/不确定性）
  sourceOrder   INTEGER NOT NULL DEFAULT 0,     -- ★原始顺序，不按相关性重排
  disclosable   INTEGER NOT NULL DEFAULT 0,     -- ★默认不可主动披露
  createdAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  UNIQUE(worldbookId, branchId, actorKey, factId)
);

CREATE INDEX idx_knownfact_actor ON NpcKnownFact(worldbookId, branchId, actorKey);
```

**这张表直接消灭 §2.1 的后门问题**：

| 现在 | 拆表后 |
|---|---|
| 知识可能在根级 `knownFacts`，也可能在 `profile.knownFacts` | **只有一个位置**：`NpcKnownFact` |
| 代码必须记得 `profile.remove("knownFacts")` | 不需要——`NpcKnownFact` 按 `actorKey` 精确查 |
| 无条数上限 | `LIMIT 8`（对应 `KNOWLEDGE_FACT_LIMIT`） |
| 无字数上限 | `SUM(LENGTH(text))` 或应用层累计 |
| 无披露控制 | `disclosable` 列 |

`sourceOrder` 的重要性来自 `npc_runtime.rs:52` 的注释：

> `"order":"original_source_order_not_relevance_or_event_time"`

**原始顺序是刻意的**——防止按"相关性"重排后把最敏感的一条排到最前面。

`disclosable` 对应旧路径的 `disclosableFact`（`npc_dialogue.rs:649-662`）：

> 本轮 disclosableFact 是作者在当前交谈目标中已开放、且属于你本人知识的一条线索。……这一许可只覆盖 disclosableFact，不代表全部 knownFacts 公开。

### 3.6 位置表（物化）

```sql
CREATE TABLE ActorPositionCurrent (
  worldbookId   INTEGER NOT NULL,
  branchId      INTEGER NOT NULL,
  actorKey      TEXT NOT NULL,
  locationKey   TEXT,                          -- NULL = 不在任何地点（离场/已死）
  revision      INTEGER NOT NULL,              -- 最后更新它的事件 seq
  updatedAt     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,

  PRIMARY KEY (worldbookId, branchId, actorKey)
);

CREATE INDEX idx_actorloc ON ActorPositionCurrent(worldbookId, branchId, locationKey);
```

**索引 `idx_actorloc` 的意义**：现在"列出灯室里的所有人"要遍历 `world.entities` 再逐个 `location_of`（`model_play.rs:282-283`）。有了这张表：

```sql
SELECT a.* FROM Actor a
JOIN ActorPositionCurrent p ON p.worldbookId=a.worldbookId AND p.actorKey=a.actorKey
WHERE p.branchId=? AND p.locationKey=?;
```

**物化表与事件的一致性**：`revision` 记最后改变它的事件 seq。恢复时用 `SELECT MAX(seq) FROM SimulationEvent` 比对，不一致就重放修正。这比"每次全量重放"便宜得多。

---

## 4. 每个 NPC 的完整记录形状

一个 NPC 在数据库里的全貌（以河湾磨坊的周伯为例）：

```
Actor
  id=2  worldbookId=1  actorKey="zhoubo"  name="周伯"
  isPlayable=0  appearance=NULL

ActorProfile
  actorId=2  role="磨坊主"
  biography="守着这座磨坊三十年，哪里出毛病一听声音就知道。"
  agenda="让学徒自己学会照看水渠。"        ← 只有他知道
  motivation=NULL                          ← 这是玩家字段
  description="头发花白的磨坊主。"

NpcTrait
  actorId=2  reactivity=0.5  forgiveness=0.5

NpcKnownFact  (branchId=1)
  factId="f1"  text="雨后上游闸口常被树枝堵住，水下就不来"
  sourceOrder=0  disclosable=1
  factId="f2"  text="工具架上有柴刀"
  sourceOrder=1  disclosable=0

NpcMoodCurrent          ← 见 03
  anger=0  fear=0  warmth=50  trust=50  affinity=50
  apologyCount=0  repairBudget=0

ActorPositionCurrent
  locationKey="millroom"

WorldStatementDef       ← 定义表，见 01
  statementId="zhoubo-sluice"  actorKey="zhoubo"
  text="雨后上游闸口常被树枝堵住，水下不来，水轮就不转。工具架上有柴刀。"
  whenConditions=[]
```

**六张表，六个职责，互不越界。**

---

## 5. 迁移映射

| 现有 | 新 | 说明 |
|---|---|---|
| `Actor.role` | `ActorProfile.role` | 移列 |
| `Actor.biography` | `ActorProfile.biography` | 移列 |
| `Actor.profile.agenda` | `ActorProfile.agenda` | 移列 |
| `Actor.profile.motivation` | `ActorProfile.motivation` | 移列 |
| `Actor.profile.npcTraits` | `NpcTrait` | 拆表 |
| `Actor.profile.knownFacts` | `NpcKnownFact` | **★拆表（关键）** |
| `Actor.profile.emotion` | `NpcMoodCurrent`（03） | 拆表 |
| `Actor.profile.secrets` | `NpcSecret` 或 `WorldSecret` | 拆表 |
| `Actor.profile.{currentForm,bodyForm,appearance,pronouns,tags,...}` | `Actor.appearance` | 合并 |
| `Actor.statusSnapshot` | 废弃（进 `SimulationEntityState`） | 删 |
| `Actor.resources` | 玩家状态表（04） | 移走 |
| `WorldEntityDef.profile` | `ActorProfile` | 由 01 拆出 |

### 迁移期的双写要点

`profile` 列**不要立刻删**。先加新表，双写，跑一段验证，再删列。顺序：

```
1. 建新表
2. 迁移脚本：从 profile 解出各字段，写入新表
3. 代码改为读新表（profile 只读不写）
4. 全量验证：随机抽 20 个世界，比对旧读法/新读法结果一致
5. 置 profile 为只读注释列（保留一个版本周期）
6. 删除 profile 列
```

---

## 6. 与审计文档的对应

| 审计条目 | 本文件的修复 |
|---|---|
| §7.4 NPC 世界感知为零 | 不是本域能解决的（需 `scene.visibleState`，见 04） |
| 旧路径 `knownFacts` 双位置后门 | `NpcKnownFact` 单一定义位置 |
| 旧路径手动 `profile.remove("knownFacts")` | 不再需要 |
| 知识无预算 | `LIMIT` / `SUM(LENGTH)` |
| 知识无披露控制 | `disclosable` 列 |
| 性情靠运行时 clamp | `CHECK` 约束 |
| "列出在场所有人"要全量重放 | `ActorPositionCurrent` + 索引 |
| `agenda` / `motivation` 混装 | 分列，按列选择可见性 |

---

*下一份：`03-情绪与好感度专章.md`*
