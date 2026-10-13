# AGENTS.md

本文件为 Codex 在此仓库中工作时提供指导。

## 项目概述

伊甸是一个 **Windows 原生桌面端的多模态交互世界与生成流平台**，名字取自传说中的最初世界。用户可以创造世界、定制 NPC，并编排文字、图片、语音和角色表现的生成流程。项目核心目标是把世界生成、剧情推进、任务演化、人物关系、地点状态、个人记忆、媒体生成和评估统一收束为：

- **技能驱动**
- **状态机约束**
- **本地优先**
- **用户可编排生成流**

2026-10-10 确认的产品方向：借鉴 SillyTavern 的角色卡、世界书与上下文组织，AIRI 的人格配置和情绪动作协议；接入 Open-LLM-VTuber 的语音与角色表现能力、ComfyUI 自定义生成工作流，并提供可选的 Jev 判定适配器。当前已实现文字世界、NPC 状态和 Jev 原生判定接线；语音、Live2D、ComfyUI 与完整角色卡/世界书能力仍待实现。详细边界见 [多模态生成流与角色表现架构](docs/多模态生成流与角色表现架构.md)。

## 当前实施顺序与范围

当前先完成文字流，按以下顺序交付：

1. 文字主链路、目标 NPC 上下文、自由输入与动作校验。
2. NPC 稳定人格、短期情绪、长期关系、个人记忆与存读档。
3. 可选 Jev Choice / Score / Noul 原生适配已接入，继续验证实际服务与中文场景效果。
4. 语音与 Live2D 角色表现。
5. 最后接入 ComfyUI、媒体资产及跨模态生成流。

五类能力保留为整体方向。前两阶段采用模块化单体 Tauri + Rust + SQLite，复用现有领域模块；流式和非流式调用共享每轮文字管线。当前不引入通用 DAG、插件平台或媒体任务底座，服务适配器在对应阶段按需添加。

文字输入与目标校验、NPC 文字闭环第一版已落地：六类话语刺激、本地情绪与定向关系规则、NPC 私有回忆、同事务提交与快照分支恢复。新共创世界还要求结构化地点、全部 NPC 初始位置及至少两段可达任务链；本地规则依据实际获准行动和 NPC 原话推进目标、解锁地点，界面显示当前目标与本轮变化。旧世界不自动补剧情或迁移，不从全局模板覆盖已有分支。

Jev 使用 `DECISION` 用途与 `jev-systemone` 协议，支持三类严格响应校验和连接探针。NPC 实际使用 Choice / Noul 判定刺激、直接表达及原文证据；Score 没有被用作情绪强度或关系增量。刺激判定失败或未配置 Jev 时使用原文字模型分类。已使用官方真实服务完成三类型探针、NPC 调用与中文小样本检查；具体效果及保守词表限制见桌面 API 测试记录，不以本地 mock 或少量样本代表全面语义质量。

配置 Jev 时，当前 `TALK` 任务还对 NPC 本轮原话进行 Noul 线索语义核验。匹配到本人 `knownFacts` / `profile.knownFacts` 的单条事实时发送 `requiredClue`、`requiredInformation`、`npcReply`，其中短标签不额外定义比具体事实更强的命题；无匹配事实时保留原两字段请求。结果须与任务、目标、线索、具体事实及完整回复严格绑定，本地复核获准行动与同地条件后推进，并同事务保存审计。未配置时保留有限词法后备，自然改写可能漏判；核验失败或确定性不足时保留对白与本轮 NPC 交互，提示任务目标未推进，可继续追问。

2026-10-11 已用真实 DeepSeek + Jev 完成一条 3 任务、5 目标的有限剧情链，并只读核对两位 NPC 的私有回忆、合格判定收据及最终持久状态；详见[桌面 API 测试](docs/桌面API测试.md)。这项验收不代表任意世界或无限剧情均可完成。

显式续章已实现并完成构建：当前分支全部受管任务完成且无剧情锁时，玩家可选择继续剧情，并可填写续章方向。`CONTINUE_STORY` 每次只提出一个含 2–4 个有序目标的新任务，本地按现有人物、地点、路线、本人平铺事实和逐步可用动作校验；不跳过失败或未完成任务，不创建人物/地点。续章上下文不含 NPC 私有回忆或任意 profile 秘密；新任务、正文、状态与任务焦点同事务提交，提交前比较分支头、活动分支、状态和图谱基线（CAS）。界面显示已完成/总目标数；一个真实世界的两段续章（新增 7 目标）及途中存读档已通过，范围与已知瑕疵见[桌面 API 测试](docs/桌面API测试.md)。

这些能力覆盖有限显式任务链，不等于无限剧情导演、通用语义理解或完整长期记忆。`NPC_SAID` 仅证明角色曾说出线索，不证明线索为真。

NPC 运行规则：`ACTOR.payload.npcState` 与 `ACTOR_RELATION.payload.npcRelationship` 由本地规则维护，叙事模型不得直接写数值或覆盖已有 NPC 的 profile。`NPC_EPISODE` 仅按世界、分支与 ownerEntityKey 读取，不混入玩家永久记忆或压缩。针对 NPC 的对话先判定刺激、计算候选状态、生成受限上下文的对白，再将节点、状态、关系、记忆一起提交；对白生成失败或结果过期时不更新 NPC。

当前技术主线：

- `Tauri`
- `Rust` 命令层与事件流
- `Vite + React + TypeScript + Tailwind CSS v4`
- `SQLite`
- `LanceDB` / embedding（后续按记忆检索需要接入，当前实现与效果需验证）

不再保留 Web 发布能力，不再以 `Next.js / App Router / Server Action / Electron` 为产品主线。

## 开发命令

Tauri 与 Rust 测试命令通过 `scripts/run-local-bin.cjs` 包装器执行，该脚本会将 `HOME/TEMP` 重定向到 `.codex-home` / `.codex-tmp`，并保留原用户目录下的 `.cargo` / `.rustup` 或显式指定的 `CARGO_HOME` / `RUSTUP_HOME`：

```bash
pnpm dev              # 启动 Tauri 桌面开发模式
pnpm build            # 构建桌面应用（不打安装包）
pnpm desktop:dev      # 同 pnpm dev
pnpm desktop:build    # 同 pnpm build
pnpm desktop:pack     # 打 Windows 安装包（NSIS）
pnpm typecheck        # TypeScript 类型检查（tsc --noEmit）
pnpm test             # 运行 vitest 测试
pnpm test:rust        # 运行真实 Rust crate 的库测试
pnpm desktop:debug-build # 构建可双击运行的 Debug 桌面 exe
```

Windows GNU 工具链可通过 `YIDIAN_GNU_TOOLCHAIN_DIR` 指定便携 GCC 根目录；包装器仅在项目子进程内配置编译器与 Rust 自带运行库，不设置全局 `CC` / `LIBRARY_PATH`。MSVC 用户沿用官方 Tauri 的 MSVC / Windows SDK 环境。Windows 应用与测试的 manifest 由 `src-tauri/build.rs` 自动嵌入，不需要手工补 DLL。

前端测试位于 `tests/` 目录，Rust 库测试位于对应 Rust 模块。纯 TypeScript 的领域逻辑已经收敛到 `core/`，避免再回到旧的 Web/Prisma 目录结构。编译与测试结果和人工界面验证应分别报告。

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
- 生成流与素材库（规划中）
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
- NPC 上下文、语义刺激判定与专用对白；表现规划留待媒体阶段
- 图片、语音与其他媒体生成工作流（规划中）

### 2. 世界技能

世界技能是发布到具体世界版本上的运行模块。运行期优先读取已发布模块；`NPC_STIMULUS` / `NPC_DIALOGUE` 缺失时使用受限的内置提示词和当前文字模型。Jev 作为可选刺激判定及当前交谈任务的线索核验提供方，不接管对白或状态提交。

普通远程旁白的自动生成模块与内置 writer 使用 `HOST_CONTEXT_V1` 运行时投影：由宿主组织当前状态、获准行动和带来源的历史记录，不直接执行自动模板中强制每轮代价、危机升级或时间推进的旧指令。自定义 meta 技能生成且带有 `generatedFromMetaSkillKey` 来源标记的版本同样使用此投影。数据库中的已发布模板、版本来源、模型绑定与参数保持不变；手工新建版本的 meta 来源标记为空，旧版本缺少该标记时也按手工版本处理，保留自定义提示词，仍受同一本地行动边界和正文验收约束。NPC 专用对白、续章与本地确定结果不走这一普通 writer 投影。

`HOST_CONTEXT_V1` 的历史投影最多保留 24 条记录、合计 12,000 字符，单条最多 6,000 字符（按序列化记录计，含来源元数据）；去除相同来源的重复记录，超出预算时整条省略，不截断正文或否定条件。省略不代表历史未发生，原始历史与存档不被删除或改写，投影收据记录选择与省略数量。

读档副本通过本分支关联的冻结快照、恢复标记、复制字段和数据库归属确定同源，最多追溯32层；保留实际节点 ID，另提供只读 canonical 来源供普通历史去重。不按正文相同合并独立事件，不读取祖先实时正文或后续进度，不相信记忆内容自报的来源；来源缺失、异常或超长链时保守保留原身份。HOST 的可用行动列表不包含未选中的旧 `NARRATIVE_CHOICE` 建议，本轮明确选中的兼容意向仍受原有本地权限和时间合同约束。

普通 writer 与机械事实验收共享同一份 `mechanicalAuthority`。其中作者规则从当前世界版本的 `WorldbookVersion.rules` 按版本与世界归属精确读取，不用地区数据、模板转述或较新版本替代；历史旁白、摘要和 `NPC_SAID` 不因此成为机械规则。`params.narrativeStyle` 的 `voice`、`perspective`、`cadence`、`sensoryFocus` 仅由宿主提取为本地表达偏好并加入写作上下文，不作为提供方 API 参数透传，也不能授权状态变化。

普通 writer 与验收器还共享同一份 `publicObservationContext`，与机械权限分开：只包含本世界/分支的当前或获准目标公共地点、已确认公开在场，以及经既有来源校验的任务发现和人物原话。`OBSERVED_ARTIFACT` 表示实际观察到的材料，不保证材料内容为真；`NPC_SAID` 表示人物说过，不升级为世界事实或机械规则。未来 `authoredFinding` / `requiredReplyText`、隐藏地点、NPC 私密档案和私有记忆不进入这一投影。两端使用同样的阅读边界，手工提示词仍保留；验收输入将观察资料计入完整长度检查，超限明确失败，不截断条件。

叙事结果的 `outcome` 是行动结果，独立于节点保存和后台 `SUCCEEDED` 状态。`NOT_EXECUTED` 可对应已保存的安全回退，前端须保留原输入和目标，不自动重发；缺少结果字段也不能当作行动完成。只有同作用域、同请求的 `COMPLETED` 且草稿仍等于提交原文才清稿，不能凭数值未变、NPC 降级提示或任意错误文本推断结果。

后台记忆压缩复用调用审计缓冲：提供方调用失败，或已返回结果后发生 JSON、输出合同、来源 CAS、提交失败时，在业务事务结束后独立保存 `MEMORY_COMPRESSOR` 失败调用日志。只记录实际可得的响应、用量和安全错误元数据，不推测 token 或费用，不记录密钥、认证头或原始配置；业务回滚不丢失调用审计，成功压缩不重复记日志，任务失败语义不变且不自动重试模型。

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
- 新世界使用 `locations`、NPC `initialLocation` 和 `initialQuest.nextQuest` 初始化；`services/world_seed.rs` 校验引用、位置、线索归属与按解锁顺序的可达性
- 受管任务使用 `TASK.payload.progression`，只有 `services/story_progression.rs` 可依据实际行动推进；普通 LLM patch 不得改完成状态、预定义解锁或玩家任务焦点
- 同轮叙事、NPC 状态/记忆、任务推进与完整快照原子提交；提交后从新图谱重新计算可用行动，常规场景同步不得复活终态任务

设计时优先考虑：

- 状态字段是否能长期稳定演化
- 状态变化是否能被日志和快照追溯
- LLM 输出是否受到系统状态约束
- 不同题材是否能在统一实体模型上扩展

## 当前重点目录

- `app/`：桌面前端
- `app/tauri/`：前端对 Rust `invoke / event` 的调用封装
- `core/state-machine/`：状态机核心、记忆策略与状态文本化逻辑
- `core/world-modeling/`：世界模板、世界种子、世界事实抽取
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
- `src-tauri/src/llm/`：OpenAI 兼容、Claude/Gemini/Ollama 原生文字协议及 Jev 原生判定适配
- `src-tauri/src/services/`：Rust 业务服务与命令共用能力
- `docs/桌面状态机与交互图谱设计.md`：状态机设计说明

## 架构原则

### 1. 本地优先

- 数据目录落在应用数据目录
- 桌面核心业务走 Tauri `invoke / event`，无需本地 HTTP 服务壳
- 允许由 Rust 适配器通过 HTTP / WebSocket 连接用户配置的本机、局域网或远程生成服务，包括 ComfyUI 和 Open-LLM-VTuber；这与桌面核心无服务壳依赖并不冲突
- 外部生成服务不可用时保留已生成素材与可用交互，报告具体节点错误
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

### 5. NPC 与多模态生成

- NPC 的稳定人格、短期情绪、定向关系和个人记忆分别建模；显示表情不等于更新内在情绪。
- 本地状态图谱是世界事实来源。Jev 或 LLM 提供语义判定和表达；状态更新、数值计算和合法性校验由本地规则执行。
- 当前文字轮次绑定世界、分支、目标角色和叙事节点，流式/非流式路径共享解析、上下文与校验。媒体任务、工作流版本和资产绑定在最后阶段按实际需求增加；届时迟到结果不得覆盖当前场景。
- 最后阶段由 ComfyUI 执行媒体节点，伊甸按需求增加跨模型生成流。生成图片和可驱动 Live2D 模型是不同资产类型，后者需要已制作的模型与绑定。
- 参考或复用外部项目时核对具体模块的许可证；待实现接口不得写成已具备的上游能力。
