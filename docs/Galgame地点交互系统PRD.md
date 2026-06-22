# Galgame 地点交互系统 PRD

## 1. 背景

通用模拟器的长期目标不是让 LLM 一轮一轮随机续写，而是构建一个可以持续演化的互动世界。玩家应该像 Galgame 或文字 RPG 一样，在不同地点遇到不同人物，选择与谁交互、做什么行动、是否移动到其他地点，并在关键剧情发生时被系统短暂锁定到事件流程中。

当前项目已经具备基础能力：

- `SimulationEntity` 表示 `WORLD / ACTOR / LOCATION / TASK / ITEM` 等实体。
- `SimulationRelation` 表示 `ACTOR_AT / LOCATION_CONNECTS / ACTOR_FOCUS_ON / ACTOR_OWNS_ITEM` 等关系。
- `ActionResolver` 已能解析 `SELF / INTERACT / LOCATION / ITEM` 行动。
- `generate_narrative_turn` 已在剧情推进前计算允许行动，并把允许行动传给 LLM。

但当前产品体验仍偏向“LLM 生成几个剧情选项”，缺少玩家可感知的地点交互层。玩家不知道当前地点有哪些人、哪些事件、可以去哪里、为什么此刻能或不能自由互动。

本 PRD 定义“地点交互系统”，把底层状态图谱产品化为游玩页内的可交互对象、行动面板和自由活动模式。

## 0. 当前实现状态

更新时间：2026-06-22。

### 0.1 已完成的 v1 闭环

- 已新增 `get_scene_interactions` Tauri command。
- 已新增前端 `SceneInteractionModel`、`InteractionActionGroup`、`InteractionAction` 等类型。
- 游戏页已接入右侧“当前地点”交互面板。
- 当前地点面板已能展示人物、事件、前往地点、物品和当前地点行动。
- 点击交互行动时，已将 `targetEntityType / targetEntityKey / actionId / interactionMode` 传入流式剧情推进。
- Rust 叙事入口已支持按 `actionId + targetEntityKey` 优先匹配允许行动。
- `RuntimeResolvedAction` 已扩展 `targetTaskKey / targetTaskName`，事件/任务交互不再误归成人物目标。
- `interactionMode` 已进入叙事变量，LLM 能感知当前交互模式。
- 已补 Rust 单元测试 `builds_scene_interactions_from_current_location_graph`，覆盖同地点人物、出口、物品和当前事件组装。

### 0.2 v1 仍然是基础版

- 当前交互面板是功能可用版，视觉上还不是最终 Galgame 舞台式交互。
- 当前自由输入已有本地目标推断雏形，但还不支持别名、模糊匹配、复杂句式和“命中但不可用”的前端原因提示。
- 当前事件锁定主要依赖 `TASK.payload.lifecycle` 和行动解析器，不是完整事件状态机。
- 当前 PatchValidator 已有地点移动关键约束，但人物交互、事件锁定、任务状态变更的校验还需要继续加深。
- 当前世界创建后的初始图谱质量依赖世界生成结果，仍可能出现人物、地点、关系不足导致交互面板偏空。

### 0.3 第二阶段已推进内容

- 默认 `WorldStateSchema` 已补齐基础行动模板：观察、自由输入、与人物交谈、调查事件、前往地点、使用物品。
- 世界创建时如果 LLM 没有输出 `actionTemplates`，会自动使用默认行动模板，不再生成空行动规则。
- `get_scene_interactions` 在缺少 `worldbookVersionId` 或 schema 时，也会回落到默认行动模板，兼容旧世界。
- 世界状态图谱初始化已加入最低可玩兜底：起始地点附近区域、双向 `LOCATION_CONNECTS`、可交互 NPC、NPC 位于当前地点、玩家与 NPC 的基础关系。
- 地点交互单元测试已扩展为要求人物、地点、事件行动组存在，并已验证通过。
- 默认行动模板单元测试已补充并验证通过。

### 0.4 第三阶段已推进内容

- 游戏页右侧“当前地点”面板已从调试式列表改为更克制的桌面工具面板。
- 视觉方向从彩色大渐变改为 Codex 式中性色、轻边框、低饱和阴影和任务面板感。
- 侧栏品牌区已弱化装饰性渐变，改为更像桌面工作台的 `>_` 标识与项目列表。
- 当前地点面板已按人物、事件、前往、物品、当前地点行动分组，并用紧凑行动按钮降低视觉噪音。
- 自由输入已加入第一版本地目标推断：输入中命中当前地点的人物、事件、出口或物品名称时，会优先转换为结构化行动。
- 自由输入已支持基础意图关键词：去/前往、问/聊/说、调查/查看/观察、使用/用。
- 命中结构化行动后，会携带 `targetEntityType / targetEntityKey / actionId / interactionMode` 进入流式剧情推进。

## 2. 产品目标

### 2.1 核心目标

玩家进入一个世界后，系统应能根据当前状态自动展示：

- 当前所在地点
- 当前地点可见人物
- 当前地点可交互事件或任务
- 当前可前往地点
- 当前可使用物品
- 当前是否允许自由输入
- 当前是否处于剧情锁定、事件锁定或对话模式

玩家可以选择一个对象，再选择一种行动。LLM 只在系统允许的对象和行动范围内生成剧情，并返回结构化状态变更。

### 2.2 体验目标

产品体验应接近 Galgame / 文字 RPG：

- 地点像舞台。
- 人物是可点击对象。
- 任务和事件是可调查对象。
- 移动是从当前地点前往相邻地点。
- 自由输入只在系统允许时开放。
- 关键事件发生时，系统可以锁定自由行动，只允许相关选择。

### 2.3 非目标

第一版不做复杂立绘、语音、Live2D 或地图美术。

第一版不做复杂战斗系统，只提供事件锁定和行动约束。

第一版不做多人同时交互。

第一版不要求所有关系都可视化成复杂节点图，优先保证地点内交互清晰。

## 3. 核心概念

### 3.1 交互模式

系统需要明确当前处于哪种交互模式。

```ts
type InteractionMode =
  | "FREE_ROAM"      // 自由活动，可看地点、人物、事件、移动、自由输入
  | "STORY_LOCKED"   // 关键剧情演出，只能选择剧情选项
  | "DIALOGUE"       // 正在与某个人物交互
  | "EVENT_LOCKED";  // 事件处理中，只允许事件相关行动
```

### 3.2 当前场景交互模型

前端不应直接从原始实体表里拼 UI，而应调用 Rust 命令获得一个面向游玩的模型。

```ts
type SceneInteractionModel = {
  worldbookId: number;
  branchId: number;
  mode: InteractionMode;
  location: InteractionLocation | null;
  visibleActors: InteractionActor[];
  activeEvents: InteractionEvent[];
  exits: InteractionExit[];
  usableItems: InteractionItem[];
  freeInputAllowed: boolean;
  lockedReason: string | null;
  actionGroups: InteractionActionGroup[];
};
```

### 3.3 交互对象

人物、地点、事件、物品都应成为玩家可以选择的对象。

```ts
type InteractionTargetType = "ACTOR" | "LOCATION" | "TASK" | "ITEM" | "SELF";

type InteractionActionGroup = {
  targetType: InteractionTargetType;
  targetKey: string | null;
  targetName: string;
  actions: InteractionAction[];
};

type InteractionAction = {
  id: string;
  label: string;
  intent: string;
  difficulty: string;
  available: boolean;
  reasons: string[];
};
```

## 4. 用户故事

### 4.1 在地点内选择人物交互

玩家位于“老陈家的堂屋”。系统显示当前地点人物：老陈、张科长。玩家点击“老陈”，系统展开行动：交谈、撒娇、试探、询问张科长、离开对话。玩家选择“试探”，LLM 生成与老陈的交互，并更新老陈的态度、玩家暴露程度、当前事件状态。

### 4.2 根据地点移动

玩家位于“堂屋”，出口显示：院子、厨房、后门。玩家点击“院子”，系统检查 `LOCATION_CONNECTS` 和地点状态。如果院子可达，则推进移动叙事并更新 `ACTOR_AT`。如果门被锁，则显示不可用原因。

### 4.3 事件锁定自由行动

张科长发现玩家异常后，当前任务进入 `EVENT_LOCKED`。系统隐藏普通自由输入，只显示事件相关行动：躲藏、逃跑、装傻、观察。事件结束后，系统回到 `FREE_ROAM`。

### 4.4 对话模式

玩家选择与某个人物对话后，系统进入 `DIALOGUE` 模式。底部输入框仍可用，但输入会绑定到当前人物。玩家可以选择话题、赠送物品、结束对话。结束后回到 `FREE_ROAM`。

### 4.5 自由输入

当 `freeInputAllowed = true` 时，玩家可以输入任意行动。系统会先经过行动解析和目标推断。如果输入明显对应当前地点对象，则转化为结构化行动；如果太越界，则作为自由行动提交给 LLM，但 PatchValidator 仍限制状态变化。

## 5. 产品界面

### 5.1 游戏主页面

游戏主页面保留当前对话体验，但增加“当前地点交互区”。

推荐布局：

- 中间：剧情文本、对话演出、最近行动。
- 底部：固定输入框。
- 右侧抽屉或浮层：当前地点交互。
- 顶部：存档、读档、世界树、状态。

### 5.2 当前地点交互区

交互区分为四组：

- 人物：当前地点可见人物。
- 事件：当前地点正在发生或可调查任务。
- 前往：可移动地点。
- 物品：当前可使用物品。

点击对象后展示该对象可用行动。

### 5.3 锁定状态提示

当不是自由活动模式时，界面需要清楚说明：

- 当前模式
- 为什么被锁定
- 当前可以做什么

示例：

```text
当前处于事件锁定：张科长正在观察你，暂时不能离开堂屋。
```

### 5.4 Codex 式桌面视觉方向

当前 UI 不追求游戏启动器式的大面积彩色渐变，而应更接近 Codex 的工作台气质：

- 背景使用接近纸面或深灰的中性色。
- 左侧菜单使用毛玻璃、轻边框、低饱和阴影，不使用强彩渐变。
- 右侧交互区像任务面板，不像广告卡片。
- 主要信息通过层级、留白、边框、字体重量区分，而不是靠颜色堆叠。
- 动画只用于状态切换、面板出现、按钮反馈，保持清爽。
- 玩家始终能看清“当前地点、当前可交互对象、下一步行动”，不要被装饰抢走注意力。

官方 Codex 页面强调“完成任务、展示来源/假设/变更/下一步、跨多个工作表面持续工作”。本项目的 UI 应借鉴这种思路：把游戏状态、可行动作、生成过程和调试信息做成可审阅的工作流，而不是只做一层漂亮皮肤。

## 6. 状态模型设计

### 6.1 WORLD 或 TASK 运行态

当前交互模式建议优先存放在当前任务或世界运行态中。

```json
{
  "interactionMode": "FREE_ROAM",
  "activeLocationKey": "location-chen-house-main-room",
  "activeActorKey": null,
  "activeEventKey": "task-strange-smell",
  "lockedActionIds": [],
  "freeInputAllowed": true,
  "allowedInteractionKinds": ["observe", "talk", "inspect", "travel", "item"]
}
```

### 6.2 LOCATION payload

```json
{
  "tags": ["室内", "安全区"],
  "visibility": "VISIBLE",
  "isUnlocked": true,
  "interactionPolicy": {
    "allowFreeInput": true,
    "allowTravel": true,
    "allowTalk": true,
    "allowInspect": true
  }
}
```

### 6.3 ACTOR payload

```json
{
  "visibility": "VISIBLE",
  "mood": "警惕",
  "relationship": 20,
  "topics": ["近况", "张科长", "气味"],
  "interactionTags": ["可交谈", "关键人物"]
}
```

### 6.4 TASK payload

```json
{
  "status": "IN_PROGRESS",
  "lifecycle": {
    "interactionMode": "EVENT_LOCKED",
    "phase": "confrontation",
    "lockedActionIds": ["travel", "free_input"],
    "freeInputAllowed": false
  }
}
```

## 7. 后端接口

### 7.1 获取当前地点交互

新增 Tauri command：

```ts
get_scene_interactions(input: {
  worldbookId: number;
  branchId: number | null;
}): SceneInteractionModel
```

Rust 侧职责：

- 读取当前活动分支。
- 读取当前状态图谱。
- 找到玩家当前地点。
- 计算同地点可见人物。
- 计算当前地点任务/事件。
- 计算可达地点。
- 计算可用物品。
- 调用 `ActionResolver` 得到 allowed actions。
- 按目标分组返回给前端。

### 7.2 剧情推进输入扩展

当前 `GenerateNarrativeTurnInput` 需要扩展：

```ts
type GenerateNarrativeTurnInput = {
  worldbookId: number;
  branchId: number | null;
  mode: string;
  selectedChoice: string | null;
  customInput: string | null;
  targetEntityType?: "ACTOR" | "LOCATION" | "TASK" | "ITEM" | "SELF";
  targetEntityKey?: string | null;
  actionId?: string | null;
  interactionMode?: InteractionMode | null;
};
```

### 7.3 行动解析结果扩展

`RuntimeResolvedAction` 已有目标字段，但需要确保前端拿得到分组后的结果：

```ts
type ResolvedAction = {
  id: string;
  label: string;
  kind: "SELF" | "INTERACT" | "LOCATION" | "ITEM";
  targetActorKey: string | null;
  targetLocationKey: string | null;
  targetItemKey: string | null;
  targetTaskKey: string | null;
  available: boolean;
  reasons: string[];
};
```

## 8. LLM 边界

LLM 不应该决定“玩家能不能和谁交互”。这必须由状态机决定。

LLM 只能接收：

- 当前地点
- 当前可见人物
- 当前事件
- 已允许行动
- 玩家选择的目标和行动
- 可写入的状态 patch schema

LLM 返回：

```json
{
  "prose": "剧情正文",
  "statePatch": {
    "entities": [],
    "relations": []
  },
  "nextInteractionMode": "FREE_ROAM",
  "choiceSet": []
}
```

系统必须校验：

- 玩家不能与不在同地点且不可见的人物直接交互。
- 玩家不能移动到未连接或锁定地点。
- 事件锁定时不能绕过锁定行动。
- LLM 不能随意改变玩家位置，除非当前行动允许移动。
- LLM 不能删除关键人物或地点，除非世界规则允许。

## 9. PatchValidator 要求

### 9.1 人物交互校验

当 `targetEntityType = ACTOR` 时：

- 目标必须存在。
- 目标必须可见。
- 默认必须与玩家处于同一地点。
- 如果行动是远程通讯，需要 action template 显式允许。

### 9.2 地点移动校验

当 `targetEntityType = LOCATION` 时：

- 目标地点必须存在或可由系统创建。
- 目标地点必须解锁。
- 当前地点与目标地点必须存在 `LOCATION_CONNECTS`。
- 只有 `travel / force_travel / risk` 等行动可以更新玩家 `ACTOR_AT`。

### 9.3 事件锁定校验

当当前模式为 `EVENT_LOCKED`：

- 禁止未授权移动。
- 禁止无关人物交互。
- 禁止自由输入绕过事件。
- 只允许事件任务相关状态变化。

### 9.4 状态更新校验

LLM 返回的 patch 需要校验：

- 实体类型合法。
- 关系类型合法。
- 状态枚举合法。
- 目标实体存在或允许创建。
- 变更与当前行动目标一致。

## 10. 实现计划与下一步

### 10.1 第一阶段：地点交互 v1 闭环（已完成）

- 新增 `get_scene_interactions`。
- 游戏页显示当前地点、人物、事件、出口、物品。
- 点击对象行动时传入目标对象和行动 ID。
- 每次剧情推进、切分支、读档后自动刷新地点交互。
- `interactionMode` 传入叙事变量。

### 10.2 第二阶段：交互质量与世界初始化

目标：保证每个新世界创建后都有最低可玩的地点、人物、事件和关系，避免交互面板空白。

需要实现：

- 世界创建后强制初始化最低交互图谱：主角、起始地点、当前任务、至少 1 个可交互人物或事件。
- 如果世界草案没有足够人物，系统应从设定里派生默认 NPC，而不是让面板空着。
- 起始地点至少生成一个可返回自身的地点行动和一个观察行动。
- 默认 transition rules 必须包含 `observe`、`talk/interact`、`travel`、`inspect_task`、`use_item` 五类行动模板。
- `LOCATION_CONNECTS` 至少应覆盖起始地点与 1 个相邻地点；如果世界只有一个地点，则先生成“附近区域”作为占位地点。

验收：

- 新建任意世界后，右侧地点交互面板不为空。
- 当前地点、人物或事件、至少一个行动按钮可见。
- 没有 NPC 的世界也会有事件或地点调查行动。

### 10.3 第三阶段：交互模式深化

目标：让系统真正区分自由活动、对话、剧情锁定、事件锁定。

需要实现：

- `TASK.payload.lifecycle.interactionMode` 成为当前模式的主来源。
- 点人物交互后可进入 `DIALOGUE` 模式，并记录 `activeActorKey`。
- 对话模式下输入框绑定当前人物，右侧面板优先显示当前人物话题和退出对话行动。
- `EVENT_LOCKED` 下隐藏无关人物和地点行动，只显示事件相关行动。
- `STORY_LOCKED` 下只显示剧情选项，不显示地点自由交互。

验收：

- 与人物对话时，LLM 明确知道当前对话目标。
- 事件锁定时不能通过右侧地点按钮或自由输入绕开。
- 退出对话后回到 `FREE_ROAM`。

### 10.4 第四阶段：自然语言目标推断

目标：自由输入不只是纯文本，而是能被系统尝试解析成“目标 + 行动”。

已完成基础版：

- 自由输入提交前会先用本地规则匹配当前地点对象名称。
- 可匹配人物、事件、地点出口和物品。
- 规则命中后会转为结构化输入：`targetEntityType / targetEntityKey / actionId`。
- 支持基础意图关键词：交谈、调查、移动、使用。

仍需实现：

- 对象别名、称谓、昵称和语义近似匹配。
- 规则未命中时才按 `SELF/free_input` 提交，并降低 patch 权限。
- 命中但行动不可用时，前端提示原因，不直接调用 LLM。
- 如果一句话同时命中多个对象，应让玩家确认或选择最可能目标。

验收：

- 输入“问老陈张科长的事”能绑定到老陈。
- 输入“去院子”能绑定到院子移动。
- 输入“调查气味”能绑定到当前事件。
- 输入明显越界时不会产生非法状态更新。

### 10.5 第五阶段：LLM patch 强校验

- PatchValidator 根据选择的目标和行动校验状态变更。
- 错误写入运行日志和 `planningData.patchApplyErrors`。
- UI 显示“状态更新失败但剧情已生成”的调试提示。

新增重点：

- 人物交互必须目标存在、可见、默认同地点。
- 事件锁定时只允许当前事件相关实体变更。
- 任务状态只能按允许枚举转移。
- 关系变更必须与当前目标相关，避免 LLM 无限制改全世界。

### 10.6 第六阶段：体验 polish

已完成基础版：

- 全局视觉基调已从彩色渐变调整为中性桌面工作台风格。
- 右侧地点面板已改为更紧凑的 Codex 式任务面板。
- 交互对象卡片和行动按钮已降低颜色噪音。

仍需实现：

- 当前地点面板做成可收起抽屉。
- 人物卡片显示关系、情绪、可交互标签。
- 事件卡片显示阶段、危险程度、剩余可行动作。
- 地点卡片显示锁定原因。
- 右侧面板在小屏下变成底部浮层。
- 给地点、人物、事件、物品行动加轻量动画和可用性提示。
- 继续统一设置页、模型页、技能页、观测页的中性色主题，避免局部残留旧渐变或高饱和卡片。

## 11. 数据与迁移

第一版不需要新增数据库表，优先复用：

- `SimulationEntity`
- `SimulationRelation`
- `SimulationEntityState`
- `SimulationState`
- `NarrativeNode`

可能需要补充：

- `TASK.payload.lifecycle.interactionMode`
- `LOCATION.payload.interactionPolicy`
- `ACTOR.payload.topics`
- `ACTOR.payload.interactionTags`

如果后续需要记录每次交互选择，可在第二版新增：

```sql
InteractionLog
```

字段包括：

- `worldbookId`
- `branchId`
- `nodeId`
- `locationKey`
- `targetEntityType`
- `targetEntityKey`
- `actionId`
- `playerInput`
- `createdAt`

## 12. 验收标准

### 12.1 基础交互

- 玩家进入世界后，可以看到当前地点。
- 当前地点的人物来自 `ACTOR_AT`，不是 LLM 临时编出来。
- 当前地点的出口来自 `LOCATION_CONNECTS`。
- 当前事件来自 `ACTOR_FOCUS_ON` 或地点关联任务。

### 12.2 行动约束

- 不在同地点的人物不会出现在可交互人物列表。
- 锁定地点不可移动。
- 事件锁定时自由输入不可绕过限制。
- 自由输入仍可用，但状态变更必须通过校验。

### 12.3 剧情推进

- 点人物交互后，LLM 知道目标人物是谁。
- 点地点移动后，玩家位置状态更新。
- 点事件调查后，事件阶段可推进。
- 每次推进后地点交互面板自动刷新。

### 12.4 状态持续性

- 存档会保留当前地点、人物位置、事件阶段。
- 读档后交互面板恢复到存档时刻。
- 分支派生后，不受源分支后续人物移动和事件推进污染。

## 13. 风险与应对

### 13.1 LLM 生成越界

风险：LLM 写出玩家瞬移、凭空出现人物、跳过锁定事件。

应对：PatchValidator 必须以行动目标为准校验状态变更。

### 13.2 状态图谱不完整

风险：世界创建时没有足够地点、人物、关系，交互面板为空。

应对：世界创建后初始化最低可玩图谱，至少包含主角、起始地点、一个当前目标、若干可见人物或事件。

### 13.3 UI 信息过多

风险：所有实体和关系都展示会变成调试面板。

应对：游戏页只展示当前地点相关对象；完整关系图谱放在状态按钮里。

### 13.4 自由输入和行动按钮冲突

风险：玩家既能点按钮又能自由输入，状态机不知道按哪个算。

应对：输入提交时也必须先进入目标推断；如果无法推断，则按 `SELF/free_input` 处理，但 patch 权限更低。

## 14. 推荐优先级

### 14.1 已完成优先级

- `get_scene_interactions`
- 当前地点人物/事件/出口显示
- 点击人物交互
- 点击地点移动

### 14.2 下一步最高优先级

下一步应优先做“交互模式深化 + 自然语言推断补强”，原因是：最低可玩图谱和默认行动模板已经有基础兜底，现在需要让玩家真正感到自己是在一个可自由活动又会被事件约束的世界里行动。

具体任务：

- 把 `TASK.payload.lifecycle.interactionMode` 真正作为当前模式来源。
- 点人物行动后进入 `DIALOGUE`，记录 `activeActorKey`。
- 在对话模式下，把自由输入自动绑定当前人物。
- 事件锁定时，只显示事件相关行动和被允许人物。
- 自由输入命中当前对象但行动不可用时，在前端提示原因，不再直接送给 LLM。
- 为人物、事件、地点、物品增加别名字段或从 payload 中抽取别名，提高自然语言命中率。
- 补集成测试：自由输入“去某地点 / 问某人物 / 调查某事件 / 使用某物品”能转成结构化行动。

### 14.3 第二优先级

- 继续统一 UI 外观。
- 设置页、模型页、技能页、观测页都收敛到同一套 Codex 式中性工具面板。
- 当前地点面板做成可收起抽屉。
- 小屏下把右侧面板切为底部浮层。

### 14.4 第三优先级

- 物品交互
- 人物话题
- 关系变化 UI
- InteractionLog

## 15. 下一轮更新建议

下一轮建议分两条线并行推进：交互系统深化与 UI 统一收口。

交互系统目标：

- 完成 `DIALOGUE / EVENT_LOCKED / STORY_LOCKED` 的真实模式切换。
- 自由输入命中对象但不可用时，前端显示原因。
- PatchValidator 继续收紧人物、事件、地点、物品变更边界。
- 每次推进后，地点面板、状态面板、世界树都从同一份状态快照刷新。

UI 目标：

- 继续去掉旧式大渐变和高饱和色块。
- 左侧菜单保持轻、窄、毛玻璃和任务列表感。
- 游戏页主区域保持“正文优先”，右侧只承担当前地点和可行动作。
- 设置、模型、技能、观测页统一成 Codex 式工具面板：标题、说明、操作、状态清晰分层。

## 16. 一句话定义

地点交互系统要把“LLM 续写剧情”升级成“玩家在状态机控制的世界里选择对象和行动，LLM 负责表现，代码负责规则和状态”。
