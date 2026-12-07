# jingling/ — 伊甸扩展实现

> 对应 `spec/` 下 21 份规格的**可运行代码初版**。
> 独立目录，不依赖项目现有代码，不修改任何现有文件。

---

## 当前完成度

| 规格 | 模块 | 代码 | 自测 |
|---|---|---|---|
| 12 骰子 | `dice/` | ✅ 完整 | 71 项通过 |
| 13 事件系统 | `world/event-pool.ts` | ✅ 完整 | 含在 world 58 项 |
| 14 随机事件 | `world/event-pool.ts` | ✅ 完整 | 含在 world 58 项 |
| 17 任务链 | `world/quest-pool.ts` | ✅ 完整 | 含在 world 58 项 |
| 20 时钟压力 | `world/clock.ts` `pressure-pool.ts` | ✅ 完整 | 含在 world 58 项 |
| 05 知识可见性 | `knowledge/` | ✅ 核心 | 51 项通过 |
| 21 压力模式 | `world/pressure-pool.ts` | 🟡 只有 `overflowPolicy` | 部分 |
| 01 世界定义 | — | ❌ 只有 SQL | — |
| 02 状态机 | — | ❌ 只有设计 | — |
| 03 章节回合 | — | ❌ 只有设计 | — |
| 04 NPC 情绪感知 | — | ❌ 未做 | — |
| 06 记忆检索 | — | ❌ 未做 | — |
| 07 文本生成 | — | ❌ 未做 | — |
| 08 输入理解 | — | ❌ 未做 | — |
| 09 审计 | — | ❌ 只有 SQL | — |
| 10/19 生图 | — | ❌ 未做 | — |
| 15 世界局势 | — | ❌ 未做 | — |
| 16 地点 | — | ❌ 只有 SQL | — |
| 18 记忆写入 | — | ❌ 未做 | — |

**完成度：5.5 / 21 份规格，约 26%。**

---

## 已实现的三个模块

### 1. `world/` — 世界推演（13 文件 / 96 KB）

```
seed.ts           确定性种子（FNV-1a 64，BigInt）
rng.ts            xorshift64* + 权重抽取 + 洗牌
types.ts          共享类型
conditions.ts     条件求值（6 种，带穷尽检查）
clock.ts          世界时钟（回合 → 时段 → 天）
event-pool.ts     事件池（条件 / 地区 / 时间三入口）
pressure-pool.ts  压力池（增长 / 跨阈值 / 预告 / 风险溢价）
quest-pool.ts     任务池（依赖图 / 环检测 / 解锁 / 完成 / 失败）
tick.ts           推演内核（串成一个回合）
sample-world.ts   示例世界：河湾磨坊
selftest.ts       58 项断言
```

```bash
node world/selftest.ts   →   结论：全部通过 ✓
```

### 2. `dice/` — 骰子检定（6 文件）

```
types.ts   RollResult / RollOutcome / ActorSheet
dnd.ts     1d20 + 调整 vs DC；优势劣势；自然 20/1；对抗检定
coc.ts     1d100 vs 技能；五档成功；奖励惩罚骰；SAN 检定
sheet.ts   角色卡：属性/技能存取、校验、按职业模板生成
selftest.ts 71 项断言
```

```bash
node dice/selftest.ts    →   结论：全部通过 ✓
```

**实测**：DC10 检定 1000 次成功率 54.4%（期望 55%），自然 1 出现率约 5%。

### 3. `knowledge/` — 知识可见性（4 文件）

```
types.ts   KnownFact / KnowledgeGrant / Audience
store.ts   记录、凭据强制、四视角投影、泄露检测、字段可见性
selftest.ts 51 项断言
```

```bash
node knowledge/selftest.ts   →   结论：全部通过 ✓
```

**三个关键约束**：

```ts
// ① 转述必须有原文凭据
requireGrantValid({ grantVia: 'TELL', targetKey: 'x' });
// → throw: 转述「x」缺少原文凭据

// ② 无授权的事实会被审计查出
store.audit();  // → [{ kind: 'NO_GRANT', ... }]

// ③ 未到过某地却知状态，也会被查出
store.audit();  // → [{ kind: 'UNVISITED_STATE', ... }]
```

---

## 运行环境

```bash
# Node 22+（用于 TypeScript 类型剥离，无需编译）
node --version   # v24.21.0 已测
```

**无外部依赖**，不需要 npm install。

一次性跑全部：

```bash
node world/selftest.ts && node dice/selftest.ts && node knowledge/selftest.ts
```

---

## 目录约定

| 类型 | 规则 | 例 |
|---|---|---|
| 目录 | 英文，小写，单词 | `world/` `dice/` `knowledge/` |
| 文件 | kebab-case | `event-pool.ts` |
| 类型 | PascalCase | `EventDefinition` |
| 函数 | camelCase | `selectRegional` |
| 常量 | SCREAMING_SNAKE | `MAX_CHAIN_DEPTH` |

**禁止**：
- `Math.random()`
- 可变全局状态
- 修改入参
- 用 `number` 存 64 位种子（精度不够，必须 `BigInt`）
- `default` 分支静默返回（新增类型时应编译报错）

---

## 与项目合并

### 三种方式

| 方式 | 适用 | 做法 |
|---|---|---|
| 整目录搬 | 想立即用完整模块 | 移到 `core/` 下，改 import 路径 |
| 按文件挑 | 只用某几块 | 单独拿走 `seed.ts` / `rng.ts` 等 |
| 对照重写 | 项目已有类似代码 | 只参考逻辑，不搬代码 |

### 合并前必做三件事

**① 统一随机源**

项目里如果已有随机实现，必须统一。两套随机会导致同一存档在不同地方算出不同结果。

**② 确认 `revision` 语义**

本实现假设 `revision` 是**回合级**单调递增整数，同回合多事件共享一个 revision。
如果项目里 revision 是事件级，种子会每个事件都变。

**③ 补条件类型**

`world/types.ts` 的 `Condition` 只有 6 种。项目里的 `Condition` 有 8 种（多了 `HOLDS` / `ITEM_AT`）。
合并时要把这些补进 `world/conditions.ts` 的 `evaluateCondition`，否则会走 `default` 分支抛错。

### 不要覆盖的地方

| 文件 | 原因 |
|---|---|
| `src-tauri/src/services/world_model/*` | 项目现有实现 |
| `app/tauri/types.ts` | 前端类型，需双向对齐 |
| `src-tauri/src/db/mod.rs` | 建表在那里，本目录只给 SQL |

---

## 下一步建议

按 `spec/11-实施看板` 的依赖链：

```
已完成  12 骰子 · 13 事件 · 14 随机 · 17 任务 · 20 时钟压力 · 05 可见性
    ↓
待做    04 NPC（情绪 + 感知 + 动向）   ← 用户提过，优先级高
    ↓
待做    18 记忆写入
    ↓
待做    15 世界局势（势力 / 声望 / 传闻）
    ↓
待做    07 文本生成（修辞自由度）
    ↓
待做    10/19 生图（视觉投影 + 负面词）
```

**04 NPC 是下一步重点**：它同时被 07（对白）和 19（生图）依赖。
