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
//! # 示例
//!
//! ```rust,ignore
//! use jingling_world::{seed, rng::DeterministicRng, state::{WorldState, Event, apply}};
//!
//! let s = seed::derive(1, 1, 10, "region:millroom", None);
//! let mut rng = DeterministicRng::new(s);
//! let roll = rng.roll(20);
//!
//! let state = WorldState::initial("xiaoman", "yard");
//! let next = apply(&state, &Event::Arrived {
//!     actor_key: "xiaoman".into(),
//!     location_key: "sluice".into(),
//! });
//! assert_eq!(next.location_key, "sluice");
//! ```
//!
//! # ⚠️ 编译状态
//!
//! 本 crate **未经 rustc 验证**（开发环境无 Rust 工具链）。
//! 合并前必须先执行：
//!
//! ```bash
//! cd jingling/core-rs && cargo test
//! ```

pub mod dice;
pub mod pressure;
pub mod rng;
pub mod seed;
pub mod state;

/// 库版本，便于日志区分
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
