# AGENTS.md

本文件为 Codex 在此仓库中工作时提供指导。

## 项目概述

通用模拟器（Generic Simulator）是从 MOB.AI 工程骨架重构出的多题材、多模型、多玩法文本模拟平台。同时支持 Web 端和桌面端（Electron），可单机本地运行，也可部署为多人服务。

技术栈：**Next.js 15 App Router + TypeScript + Prisma + SQLite + Tailwind CSS v4 + Electron + LanceDB**

## 开发命令

所有命令都通过 `scripts/run-local-bin.cjs` 包装器执行，该脚本会将 `HOME/TEMP` 重定向到 `.codex-home` / `.codex-tmp`：

```bash
pnpm dev              # 启动 Web 开发服务器，端口 3017
pnpm build            # 生产构建（standalone 模式）
pnpm start            # 生产启动，端口 3017
pnpm desktop:dev      # 启动 Electron 桌面开发模式
pnpm desktop:build    # 打包 Electron 桌面应用
pnpm typecheck        # TypeScript 类型检查（tsc --noEmit）
pnpm test             # 运行 vitest 测试（tests/**/*.test.ts）
pnpm prisma:generate  # 生成 Prisma client 到 src/generated/prisma/
pnpm prisma:push      # 推送 schema 到 SQLite（--skip-generate）
```

测试位于 `tests/` 目录，使用 vitest。Prisma client 输出到 `src/generated/prisma/`，并已被 `.gitignore` 排除。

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

## 架构

### 路由结构

- `/`：首页，展示项目列表、创建项目表单和核心能力
- `/projects/[slug]`：项目详情，包含世界观工作台、游戏界面、叙事节点与记忆展示
- `/admin`：后台首页
- `/admin/models`：模型配置 CRUD
- `/admin/skills`：平台元技能管理
- `/admin/world-skills`：世界技能包矩阵

所有页面使用 `export const dynamic = "force-dynamic"`。所有数据变更均为 Server Action。

### 双层技能系统

这是当前项目最重要的抽象。

1. **平台元技能**（`SkillTemplate` / `SkillVersion`，在 `/admin/skills` 管理）

这些技能负责回答“如何为某个世界版本生成运行时技能模块”。它们不直接产出剧情，而是生成真正运行期消费的世界技能。关键的 `meta.module.*` 系列技能与 `WorldSkillModuleKey` 一一对应。

2. **世界技能包**（`WorldSkillPack` / `WorldSkillModule` / `WorldSkillModuleVersion`，在 `/admin/world-skills` 管理）

按世界版本生成。每个技能包包含 12 个模块，如：

- `WORLD_CONTEXT_NORMALIZER`
- `NARRATIVE_WRITER`
- `MEMORY_COMPRESSOR`
- `LOOP_GUARD`
- `STYLE_GUARD`
- `EVAL_JUDGE`

这些模块是游戏运行时真正消费的技能定义。

生成流程：

选择一个世界版本 → 对某个模块点击“生成” → 执行对应 `meta.module.*` 元技能 → 将结果保存为 `WorldSkillModuleVersion`

### 核心库（`src/lib/`）

- `prisma.ts`：Prisma 单例客户端
- `database.ts`：`isDatabaseConfigured()` 守卫函数
- `utils.ts`：`slugify()`、`formatDateTime()`、表单数据提取工具
- `crypto.ts`：AES-256-GCM 加解密与遮蔽显示
- `skill/runtime.ts`：平台技能执行引擎，负责解析已发布技能、渲染模板、调用模型和 fallback
- `skill/defaults.ts`：平台默认技能定义
- `world-skill/service.ts`：世界运行技能解析、生成与执行封装
- `world-skill/defaults.ts`：12 个世界技能模块的 fallback 草稿
- `worldbook/template.ts`：世界模板 schema 与解析器
- `worldbook/seed.ts`：世界模板 / 文本简述转统一种子数据
- `worldbook/persist.ts`：事务化落库
- `worldbook/dialogue.ts`：通过技能生成世界模板，同时提供 fallback
- `narrative/engine.ts`：确定性 fallback 叙事引擎
- `memory/policy.ts`：记忆压缩策略
- `memory/service.ts`：记忆加载、永久记忆创建、摘要压缩

### 关键架构模式

**Fallback 优先的 AI 设计**

每个 AI 调用都必须提供 `fallback()`。当模型不可用、未激活或出错时，系统会优雅降级到确定性输出。

**幂等性**

`NarrativeNode` 使用唯一 `idempotencyKey`，避免重复提交产生重复剧情节点。

**记忆压缩**

当 `RECENT_CONTEXT` 超过 4 条时，通过 `MEMORY_COMPRESSOR` 世界技能将超出内容压缩为 `SUMMARY_MEMORY`，并记录完整 `LlmCallLog`。

**世界观版本管理**

`Worldbook` 通过 `publishedVersionId` 指向当前已发布版本，运行期始终读取已发布版本。

### Prisma Schema 关键关系

- `SimulationProject -> Worldbook -> WorldbookVersion -> WorldSkillPack -> WorldSkillModule -> WorldSkillModuleVersion`
- `SimulationProject -> Actor / SimulationState / NarrativeNode / MemoryEntry / LlmCallLog`
- `ModelConfig` 同时被 `SkillTemplate` 和 `WorldSkillModuleVersion` 引用
- `NarrativeNode` 是自引用树，并与 `NarrativeSegment` 一对一
- `MemoryEntry` 具有 `[projectId, type, memoryKey]` 复合唯一约束

### MemoryType 枚举

- `RECENT_CONTEXT`
- `STORY_STATE`
- `TASK`
- `RELATION`
- `LOCATION`
- `ITEM`
- `SUMMARY_MEMORY`
- `PERMANENT_MEMORY`

### UI 约定

- Tailwind CSS v4（基于 `@import "tailwindcss"`）
- 界面全部中文（zh-CN）
- 无组件库，纯 Tailwind 工具类
- 统一卡片样式：`rounded-2xl border border-slate-200 bg-white p-6 shadow-sm`
- 空状态使用虚线边框卡片
- 数据库未配置提示使用 amber 警告框

### 当前开发阶段

已完成：

- 模型 CRUD 后台
- 平台元技能 CRUD 及版本管理
- 世界技能包生成（每个世界版本 12 个模块）
- 文本快速建世界 + JSON 模板导入
- LLM 驱动的世界观对话生成
- 叙事引擎（LLM 路径 + 确定性 fallback）
- 记忆压缩（含 fallback）
- 所有 AI 调用的 `LlmCallLog` 记录

规划中但尚未完成：

- 向量检索
- BullMQ 异步压缩
- Eval 系统
- 用户认证 / Session
- 防循环护栏深度集成
- 存档 / 分支能力
