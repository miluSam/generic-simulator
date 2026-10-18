# CLAUDE.md

本文件为其他代码代理在本仓库协作时提供中文说明。

## 项目概述

伊甸是 **Windows 原生桌面端的多模态交互世界与生成流平台**，名字取自传说中的最初世界。它围绕“技能驱动 + 交互状态机 + 本地运行 + 用户可编排生成流”建设。产品方向与边界以 `AGENTS.md` 和 [多模态生成流与角色表现架构](docs/多模态生成流与角色表现架构.md) 为准。

核心目标：

- 世界可生成
- 剧情可推进
- 任务可演化
- 人物可交互
- 地点可占用、可变化
- 关系可积累、可断裂
- 分支可隔离
- NPC 的人格、情绪、关系和个人记忆可持续演化
- 用户可组合 ComfyUI 图片生成、Open-LLM-VTuber 语音和 Live2D 表现、LLM 叙事及可选 Jev 判定
- 借鉴 SillyTavern 的角色与知识组织、AIRI 的情绪动作协议；完整导入和媒体表现仍处于规划阶段

## 当前实施顺序

文字主链路与目标 NPC 上下文/行动校验 → NPC 人格、情绪、关系、记忆与存档 → 可选 Jev 判定 → 语音/Live2D → 最后 ComfyUI、媒体资产与跨模态生成流。

文字输入与目标校验、NPC 文字闭环第一版已落地：刺激判定、本地情绪与定向关系、角色私有记忆及同事务存档/分支恢复。新共创世界要求结构化地点、全部 NPC 的初始位置和可达的第一章（至少两步有序目标；后面的章节在游玩时续写）；作者核验指出的措辞问题会自动只改那几句再核验，最多两轮；本地规则从获准行动及 NPC 原话线索推进目标、解锁地点，前端显示当前目标与本轮变化。

Jev 原生协议已接入：`DECISION` + `jev-systemone` 支持 Choice / Score / Noul 严格校验和连接探针；NPC 实际使用 Choice / Noul 判定话语刺激与证据，不请求无用途的强度分数。数值由本地规则更新，刺激判定失败或未配置 Jev 时使用文字模型分类。官方真实三类型探针、NPC 调用和中文小样本检查已执行，效果与保守词表限制见桌面 API 测试记录；不以 mock 或少量样本代表全面质量。

配置 Jev 时，当前 `TALK` 任务的 NPC 原话另经 Noul 线索语义核验。本人 `knownFacts` / `profile.knownFacts` 有匹配单条事实时发送 `requiredClue`、`requiredInformation`、`npcReply`，短标签不替代具体事实；无匹配事实时使用原两字段请求。结果完整绑定任务、目标、线索、具体事实和本轮完整回复；实际目标推进仍由本地行动与状态规则校验，并同事务保存审计。未配置时使用有限词法后备，自然改写可能漏判。核验失败或确定性不足会保留对白与本轮 NPC 交互，提示目标未推进，允许继续追问。

2026-10-11 真实 DeepSeek + Jev 已完成一条 3 任务、5 目标的有限剧情链，两位 NPC 私有回忆和最终持久状态通过只读核对；记录见[桌面 API 测试](docs/桌面API测试.md)。更广泛世界与长期游玩仍需独立验收。

显式续章 `CONTINUE_STORY` 已实现并构建：当前分支全部受管任务完成且无剧情锁后，玩家可继续剧情并填写可选方向。每章新增一个含 1–4 个有序目标的任务（通常两到三个取信息的步骤），只引用现有人物、地点、路线与本人平铺事实；本地逐步验证可达性和行动权限，不跳过未完成/失败任务。NPC 私有回忆和任意 profile 秘密不进入续章上下文；新任务与叙事、状态、焦点同事务提交，分支/状态/图谱基线比较（CAS）拒绝过期结果。前端显示目标完成数；一个真实世界的两段续章和途中恢复已通过，详见[桌面 API 测试](docs/桌面API测试.md)，不等同无限导演或全面叙事一致。

模型不得覆盖本地托管的 NPC 心理字段或任务推进字段；NPC 私有回忆不得混入其他角色上下文。`NPC_SAID` 只证明说过线索，不等于世界真相。旧世界不自动补任务或迁移，已有分支不从现行全局模板补写。有限显式任务链不等于无限导演；完整语义、长期记忆检索和媒体能力仍待实现。

采用模块化单体 Tauri + Rust + SQLite，不建设通用 DAG、插件平台或媒体任务底座；流式和非流式共用规则与持久化服务。具体能力与验证边界见架构文档。

技术主线：

- `Tauri`
- `Rust`
- `Vite + React + TypeScript`
- `SQLite`
- `LanceDB` / embedding（按后续检索需求接入与验证）

## 开发命令

```bash
pnpm dev
pnpm build
pnpm desktop:pack
pnpm typecheck
pnpm test
pnpm test:rust
pnpm test:desktop-api
```

## 核心抽象

### 1. 技能系统

仓库统一使用 `skill` 命名，不再以旧的提示词命名作为主抽象。

- 平台技能：定义“如何生成、如何运行、如何评估”
- 世界技能：挂到具体世界版本上的运行模块
- 所有 AI 调用都要求日志与可审计

### 2. 交互状态图谱

LLM 不直接拥有世界真相。世界真相应该体现在状态图谱与快照里。

当前状态机围绕以下实体展开：

- `WORLD`
- `ACTOR`
- `LOCATION`
- `TASK`
- `RELATION`

关系层用于描述：

- 人物处于哪个地点
- 人物当前关注哪个任务
- 世界包含哪些地点
- 地点当前承载哪些任务

新世界由 `services/world_seed.rs` 校验地点连通、NPC 位置、线索知识与按任务顺序的可达性；`services/story_progression.rs` 根据实际行动维护 `TASK.payload.progression`。剧情、NPC 记忆和任务变化在同一事务保存，提交后重新计算可用动作。常规同步不得覆盖作者描述或复活终态任务。

### 3. 分支系统

项目启动即有默认 `main` 分支。

从任意快照派生分支时，需要复制：

- 叙事节点基线
- 记忆基线
- 状态图谱基线
- 关系基线

## 代码关注点

### 桌面前端

- `app/App.tsx`
- `app/tauri/api.ts`
- `app/tauri/types.ts`

### Rust 命令层

- `src-tauri/src/commands/world_modeling/worldbook.rs`
- `src-tauri/src/commands/world_modeling/world_skill.rs`
- `src-tauri/src/commands/narrative/generation.rs`
- `src-tauri/src/commands/state_machine/memory.rs`
- `src-tauri/src/commands/state_machine/branch.rs`
- `src-tauri/src/commands/state_machine/graph.rs`
- `src-tauri/src/commands/runtime/eval.rs`
- `src-tauri/src/commands/runtime/observability.rs`
- `src-tauri/src/commands/runtime/system.rs`

### 数据与运行基础设施

- `core/state-machine/`
- `core/world-modeling/`
- `core/skill/foundation/`
- `src-tauri/src/models/`
- `src-tauri/src/app_state.rs`
- `src-tauri/src/db/`
- `src-tauri/src/llm/`
- `src-tauri/src/services/`

## 工作原则

1. 新功能优先落在 Rust 命令层，不要回到 Web API 或 Server Action 思路。
2. 先定义状态与关系，再决定文案生成方式。
3. 所有长耗时生成优先支持事件流。
4. 重要写操作优先考虑幂等性、日志和分支隔离。
5. 文档与代码注释统一使用中文。
6. 前端业务继续使用 Tauri；Rust 适配器可以连接本机或远程 ComfyUI、语音等服务。桌面核心不需要 HTTP 服务壳，不等于禁止外部生成服务。
