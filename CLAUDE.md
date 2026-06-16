# CLAUDE.md

本文件为其他代码代理在本仓库协作时提供中文说明。

## 项目概述

通用模拟器（Generic Simulator）已经切换为 **Windows 原生桌面端** 主线。它不是从其他项目拆分出的演示壳，而是一个围绕“技能驱动 + 交互状态机 + 本地运行”构建的叙事模拟器。

核心目标：

- 世界可生成
- 剧情可推进
- 任务可演化
- 人物可交互
- 地点可占用、可变化
- 关系可积累、可断裂
- 分支可隔离

技术主线：

- `Tauri`
- `Rust`
- `Vite + React + TypeScript`
- `SQLite`
- `LanceDB`

## 开发命令

```bash
pnpm dev
pnpm build
pnpm desktop:pack
pnpm typecheck
pnpm test
```

## 核心抽象

### 1. 技能系统

仓库统一使用 `skill` 命名，不再以旧的提示词命名作为主抽象。

- 平台技能：定义“如何生成、如何运行、如何评估”
- 世界技能：挂到具体世界版本上的运行模块
- 所有 AI 调用都要求日志、回退与可审计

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

### 3. 分支系统

项目启动即有默认 `main` 分支。

从任意快照派生分支时，需要复制：

- 叙事节点基线
- 记忆基线
- 状态图谱基线
- 关系基线

## 代码关注点

### 桌面前端

- `desktop/App.tsx`
- `desktop/api.ts`
- `desktop/types.ts`

### Rust 命令层

- `src-tauri/src/commands/simulation/project.rs`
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

- `src/shared/state-machine/`
- `src/shared/world-modeling/`
- `src/shared/narrative/fallback/`
- `src/shared/skill/foundation/`
- `src-tauri/src/models/`
- `src-tauri/src/app_state.rs`
- `src-tauri/src/db.rs`
- `src-tauri/src/llm.rs`

## 工作原则

1. 新功能优先落在 Rust 命令层，不要回到 Web API 或 Server Action 思路。
2. 先定义状态与关系，再决定文案生成方式。
3. 所有长耗时生成优先支持事件流。
4. 重要写操作优先考虑幂等性、日志和分支隔离。
5. 文档与代码注释统一使用中文。
