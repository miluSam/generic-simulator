//! 伊甸世界推演内核
//!
//! 对应 `spec/` 下的规格，是 TypeScript 参考实现的 Rust 移植版。
//!
//! # 设计原则
//!
//! **LLM 不拥有世界真相，状态机拥有。**
//!
//! ```text
//! state = initial + replay(events)
//! ```
//!
//! 状态不存两份，只存事件，状态是投影。
//!
//! # 三个不变量
//!
//! 1. `apply` 是纯函数：同样的 `state` + `event` 永远同样结果
//! 2. `replay` 必须确定：同事件序列永远同状态
//! 3. `revision` 单调递增，事件 append-only
//!
//! # 模块
//!
//! ```text
//! seed       确定性种子（FNV-1a 64）
//! rng        xorshift64* + 权重抽取
//! state      13 种事件 + 纯函数 apply + replay
//! dice       DND d20 / COC d100 / SAN
//! pressure   压力轨道 / 跨阈值 / 预告 / 风险溢价
//! worlddef   实体 / 状态槽 / 动作 / 效果 / 条件
//! effects    Effect → Event 解释器
//! npc        五维情绪 / 八种刺激转移表
//! memory     写入策略 / 重要度 / 受众
//! engine     playTurn 编排（玩家侧）
//! ```
//!
//! # 未移植的部分
//!
//! 世界推演侧（时钟推进、压力增长、事件池抽取、任务链）在 TS 版的
//! `world/tick.ts` 里是完整实现，Rust 侧尚未移植。
//! 所以 `engine::play_turn` 只覆盖"玩家侧五步"，不含世界推进。
//!
//! # 编译状态
//!
//! ```bash
//! cd jingling/core-rs && cargo test && cargo clippy -- -D warnings
//! ```

pub mod audit;
pub mod chapter;
pub mod clock;
pub mod conditions;
pub mod dice;
pub mod effects;
pub mod engine;
pub mod event_pool;
pub mod input;
pub mod knowledge;
pub mod location;
pub mod memory;
pub mod narrative;
pub mod npc;
pub mod pressure;
pub mod quest_pool;
pub mod rng;
pub mod seed;
pub mod situation;
pub mod state;
pub mod tick;
pub mod visual;
pub mod worlddef;

/// 库版本，便于日志区分
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
