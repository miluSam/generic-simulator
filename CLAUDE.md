# CLAUDE.md

本文件为 Claude Code（claude.ai/code）在此仓库中工作时提供指导。

## 项目概述

通用模拟器（Generic Simulator）—— 从 MOB.AI 工程骨架重构出的**多题材、多模型、多玩法文本模拟平台**。同时支持 Web 端和桌面端（Electron），可单机本地运行，也可部署为多人服务。

技术栈：**Next.js 15 App Router + TypeScript + Prisma + SQLite + Tailwind CSS v4 + Electron + LanceDB**。

## 开发命令

所有命令通过 `scripts/run-local-bin.cjs` 包装器执行，该脚本会将 HOME/TEMP 重定向到 `.codex-home`/`.codex-tmp` 目录：

```bash
pnpm dev              # 启动 Web 开发服务器，端口 3017
pnpm build            # 生产构建（standalone 模式）
pnpm start            # 生产启动，端口 3017
pnpm desktop:dev      # 启动 Electron 桌面开发模式
pnpm desktop:build    # 打包 Electron 桌面应用
pnpm typecheck        # TypeScript 类型检查（tsc --noEmit）
pnpm test             # 运行 vitest 测试（tests/**/*.test.ts）
pnpm prisma:generate  # 生成 Prisma client → src/generated/prisma/
pnpm prisma:push      # 推送 schema 到 SQLite（--skip-generate）
```

测试位于 `tests/` 目录，使用 vitest。Prisma client 输出到 `src/generated/prisma/`（非默认的 `node_modules/.prisma`），且已被 `.gitignore` 排除。

## 环境变量

参考 `.env.example`。必需：`DATABASE_URL`（SQLite 文件路径）、`ENCRYPTION_KEY`；可选：`SESSION_SECRET`、`EMBEDDING_DIR`（LanceDB 向量库路径）。

`ENCRYPTION_KEY` 为 64 字符十六进制字符串（AES-256 密钥），生成方式：
```bash
node -e "console.log(require('crypto').randomBytes(32).toString('hex'))"
```

## 架构

### 路由结构

- `/` — 首页：项目列表、创建项目表单、核心能力展示
- `/projects/[slug]` — 项目详情：世界观工作台、游戏界面、叙事节点、记忆展示
- `/admin` — 后台首页，含统计卡片
- `/admin/models` — 模型配置 CRUD（LLM 供应商管理）
- `/admin/prompts` — 平台元 Prompt 管理（模板 + 版本工作流）
- `/admin/world-prompts` — 世界 Prompt 包矩阵（每个世界版本 12 个模块）

所有页面使用 `export const dynamic = "force-dynamic"`。所有数据变更均为 Server Action。

### 双层 Prompt 系统

这是整个项目架构上最重要的设计：

1. **平台元 Prompt**（`PromptTemplate`/`PromptVersion`，在 `/admin/prompts` 管理）：这些是"元 Prompt"，负责为特定世界版本生成运行时 Prompt 模块。回答"如何为世界 X 编写 Prompt"的问题。关键的 `meta.module.*` 系列 Prompt 与 `WorldPromptModuleKey` 一一对应。

2. **世界 Prompt 包**（`WorldPromptPack`/`WorldPromptModule`/`WorldPromptModuleVersion`，在 `/admin/world-prompts` 管理）：按世界版本生成。每个包包含 12 个模块（`WORLD_CONTEXT_NORMALIZER`、`NARRATIVE_WRITER`、`MEMORY_COMPRESSOR`、`LOOP_GUARD`、`STYLE_GUARD`、`EVAL_JUDGE` 等），这些是游戏运行时实际消费的 Prompt。

生成流程：选择一个世界版本 → 对某个模块点击"生成" → 执行对应的 `meta.module.*` 元 Prompt → 将结果保存为 `WorldPromptModuleVersion`。

### 核心库（`src/lib/`）

- **`prisma.ts`**：Prisma 单例客户端，开发模式下通过 `globalThis` 缓存避免热重载时重复创建。
- **`database.ts`**：`isDatabaseConfigured()` 守卫函数——页面在查询数据库前先检查环境变量是否配置。
- **`utils.ts`**：`slugify()`（支持中文的 slug 生成）、`formatDateTime()`（zh-CN 格式化）、表单数据提取辅助函数（`toOptionalString`、`toBoolean`、`toInteger`）。
- **`crypto.ts`**：AES-256-GCM 加密工具。`encrypt()`/`decrypt()` 加解密，`safeDecrypt()` 兼容明文（非 `enc:` 前缀直接透传），`maskSensitive()` 遮蔽显示（前4后4）。密钥来自 `ENCRYPTION_KEY` 环境变量。`ModelConfig` 的 `apiKey`/`accessKeyId`/`secretAccessKey` 字段在 `model-action.ts` 保存时加密，在 `runtime.ts` 调用模型时通过 `safeDecrypt()` 解密。
- **`prompt/runtime.ts`**：核心 AI 执行引擎。`executeStructuredPrompt()` 接收 prompt key、变量、zod schema 和 `fallback()` 函数。解析链路：数据库已发布版本 → 代码默认值 → fallback。调用 OpenAI 兼容的 `/chat/completions` API。JSON 提取策略：直接解析 → 代码块匹配 → 正则匹配大括号。
- **`prompt/defaults.ts`**：所有平台 Prompt 的硬编码默认定义——当数据库中没有已发布版本时使用。包含 `world_generation_dialogue`、`meta.world_prompt_blueprint` 以及所有 `meta.module.*` Prompt。
- **`world-prompt/service.ts`**：`resolveWorldRuntimePrompt()` 自动按需生成缺失模块，`executeWorldRuntimeStructuredPrompt()` 封装了带世界运行时解析的 `executeStructuredPrompt`，`buildWorldPromptBlueprint()` 为每个世界版本生成蓝图。
- **`world-prompt/defaults.ts`**：12 个世界 Prompt 模块的 fallback 模板。`WORLD_PROMPT_META_KEY_MAP` 将模块 key 映射到元 Prompt key。`buildWorldPromptFallbackDraft()` 为每个模块类型生成默认的 system/userPrompt。
- **`worldbook/template.ts`**：世界模板 JSON 格式的 Zod schema + 解析器（meta、world、playableActor、supportingActors、initialState）。
- **`worldbook/seed.ts`**：两种创建路径：`buildWorldbookSeedFromTemplate()`（结构化 JSON）和 `buildWorldbookSeedFromBrief()`（文本字段，逗号/换行分隔解析）。输出统一的 `WorldbookCreationSeed` 数据结构。
- **`worldbook/persist.ts`**：在事务中将 `WorldbookCreationSeed` 写入数据库（worldbook、version、actor、state、永久记忆）。
- **`worldbook/dialogue.ts`**：`generateWorldbookTemplateFromDialogue()` 调用 LLM 从自然语言生成世界模板，`buildWorldbookDialogueFallback()` 为确定性 fallback。
- **`narrative/engine.ts`**：确定性 fallback 叙事引擎。`buildOpeningNarrative()` 和 `buildAdvancedNarrative()` 生成 prose、选项、场景/任务状态转换，不依赖任何 LLM。作为 LLM 叙事生成时的 `fallback` 参数使用。通过关键词匹配（"前往"、"调查"、"谈判"等）推导场景变化和任务变化。
- **`memory/policy.ts`**：压缩策略——`PERMANENT_MEMORY` 永不压缩，`SUMMARY_MEMORY` 跳过压缩，其他类型在 `importance < 80` 时触发压缩。
- **`memory/service.ts`**：`compressMemoryIfNeeded()` 当 `RECENT_CONTEXT` 条目 > 4 时触发，将超出的条目压缩为 `SUMMARY_MEMORY` 并标记 `isCompressed: true`。`createPermanentMemory()` 创建带有 `isPermanent: true` 标记的永久记忆。`loadMemoryContext()` 按重要性降序加载前 20 条记忆。

### 关键架构模式

**Fallback 优先的 AI 设计**：每个 AI 调用都必须提供 `fallback()` 函数，该函数产生确定性、结构合法的输出。当模型不可用、未激活或出错时，系统优雅降级到 fallback。这意味着即使没有配置任何 LLM，应用仍然可以正常运行。

**幂等性**：`NarrativeNode` 有唯一的 `idempotencyKey`（项目 + 父节点 + 模式 + 动作文本的 SHA1 哈希）。重复提交返回已有节点，不会重复创建。

**记忆压缩**：每次叙事推进后，如果 `RECENT_CONTEXT` 条目超过 4 条，超出的条目通过 `MEMORY_COMPRESSOR` 世界模块调用 LLM 压缩为 `SUMMARY_MEMORY`，fallback 策略是直接拼接字符串。同时记录完整的 `LlmCallLog`。

**世界观版本管理**：`Worldbook` 有 `publishedVersionId` 指向 `WorldbookVersion`。发布时创建新版本；运行时始终读取已发布版本。

### Prisma Schema 关键关系

- `SimulationProject` → `Worldbook` → `WorldbookVersion` → `WorldPromptPack` → `WorldPromptModule` → `WorldPromptModuleVersion`
- `SimulationProject` → `Actor`（可操控角色，`isPlayable` 区分主控/配角）、`SimulationState`（当前场景/任务），`NarrativeNode`（剧情树，自引用父子关系）、`MemoryEntry`、`LlmCallLog`
- `ModelConfig` 同时被 `PromptTemplate` 和 `WorldPromptModuleVersion` 引用
- `NarrativeNode` 有自引用的 parent/children 树，与 `NarrativeSegment` 一对一关联（存储 prose），与 `Actor` 关联
- `MemoryEntry` 有复合唯一约束 `[projectId, type, memoryKey]`，支持 upsert

### 内存类型（MemoryType 枚举）

`RECENT_CONTEXT`（短期上下文）、`STORY_STATE`（剧情状态）、`TASK`（任务）、`RELATION`（关系）、`LOCATION`（位置）、`ITEM`（物品）、`SUMMARY_MEMORY`（摘要记忆）、`PERMANENT_MEMORY`（永久记忆）

### UI 模式

- Tailwind CSS v4（基于 `@import "tailwindcss"` 导入，无需配置文件）
- 界面全部中文（zh-CN）
- 无组件库——纯 Tailwind 工具类
- 统一的卡片样式：`rounded-2xl border border-slate-200 bg-white p-6 shadow-sm`
- 空状态使用 `border-dashed` 虚线边框卡片 + 描述文字
- 数据库未配置的警告使用 amber 色警告框

### 当前开发阶段

项目处于早期骨架阶段。已完成：

- 模型 CRUD 后台
- 平台元 Prompt CRUD 及版本管理
- 世界 Prompt 包生成（每个世界版本 12 个模块）
- 两种世界观创建路径：文本快速建世界 + JSON 模板导入
- LLM 驱动的对话生成世界观
- 叙事引擎（LLM 路径 + 确定性 fallback 双路径）
- 记忆压缩（含 fallback）
- 所有 AI 调用的 `LlmCallLog` 记录

规划中但尚未构建：向量检索、BullMQ 异步压缩、Eval 系统、用户认证/Session、防循环护栏集成、存档/分支功能。