# patches/ —— 三个补丁，补的是核实过的空白

> 2026-12-08 修订两次：
> 1. 读到《四维演进架构设计》后删掉 `dice.rs` / `clock.rs`（被更好的方案覆盖）
> 2. 协作者修完 Issue #44 后删掉 `chapter-fast-forward-fix.rs`（被更彻底的方案取代）
>
> 全部放 `jingling/patches/`，不改项目任何文件。

---

## 〇、先说删掉的两个

### `dice.rs` —— 被设计文档覆盖

我用确定性哈希派生种子（`FNV-1a(worldbook_id|branch_id|revision|roll_id)`）。
好处是重放不用存额外数据，坏处是——**玩家读代码就能算出下一次骰子**。

协作者用 `getrandom` + 拒绝采样 + `Event::DiceChecked` 存 `rng_nonce`。
既防作弊，又可重放，还能审计。**我的更差。**

### `chapter-fast-forward-fix.rs` —— 被更彻底的方案取代

我提的修法是"冻结 `ChapterStart`，章首已满足的步骤标 `auto_passed` 不阻塞"。

协作者的做法是**直接拒绝**这种章节配置：

```rust
// chapter.rs:320-324
// 每一步的条件在本章开始时都还没成立
for (index, step) in chapter.steps.iter().enumerate() {
    if state.holds_condition(&merged, &step.goal) {
        issues.push(issue(format!("steps[{}].goal", index),
            format!("第 {} 步一开始就已经成立，等于没有这一步；换一个此刻还没做成的目标", index + 1)));
    }
}
```

**这比我的更根本。** 我是在运行时兜住异常，他是从源头不让异常产生。

逻辑上他也对：如果一个步骤在章节开始时就已经成立，那它本来就不该是一步。

而且他顺手修了我提的附带问题——`completed_step_descriptions` 加了钳制：

```rust
let from = before_done.min(steps.len());
let to = after_done.clamp(from, steps.len());
```

**核实结果**（`chapter::validate` 的覆盖面）：

| 路径 | 是否走 validate |
|---|---|
| 建世界 `draft.rs:383` | ✅ |
| 续章 `continuation.rs:79` | ✅ |
| 动态改道 `model_continuation.rs:160` | ✅ |
| `.yidian` 导入 `world_package.rs:765` | ✅ 另加 `steps.is_empty()` 检查 |

三条论点全部成立。

---

## 一、留下的三个

### 1. `variation.rs`（1548 行，49 项测试）

**补的空白**：`variation` / `RunSeed` / `mood_spread` / `jitter_weights` /
`slot_pool` / `Variant` 在 `src-tauri/src` 里**全部 0 命中**。

"同一个世界定义每次开档都一样"这件事，一行都没动。

**核心区分 —— 两类随机不能混**：

| | 检定 | 世界变异 |
|---|---|---|
| 随机源 | `getrandom`（OS） | 确定性哈希派生 |
| 时机 | 每次行动 | 建世界那一次 |
| 为什么 | 玩家算不出下一骰 | `replay` 必须稳定 |

`director.rs` 内部 0 处随机调用，完全确定性——因为 `DirectorTicked` 要能重放。
变异必须走同一条路。

**感知上的随机来自不可预测，不是不可复现。**

**四层应用**：

1. **NPC 初始情绪** —— 只抖 `warmth`/`trust`/`affinity`，**不动 `anger`/`fear`**
2. **地点状态槽** —— 按权重抽候选值
3. **地点线索** —— `required` 必给，真相不能被抽掉
4. **任务池** —— `main` 全保留

**安全网** —— 三处依赖槽位确定取值的地方全部检查：

```rust
detect_unsafe_variation(&world, &variation, &chapters)
detect_unsafe_halt_variation(&variation, &arms)
```

① 章节 `Step.goal`　② `director.arcs[].halt_when`　③ `modules` 里的目标条件

**边界**：只是静止检查。挡不住"日程运行中改槽位 + 章节后续步骤恰好依赖它"。

---

### 2. `situation.rs`（643 行，16 项测试）

**部分空白**：

| 关键词 | 命中 | 判断 |
|---|---|---|
| `势力` / `faction` | 0 / 0 | 真空白 |
| `声望` / `reputation` | 0 / 0 | 真空白 |
| `传闻` | 8 | 已被 §5.4 覆盖，**不实现** |

`Worldbook.factions` 现在是字符串数组，从未被任何逻辑读取。

五档立场（**一次最多移一档**）+ 三层声望加权（0.5 / 0.3 / 0.2）。

**四个关键设计**：

| 设计 | 理由 |
|---|---|
| 立场一次最多移一档 | 允许跨档会让 `delta` 的数值失去意义——写 `+5` 和 `+1` 效果一样 |
| 声望只影响表现，不写回 `Mood` | `Mood` 归 `react()` / `fade()` / `ADJUST_RELATION`，立场再改会打架 |
| 三层加权是"读时计算" | 同步派答不上"玩家换地点，本地声望该不该重置" |
| 不显示数字 | 与项目 `view()` 返回 `moodWord` 而非 `trust` 一致 |

**迁移零风险**：保留 `factions`，新增 `faction_defs`（`serde(default)`）。

---

### 3. `quest.rs`（866 行，16 项测试）

**真空白**：`Quest` / `任务链` / `支线` / `时限` / `任务日志` 全部 0 命中。

（`任务` 10 次、`目标` 11 次、`依赖` 8 次，但全指章节步骤目标 / 模块依赖。）

项目只有 `Chapter.steps`（1–6 步线性），表达不了：

- 「修好水轮」和「找到失踪的孩子」**同时进行**
- 「如果你先把灯点了，周伯才会告诉你真相」**依赖**
- 「这个任务有时限」**压力**
- 「这个任务可以放弃」**终态**

**与章节步骤分工，不竞争**：

```
章内推进  →  Chapter.steps（保持现状）
跨章目标  →  Quest
支线      →  Quest
主线      →  Chapter.steps
```

**`find_orphans`** —— 找出"无前置但也没被授予"的任务。作者配置错误的常见形态。

---

## 二、编译验证

补丁用项目真实类型但项目是 `pub(crate)`，所以 `fixture.rs` 复刻了最小签名：

```text
src/lib.rs      把 fixture 的类型提到根，再挂载补丁
fixture.rs      WorldState / Event / Condition / Step 的最小复刻
../variation.rs
../situation.rs
../quest.rs
```

```
cargo test                             ✅ 79 passed
cargo clippy --all-targets -D warnings ✅ 无警告
cargo fmt --check                      ✅
```

**⚠️ 不等于能直接编译进项目** —— 真实定义还有 `Route` / `TimeDef` /
`attributes` / `director` 等，合并时需调整。

---

## 三、建议顺序

| 顺序 | 事项 | 理由 |
|---|---|---|
| 1 | `variation` 上线但 `strength = OFF` | 先通管道，行为完全不变 |
| 2 | 逐层打开 `SUBTLE` → 槽位 → 线索 → 任务 | 每开一层跑一次金标准集 |
| 3 | `situation` | 独立，无依赖 |
| 4 | `quest` | 独立，无依赖 |

**不要一次把四层变异全开** —— 出问题说不清是哪层。

---

## 四、合并时最需要注意的三件事

**① 变异不能用 `getrandom`**

`dice.rs` 用 `getrandom` 是对的（检定要防作弊）。
变异用它会让 `replay` 每次得到不同初始状态，事件回溯全废。

**② 声望别写回 `Mood`**

`Mood` 现在只由三条路径改，加第四条会让"同一回合内情绪前后不一致"变成可复现的 bug。

**③ 变异只在建世界跑一次**

别在 `tick` 里加"随机的世界演化"。那是第七个禁止事项——
每回合重掷会让 NPC 情绪跳变，看着像精神病。
