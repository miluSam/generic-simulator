# AGENTS.md

本文件为 Codex 在此仓库中工作时提供指导。

## 项目概述

通用模拟器（Generic Simulator）是一个 **Windows 原生桌面端** 的多题材文本模拟器。项目核心目标是把世界生成、剧情推进、任务演化、人物关系、地点状态、记忆压缩和评估统一收束为：

- **技能驱动**
- **状态机约束**
- **本地优先**

当前技术主线：

- `Tauri`
- `Rust` 命令层与事件流
- `Vite + React + TypeScript + Tailwind CSS v4`
- `SQLite`
- `LanceDB`

不再保留 Web 发布能力，不再以 `Next.js / App Router / Server Action / Electron` 为产品主线。

## 开发命令

所有命令都通过 `scripts/run-local-bin.cjs` 包装器执行，该脚本会将 `HOME/TEMP` 重定向到 `.codex-home` / `.codex-tmp`：

```bash
pnpm dev              # 启动 Tauri 桌面开发模式
pnpm build            # 构建桌面应用（不打安装包）
pnpm desktop:dev      # 同 pnpm dev
pnpm desktop:build    # 同 pnpm build
pnpm desktop:pack     # 打 Windows 安装包（NSIS）
pnpm typecheck        # TypeScript 类型检查（tsc --noEmit）
pnpm test             # 运行 vitest 测试
pnpm desktop:debug-build # 构建可双击运行的 Debug 桌面 exe
```

测试位于 `tests/` 目录。纯 TypeScript 的领域逻辑已经收敛到 `core/`，避免再回到旧的 Web/Prisma 目录结构。

## 环境变量

参考 `.env.example`。必需项：

- `DATABASE_URL`：SQLite 文件路径
- `ENCRYPTION_KEY`：64 字符十六进制 AES-256 密钥

可选项：

- `SESSION_SECRET`
- `EMBEDDING_DIR`

密钥可通过以下命令生成：

```bash
node -e "console.log(require('crypto').randomBytes(32).toString('hex'))"
```

## 桌面导航结构

桌面前端当前围绕以下模块组织：

- 世界
- 状态机
- 模型
- 技能
- 世界技能
- 运行观测
- Eval
- 剧情分支
- 设置

前端不得再绕回本地 HTTP、Web 路由或 Server Action。所有业务调用统一走：

- 普通命令：Tauri `invoke`
- 流式生成：Rust 后台事件

## 技能系统

项目统一采用 **技能（Skill）驱动** 抽象。

### 1. 平台技能

平台技能负责定义生成规则、运行规则和元能力，例如：

- 世界观生成
- 世界技能模块生成
- 叙事规划
- 记忆压缩
- Eval 判定

### 2. 世界技能

世界技能是发布到具体世界版本上的运行模块。运行期应读取已发布世界技能，而不是临时拼接旧式提示词。

### 3. Fallback 原则

所有 AI 主链路必须有清晰 fallback：

- 模型不可用时仍能运行
- 世界生成失败时仍能给出结构化可落库结果
- 剧情推进失败时仍能维持状态图谱推进

## 交互状态机

这个项目的核心难点不是“生成文字”，而是让 **剧情、任务、人物、地点、关系、世界局势** 都具备连续状态。

当前桌面端已经引入状态图谱层，核心实体包括：

- `WORLD`
- `ACTOR`
- `LOCATION`
- `TASK`
- `RELATION`

核心思想：

- 每个实体都有可追踪状态快照
- 每轮推进都允许更新实体状态与实体关系
- 人物、地点、任务必须是可交互节点，而不是叙事文本里的装饰词
- 分支创建时需要复制状态图谱基线，保证分支隔离

设计时优先考虑：

- 状态字段是否能长期稳定演化
- 状态变化是否能被日志和快照追溯
- LLM 输出是否受到系统状态约束
- 不同题材是否能在统一实体模型上扩展

## 当前重点目录

- `app/`：桌面前端
- `app/tauri/`：前端对 Rust `invoke / event` 的调用封装
- `core/state-machine/`：状态机核心、记忆策略与状态文本化逻辑
- `core/world-modeling/`：世界模板、世界种子、世界事实抽取与世界生成 fallback
- `core/narrative/fallback/`：纯叙事 fallback 引擎
- `core/skill/foundation/`：技能模板与基础渲染能力
- `core/retrieval/`：embedding 与检索相关纯常量
- `src-tauri/src/commands/simulation/`：世界管理与主线模拟入口
- `src-tauri/src/commands/world_modeling/`：世界观、世界技能与世界运行配置
- `src-tauri/src/commands/state_machine/`：状态图谱、记忆、快照与分支
- `src-tauri/src/commands/narrative/`：剧情推进与叙事生成
- `src-tauri/src/commands/runtime/`：系统设置、运行观测与 Eval
- `src-tauri/src/commands/skill/`：模型与平台技能中心
- `src-tauri/src/models/`：按领域拆分的命令 DTO
- `src-tauri/src/app_state.rs`：应用数据目录与运行路径装配
- `src-tauri/src/db/`：SQLite 表结构初始化
- `src-tauri/src/llm/`：OpenAI-compatible 模型调用层
- `src-tauri/src/services/`：Rust 业务服务与命令共用能力
- `docs/桌面状态机与交互图谱设计.md`：状态机设计说明

## 架构原则

### 1. 本地优先

- 数据目录落在应用数据目录
- 不依赖 `localhost`
- 不依赖 Redis
- 不依赖远程 Web 服务壳

### 2. 流式优先

世界生成、剧情生成等长耗时任务要优先支持流式事件，让桌面前端能看到阶段与 chunk。

### 3. 幂等与可回放

- 关键写操作需要 request id / idempotency key
- 重要状态变更需要日志与快照
- 分支派生必须可回放、可审计

### 4. 状态先于文案

在复杂剧情系统里，文案只是状态变化的表现层。新增功能时，先思考：

1. 这会新增什么实体？
2. 这会改变什么状态？
3. 这会影响什么关系？
4. 这能否被分支复制与回放？

只有这四个问题明确之后，再考虑 LLM 如何生成更好的表达。
