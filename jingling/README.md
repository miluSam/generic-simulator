# jingling/ — 伊甸扩展实现

> `spec/` 下 21 份规格的**可运行代码**。
> 独立目录，不依赖项目现有代码，不修改任何现有文件。

---

## 一句话

```bash
node run-all.ts
```

```
✓ world          59 项      ✓ npc            95 项
✓ worlddef       53 项      ✓ memory         65 项
✓ dice           67 项      ✓ situation      63 项
✓ knowledge      47 项      ✓ location       60 项
                            ✓ chapter        37 项
                            ✓ input          61 项
────────────────────────────────────────────────
合计 607 项，全部通过 ✓
```

---

## 完成度

| 规格 | 目录 | 状态 |
|---|---|---|
| 01 世界定义 | `worlddef/` | ✅ 校验 + 构造器 |
| 02 状态机 | `world/tick.ts` | 🟡 事件重放，未做物化表 |
| 03 章节回合 | `chapter/` | ✅ 含章首快进修复 |
| 04 NPC 状态机 | `npc/` | ✅ 情绪 + 感知 + 意图 |
| 05 知识可见性 | `knowledge/` | ✅ 含泄露检测 |
| 06 记忆检索 | `memory/` | ✅ 三通道装配 |
| 07 文本生成 | — | ❌ |
| 08 输入理解 | `input/` | ✅ 五种读数 |
| 09 审计 | — | ❌ 只有 SQL |
| 10 生图设计 | — | ❌ |
| 12 骰子 | `dice/` | ✅ DND + COC |
| 13 事件系统 | `world/event-pool.ts` | ✅ |
| 14 随机事件 | `world/event-pool.ts` | ✅ |
| 15 世界局势 | `situation/` | ✅ 势力/声望/传闻 |
| 16 地点 | `location/` | ✅ 危险度/容量/感官 |
| 17 任务链 | `world/quest-pool.ts` | ✅ |
| 18 记忆写入 | `memory/` | ✅ 重要度/受众 |
| 19 生图接入 | — | ❌ |
| 20 时钟压力 | `world/` | ✅ |
| 21 压力模式 | `world/pressure-pool.ts` | 🟡 只有溢出策略 |

**完整 14 份 / 部分 2 份 / 未做 4 份**（不算 11 看板）

---

## 十个模块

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
