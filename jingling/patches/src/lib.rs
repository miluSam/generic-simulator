//! 补丁草案的编译验证夹具
//!
//! **这个 crate 只做一件事：证明补丁能编译、能跑测试。**
//!
//! 结构：
//! ```text
//! src/lib.rs       ← 本文件：把 fixture 的类型提到根，再挂载补丁
//! ../fixture.rs    ← 项目类型的最小复刻（WorldState / Event / Condition / Step）
//! ../variation.rs  ← 世界变异（种子 / 混沌 / 四层随机）
//! ../situation.rs  ← 势力与声望
//! ../quest.rs      ← 任务链
//! ../chapter-fast-forward-fix.rs  ← 章首快进 bug
//! ```
//!
//! # 已经删掉的两个补丁
//!
//! 原本还有 `dice.rs` 和 `clock.rs`，读到协作者的
//! 《四维演进架构设计》后**主动删除**——那份文档的方案更好：
//!
//! - `dice.rs` → 文档用 `getrandom` 无偏拒绝采样 + `Event::DiceChecked` 落库，
//!   既防作弊又可重放；我用的是确定性哈希派生种子，玩家可以读代码算出骰子。
//! - `clock.rs` → 文档的 `DirectorArcDef` 局势钟有 `visibility` / `halt_when` /
//!   `milestones`，比我的 `PressureTrack` 完整。
//!
//! **重复实现别人的设计不是贡献，是负担。**
//!
//! 补丁文件里用 `super::Condition` 这样的路径引用项目类型，
//! 所以 fixture 的类型必须提到 crate 根。

#![allow(dead_code)]
#![allow(unused_imports)]

#[path = "../fixture.rs"]
mod fixture;

// 把 fixture 的类型提到根，让 `super::Condition` 这类路径解析得到
pub use fixture::*;

#[path = "../situation.rs"]
pub mod situation;

#[path = "../variation.rs"]
pub mod variation;

#[path = "../quest.rs"]
pub mod quest;

#[path = "../chapter-fast-forward-fix.rs"]
pub mod chapter_fix;
