# world/ — 世界局势推演（初版实现）

> 对应规格：`spec/12`（骰子）、`spec/13`（事件）、`spec/14`（随机）、
> `spec/15`（局势）、`spec/20`（时钟压力）、`spec/21`（模式权限）

这个目录是**独立可运行的初版实现**，不依赖项目现有代码，也不修改任何现有文件。
目的是先跑通逻辑，之后按需合并。

---

## 1. 目录结构

```
world/
├── seed.ts            确定性种子（FNV-1a 64）
├── rng.ts             xorshift64* + 权重抽取 + 洗牌
├── types.ts           全部共享类型
├── conditions.ts      条件求值（6 种条件）
├── clock.ts           世界时钟（回合 → 时段 → 天）
├── event-pool.ts      事件池（条件 / 地区 / 时间 三个入口）
├── pressure-pool.ts   压力池（增长 / 跨阈值 / 预告 / 风险溢价）
├── quest-pool.ts      任务池（依赖图 / 环检测 / 解锁 / 完成 / 失败）
├── tick.ts            推演内核（把上面全部串成一个回合）
├── sample-world.ts    示例世界：河湾磨坊
├── selftest.ts        自测（58 项断言）
├── index.ts           统一出口
└── README.md
```

---

## 2. 跑起来

```bash
# 需要 Node 22+（用于 TypeScript 类型剥离）
node world/selftest.ts
```

当前输出：

```
一、种子确定性          5 项
二、RNG 质量            6 项
三、时钟                5 项
四、条件求值           11 项
五、压力跨过判定       13 项
六、任务依赖图          7 项
七、完整推演（20 回合） 6 项
八、重放一致性          3 项
九、种子参与权重抽取    4 项
────────────────────────────
合计 58 项，全部通过
```

---

## 3. 核心设计

### 3.1 随机必须可复现

```ts
const seed = deriveSeed({
  worldbookId: 1,
  branchId: 2,
  revision: 10,
  key: 'region:millroom',
});
// 同一组输入 → 永远同一个种子
```

**禁止 `Math.random()`**。随机只发生一次，之后全靠重放。

### 3.2 阈值只按"跨过"判定

```ts
// ✅ 正确：from < at <= to
crossedThresholds(track, { fromValue: 6, toValue: 7 });  // → []

// ❌ 错误：to >= at
// 玩家压制后回升会重复触发同一段剧情
```

这是本模块最容易写错的地方，自测里有 4 项专门守它。

### 3.3 压力满不结束游戏

```ts
overflowPolicy({ mode: 'BALANCED', pressureCanEndGame: false })
// → 'ESCALATE'（恶化但不结束）

overflowPolicy({ mode: 'IMMERSIVE', pressureCanEndGame: true })
// → 'END_GAME'（只有玩家显式开启才允许）
```

### 3.4 一个回合的顺序

```
① 时钟推进       advanceClock
② 压力增长       tickPressure
③ 阈值触发       crossedThresholds
④ 事件选择       条件 / 地区 / 时间，按优先级截断到 2 个
⑤ 任务推进       失败 → 时限 → 目标 → 完成 → 解锁
⑥ 刷新预告       forecastThresholds
```

全部纯函数，`snapshot` 不可变。

---

## 4. 内容怎么写

### 4.1 事件

```ts
{
  eventKey: 'lamp-oil-runs-out',
  title: '灯油见底',
  category: 'AMBIENT',
  trigger: { kind: 'ALL', conditions: [] },   // 无条件，靠池触发
  nextEvents: [
    { eventKey: 'lamp-goes-out', delayTurns: 2, conditions: [] },
  ],
  onceOnly: true,
  cooldownTurns: 0,
  priority: 60,
}
```

### 4.2 压力轨道

```ts
{
  trackKey: 'chaos',
  maxValue: 10,
  ratePerTurn: 0,
  ratePerPhase: 1,          // 每跨一个时段 +1
  thresholds: [
    { atValue: 3, eventKey: 'roads-become-dangerous',
      message: '路上开始有流民了', onceOnly: true },
  ],
  reliefs: [
    { triggerKind: 'QUEST', triggerKey: 'repair-wheel',
      delta: -2, message: '镇上的人松了口气' },
  ],
}
```

### 4.3 任务

```ts
{
  questKey: 'repair-wheel',
  requires: [],                                  // 前置
  objectives: [
    { objectiveKey: 'clear-sluice',
      description: '到上游闸口砍开堵住的树枝',
      goal: { type: 'SLOT', entityKey: 'gate',
              slotKey: 'channel', value: '通了' },
      required: true },
  ],
  deadlineTurn: null,
  failureConditions: [],
}
```

**注意**：`goal` 是**条件**，不是动作。见规格 4.8「目标 = 条件」。

---

## 5. 怎么合并到项目

### 5.1 三种合并方式

| 方式 | 适用 | 做法 |
|---|---|---|
| **整目录搬** | 想立即用一个完整模块 | 把 `world/` 移到 `core/world/`，改 import 路径 |
| **按文件挑** | 只想用某几块 | 单独拿走 `seed.ts` / `rng.ts` 等 |
| **对照重写** | 项目已有类似代码 | 只参考逻辑，不搬代码 |

### 5.2 合并前必做的三件事

**① 确认随机源一致**

项目里如果已有随机实现，必须统一。两套随机源会导致同一存档在不同地方算出不同结果。

**② 确认 `revision` 语义**

本模块假设 `revision` 是**回合级**单调递增整数，同回合多事件共享一个 revision。
如果项目里 revision 是事件级，种子会每个事件都变。

**③ 确认条件类型能对上**

`types.ts` 里的 `Condition` 只有 6 种。项目里的 `Condition` 有 8 种（多了 `HOLDS` / `ITEM_AT`）。
合并时要把这些补进 `conditions.ts` 的 `evaluateCondition`，否则会走 `default` 分支抛错。

### 5.3 不要覆盖的地方

| 文件 | 原因 |
|---|---|
| `src-tauri/src/services/world_model/*` | 项目现有实现，合并应新增而非替换 |
| `app/tauri/types.ts` | 前端类型，需要双向对齐 |
| `src-tauri/src/db/mod.rs` | 建表在这里，本模块只给 SQL 不给 Rust |

**本目录是纯新增，不碰任何现有文件。**

---

## 6. 与规格的对应

| 规格 | 本目录的实现 | 未实现 |
|---|---|---|
| spec/12 骰子 | `rng.ts`（骰子原语） | DND/COC 检定规则（`dice` 目录单独做） |
| spec/13 事件 | `event-pool.ts` + `tick.ts` | 效果执行（`effects` 是字符串占位） |
| spec/14 随机 | `event-pool.ts` 的 region/timed | 传闻生成 |
| spec/15 局势 | 未实现 | 势力 / 声望 / 传闻 |
| spec/20 时钟压力 | `clock.ts` + `pressure-pool.ts` | 灾厄 |
| spec/21 模式权限 | `overflowPolicy` | 召唤 / 坏结局 / 上帝模式 |

**核心三项（事件池、任务池、压力池）已完整实现。**

---

## 7. 代码约定

### 7.1 命名

| 类型 | 规则 | 例 |
|---|---|---|
| 文件 | kebab-case | `event-pool.ts` |
| 类型 | PascalCase | `EventDefinition` |
| 函数 | camelCase | `selectRegional` |
| 常量 | SCREAMING_SNAKE | `MAX_CHAIN_DEPTH` |
| 私有 | 无前缀 | `rankAndLimit` |

### 7.2 禁止

```ts
// ❌ Math.random()
// ❌ 可变全局状态
// ❌ 修改入参
// ❌ 用 number 存 64 位种子（精度不够，必须 BigInt）
// ❌ 在 default 分支静默返回 false（新增条件类型时应编译报错）
```

### 7.3 类型安全

`conditions.ts` 和 `event-pool.ts` 用了穷尽检查：

```ts
default: {
  const exhaustive: never = condition;   // 新增类型时这里编译报错
  throw new Error(`未知的条件类型：${JSON.stringify(exhaustive)}`);
}
```

**这是故意的**：让"忘记处理新类型"在编译期暴露。

---

## 8. 已知限制

| 限制 | 说明 |
|---|---|
| 条件只有 6 种 | 项目有 8 种，合并时需补齐 |
| 效果是字符串 | `effects: string[]` 只是占位，未真正执行 |
| 无存档序列化 | `Map` / `Set` 需要转 JSON，合并时要做 |
| 无 UI | 纯逻辑层 |
| 单地点 | `tickWorld` 假设玩家不动，移动要调 `onLocationChanged` |

---

## 9. 下一步

按 `spec/11-实施看板` 的阶段 F–K：

```
F 骰子 + 地点     ← 骰子原语已有，缺 DND/COC 规则
G 事件系统        ← 本目录已覆盖
H 随机 + 局势     ← 随机已覆盖，局势未做
I 任务链          ← 本目录已覆盖
J 记忆写入        ← 未做
K 生图接入        ← 未做
```

**下一步建议**：先补 `dice/`（DND/COC 检定），因为压力与事件的"风险"最终要靠它落地。
