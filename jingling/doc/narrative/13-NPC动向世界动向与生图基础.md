# 13 · NPC 动向、世界动向与生图基础审计

> 三个问题：
> ① NPC 会自己动吗？
> ② 世界会自己变吗？
> ③ 将来生图，现在的数据够用吗？

---

## 1. 先给结论

| 问题 | 结论 |
|---|---|
| NPC 动向 | **几乎为零。** 位置永不改变，只有情绪/关系/记忆/陈述四个维度会动，且全部由玩家触发 |
| 世界动向 | **单向驱动。** 所有变化都由玩家动作产生，唯一的自发机制是情绪随时间衰减 |
| 生图基础 | **有骨架，没肉。** 五个维度（谁/在哪/何时/什么心情/在做什么）都有，但缺视觉层、构图、风格、一致性锚点 |

三个问题的共同根因：**系统只建模了"状态"，没建模"演化"。**

---

# 第一部分 · NPC 动向

## 2. 什么会变，什么不会变

### 2.1 全维度清单

| 维度 | 会变吗 | 由谁触发 | 存储 |
|---|---|---|---|
| **位置** | ✗ **永不** | — | `state.actors`，只在 `initial()` 写一次 |
| **情绪**（anger/fear/warmth） | ✓ | 玩家对话刺激 / 时间衰减 | `NpcMoodChanged` 事件 |
| **关系**（trust/affinity） | ✓ | 同上 | 同上 |
| **私有记忆** | ✓ | 每次交谈后 | `NpcRemembered` 事件 |
| **已说陈述** | ✓ 单向 | 条件成立后说出，不重复 | `StatementHeard` 事件 |
| **知识** | ✗ 初始固定 | — | 定义里的 `statements` |
| **外观** | ✗ | — | `description` 静态文本 |
| **服装** | ✗ 无此概念 | — | — |
| **身体状态**（伤/累/病） | ✗ 无此概念 | — | — |
| **目标/意图** | ✗ 无此概念 | — | `profile.agenda` 只是文本 |
| **状态槽** | △ 技术上可定义 | 只有作者写效果才变 | `EntityDef.slots` |

**十个维度，只有四个会动。其中两个（记忆、陈述）是记录型，不是行为型。**

### 2.2 位置永不改变的证据

```rust
// engine.rs:37-41  initial() —— 唯一写入点
if entity.kind == EntityKind::Actor && entity.key != world.player {
    if let Some(location) = &entity.location {
        state.actors.insert(entity.key.clone(), location.clone());
    }
}
```

```rust
// engine.rs:54-81  apply() —— 没有任何分支碰 actors
Event::Arrived { location } => self.location = location.clone(),   // ← 只改玩家
Event::SlotChanged { .. } => { ... }      // 槽
Event::ItemMoved { .. } => { ... }        // 物品
Event::NpcMoodChanged { .. } => { ... }   // 情绪
// 没有 ActorMoved
```

```rust
// engine.rs:101  location_of() —— 只读
EntityKind::Actor => self.actors.get(key).cloned(),
```

**没有任何事件能让一个 NPC 从一个地点移动到另一个地点。**

设计文档 §4.14 承认：

> NPC 行动（立场，后续另立设计）

### 2.3 后果：NPC 是"对话终端"，不是"角色"

| 玩家期待 | 实际 |
|---|---|
| 周伯在院子里忙，你走过去他抬头 | 周伯永远在磨房，永远同一个姿势 |
| 你说了难听的话走开，他追出来 | 他不动，只有情绪数值变了 |
| 天黑了，NPC 各自回家 | 没有人回家 |
| 两个 NPC 聊天 | 不可能发生 |
| NPC 主动找你 | 不可能发生 |
| 你偷东西，NPC 看见并阻止 | **做不到**（没有"看见"机制，也没有移动） |

**最刺眼的一条"看见"**：

系统有 `ContentsSeen` 事件，但那是**玩家**看到容器内容。**NPC 没有"看见"的概念**：

```rust
// npc.rs:412  speaker_context 的 scene 只有四个字段
"scene": {
    "place": name(&here),
    "description": ...,          // 地点描述
    "othersPresent": others,     // 在场者的名字
    "time": ...,
}
```

**NPC 不知道玩家在他面前做了什么。**

你在他面前撬开抽屉，他的 `scene` 里没有任何变化。

### 2.4 唯一的"自发"：情绪衰减

```rust
// npc.rs:333-342
pub(crate) fn fade(world, state, segments) -> Vec<Event> {
    state.npcs.iter().filter_map(|(actor, before)| {
        let calming = 0.5 + traits_of(world, actor).forgiveness.clamp(0.0, 1.0);
        let mut after = *before;
        after.anger -= 8.0 * calming * segments as f64;
        after.fear  -= 8.0 * calming * segments as f64;
        ...
    }).collect()
}
```

**但 `fade()` 只在 `time_passes()` 里被调用，而时间只在移动或显式效果时推进。**

所以：**如果玩家一直站着说话，NPC 的怒气永远不会消。**

这已经不叫"自发"，叫"跟着玩家走"。

## 3. 缺什么

### 3.1 四个层次

```
层次 1：NPC 能移动               ← 完全没有
层次 2：NPC 能感知               ← 完全没有（不知道玩家做了什么）
层次 3：NPC 有意图并主动行动      ← 完全没有
层次 4：NPC 之间交互             ← 完全没有
```

**这四层全部缺失。** 设计文档把它们都推给了"后续另立设计"。

### 3.2 最小可行方案（层次 1+2）

不需要完整 AI，只需要两张表和一个规则：

```sql
-- ① NPC 移动事件（复用 ItemMoved 的模式）
Event::ActorMoved { actor: String, from: String, to: String }

-- ② 效果类型
EffectKind::MoveActor { actor: String, to: String }

-- ③ 条件：NPC 在不在场
Condition::ActorAt { actor: String, location: String }
```

有了这三样，作者就能写：

```json
{
  "verb": "OPERATE", "target": "bell", "label": "敲钟",
  "effects": [
    {"type": "MOVE_ACTOR", "actor": "zhoubo", "to": "yard"}
  ]
}
```

——「敲钟，周伯从磨房出来」。

**这是最便宜的"NPC 动向"，一条效果就够了。**

### 3.3 感知层（层次 2）

给 `speaker_context` 的 `scene` 加：

```json
"scene": {
  "place": "磨房",
  "visibleState": [{"thing":"灯座","state":"亮"},{"thing":"抽屉","state":"拉开"}],
  "visibleItems": ["桌上的信"],
  "othersPresent": ["小满"],
  "recentHere": ["你刚拉开抽屉", "你点亮了灯"],    // ★本回合在这个地点发生的事
  "time": "晌午"
}
```

`recentHere` 是关键——它让 NPC 能说「你刚才翻我抽屉做什么」。

数据来源：`SimulationEvent` 里 `targetKey == 当前地点` 的最近几条，按 `revision` 倒序取 3 条。

**这不需要新的物理，只需要一个查询。**

---

# 第二部分 · 世界动向

## 4. 什么会变

### 4.1 世界状态的变化源

| 维度 | 会变吗 | 触发源 | 自发？ |
|---|---|---|---|
| 地点状态槽（门/灯/闸） | ✓ | 玩家动作效果 | ✗ |
| 物品位置 | ✓ | 玩家动作效果 | ✗ |
| 玩家位置 | ✓ | 玩家 `GO` | ✗ |
| 时间 | △ | 移动 / `AdvanceTime` | ✗ |
| 章节进度 | ✓ | 步骤条件成立 | ✗ |
| 材料揭示 | ✓ | 玩家动作效果 | ✗ |
| 地点解锁 | ✓ | 玩家动作效果 | ✗ |
| 资源 | ✓ | 玩家动作效果 | ✗ |
| **情绪衰减** | ✓ | 时间推进 | **✓ 唯一** |
| 天气 | ✗ | — | — |
| NPC 位置 | ✗ | — | — |
| 物品自然损耗 | ✗ | — | — |
| 火/水/风传播 | ✗ | — | — |
| 植物/动物 | ✗ | — | — |
| 建筑损坏 | ✗ | — | — |

### 4.2 所有变化都是"玩家动作的返回值"

```
玩家动作 → execute() → Vec<Event> → apply() → WorldState
                ↑
        （没有别的入口）
```

**除了 `fade()`，没有任何代码路径能在玩家没动作时产生事件。**

代码证据：`append_events` 的调用方只有 `append_turn`（`store.rs:241`），而 `append_turn` 只被 `commit_turn` 调用（`model_play.rs:934`），`commit_turn` 只被 `model_play_turn` 调用。

**整条链路只有一个入口：玩家提交。**

### 4.3 README 与实际的不一致

README 写：

> **世界局势** 会随着玩家行为和**系统事件**持续演化

**"系统事件"是什么？**

搜索全部代码，唯一符合"系统生成的事件"的是：

```rust
// npc.rs:340
Event::NpcMoodChanged { ..., stimulus: "TIME".into(), ... }
```

**只有一个。**

这不能叫"持续演化"。

## 5. 缺什么

### 5.1 "世界在动"的三种最低表达

| 表达 | 现在 | 最低实现 |
|---|---|---|
| **时间流逝带来变化** | 只有情绪衰减 | 每个回合默认推进一个时间段 |
| **NPC 自主行动** | 无 | 见 §3.2 |
| **环境周期**（昼夜/天气/潮汐） | 无 | `TimeDef` 必填 + 每段有 `ambient` 描述 |

### 5.2 最便宜的"世界在动"：定时事件

```sql
-- 世界级定时效果：每 N 个回合触发一次
CREATE TABLE WorldTickEffect (
  worldbookId INTEGER, branchId INTEGER,
  everyTurns  INTEGER NOT NULL,      -- 每几回合
  effect      TEXT NOT NULL,         -- EffectKind JSON
  lastFired   INTEGER DEFAULT 0      -- 上次触发的 turn seq
);
```

配合 `commit_turn`：

```rust
let turn_seq = current_turn_seq;
for tick in load_ticks(wb, br)? {
    if turn_seq % tick.every_turns == 0 && turn_seq != tick.last_fired {
        events.extend(apply_tick(tick)?);
    }
}
```

**这样作者能写「每 5 回合，灯油少一点」，世界就开始自己动了。**

### 5.3 为什么现在没有

不是技术难，是**设计取向**：

> 事实只在状态里（原则 1）
> 动作声明效果（原则 2）

自发事件不来自"动作"，破坏了原则 2 的纯粹性。

**但原则 2 的本意是"叙述不能改状态"，不是"只有玩家能改状态"。** 系统事件（时间、NPC 行动）本来就是合法的状态变更源，只是没实现。

---

# 第三部分 · 生图基础

## 6. M5 设计的变量绑定

项目自己的规划（`docs/多模态生成流与角色表现架构.md` §5）：

> 在伊甸把"**NPC 外貌、当前服装、情绪、场景、参考图、种子**"等变量绑定到实际节点输入。

六个变量。逐个对照现有数据：

| # | M5 要求 | 系统现在有 | 质量 | 判定 |
|---|---|---|---|---|
| 1 | **NPC 外貌** | `profile.appearance` / `description` / `currentForm` / `bodyForm` | 散文文本 | △ 有但不可直接用 |
| 2 | **当前服装** | **无此概念** | — | ✗ **缺失** |
| 3 | **情绪** | `moodWord`（7 种）+ 5 个数值 | 离散词 | ✓ 可用 |
| 4 | **场景** | `location.name` + `description` + `time` | 散文 + 可选时间 | △ 有但不可直接用 |
| 5 | **参考图** | **无资产系统**（M5 才有） | — | ✗ 缺失（设计内） |
| 6 | **种子** | **无** | — | ✗ 缺失 |

**六项里：1 项可用、2 项"有但需转换"、3 项完全缺失。**

## 7. 好消息：五维度骨架齐全

生图提示词本质需要回答五个问题。逐个检查：

| 问题 | 对应数据 | 有没有 |
|---|---|---|
| **谁在画面里？** | `present[]`（在场实体，含 kind/name/description/mood） | ✓ |
| **他们在哪？** | `state.location` + `location.description` | ✓ |
| **什么时候？** | `state.slot(TIME_ENTITY, TIME_SLOT)` | ✓（可选） |
| **什么心情？** | `present[].mood`（7 词） | ✓ |
| **在做什么？** | `ActionPerformed{verb, target}` + `thisTurn.action` | ✓ |

**五个维度全都有。** 这是很好的基础——比"从一段散文里猜"强得多。

## 8. 坏消息：缺的是"视觉层"

### 8.1 散文不是提示词

现在的 `description`：

```
"头发花白的磨坊主。"
"石磨占了大半间屋子，墙外就是水轮。"
```

生图需要的是：

```
"elderly Chinese man, 60s, white hair, weathered face, deep wrinkles,
 wearing a faded blue linen shirt, standing beside a large stone mill,
 warm afternoon light from a side window, dust motes in air,
 medium shot, three-quarter view"
```

**差距在四个地方：**

| 差距 | 说明 |
|---|---|
| **语言** | 中文散文 → 英文标签（多数模型） |
| **颗粒度** | "花白" → "white hair, salt-and-pepper, receding hairline" |
| **可渲染性** | "守了三十年" → 不可画，要转成"deep wrinkles, calloused hands" |
| **稳定性** | 同一段文字每次理解不同 → 同一角色每张图不一样 |

**第四条最致命**：没有视觉一致性锚点，生成的图不能当"同一个角色的立绘"用。

### 8.2 没有构图概念

现在完全不知道：

- 景别（特写 / 中景 / 全景）
- 视角（平视 / 俯视 / 仰视）
- 构图（居中 / 三分 / 过肩）
- 谁在焦点

**`present[]` 只是"在场名单"，不是"画面构图"。**

三个人在场，画谁？画几个人？

### 8.3 没有风格控制

没有一个字段能表达"这个世界的画风"。

`meta.genre` 是 `"乡村日常"`——这不是画风。

**结果：每个世界生成的图风格随机。**

### 8.4 光照只有"时间段"

`TimeDef.phases` 可以是 `["清晨","晌午","入夜"]`。

映射到光照需要一张表（见 §9.2），现在没有。

而且——**时间是可选的**。没启用时间的世界，连这个都没有。

### 8.5 NPC 不动 → 场景锁死

这是最根本的限制，与第一部分直接相关。

```
周伯永远在磨房
  → 你能生成的图只有"磨房里的周伯"
  → 做不出"周伯在院子里"、"周伯追出来"
  → 角色立绘的"场景变体"永远只有一张背景
```

**生图功能的丰富度，直接受限于 NPC 能动多少。**

## 9. 可落地的方案：视觉投影层

### 9.1 核心思路

**不需要新物理，只需要一张映射表。**

现有五个维度已经够，缺的是"翻译"。

```rust
fn project_visual(world: &WorldDef, state: &WorldState, turn: &Turn) -> VisualPrompt
```

### 9.2 映射表（手工可写，不需要模型）

#### 情绪 → 表情

| moodWord | expression |
|---|---|
| 恼火 | `angry, furrowed brows, tight lips` |
| 害怕 | `fearful, wide eyes, tense shoulders` |
| 有点恼火 | `slightly annoyed, narrowed eyes` |
| 有点不安 | `uneasy, glancing sideways` |
| 戒备 | `wary, guarded expression, stiff posture` |
| 亲近 | `warm smile, relaxed, soft eyes` |
| 平静 | `calm, neutral expression` |

#### 时间段 → 光照

| time | lighting |
|---|---|
| 清晨 | `soft morning light, cool blue tones, long shadows` |
| 上午 | `bright daylight, clear` |
| 晌午 | `harsh overhead sunlight, high contrast` |
| 下午 | `warm golden light, side-lit` |
| 傍晚 | `golden hour, orange sky, rim light` |
| 入夜 | `dim moonlight, warm lantern glow, deep shadows` |
| 深夜 | `almost dark, single light source, heavy shadows` |

#### 动词 → 姿态

| verb | pose |
|---|---|
| `GO` | `walking, mid-stride` |
| `LOOK` | `looking at something, head turned` |
| `SEARCH` | `bending over, rummaging, hands busy` |
| `READ` | `holding a document, eyes down` |
| `TALK` | `facing another person, gesturing` |
| `USE` | `hands working with a tool` |
| `OPERATE` | `both hands on a mechanism` |
| `TAKE` | `reaching out, grasping` |
| `PUT` | `placing something down` |
| `GIVE` | `extending hand toward another` |
| `REST` / `WAIT` | `sitting, idle` |

#### 状态槽 → 视觉细节

```json
{"entity":"lamp","slot":"lit","value":"亮"}  →  "oil lamp is lit, warm flame"
{"entity":"gate","slot":"位置","value":"拉起"} →  "the sluice gate is raised"
{"entity":"wheel","slot":"状态","value":"转着"} → "the water wheel is turning, water splashing"
```

**这张表需要作者为每个状态槽写一次「视觉化短语」。**

可以放在 `SlotDef` 里：

```json
{"key":"lit","values":["熄","亮"],"initial":"熄",
 "visual":{"熄":"unlit lamp, dark wick","亮":"oil lamp burning, warm glow"}}
```

### 9.3 输出结构

```json
{
  "schema": "visual/v1",
  "subjects": [
    {
      "entityKey": "zhoubo",
      "role": "main",
      "appearance": "elderly Chinese man, 60s, white hair, weathered face, deep wrinkles",
      "clothing": "faded blue linen shirt, cloth apron",
      "expression": "slightly annoyed, narrowed eyes",
      "pose": "both hands on a mechanism",
      "position": "center"
    }
  ],
  "setting": {
    "location": "an old water mill interior, large stone millstone, wooden beams",
    "time": "harsh overhead sunlight, high contrast",
    "stateDetails": ["the sluice gate is raised", "the water wheel is turning"],
    "atmosphere": "dust motes in air, warm and busy"
  },
  "composition": {"shot": "medium shot", "angle": "eye level", "rule": "rule of thirds"},
  "style": {"preset": "realistic", "palette": "warm earth tones"},
  "negative": "text, watermark, extra fingers, deformed hands"
}
```

### 9.4 那 6 个缺失变量怎么补

| 缺失 | 补法 | 成本 |
|---|---|---|
| **服装** | `ActorProfile.clothing` 字段（一句话描述） | 低（加一列） |
| **参考图** | M5 资产系统（设计内，未做） | 中 |
| **种子** | 由 `worldbookId + branchId + turnId` 哈希生成 | 低 |
| **外貌标签** | 作者写 `appearancePrompt`（英文标签），或一次 LLM 转换后缓存 | 中 |
| **风格** | `WorldModel.stylePreset` 字段 | 低 |
| **构图** | 由 `present.length` 推导（1 人=中景，2 人=双人构图，0 人=空镜） | 低 |

**六项里四项是"加一列"，一项是设计内待做，一项是哈希。**

## 10. 现在能不能出图？

**分场景评估：**

| 目标 | 现在可行 | 质量 | 缺什么 |
|---|---|---|---|
| **场景空镜**（地点+时间+状态） | ✓ 可以 | 中 | 风格、构图 |
| **单人半身像**（角色+情绪） | △ 勉强 | 低 | 外观标签、服装、一致性锚点 |
| **角色立绘**（固定形象） | ✗ 不行 | — | 视觉一致性（每张都不一样） |
| **多人在场**（谁画进去） | ✗ 不行 | — | 构图规则 |
| **动作瞬间**（正在做什么） | △ 勉强 | 低 | 姿态映射未实现 |
| **情绪变体**（同一角色 7 种表情） | ✗ 不行 | — | 一致性锚点 |
| **场景变体**（同一角色不同地点） | ✗ 不行 | — | **NPC 不能移动** |

### 10.1 最关键的三个障碍

按影响排序：

| # | 障碍 | 说明 |
|---|---|---|
| 1 | **视觉一致性** | 同一角色多张图不一致 → 无法做"立绘" |
| 2 | **NPC 不能移动** | 场景锁死 → 无法做变体 |
| 3 | **外观在散文里** | 模型每次理解不同 → 加剧第 1 条 |

**第 1 和第 3 是同一个问题**：没有稳定的"角色视觉卡"。

### 10.2 视觉一致性怎么解

行业标准做法是 **character sheet + reference image + fixed seed**：

```
① 作者（或一次性生成）为每个 NPC 定一张"角色卡"：
   - 英文标签描述（不变）
   - 1–3 张参考图（不变）
   - 固定 seed 范围

② 每次生图：
   - 用同一张角色卡
   - 只变表情/姿态/场景
   - 因 IP-Adapter / reference 保持一致性
```

**系统现在缺的就是 ①。**

好在①是**一次性工作**：作者建世界时为每个 NPC 写一次。

这可以落成：

```sql
CREATE TABLE ActorVisualCard (
  actorKey      TEXT PRIMARY KEY,
  worldbookId   INTEGER NOT NULL,
  appearancePrompt TEXT NOT NULL,   -- "elderly Chinese man, 60s, ..."
  clothingPrompt   TEXT,            -- "faded blue linen shirt"
  referenceAssetId TEXT,            -- M5 资产
  seedBase      INTEGER,            -- 固定种子
  loraName      TEXT,
  loraWeight    REAL,
  updatedAt     TEXT
);
```

**有了这张表，生图从"猜"变成"查表"。**

## 11. 与现有机制的契合度

好消息：**生图层不需要动状态机。**

```
WorldState ──┐
             ├→ project_visual() → VisualPrompt → ComfyUI
thisTurn   ──┘       ↑
                ActorVisualCard
                SlotDef.visual
                TimeDef 映射表
```

**全是只读投影，不改变任何真相源。** 符合项目"事实只在状态里"的原则。

这也意味着：**可以先做生图，再补 NPC 移动。** 顺序上不冲突。

但如果先不做 NPC 移动，生图的内容丰富度会长期受限（永远同一个背景）。

---

# 12. 优先级建议

## 12.1 三个问题的答案

| 问题 | 答案 | 严重度 |
|---|---|---|
| NPC 动向 | 位置永不改变，只有 4 个维度会动 | **P0**（世界像布景） |
| 世界动向 | 单向驱动，唯一自发机制是情绪衰减 | **P1**（世界不会自己变） |
| 生图基础 | 骨架齐、视觉层缺 | **P1**（可做，但需先补视觉卡） |

## 12.2 如果只能做三件事

| # | 做什么 | 成本 | 收益 |
|---|---|---|---|
| 1 | **`MoveActor` 效果 + `ActorMoved` 事件** | 低（约 50 行） | 世界立刻活了 |
| 2 | **`ActorVisualCard`（外观标签 + 固定 seed）** | 低（一张表 + 作者填） | 生图可用 |
| 3 | **`scene.recentHere`（NPC 知道刚发生了什么）** | 低（一个查询） | NPC 不再"瞎" |

**这三件事都不改架构，都是加法。**

## 12.3 三个问题的统一根因

```
系统建模了「状态是什么」
没有建模「状态怎么变」
      ↓
  NPC 不动（没有移动规则）
  世界不变（没有自发规则）
  生图单薄（没有变化就没有新画面）
```

**"动向"不是三个问题，是一个问题的三种表现。**

---

*相关文档：*
*`11-物理规律违反审计.md` —— 物理层为什么空*
*`12-奇幻度缺失审计.md` —— 表达层为什么干*
*本文 —— 演化层为什么静止*
