# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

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

## 三层技能架构

项目统一为**技能驱动（Skill-driven）**架构，分为三层：

### 第一层：平台元技能（Platform Meta-Skills）

17 个硬编码的平台技能，定义在 `src/lib/skill/defaults.ts`，启动时通过 `ensurePlatformSkillDefaults()` 写入 `SkillTemplate`/`SkillVersion` 表。分为三类：

- **世界观生成技能**（2 个）：`world_generation_dialogue`（对话式世界生成）、`world_generation_chat`（聊天式世界创建）
- **世界技能蓝图元技能**（1 个）：`world_skill_blueprint`（生成风格指南、记忆策略、模块注释）
- **模块生成元技能**（14 个）：对应 12 个 `WorldSkillModuleKey`，每个负责生成一种世界运行时模块的 prompt

### 第二层：世界技能包（World Skill Packs）

每个 `WorldbookVersion` 拥有一个 `WorldSkillPack`，包含 12 个 `WorldSkillModule`：

| 模块 Key | 职责 |
|---|---|
| `WORLD_CONTEXT_NORMALIZER` | 世界上下文标准化 |
| `DIALOGUE_INTENT_PARSER` | 对话意图解析 |
| `NARRATIVE_PLANNER` | 叙事规划 |
| `NARRATIVE_WRITER` | 叙事写作 |
| `CHOICE_GENERATOR` | 选项生成 |
| `STATE_UPDATER` | 状态更新 |
| `MEMORY_EXTRACTOR` | 记忆提取 |
| `MEMORY_COMPRESSOR` | 记忆压缩 |
| `RETRIEVAL_ASSEMBLER` | 检索装配 |
| `LOOP_GUARD` | 循环守卫 |
| `STYLE_GUARD` | 风格守卫 |
| `EVAL_JUDGE` | 评估裁判 |

世界技能不是直接编写的——它们在运行时由平台元技能通过 LLM 调用动态生成，存入 `WorldSkillModule`/`WorldSkillModuleVersion` 表。生成失败时回退到 `src/lib/world-skill/defaults.ts` 中的硬编码 fallback。

### 第三层：规则引擎 Fallback

`src/lib/narrative/engine.ts` 提供纯规则驱动的叙事生成（基于关键词匹配和模板拼接），确保即使没有配置模型也能产出有效输出。

## 完整数据流

**创建世界**：Project → Worldbook（模板/对话/AI 生成）→ `persistWorldbookSeed()`（世界+角色+状态+永久记忆写入事务）→ 生成 WorldSkillPack（12 个 LLM 生成的模块）→ 开始叙事

**叙事推进**：`startNarrativeAction()` → LoopGuard + StyleGuard + NarrativePlanner → NarrativeWriter → StateUpdater → MemoryExtractor → MemoryCompression（异步）

## 关键目录

- `src/lib/skill/` — 平台技能默认定义（`defaults.ts`）与运行时引擎（`runtime.ts`）
- `src/lib/world-skill/` — 世界技能模块定义、fallback 与运行时服务
- `src/lib/worldbook/` — 世界观模板（`template.ts`）、种子生成（`seed.ts`）、对话生成（`dialogue.ts`）、落库（`persist.ts`）
- `src/lib/memory/` — 记忆加载、压缩（`service.ts`）与压缩策略（`policy.ts`）
- `src/lib/narrative/` — 规则引擎 fallback 叙事生成器（`engine.ts`）
- `src/lib/vector/` — LanceDB 向量存储（基础设施，尚未接入叙事/记忆系统）
- `src/lib/stream/` — SSE 流解析（`sse.ts`）与 fallback 流生成（`fallback.ts`）
- `src/lib/crypto.ts` — AES-256-GCM 加密（API Key 等敏感值）
- `src/lib/prisma.ts` — Prisma client 单例，包含**旧表名自动迁移中间件**（`PromptTemplate` → `SkillTemplate` 等）
- `src/lib/config-service-binding.ts` — 从外部 config-service MySQL 同步技能→模型绑定
- `src/app/actions/` — Server Actions，按域分目录：`project/`、`worldbook/`、`narrative/`、`admin/`
- `src/app/admin/` — 后台管理页面：模型中心、平台元技能、世界技能包
- `prisma/` — Prisma schema 与迁移
- `electron/` — Electron 主进程（`main.js`）与预加载脚本（`preload.js`）

## 关键架构原则

1. 所有 AI 能力都应抽象成技能，而不是散落在代码中的硬编码 prompt
2. 所有技能执行都必须带 `fallback()`，保证无模型时仍可运行
3. 世界运行期读取的应是已发布的世界技能版本，而不是平台元技能
4. 重要链路需要记录 `LlmCallLog`，便于追踪技能版本、模型和耗时

## 记忆系统

8 种记忆类型：`RECENT_CONTEXT`、`STORY_STATE`、`TASK`、`RELATION`、`LOCATION`、`ITEM`、`SUMMARY_MEMORY`、`PERMANENT_MEMORY`。

压缩策略（`src/lib/memory/policy.ts`）：永久记忆（importance > 100）永不压缩；摘要记忆（importance > 80）不压缩；低于 80 的可被压缩。当未压缩的 `RECENT_CONTEXT` 超过 4 条时触发压缩。

## 桌面端（Electron）

Electron 主进程（`electron/main.js`）是自引导的——首次启动自动创建用户数据目录并生成 `.env` 文件（含 `DATABASE_URL`、`ENCRYPTION_KEY`、`EMBEDDING_DIR`）。开发模式下连接已有 `pnpm dev` 服务器，生产模式下内嵌 Next.js standalone 服务器。

## Config Service 绑定

`src/lib/config-service-binding.ts` 连接外部 config-service 的 MySQL 数据库，将 `aiconfig`→`aimodel` 的模型绑定同步到本地 SQLite，覆盖 `SkillTemplate.selectedModelId` 和 `WorldSkillModuleVersion.selectedModelId`。同步频率限制为每 30 秒一次。通过 `resolvePlatformSkill()` 调用链自动触发。