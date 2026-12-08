# patches/ —— 三个补丁，补设计文档没覆盖的空白

> 2026-12-08 修订：读到协作者的《四维演进架构设计》后，
> **主动删掉了两个已被更好方案覆盖的补丁**，只留三个。
>
> 全部放 `jingling/patches/`，不改项目任何文件。

---

## 〇、先说这次修订

我一开始写了五个补丁。推之前拉了最新代码，发现协作者在 `12-07 17:38`
推了 `docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md`
（1193 行）。

读完之后，**五个补丁里有两个应该删掉**：

| 我写的 | 文档怎么做的 | 判断 |
|---|---|---|
| `dice.rs`（xorshift64\* + FNV 种子派生） | `getrandom` 无偏拒绝采样 + `Event::DiceChecked` 落库 + `ClampPolicy` 十大钳制 + `DifficultyTier` 四档 | **我的更差，删** |
| `clock.rs`（PressureTrack + 阈值 + 预告） | `DirectorArcDef` 局势钟：`max_segments` / `milestones` / `halt_when` / `visibility` | **我的更差，删** |

**为什么我的骰子方案更差**：

我用确定性哈希派生种子（`FNV-1a(worldbook_id|branch_id|revision|roll_id)`）。
好处是重放不用存额外数据，坏处是——**玩家可以读代码算出下一次骰子**。

文档的方案是"OS 真随机掷一次，`rng_nonce` 落进 `Event::DiceChecked`，
之后重放全读事件"。既防作弊，又可重放，还能审计"这一骰是什么时候掷的"。

**重复实现别人的设计不是贡献，是负担。**

---

## 一、留下的三个补丁

### 1. `chapter-fast-forward-fix.rs`（400 行，5 项测试）

**这是一个真 bug，而且设计文档没有发现。**

关键词检查：`auto_passed` / `startState` / `start_state` / `fastForward`
在 1193 行文档里 **0 命中**。

**bug 本体** —— `play.rs:136` 的 `steps_done`：

```rust
let mut state = WorldState::replay(world, &events[..start]);
let mut done = 0;
let advance = |state, done| { /* 前进 */ };
advance(&state, &mut done);        // ← 在遍历本章事件之前就调了一次
for event in &events[start..] { .. }
```

**只要"本章第 1 步的 goal"在章节开始时已成立**，`done` 会从 0 直接跳。

**后果** —— `model_play.rs:226`：

```rust
let actions = if finished { Vec::new() } else { actions_here(world, state) };
```

所有步骤章首都满足 → `finished = true` → **`actions` 为空** → 玩家没有任何可点的动作，
`model_play.rs:857` 又拒绝提交 → **彻底卡死**。

**三种真实触发场景**：

1. **跨章材料** —— 上一章拿到的材料，本章第 1 步就是"读它"
2. **动态改道** —— `store.rs:146` 设了 `start_event` 但没重算 `start_state`
3. **零步章节** —— 作者写了空 `steps`，`done == len == 0` → `finished = true`

**修法** —— 冻结章节开始状态，用"相对变化"判断步骤归属：

```rust
pub(crate) struct ChapterStart {
    pub state: WorldState,
    pub event_count: usize,
    pub auto_passed: BTreeSet<String>,   // 章首就已满足的步骤
}

pub(crate) fn steps_done_fixed(world, events, start: &ChapterStart, steps) -> usize
pub(crate) fn is_chapter_finished(steps, done, start) -> bool
pub(crate) fn is_fast_forwarded(steps, done, start) -> bool
```

`auto_passed` 的步骤：**不阻塞**（`finished` 仍可达成），**不计功**（不在完成提示里出现）。

#### ⚠️ 这个 bug 会让设计文档的防软锁失效

文档 §5.5 的核心是这个：

```rust
pub(crate) fn verify_no_softlock(
    world: &WorldDef,
    current_state: &WorldState,
    remaining_steps: &[Step],
    candidate_events: &[Event],
) -> Result<(), Issue> {
    if remaining_steps.is_empty() {
        return Ok(());          // ← 这里
    }
    ...
}
```

`remaining_steps` 从哪来？从 `chapter.steps[done..]`。

**而 `done` 是 `steps_done` 算出来的。**

如果章首快进让 `done == steps.len()`：

```text
remaining_steps = steps[len..] = []
        ↓
verify_no_softlock 立刻 return Ok(())
        ↓
防软锁沙箱完全不起作用
        ↓
而且此时 actions 已为空，玩家本来就已经卡死了
```

**两道防线会同时失效，且失效是静默的**——不报错，只是不保护了。

所以这个 bug 应该在**阶段 D 之前**修掉，否则 §5.5 的三道防线建在流沙上。

---

### 2. `quest.rs`（866 行，16 项测试）

**真空白**。关键词检查：

| 关键词 | 1193 行文档中命中 |
|---|---|
| `Quest` | **0** |
| `任务链` | **0** |
| `支线` | **0** |
| `时限` | **0** |
| `任务日志` | **0** |

（`任务` 10 次、`目标` 11 次、`依赖` 8 次，但全部指章节步骤目标 / 模块依赖，不是任务链。）

项目只有 `Chapter.steps`（1–6 步线性），表达不了：

- 「修好水轮」和「找到失踪的孩子」**同时进行**
- 「如果你先把灯点了，周伯才会告诉你真相」**依赖**
- 「这个任务有时限」**压力**
- 「这个任务可以放弃」**终态**

提供：

```rust
pub(crate) fn detect_cycle(quests: &[QuestDef]) -> Option<Vec<String>>
pub(crate) fn topological_order(quests) -> Result<Vec<String>, String>
pub(crate) fn find_orphans(quests, granted) -> Vec<String>
pub(crate) fn tick(quests, states, world_state, world, current_turn) -> QuestTick
```

**关键设计**：

**① 与章节步骤分工，不竞争**

```
章内推进  →  Chapter.steps（保持现状）
跨章目标  →  Quest
支线      →  Quest
主线      →  Chapter.steps
```

现有章节完全不动，任务层作为**可选能力**叠加 —— 符合设计文档 §7.2 的兼容矩阵。

**② `find_orphans`** —— 找出"无前置但也没被授予"的任务。
这是作者配置错误的常见形态：写了任务但忘了挂触发点。

**③ 失败提示必须具体**

```
✅ "水轮彻底坏了，赶不上今天的麦子。"
❌ "任务失败。"
```

---

### 3. `situation.rs`（势力与声望，558 行）

**部分空白**。关键词检查：

| 关键词 | 命中 | 判断 |
|---|---|---|
| `势力` / `faction` | **0** / **0** | 真空白 |
| `声望` / `reputation` | **0** / **0** | 真空白 |
| `传闻` | 8 | **已被文档覆盖，不实现** |

项目 `Worldbook.factions` 是个**字符串数组，从未被任何逻辑读取**。

提供：

```rust
pub(crate) fn shift_stance(current: Stance, delta: i32) -> Stance
pub(crate) fn effective_reputation(global, faction, location) -> i32
pub(crate) fn stance_modifier(stance) -> i32
pub(crate) struct SituationState { factions, reputations }
```

**四个关键设计**：

| 设计 | 理由 |
|---|---|
| 立场一次最多移一档 | 允许跨档会让 `delta` 的数值失去意义——作者写 `+5` 和 `+1` 效果一样 |
| 声望只影响表现，不写回 `Mood` | `Mood` 的领域归 `react()` / `fade()` / `ADJUST_RELATION`，立场再改会打架 |
| 三层加权是"读时计算"，不是"写时同步" | 同步派答不上"玩家换地点，本地声望该不该重置" |
| 不显示数字 | 与项目 `view()` 返回 `moodWord` 而非 `trust` 一致 |

**传闻部分不实现** —— 设计文档 §5.4 的 `ActorRumoredAt` + `Known.actor_intel` 已经覆盖，
本补丁只保留 `can_hear_rumor` / `becomes_rumor` 两个判定函数作为钩子。

**迁移建议（零风险）**：

```rust
pub factions: Vec<String>,          // 现有字段，不动
pub faction_defs: Vec<FactionDef>,  // 新增，带 serde(default)
```

老世界 `faction_defs` 为空 → 行为完全不变。

---

## 二、编译验证

补丁用项目真实类型，但项目是 `pub(crate)`，外部 crate 引不到。
所以在 `fixture.rs` 里复刻了项目的最小类型签名：

```text
src/lib.rs      把 fixture 的类型提到根，再挂载补丁
fixture.rs      WorldState / Event / Condition / Step 的最小复刻
../situation.rs
../quest.rs
../chapter-fast-forward-fix.rs
```

每个类型都照抄项目 `mod.rs` 的真实签名：

- `WorldState` 的字段顺序、`BTreeMap` / `BTreeSet` 的选择
- `Event` 的 13 个变体
- `Condition` 的 8 个变体
- `Step` 的字段

**验证结果**：

```
cargo build                            ✅
cargo test                             ✅ 35 passed
cargo clippy --all-targets -D warnings ✅ 无警告
cargo fmt --check                      ✅
```

**⚠️ 这不等于"补丁能直接编译进项目"**。
项目里 `Condition` / `Event` / `WorldState` 的真实定义更复杂
（有 `Route`、`Worldbook`、`TimeDef`、`attributes`、`progression` 等），
合并时仍需按实际调整。

---

## 三、建议的合并顺序

| 顺序 | 补丁 | 理由 | 对应阶段 |
|---|---|---|---|
| **1** | `chapter-fast-forward-fix` | 真 bug，且会让 §5.5 防软锁失效 | **阶段 D 之前** |
| **2** | `quest` | 真空白，独立 | 任意 |
| **3** | `situation` | 真空白，独立 | 任意 |

**第 1 项有前置性** —— 如果先做阶段 D 的 `verify_no_softlock`，
再发现 `done` 一开始就等于 `steps.len()`，等于白做。

---

## 四、如果要合并，最需要注意的三件事

**① 章首快进 bug 要单独成一个 PR**

它和设计文档的四个方向都无关，是一个独立的正确性问题。
混进阶段 A–F 任何一个都会让 review 变复杂。

**② 不要引入 `rand`**

设计文档已经选了 `getrandom`（项目 `Cargo.toml` 已有）。
`situation.rs` 和 `quest.rs` 都**不需要任何随机数**，别为了"可能用到"引入。

**③ 声望别写回 `Mood`**

这是最容易犯的错。`Mood` 现在只由三条路径改，
加第四条会让"同一回合内情绪前后不一致"变成可复现的 bug。
