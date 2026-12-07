# jingling/ — 伊甸扩展实现

> `spec/` 下 21 份规格的**可运行代码**。
> 独立目录，不依赖项目现有代码，不修改任何现有文件。

---

## 一句话

```bash
npm run verify        # 类型 ×2 + 导出 + 自测
```

```
✓ world          59     ✓ location       60
✓ worlddef       53     ✓ chapter        37
✓ state          42     ✓ input          61
✓ dice           67     ✓ narrative      57
✓ knowledge      47     ✓ audit          45
✓ npc            95     ✓ visual        109
✓ memory         65     ✓ engine         60   ← 编排层
✓ situation      63
────────────────────────────────────────
合计 920 项，15 个模块，全部通过 ✓
```

**21 份规格全部有对应实现，并且由 `engine/` 串成完整回合。**

---

## 验证：四项全部通过

```bash
npm install          # 一次，装 typescript + @types/node

npm run test         # 14 模块 860 项自测
npm run exports      # 244 个导出完整性
npm run check        # tsc --noEmit（全量）
npm run check:strict # tsc --noEmit（只查生产代码 + noUncheckedIndexedAccess）
```

| 检查 | 结果 |
|---|---|
| 自测 | ✅ 860 项 |
| 导出完整性 | ✅ 244 个导出 / 14 模块 |
| 类型（全量） | ✅ **0 错误** |
| 类型（严格） | ✅ **0 错误** |
| Rust 编译 | ✅ 57 项测试 |
| Rust clippy | ✅ 无警告 |

### 为什么有两套 tsconfig

| 配置 | 范围 | `noUncheckedIndexedAccess` |
|---|---|---|
| `tsconfig.json` | 全部 TS 文件 | 关 |
| `tsconfig.strict.json` | **只查生产代码**（排除 `*selftest.ts`） | **开** |

严格模式修了生产代码里 19 处真实的越界风险（`dice[0]` / `STANCE_ORDER[i]` / `items[i]` 等在 `noUncheckedIndexedAccess` 下都返回 `T | undefined`）。

测试文件里有 49 处同类问题，但测试数据的长度是构造时确定的，为此放宽该项并把严格检查聚焦到生产代码——**测试代码仍受其它所有严格项检查**。



---

## 完成度

| 规格 | 目录 | 状态 |
|---|---|---|
| 01 世界定义 | `worlddef/` | ✅ 校验 + 构造器 |
| 02 状态机 | `state/`（TS）+ `core-rs/state.rs` | ✅ 13 种事件 + 重放 |
| 03 章节回合 | `chapter/` | ✅ 含章首快进修复 |
| 04 NPC 状态机 | `npc/` | ✅ 情绪 + 感知 + 意图 |
| 05 知识可见性 | `knowledge/` | ✅ 含泄露检测 |
| 06 记忆检索 | `memory/` | ✅ 三通道装配 |
| 07 文本生成 | `narrative/` | ✅ 三层修辞 + 泄漏检查 |
| 08 输入理解 | `input/` | ✅ 五种读数 |
| 09 审计 | `audit/` | ✅ prompt 拆 8 层 |
| 10 生图设计 | `visual/projection.ts` | ✅ 状态 → 提示词 |
| 12 骰子 | `dice/`（TS）+ `core-rs/dice.rs` | ✅ DND + COC |
| 13 事件系统 | `world/event-pool.ts` | ✅ |
| 14 随机事件 | `world/event-pool.ts` | ✅ |
| 15 世界局势 | `situation/` | ✅ 势力/声望/传闻 |
| 16 地点 | `location/` | ✅ 危险度/容量/感官 |
| 17 任务链 | `world/quest-pool.ts` | ✅ |
| 18 记忆写入 | `memory/` | ✅ 重要度/受众 |
| 19 生图接入 | `visual/index.ts` | ✅ 三服务 + 负面四层 |
| 20 时钟压力 | `world/`（TS）+ `core-rs/pressure.rs` | ✅ |
| 21 压力模式 | `world/pressure-pool.ts` | ✅ 溢出策略 |

**21 / 21 全部完成**（11 是索引，不算模块）。

---

## 两个实现层

### TS 层（15 个模块，920 项测试）

可直接 `node` 运行，用于**验证逻辑正确性**。

### Rust 层（`core-rs/`，5 个模块，57 项测试）

项目真正运行的是 Rust。这里把核心逻辑移植过来：

```
core-rs/src/
  seed.rs      确定性种子（FNV-1a 64）
  rng.rs       xorshift64* + 权重抽取
  state.rs     13 种事件 + 纯函数 apply + replay
  dice.rs      DND d20 / COC d100 / SAN
  pressure.rs  压力轨道 / 跨阈值 / 预告 / 风险溢价
```

**零外部依赖**（不引入 rand/serde/anyhow），独立 crate，不改项目任何文件。

✅ **已编译验证**：

```bash
cd core-rs
cargo test                    # 57 passed, 0 failed
cargo clippy -- -D warnings   # 无警告
cargo fmt --check             # 通过
```

环境：rustc 1.100.1 / MinGW-w64 GCC 16.2.0（ucrt，装在无空格路径 `D:\mingw64`）。

---

## 引擎层：把 15 个模块串成一个回合

此前 14 个模块各自独立——`state` / `npc` / `memory` / `knowledge` / `chapter` 被 **0 个模块引用**。

`engine/` 补上这一层，按 `spec/20 §5.1` 的顺序：

```
① input.parseInput          输入理解
② 动作执行 + effects        ← 新增 effect 解释器
③ npc 情绪衰减 + 刺激        ← 此前没被调用
④ world.tickWorld           时钟/压力/事件选择/任务
⑤ 事件 effects              ← 此前 effects 字段 0 次引用
⑥ memory 写入               ← 此前没被调用
⑦ chapter 推进              ← 此前没被调用
⑧ narrative 校验            ← 此前没被调用
```

**职责划分**（关键）：

| 结构 | 管什么 |
|---|---|
| `WorldState` | 实体状态：槽位 / 物品 / 资源 / 关系 / 已知 —— **唯一真相** |
| `WorldSnapshot` | 世界状态：时钟 / 压力 / 任务 / 已触发 —— 与 state 不重叠 |

用法：

```ts
const result = playTurn({
  playerInput: '拿起柴刀',
  world: MILL_WORLD,           // WorldContent
  def: millDef,                // WorldDef
  snapshot, state, moods, memories,
  chapter: null,
  worldbookId: 1, branchId: 1, revision: 1, turn: 1,
});

result.state          // 新状态（纯函数，入参不变）
result.stateEvents    // 本回合产生的 state 事件
result.triggeredEvents // 本回合触发的事件
result.log            // 分模块日志 [INPUT] [ACTION] [MOOD] [EVENT] ...
```

`effects` 从"不透明字符串"升级成结构化类型（与 `worlddef` 的 `Effect` 同一套），
事件后果由 `engine/effects.ts` 翻译成 `state.Event` 后应用——
**"状态怎么变"仍然只有 `state.apply` 一处实现**。



## 十个模块（TS）

| 目录 | 文件 | 做什么 |
|---|---|---|
| `world/` | 13 | 种子、随机、时钟、事件池、压力池、任务池、推演内核 |
| `worlddef/` | 4 | 实体/动作/效果定义与 13 条不变量校验 |
| `dice/` | 6 | DND d20 / COC d100 检定、SAN、角色卡 |
| `knowledge/` | 4 | 已知记录、凭据强制、四视角投影、泄露检测 |
| `npc/` | 2 | 五维情绪、八种刺激转移表、感知装配、意图评估 |
| `memory/` | 2 | 写入策略、重要度、受众、三通道装配 |
| `situation/` | 2 | 世界变量、势力立场、三层声望、传闻失真 |
| `location/` | 2 | 区域、危险度、容量、感官素材 |
| `chapter/` | 2 | 步骤、冻结 startState、章首快进修复 |
| `input/` | 2 | 五种读数、复合句拆分、三处泄漏修复 |

---

## 三个已修的既有缺陷

### ① 章首快进（`chapter/`）

**现状**：`play.rs:145` 在遍历事件前就调 `advance()`，章节可能一开始就判完成，玩家卡在步骤零。

**修法**：

```ts
// 步骤归属 = 开始时没满足 && 现在满足
const satisfiedAtStart = holdsAtStart(step.goal);
if (satisfiedAtStart) continue;          // 不是玩家做到的
if (holds(step.goal)) done.add(step.stepKey);
```

一开始就满足的步骤标 `autoPassed`：提示但不阻塞，也不算玩家完成。

### ② 容器内物品等同于"就在这里"（`world/`）

**现状**：`location_of()` 递归到容器位置，导致"抽屉里的信"≡"地上的信"；但 `known.rs` 又把它当不可见。同一件东西，展示面板藏起来，动作列表却提供。

**修法**：拆成两个概念——`location_of`（放置）与 `reachable_by_player`（可达，需要容器打开且被观察）。

### ③ 复合输入被当单动作（`input/`）

**现状**：`"拿起柴刀，走向闸口"` 会被当成一个动作执行，导致"两个动作一起做了"。

**修法**：拆分后返回 `AMBIGUOUS` + 反问，让玩家选一个。

---

## 运行

```bash
# Node 22+，无需编译、无需 npm install
node run-all.ts
```

单模块：

```bash
node world/selftest.ts
node dice/selftest.ts
node chapter/selftest.ts
```

---

## 代码约定

| 类型 | 规则 | 例 |
|---|---|---|
| 目录 | 英文小写单词 | `worlddef/` `situation/` |
| 文件 | kebab-case | `event-pool.ts` |
| 类型 | PascalCase | `EventDefinition` |
| 函数 | camelCase | `selectRegional` |
| 常量 | SCREAMING_SNAKE | `MAX_CHAIN_DEPTH` |

**禁止**：
- `Math.random()`
- 可变全局状态
- 修改入参
- `number` 存 64 位种子（精度不够，必须 `BigInt`）
- `default` 分支静默返回（新增类型时应编译报错）

**Node type-stripping 的限制**（踩过）：

```ts
// ❌ 不支持参数属性
constructor(private readonly id: number) {}

// ✅ 显式声明
private readonly id: number;
constructor(id: number) { this.id = id; }
```

---

## 合并注意

### 三件事必做

**① 统一随机源**

两套随机会让同一存档在不同地方算出不同结果。

**② 确认 `revision` 语义**

本实现假设**回合级**递增。若是事件级，种子会每个事件都变。

**③ 补条件类型**

`world/types.ts` 是 6 种（推演够用），`worlddef/types.ts` 是完整 8 种。
合并时统一到完整版，否则 `evaluateCondition` 会走 `default` 抛错。

### 不要覆盖

| 路径 | 原因 |
|---|---|
| `src-tauri/src/services/world_model/*` | 项目现有实现 |
| `app/tauri/types.ts` | 前端类型，需双向对齐 |
| `src-tauri/src/db/mod.rs` | 建表在那里 |

---

## 下一步

剩下 4 份未做：

| 规格 | 依赖 | 难度 |
|---|---|---|
| 07 文本生成 | 04（已完成） | 中 |
| 09 审计 | 01（已完成） | 低（主要是 SQL） |
| 10 生图设计 | 16（已完成） | 中 |
| 19 生图接入 | 10 | 高（需真实服务） |

**建议先做 09**：它依赖都已就绪，且 SQL 已经写好在 `spec/sql/`。
