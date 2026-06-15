# CLAUDE.md

本文件为协作代理在此仓库中工作时提供指导。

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

## 核心抽象

项目当前已经统一为**技能驱动（Skill-driven）**架构：

- 平台元技能：定义“如何生成某类世界运行技能”
- 世界技能包：绑定到具体世界版本的运行时技能模块
- 模型消息字段仍保留 `system??` / `user??`，因为它们描述的是技能内部的消息模板，而不是平台顶层抽象

## 后台路由

- `/admin/models`
- `/admin/skills`
- `/admin/world-skills`

## 关键目录

- `src/lib/skill`
- `src/lib/world-skill`
- `src/lib/worldbook`
- `src/lib/memory`
- `src/app/actions`
- `prisma`

## 关键架构原则

1. 所有 AI 能力都应抽象成技能，而不是散落在代码中的硬编码 ??。
2. 所有技能执行都必须带 `fallback()`，保证无模型时仍可运行。
3. 世界运行期读取的应是已发布的世界技能版本，而不是平台元技能。
4. 重要链路需要记录 `LlmCallLog`，便于追踪技能版本、模型和耗时。
