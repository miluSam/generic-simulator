//! 流式回合的阶段进度。
//!
//! 只向前端报告宿主当前在做哪一步（人物反应、撰写、核对、保存），不携带任何正文、
//! 模型输出或状态内容；正文仍然只在验收和提交之后才出现。报告器通过 task-local
//! 注入，同步接口与测试不注入时 `report` 为空操作，不改变任何回合逻辑。

use std::future::Future;
use std::sync::Arc;

pub(crate) type PhaseReporter = Arc<dyn Fn(&'static str) + Send + Sync>;

tokio::task_local! {
    static PHASE_REPORTER: PhaseReporter;
}

/// 人物对玩家行动作出反应（刺激判定、关系与情绪）。
pub(crate) const NPC: &str = "npc";
/// 文字模型正在撰写本轮正文。
pub(crate) const WRITING: &str = "writing";
/// 宿主正在核对正文或续章结构。
pub(crate) const REVIEWING: &str = "reviewing";
/// 正文已通过，正在同事务保存剧情、状态与记忆。
pub(crate) const SAVING: &str = "saving";

pub(crate) async fn with_reporter<F: Future>(reporter: PhaseReporter, future: F) -> F::Output {
    PHASE_REPORTER.scope(reporter, future).await
}

pub(crate) fn report(phase: &'static str) {
    let _ = PHASE_REPORTER.try_with(|reporter| reporter(phase));
}
