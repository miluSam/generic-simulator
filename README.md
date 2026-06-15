# 通用模拟器

这是一个从 `MOB.AI` 工程骨架重构出来的多题材、多模型、多玩法文本模拟平台。项目目标不是继续做“某个题材的换皮 ?? 应用”，而是把 AI 行为统一抽象成**技能（Skill）**，让世界生成、剧情推进、记忆压缩和评估都走同一套可配置、可追踪、可回滚的技能驱动链路。

## 当前阶段

当前仓库处于早期骨架阶段，已经包含：

- `Next.js 15 + TypeScript + Prisma + SQLite` 基础工程
- Web 与 Electron 双端运行能力
- 平台技能中心与世界技能包中心
- 世界观模板导入 / 对话生成双路径
- 剧情推进、记忆压缩与 fallback 规则链路

## 核心能力

- 多模型接入与后台模型管理
- 技能系统与版本管理
- 世界观模板导入 / 对话生成
- 选项模式 / 对话模式双推进
- 结构化记忆、摘要记忆、永久记忆
- 日志、Eval、成本与质量观测

## 目录说明

- `src/app`：前台页面、后台页面与 API 路由
- `src/lib/skill`：平台技能默认定义与运行时执行引擎
- `src/lib/world-skill`：世界技能模块默认定义与运行时解析
- `src/lib/worldbook`：世界观模板、种子生成与落库逻辑
- `src/lib/memory`：记忆加载、压缩与策略
- `prisma`：数据模型
- `docs`：规划、实施方案与设计文档
- `templates`：模板导入示例

## 开发命令

```bash
pnpm install
pnpm prisma:generate
pnpm prisma:push
pnpm dev
```

## 环境变量

参考 `.env.example`。

## 建议阅读顺序

1. `AGENTS.md`
2. `prisma/schema.prisma`
3. `src/lib/skill/runtime.ts`
4. `src/lib/world-skill/service.ts`
5. `src/app/actions/narrative/action.ts`
