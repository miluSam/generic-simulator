# 通用模拟器

通用模拟器是一个 **Windows 原生桌面端叙事模拟器**。项目目标不是做某个固定题材的聊天工具，而是把世界生成、剧情推进、任务演化、人物关系、地点变化、记忆压缩、Eval 校验统一抽象成 **技能（Skill）驱动 + 状态机约束** 的本地运行系统。

当前主线已经切到：

- `Tauri + Rust 命令层 + Vite + React + TypeScript`
- 本地 `SQLite` 主数据库
- 本地 `LanceDB` 向量检索
- Rust 事件流驱动的世界生成与剧情生成
- 分支隔离的交互状态图谱

## 产品定位

这个项目要做的不是“生成几段剧情”，而是一个可以长期运行的交互世界：

- **剧情** 会推进
- **任务** 会分解、挂起、失败、转移
- **人物** 会带着立场、关系、位置、目标持续变化
- **地点** 会承载事件、风险、资源和进入条件
- **世界局势** 会随着玩家行为和系统事件持续演化

LLM 的职责不是凭空替代系统逻辑，而是在状态机允许的边界内，为这些节点生成动态表现、解释和细节变化。

## 当前桌面能力

- 项目创建、归档与默认分支初始化
- 模型中心 CRUD
- 平台技能模板 / 版本 / 发布
- 世界观创建、版本发布与世界技能生成
- 世界生成流式输出
- 剧情推进、记忆写入、压缩任务入队
- Eval 运行入口
- 剧情快照与派生分支
- 人物 / 地点 / 任务 / 世界节点的状态图谱查看
- LLM 调用日志、本地任务、应用日志目录

## 核心架构

### 1. 技能驱动

所有 AI 行为统一走技能系统，不再保留散落的旧式提示词调用。

- 平台技能：定义生成规则、运行规则与工具技能
- 世界技能：针对具体世界版本发布后的运行模块
- 所有调用都要求可回退、可记录、可审计

### 2. 交互状态机

运行时不只保存 prose 文本，还保存一个可持续推进的交互状态图谱：

- `WORLD`
- `ACTOR`
- `LOCATION`
- `TASK`
- `RELATION`

每轮推进都要同时产出两类结果：

- 面向用户的叙事文本
- 面向系统的状态快照与关系变更

### 3. 分支隔离

项目启动默认拥有 `main` 分支。快照和派生分支会复制：

- 叙事节点基线
- 记忆基线
- 状态图谱基线
- 关系基线

这样不同分支的剧情、任务、人物关系和地点占用可以真正隔离。

## 目录说明

- `app/`：桌面前端，只负责 React UI 与交互编排
- `app/tauri/`：前端到 Rust 的 `invoke / event` 封装层
- `core/`：TypeScript 纯领域逻辑，只放状态机、世界建模、叙事 fallback、技能模板与检索常量
- `src-tauri/src/commands/simulation/`：项目与主线模拟入口
- `src-tauri/src/commands/world_modeling/`：世界观创建、世界技能生成与发布
- `src-tauri/src/commands/state_machine/`：状态图谱、记忆压缩、快照与分支
- `src-tauri/src/commands/narrative/`：剧情推进与叙事生成
- `src-tauri/src/commands/runtime/`：运行观测、系统设置与 Eval
- `src-tauri/src/models/`：按领域拆分的桌面命令 DTO
- `src-tauri/src/app_state.rs`：应用数据目录、数据库路径与设置装配
- `src-tauri/src/db/`：SQLite 初始化与迁移入口
- `src-tauri/src/llm/`：OpenAI-compatible 模型调用与密钥处理
- `src-tauri/src/services/`：Rust 业务服务与命令共用能力
- `docs/`：桌面架构、状态机与迁移文档
- `templates/`：世界模板与导入样例
- `tests/`：当前自动化测试

## 开发命令

```bash
pnpm install
pnpm dev
pnpm build
pnpm desktop:pack
pnpm typecheck
pnpm test
```

## 建议阅读顺序

1. `AGENTS.md`
2. `docs/总开发计划与分块实施计划.md`
3. `docs/桌面状态机与交互图谱设计.md`
4. `src-tauri/src/commands/` 下的六个领域目录
5. `app/App.tsx`
