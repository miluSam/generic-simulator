# 世界变异：现状与对接（2026-12-08）

> 协作者在 `12-08 10:06 ~ 12:01` 连推 6 个提交，实现了阶段 B–F（+18251 行）。
> 本文核实"变异这一块还剩什么"，并说明对接方式。

---

## 一、先说结论

**`variation` / `RunSeed` / `mood_spread` / `jitter_weights` / `slot_pool` / `Variant`
在 `src-tauri/src` 里全部 0 命中。**

协作者按设计文档做完了 B–F，但**"同一个世界定义每次开档都一样"这件事没动**。

| 已实现 | 状态 |
|---|---|
| `dice.rs` | ✅ `getrandom` 无偏拒绝采样 + `rng_nonce` 落库 |
| `clamp.rs` | ✅ 九/十大硬钳制 |
| `director.rs`（局势钟 / 日程 / 认知迷雾） | ✅ 确定性，0 处随机调用 |
| `modules.rs`（可插拔题材） | ✅ |
| `recall.rs` / `checkpoint.rs` / `world_package.rs` | ✅ |
| **世界变异（种子 / 初始情绪 / 槽位 / 线索 / 任务池抖动）** | ❌ **零覆盖** |

---

## 二、一个必须说清的区分

项目现在有"随机"，但只有一种：

```rust
// src-tauri/src/services/world_model/dice.rs
pub(crate) fn roll_die_unbiased(sides: u8) -> Result<(u8, [u8; 4]), String> {
    let mut nonce = [0u8; 4];
    getrandom::fill(&mut nonce)?;          // ← OS 真随机
    ...
}
```

这是**检定**，每次行动掷一次，`rng_nonce` 落进 `Event::DiceChecked`。

**世界变异是另一回事**：

| | 检定 | 世界变异 |
|---|---|---|
| 随机源 | `getrandom`（OS） | 确定性哈希派生 |
| 时机 | 每次行动 | 建世界那一次 |
| 为什么 | 玩家不能算出下一骰 | `replay` 必须稳定 |
| 不这么做会怎样 | 防作弊失效 | 重放得到不同初始状态，事件回溯崩掉 |

`director.rs` 内部 0 处随机调用，是完全确定性的——这是对的，因为 `DirectorTicked` 要能重放。

**所以变异不能用 `getrandom`。** 它必须在建世界时取一次熵，之后全靠派生。

---

## 三、"确定性"为什么也算随机

玩家不知道 `RunSeed`。

第二次开档：

```text
新 RunSeed（getrandom 取一次）
   → 周伯的 trust 是 43 而不是 50
   → 磨坊的光线是「昏暗」而不是「自然光」
   → 抽屉里是「账本残页」而不是「一封信」
   → 可接的支线是另外三条
```

对玩家来说这就是随机的。

对系统来说同一个存档永远同一个世界——调试、复现、金标准集测试都不受影响。

**感知上的随机来自不可预测，不是不可复现。**

---

## 四、四层应用（`variation.rs`）

### ① NPC 初始情绪

```rust
pub(crate) fn variant_mood(seed: RunSeed, actor: &str, base: Mood, spread: i32) -> Mood
```

**只抖 `warmth` / `trust` / `affinity`，不抖 `anger` / `fear`。**

这两个是"事件的结果"，不是"人的底色"。开档就带着 20 点愤怒的周伯，
会让作者写的第一句台词对不上。

`mood_never_touches_anger_or_fear` 用 200 个种子验证了这条。

### ② 地点状态槽

```rust
pub(crate) struct SlotPool {
    pub entity: String,
    pub slot: String,
    pub values: Vec<(String, u32)>,   // (候选值, 权重)，第一项是默认值
}
```

作者写："磨坊的光线在 自然光 / 昏暗 / 常明 之间按 5:3:2 抽"。

**必须与 `director` 的 `halt_when` / 章节 `Step.goal` 交叉校验** —— 见第六节。

### ③ 地点线索

```rust
pub(crate) fn select_clues(seed, location, candidates, max_count) -> Vec<ClueCandidate>
```

`required = true` 的**必定出现**。真相不能被抽掉。

### ④ 任务池

```rust
pub(crate) fn select_quests(seed, chapter_seq, candidates, strength, max_count) -> Vec<QuestCandidate>
```

`main = true` 的全部保留，其余按比例抽。

### ⑤ 事件权重抖动

```rust
pub(crate) fn jitter_weights(seed, event_key, revision, weights, spread_percent) -> Vec<(usize, u32)>
```

**权重永不归零** —— 否则某个事件永远不出现，作者配了等于白配。

---

## 五、强度四档

| 档位 | 情绪抖动 | 槽位浮动概率 | 任务保留比例 |
|---|---|---|---|
| `OFF` | 0 | 0%（永远取默认值） | 100% |
| `SUBTLE` | ±5 | 30% | 85% |
| `STANDARD` | ±12 | 55% | 70% |
| `WILD` | ±25 | 85% | 55% |

`OFF` 必须**完全等价于"没有这个功能"**。

上限设计：

- 情绪抖动 ≤ 25 —— 超过会抹掉"周伯一开始就不太信你"这种设定
- 线索 ≤ 8 条/地点 —— 超过玩家失去焦点
- 任务 ≤ 12 个同时激活 —— 超过任务日志失去焦点

---

## 六、安全网（这是本模块最重要的一段）

```rust
pub(crate) fn detect_unsafe_variation(
    world: &WorldDef,
    variation: &VariationDef,
    chapters: &[&[Step]],
) -> Vec<UnsafeVariation>
```

**现在有三个地方依赖槽位的确定取值，随机化会打破它们：**

### ① 章节步骤

```rust
Condition::Slot { entity: "gate", slot: "channel", value: "通了" }
```

如果 `gate.channel` 被配成浮动槽：

- 某些存档一开始就是"通了" → 第 1 步可能直接满足 → **章首快进**（Issue #44）
- 某些存档永远不是"通了" → 第 2 步永远等不到 → **玩家卡死**

### ② `director.arcs[].halt_when`

```rust
pub halt_when: Vec<Condition>,   // 成立时局势钟被玩家阻止/冻结
```

如果 `halt_when` 依赖的槽位浮动，某些存档的局势钟**永远停不下来**，
一直推进到 `max_segments` 触发坏结局。

### ③ `modules` 里的条件

`modules.rs` 现在有题材模块，模块内的目标条件同样依赖槽位。

### ⚠️ 这个安全网只是静止检查

它看的是"作者配了浮动 + 章节依赖了这个槽位"。

**挡不住动态情况**：`director` 的日程在运行中改变槽位，而章节后续步骤恰好依赖它。

设计文档 §5.5 的 `verify_no_softlock` 才是运行时防线——但那需要 Issue #44 先修，
否则 `remaining_steps` 一上来就是空集，防线直接跳过。

---

## 七、与现有代码的对接

### 7.1 `WorldDef` 加一个可选字段

```rust
// services/world_model/mod.rs
pub(crate) struct WorldDef {
    // ... 现有字段不动
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation: Option<variation::VariationDef>,
}
```

与现有 `time` / `modules` / `director` 完全同构。没配的世界零开销、行为不变。

### 7.2 种子存哪

三种选择：

| 方案 | 优点 | 缺点 |
|---|---|---|
| 新表 `WorldSeed(worldbook_id, branch_id, seed_value)` | 干净，分支可独立种子 | 加一张表 |
| 复用 `WorldModel.definition` 的 `variation_seed` 键 | 零迁移 | 与定义混在一起 |
| 存进 `WorldState` 并进事件流 | 天然可重放 | 每次 replay 都要读 |

**推荐第一种。** 分支本来就该能选"继承父种子"（同世界不同走向）或"重掷"。

### 7.3 建世界的调用顺序

```text
draft.rs / continuation.rs
  ↓
WorldDef::validate()                     ← 现有
VariationDef::validate(&world)           ← 新增
detect_unsafe_variation(&world, ..)      ← 新增，有输出就拒绝
  ↓
RunSeed::from_entropy()                  ← 唯一一次 getrandom
  ↓
apply_variation(&world, &variation, seed) → VariantResult
  ↓
把 VariantResult 的 moods / slots 写进 initial
  ↓
落库：WorldSeed + 已变异的 initial
```

### 7.4 运行时

**不再变异。** 所有回合读已落库的 `initial`。

这条必须写进注释，否则下一个人会想在 `tick` 里加"随机的世界演化"——
那就是第七个禁止事项。

---

## 八、七个禁止事项

| # | 禁止 | 后果 |
|---|---|---|
| 1 | 用 `getrandom` 做世界变异 | `replay` 每次不同，事件回溯废掉 |
| 2 | 用确定性派生做检定 | 玩家能算出下一骰，防作弊失效 |
| 3 | 所有维度共用一个随机流 | 加新维度会让所有旧存档的表现全变 |
| 4 | 随机化章节 / `halt_when` 依赖的槽位 | 玩家卡死 |
| 5 | 随机化 `anger` / `fear` | 和作者写的第一句台词对不上 |
| 6 | 抽掉 `required` 线索 | 真相没了，玩家走不完 |
| 7 | 每回合重掷变异 | NPC 情绪每回合跳变，看着像精神病 |

---

## 九、验证

```
cargo build                            ✅
cargo test                             ✅ 82 passed（variation 47 项）
cargo clippy --all-targets -D warnings ✅ 无警告
cargo fmt --check                      ✅
```

47 项测试分布：

| 类别 | 数量 | 覆盖 |
|---|---|---|
| 种子派生 | 7 | 同种子同结果、四要素各自影响、无拼接歧义、0 种子替换 |
| RNG | 6 | 可复现、区间覆盖、全 0 权重、分布、不重复抽样 |
| NPC 情绪 | 5 | 0 抖动不变、不动 anger/fear、范围、确定性、不同 NPC 不同步 |
| 地点槽位 | 4 | OFF 永远默认、标准档能变、确定性、空池 |
| 线索抽样 | 6 | required 必留、上限、确定性、不同地点不同、排序 |
| 任务抽样 | 5 | main 必留、OFF 全留、WILD 少留、确定性、不同章节不同 |
| 事件抖动 | 3 | 0 抖动不变、永不归零、确定性 |
| 安全网 | 3 | 检出章节依赖、OFF 不报、无关槽位不报 |
| 整体应用 | 4 | 确定性、不同种子不同、OFF 无情绪、玩家不参与 |
| 配置校验 | 5 | 悬空实体、缺槽位、全 0 权重、重复配置、默认合法 |

---

## 十、优先级

| 顺序 | 事项 | 理由 |
|---|---|---|
| **1** | Issue #44（章首快进） | 变异会让它的触发概率从"罕见"变"常见" |
| **2** | `variation` 上线，`strength = OFF` | 先把管道接通，行为不变 |
| **3** | 逐层打开 `SUBTLE` | 先只开情绪抖动，观察 |
| **4** | 打开槽位 / 线索 / 任务 | 每开一层跑一次金标准集 |

**不要一次全开。** 四层同时变，出问题说不清是哪层。
