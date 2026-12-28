# 伊甸（Eden / Generic Simulator）

> **本地优先、事件溯源驱动的桌面端互动叙事世界模拟器**
>
> 基于 `Tauri 2 + Rust + Vite + React + TypeScript + SQLite` 构建。

---

## 界面预览

**主工作区（暗色主题）** — 主线分支进度、事件溯源状态结算（如 `检验灯电量 18 → 16`）、线索入库与自由/结构化双模行动输入：

![伊甸桌面端暗色主工作区](docs/screenshots/eden-workspace-dark.png)

**浅色主题对话与 NPC 私有记忆** — 独立 NPC 记忆留存（`阿葵记住了这次交谈`）、明确的任务阶段推进与下一步快捷入口：

![伊甸浅色对话与NPC记忆界面](docs/screenshots/eden-dialogue-light.png)

**场景任务与角色背包抽屉** — 结构化场景行动、角色数值范围约束与随身物品属性实时跟随当前时间线：

<p align="center">
  <img src="docs/screenshots/eden-scene-panel.png" alt="人物与地点及场景行动抽屉" width="49%" />
  <img src="docs/screenshots/eden-inventory-drawer.png" alt="角色属性与背包时间线抽屉" width="49%" />
</p>

---

## 项目简介

**伊甸（Eden）** 致力于构建一个能够长期运行、状态可验证的交互世界，而不只是让大模型随口生成几段剧情。

在伊甸的架构中，**本地 Rust 引擎掌握世界事实、规则校验与状态结算，大语言模型（LLM）在明确的状态边界内负责世界共创、角色演绎与叙事生成**：

- **状态可回溯**：世界变更基于事件溯源与状态快照持久化，支持时间线存档与分支隔离；
- **数值不乱飘**：自由行动、资源消耗、掷骰检定与状态改写由本地规则与硬约束钳制，防止大模型凭空篡改世界状态；
- **题材可插拔**：从写实悬疑、克苏鲁调查到修仙玄幻，按需启用模块与数值面板，未启用模块零提示词、零 UI、零 Token 负担；
- **生态可互通**：支持 `.yidian` 世界种子包 / 存档包安全导入导出，以及将本地 TXT / EPUB 小说自动拆解为可游玩世界。

---

## 核心特性

### 1. 事件溯源与声明式世界引擎
- **唯一事实来源（Event Sourcing）**：关键世界状态变迁通过结构化事件流与 `WorldStateCheckpoint` 状态快照记录与重放。
- **时间线快照与分支隔离**：默认提供 `main` 分支，可随时创建快照并派生独立分支；各分支的叙事节点、人物关系、地点状态、记忆与任务进度完全隔离。
- **事实与零剧透约束**：区分世界客观真相与对外叙事边界，避免旁白泄漏隐藏设定或捏造未发生事件。

### 2. 可插拔题材模块系统（World Modules）
支持 7 大按需挂载的规则模块，并支持通过题材预设一键装配（如**修仙 · 玄幻**、**克苏鲁 · 悬疑**、**现代探案**等）：
- **基础属性 / 生命与理智资源条 / 境界进阶序列 / 功法与能力表 / 多币种货币 / 检定掷骰 / 自定义扩展表（`CustomSheets`）**
- **三零原则**：未启用的模块**不注入 Prompt、不渲染界面、不产生额外 Token 开销**。
- **字段锁定（`FieldLocked`）**：玩家可在游玩中锁定指定角色数值或设定字段，防止自动结算覆盖。

### 3. 自由行动与真随机检定引擎
- **操作系统级真随机投骰**：基于 OS `getrandom` 实现无偏随机数与多面骰检定（d4–d100 / 难度检定），彻底告别 LLM "伪随机"。
- **三档输入路由与两跳自由裁定**：支持直接叙事、结构化标准行动与自由行动两跳裁定，并配套实时检定卡片（`DiceCheckCard`）。
- **硬约束钳制（`ClampPolicy` C1–C10）**：对大模型提出的状态修改建议执行 10 项确定性边界校验与钳制，守住因果与数值底线。

### 4. 幕后导演与长程世界记忆
- **双层幕后导演**：
  - **Layer 1 确定性导演**：推进 NPC 日程、局势钟（Situation Clock）与周期性世界事件；
  - **Layer 2 轻量 AI 导演**：按节拍调度支线演化，并结合**防软锁反演沙箱**保护主线推进不死锁。
- **认知迷雾（`Known`）**：独立追踪玩家已知信息，支持搜寻扑空留痕与潜伏传闻，避免全知视角。
- **编年史混合召回（`WorldChronicle`）**：面向长线游玩的结构化记忆压缩与三路混合召回；导入存档包时自动重建分支编年史。

### 5. 多角色 NPC 状态机、共创蓝图与显式续章
- **独立 NPC 建模**：每位 NPC 拥有独立人格、六类话语刺激分类、渐变情绪、定向信任/亲近值及归属隔离的个人私有记忆。
- **世界共创流水线**：支持"玩法蓝图 → 世界作者 → 依据审核"多阶段共创流程，带实时进度提示，可校验地点连通性、人物归属与可达任务链。
- **有限任务链与显式续章**：支持交谈、移动、调查、工具消耗等结构化推进；章节任务完成后可按可选剧情方向显式开启下一章，并支持扩展阶段玩法技能。

### 6. `.yidian` 世界/存档包 与 TXT / EPUB 小说建世界
- **`.yidian` 便携包**：支持导出/导入**世界种子包**（分享世界观与开局设定）和**完整存档包**（迁移整条游玩进度），内置 5 步沙箱校验，**严格剥离全部 API Key 与本机凭据**。
- **小说导入向导**：支持读取本地 `.txt` / `.epub` 小说，通过 4 步向导自动抽提世界观、人物、地点与初始脉络，内置 **4 道 Token 费用闸门**、断点续跑与 3 种开局视角选择，并支持 6 标签页审校暂存后再生成世界。

### 7. 多协议模型接入与精细生成控制
由 Rust 端直接调用各家模型接口，无需额外部署中转服务：

| 服务商 / 协议 | 典型地址 | 协议类型 | 说明 |
| --- | --- | --- | --- |
| **OpenAI 兼容 / 自部署** | `https://api.openai.com/v1` 或 `http://localhost:8080/v1` | Chat Completions | 兼容 OpenAI、vLLM、`llama-server` 等自部署模型 |
| **DeepSeek** | `https://api.deepseek.com` | OpenAI 兼容 | 支持 JSON Output 与推理模型配置 |
| **Google Gemini** | `https://generativelanguage.googleapis.com` | Gemini Native / OpenAI 兼容 | 原生 `generateContent` 流式接口 |
| **Anthropic Claude** | `https://api.anthropic.com` | Anthropic Messages 原生 | 原生 Messages API |
| **Ollama** | `http://localhost:11434` | Ollama `/api/chat` 原生 | 本地模型运行，默认无需密钥 |
| **Jev（可选判定）** | `https://api.typesafe.ai` | System One 原生 | 可选用于 NPC 话语刺激与线索语义核验 |

- **每模型独立生成配置**：支持在模型设置面板为每个模型单独配置**最大回复长度（`Max Tokens`）**与**思考程度（`Thinking Mode`：自动 / 关闭 / 低 / 中 / 高）**，自动映射至各家原生协议及 `llama-server` / vLLM 参数。
- **本地加密与安全观测**：API Key 使用 `AES-GCM` 加密保存于本地数据库；内置 LLM 调用审计日志、本地任务队列与 Eval 运行入口。

---

## 技术栈与项目结构

- **前端**：React 18 + TypeScript 5 + Vite 8 + Tailwind CSS 4 + Zod
- **桌面与后端**：Tauri 2 + Rust (`rusqlite` 内置 SQLite、`reqwest` + `rustls`、`tokio`、`aes-gcm`、`getrandom`、`zip`、`quick-xml`)
- **测试**：Vitest（前端领域与 UI 测试） + Cargo Test（Rust 引擎与持久化测试） + Node Desktop API 契约测试

```text
generic-simulator/
├── app/                         # React 桌面前端 UI 与交互编排
│   ├── components/              # 游玩主界面、模型配置、小说导入、世界包与状态抽屉等组件
│   └── tauri/                   # 前端到 Rust 的 invoke / event 类型封装层
├── core/                        # TypeScript 纯领域逻辑、类型契约与模板
├── src-tauri/                   # Tauri 2 原生桌面与 Rust 核心引擎
│   └── src/
│       ├── commands/            # 按领域拆分的 Tauri 命令层
│       │   ├── narrative/       # 剧情推进、NPC 对话与叙事生成
│       │   ├── runtime/         # 系统设置、观测审计、世界包与 Eval
│       │   ├── skill/           # 模型配置与平台/世界技能管理
│       │   ├── state_machine/   # 状态图谱、记忆压缩、快照与分支
│       │   └── world_modeling/  # 世界观共创、蓝图、小说导入与发布
│       ├── db/                  # SQLite Schema 初始化与无损迁移
│       ├── llm/                 # 多协议 LLM 适配器、流式解析、Jev 判定与密钥加密
│       ├── models/              # 领域模型与 IPC DTO
│       └── services/            # 核心业务服务
│           ├── world_model/     # 四维世界引擎（模块/检定/钳制/导演/认知迷雾/编年史）
│           └── novel_import/    # TXT/EPUB 解析、预算闸门、抽提与合成管线
├── docs/                        # 架构设计、PRD、模型接入与测试说明
├── templates/                   # 世界模板与样例
├── tests/                       # Vitest 与桌面 API 自动化测试
└── LICENSE                      # 非商业个人学习许可（保留所有权利）
```

---

## 快速开始

### 环境要求

- **操作系统**：Windows 10 / 11（当前主要开发与打包目标为 Windows 桌面端）
- **Node.js**：>= 20，推荐配合 **pnpm**（`pnpm@10.13.1`）
- **Rust**：>= 1.77.2（通过 `rustup` 安装，确保 `.cargo/bin` 在 `PATH` 中）
- **C/C++ 工具链**：
  - **MSVC 用户**：安装 Visual Studio C++ 生成工具与 Windows SDK（Tauri 官方默认环境）；
  - **Windows GNU 工具链用户**（`x86_64-pc-windows-gnu`）：可将环境变量 `YIDIAN_GNU_TOOLCHAIN_DIR` 指向便携 GCC 根目录（内含 `bin/gcc.exe`、`bin/ar.exe`、`bin/windres.exe`），`scripts/run-local-bin.cjs` 会自动为子进程装配编译参数，不污染全局环境。

### 安装与启动

```bash
# 1. 克隆仓库
git clone https://github.com/miluSam/generic-simulator.git
cd generic-simulator

# 2. 安装前端依赖
pnpm install

# 3. 启动桌面开发模式（自动拉起 Vite 与 Tauri 窗口）
pnpm dev
```

### 测试与构建命令

```bash
# TypeScript 静态类型检查
pnpm typecheck

# 运行前端领域与组件单元测试（Vitest）
pnpm test

# 运行桌面原生 API 契约测试
pnpm test:desktop-api

# 运行 Rust 核心引擎库测试
pnpm test:rust

# 构建 Release 桌面可执行文件（产出位于 src-tauri/target/release/generic-simulator-desktop.exe）
pnpm build

# 构建 Debug 桌面可执行文件
pnpm desktop:debug-build

# 打包 Windows NSIS 安装包
pnpm desktop:pack
```

---

## 文档导航

- [四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包](docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md)
- [模型接入说明](docs/模型接入.md)
- [桌面状态机与交互图谱设计](docs/桌面状态机与交互图谱设计.md)
- [多模态生成流与角色表现架构](docs/多模态生成流与角色表现架构.md)
- [剧情存档与世界树系统 PRD](docs/剧情存档与世界树系统PRD.md)
- [桌面 API 测试与验收记录](docs/桌面API测试.md)

---

## 隐私与安全边界

- **本地优先存储**：世界数据、剧情存档与运行日志全部保存在用户本机 SQLite 数据库中，不经过第三方中心服务器。
- **密钥隔离**：模型 API Key 在本机采用 `AES-GCM` 加密持久化，不写入 `.yidian` 导出包、不回显原文、不打印到常规日志。
- **模型费用透明**：连接测试、AI 共创、续章及小说拆解等均由用户显式触发，小说导入链路内置多道 Token 预算确认闸门。

---

## 当前边界与后续方向

当前版本专注于**高可靠性的纯文字互动世界与规则引擎闭环**；以下多模态与扩展方向保留在长期架构设计中，尚未接通完整闭环：
- 语音识别 / 语音合成与 Live2D 角色表现（规划对接 Open-LLM-VTuber 协议）
- ComfyUI 工作流编排与角色/场景跨模态素材生成
- 向量库（LanceDB）深度语义检索增强

---

## 版权与许可（Copyright & License）

**Copyright © 2026 miluSam. All Rights Reserved.**

本项目采用自定义**非商业个人学习许可（保留所有权利）**，完整条款请阅读根目录下的 [LICENSE](LICENSE) 文件。

- **允许**：个人出于学习、研究与本地体验目的查看、克隆、编译和运行本软件。
- **严禁**：未经版权方 **miluSam** 事先书面授权，**禁止任何形式的商业使用**（包括售卖、SaaS、商业集成、广告变现、企业商用等），**禁止任何形式的二次分发与再发布**（包括重新打包分发安装包、镜像托管、改名套壳或传播修改/衍生版本），且不得移除版权声明。
- **商业或分发授权**：如需商业使用或分发授权，请通过本仓库联系版权方 `miluSam` 另行签署书面许可协议。
