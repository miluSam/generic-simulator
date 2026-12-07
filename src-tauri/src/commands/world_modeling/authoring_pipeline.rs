//! 统一创作管线（设计 4.15）：本地检查已通过的草案 → 核验 → 被拒且有具体原文：只改那几句（片段修订）
//! → 复核改动处，最多两轮 → 仍不通过交给玩家。建世界（新模型）先用；续章在第 5 阶段接入。
//!
//! 每种草案只提供：完整核验与复核请求怎么建、修订后的本地检查、修订结果怎么应用、被拒时给玩家的说明。
use super::*;
use crate::services::authoring_review::{AuthoringReviewOutcome, RejectedReviewChain};

/// 每轮多一次修订调用和一次核验
pub(crate) const AUTO_SPAN_REPAIR_ROUNDS: usize = 2;

pub(crate) trait ReviewSubject: Sync {
    fn full(&self, draft: &Value) -> Result<AuthoringReviewRequest, String>;
    /// 能只审改动处时给出复核请求（基准完整核验、当时的草案、指出过的字段）
    fn recheck(&self, draft: &Value, full: &AuthoringReviewRequest, base_id: i64, base_plan: &Value, flagged: &BTreeSet<String>) -> Option<AuthoringReviewRequest>;
    /// 修订后的草案仍须通过的本地检查；返回整理后的草案或问题
    fn local_check(&self, draft: Value) -> Result<Value, Vec<String>>;
    fn apply_edits(&self, draft: &mut Value, edits: &Value) -> usize;
    fn rejection_messages(&self, outcome: &AuthoringReviewOutcome) -> Vec<String>;
}

pub(crate) enum PipelineOutcome {
    Approved { call_id: i64, repaired: usize },
    /// 核验仍不通过（或没能完成）：给玩家的说明，以及最后一次核验指出的具体问题（给作者重写参考）
    Rejected { messages: Vec<String>, findings: Vec<Value>, repaired: usize },
    /// 修订后的草案没通过本地检查，或记录无法保存
    Blocked(Vec<String>),
}

pub(crate) async fn review_with_repair(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: &mut Value,
    chain: Option<RejectedReviewChain>,
    subject: &dyn ReviewSubject,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) -> PipelineOutcome {
    review_with_repair_scoped(
        connection,
        None,
        model,
        encryption_key_path,
        draft,
        chain,
        subject,
        on_phase,
    )
    .await
}

pub(crate) async fn review_with_repair_scoped(
    connection: &mut Connection,
    scope: Option<(i64, i64)>,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: &mut Value,
    chain: Option<RejectedReviewChain>,
    subject: &dyn ReviewSubject,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) -> PipelineOutcome {
    let mut repaired = 0;
    let mut flagged = chain.as_ref().map(|chain| chain.flagged.clone()).unwrap_or_default();
    let mut base = chain.map(|chain| (chain.base_id, chain.base_plan));
    let review_scope = scope.map(|(worldbook_id, branch_id)| (worldbook_id, None, branch_id));
    for round in 0..=AUTO_SPAN_REPAIR_ROUNDS {
        let full = match subject.full(draft) {
            Ok(request) => request,
            Err(_) => return PipelineOutcome::Blocked(vec!["草案无法形成完整的作者核验请求，请检查章节与材料或精简草案".into()]),
        };
        let request = base.as_ref()
            .and_then(|(base_id, base_plan)| subject.recheck(draft, &full, *base_id, base_plan, &flagged))
            .unwrap_or(full);
        let outcome = authoring_review::execute_review(model, &request, encryption_key_path).await;
        let Ok(call_id) = outcome.save(connection, model, review_scope) else {
            return PipelineOutcome::Blocked(vec!["作者核验记录保存失败，当前不能创建世界，请先检查运行观测".into()]);
        };
        if outcome.approved {
            return PipelineOutcome::Approved { call_id, repaired };
        }
        let findings = outcome.findings();
        flagged.extend(findings.iter().filter_map(|finding| finding["path"].as_str().map(|path| format!("/plan{path}"))));
        if base.is_none() && outcome.has_verdict() {
            base = Some((call_id, draft.clone()));
        }
        if round == AUTO_SPAN_REPAIR_ROUNDS || findings.is_empty() {
            return PipelineOutcome::Rejected { messages: subject.rejection_messages(&outcome), findings, repaired };
        }
        on_phase("world_repair");
        let apply = |draft: &mut Value, edits: &Value| subject.apply_edits(draft, edits);
        match authoring_span_repair::repair_reviewed_spans_scoped(connection, scope, model, encryption_key_path, draft, &findings, &apply).await {
            Ok((revised, applied)) if applied > 0 => match subject.local_check(revised) {
                Ok(revised) => {
                    *draft = revised;
                    repaired += applied;
                    on_phase("world_review");
                }
                Err(issues) => return PipelineOutcome::Blocked(issues),
            },
            _ => return PipelineOutcome::Rejected { messages: subject.rejection_messages(&outcome), findings, repaired },
        }
    }
    unreachable!("最后一轮总会返回")
}
