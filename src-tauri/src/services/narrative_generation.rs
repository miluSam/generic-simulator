use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::models::{
    NarrativeGenerationFailureKind, NarrativeGenerationStage, NarrativeGenerationStatusDto,
    NarrativeTurnOutcome,
};

const RECEIPT_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_FINISHED_RECEIPTS: usize = 256;

// Only classify errors authored by our runtime boundaries. Provider messages
// and rejected prose must never enter the process-local receipt.
fn failure_kind(error: &str) -> NarrativeGenerationFailureKind {
    if error == "CONTINUATION_STRUCTURE_REJECTED" {
        return NarrativeGenerationFailureKind::ContinuationStructureRejected;
    }
    if error == "AUTHORING_REVIEW_UNAVAILABLE" {
        return NarrativeGenerationFailureKind::AuthoringReviewUnavailable;
    }
    if error
        .strip_prefix("AUTHORING_REVIEW_REJECTED:")
        .is_some_and(|codes| {
            !codes.is_empty()
                && codes
                    .split(',')
                    .all(|code| super::authoring_review::issue_message(code).is_some())
        })
    {
        return NarrativeGenerationFailureKind::AuthoringReviewRejected;
    }
    for prefix in ["世界技能返回无效 JSON", "世界技能流式返回无效 JSON"] {
        if error
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(['：', ':', '，', '。']))
        {
            return NarrativeGenerationFailureKind::ModelOutputInvalid;
        }
    }
    match error {
        "AI 旁白的事实核验信心不足，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型" => {
            NarrativeGenerationFailureKind::FactReviewLowConfidence
        }
        "AI 旁白未通过事实验收，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型" => {
            NarrativeGenerationFailureKind::FactReviewRejected
        }
        "AI 旁白的事实验收未能完成，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型" => {
            NarrativeGenerationFailureKind::FactReviewUnavailable
        }
        _ => NarrativeGenerationFailureKind::Unknown,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GenerationScope {
    database_path: PathBuf,
    worldbook_id: i64,
    branch_id: i64,
}

impl GenerationScope {
    fn idle_status(&self) -> NarrativeGenerationStatusDto {
        NarrativeGenerationStatusDto {
            worldbook_id: self.worldbook_id,
            branch_id: self.branch_id,
            running: false,
            request_id: None,
            started_at_ms: None,
            stage: NarrativeGenerationStage::Idle,
            result_node_id: None,
            outcome: None,
            failure_kind: None,
        }
    }
}

/// Resolve only existing rows. This path must never create a world, branch or DB.
pub(crate) fn resolve_generation_scope(
    database_path: &Path,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<GenerationScope, String> {
    let canonical_path = std::fs::canonicalize(database_path)
        .map_err(|error| format!("读取剧情数据库路径失败：{error}"))?;
    let connection = Connection::open_with_flags(
        &canonical_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("只读打开剧情数据库失败：{error}"))?;
    let branch_id = connection
        .query_row(
            "SELECT nb.id FROM Worldbook wb JOIN NarrativeBranch nb \
             ON nb.id = COALESCE(?2, wb.activeBranchId) AND nb.worldbookId = wb.id \
             WHERE wb.id = ?1",
            params![worldbook_id, branch_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取剧情生成分支失败：{error}"))?
        .ok_or_else(|| "世界或所选剧情分支不存在".to_string())?;
    // Windows paths are case-insensitive; aliases such as `dir/../dir` have
    // already been removed by canonicalize. Never expose the path in the DTO.
    #[cfg(windows)]
    let canonical_path = PathBuf::from(canonical_path.to_string_lossy().to_lowercase());
    Ok(GenerationScope {
        database_path: canonical_path,
        worldbook_id,
        branch_id,
    })
}

struct Entry {
    token: u64,
    status: NarrativeGenerationStatusDto,
    finished_at: Option<Instant>,
}

#[derive(Default)]
struct Registry {
    entries: HashMap<GenerationScope, Entry>,
    next_token: u64,
}

impl Registry {
    fn prune(&mut self, now: Instant) {
        self.entries.retain(|_, entry| {
            entry
                .finished_at
                .map_or(true, |finished| now.duration_since(finished) < RECEIPT_TTL)
        });
        let mut finished: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(scope, entry)| entry.finished_at.map(|at| (scope.clone(), at)))
            .collect();
        if finished.len() > MAX_FINISHED_RECEIPTS {
            finished.sort_by_key(|(_, at)| *at);
            let remove_count = finished.len() - MAX_FINISHED_RECEIPTS;
            for (scope, _) in finished.into_iter().take(remove_count) {
                self.entries.remove(&scope);
            }
        }
    }
}

type SharedRegistry = Arc<Mutex<Registry>>;

fn registry() -> &'static SharedRegistry {
    static REGISTRY: OnceLock<SharedRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| Arc::new(Mutex::new(Registry::default())))
}

/// Both command transports acquire this lease *before* invoking the pipeline.
/// Dropping the task/future or unwinding a panic releases it as FAILED.
pub(crate) struct NarrativeGenerationLease {
    registry: SharedRegistry,
    scope: GenerationScope,
    token: u64,
}

impl NarrativeGenerationLease {
    pub(crate) fn branch_id(&self) -> i64 {
        self.scope.branch_id
    }

    pub(crate) fn mark_streaming(&self) {
        let mut registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = registry.entries.get_mut(&self.scope) {
            if entry.token == self.token && entry.status.running {
                entry.status.stage = NarrativeGenerationStage::Streaming;
            }
        }
    }

    pub(crate) fn succeed(&self, node_id: i64, outcome: NarrativeTurnOutcome) {
        if node_id > 0 {
            self.finish(Some((node_id, outcome)), None);
        } else {
            self.fail();
        }
    }

    pub(crate) fn fail(&self) {
        self.finish(None, Some(NarrativeGenerationFailureKind::Unknown));
    }

    /// A read-only recovery judgment did not create a narrative turn. Release
    /// its shared concurrency lock without relabelling a saved dialogue FAILED.
    /// Never removes a newer request or invents a successful node receipt.
    pub(crate) fn release_without_turn(&self) {
        let mut registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if registry
            .entries
            .get(&self.scope)
            .is_some_and(|entry| entry.token == self.token)
        {
            registry.entries.remove(&self.scope);
        }
    }

    pub(crate) fn fail_with_error(&self, error: &str) {
        self.finish(None, Some(failure_kind(error)));
    }

    fn finish(
        &self,
        result: Option<(i64, NarrativeTurnOutcome)>,
        failure_kind: Option<NarrativeGenerationFailureKind>,
    ) {
        let mut registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = registry.entries.get_mut(&self.scope) {
            if entry.token == self.token && entry.status.running {
                entry.status.running = false;
                entry.status.stage = if result.is_some() {
                    NarrativeGenerationStage::Succeeded
                } else {
                    NarrativeGenerationStage::Failed
                };
                entry.status.result_node_id = result.map(|(node_id, _)| node_id);
                entry.status.outcome = result.map(|(_, outcome)| outcome);
                entry.status.failure_kind = failure_kind;
                entry.finished_at = Some(Instant::now());
            }
        }
        registry.prune(Instant::now());
    }
}

impl Drop for NarrativeGenerationLease {
    fn drop(&mut self) {
        self.fail();
    }
}

pub(crate) fn acquire_generation(
    scope: GenerationScope,
    request_id: Option<String>,
) -> Result<NarrativeGenerationLease, String> {
    acquire_in(registry().clone(), scope, request_id)
}

fn acquire_in(
    registry: SharedRegistry,
    scope: GenerationScope,
    request_id: Option<String>,
) -> Result<NarrativeGenerationLease, String> {
    if request_id
        .as_ref()
        .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
    {
        return Err("剧情请求标识无效".to_string());
    }
    let mut state = registry.lock().unwrap_or_else(|error| error.into_inner());
    state.prune(Instant::now());
    if state
        .entries
        .get(&scope)
        .is_some_and(|entry| entry.status.running)
    {
        return Err("此时间线已有剧情正在生成，请等待当前生成结束".to_string());
    }
    state.next_token += 1;
    let token = state.next_token;
    let started_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut status = scope.idle_status();
    status.running = true;
    status.request_id =
        Some(request_id.unwrap_or_else(|| format!("narrative-{started_at_ms}-{token}")));
    status.started_at_ms = Some(started_at_ms);
    status.stage = NarrativeGenerationStage::Generating;
    state.entries.insert(
        scope.clone(),
        Entry {
            token,
            status,
            finished_at: None,
        },
    );
    drop(state);
    Ok(NarrativeGenerationLease {
        registry,
        scope,
        token,
    })
}

pub(crate) fn generation_status(scope: &GenerationScope) -> NarrativeGenerationStatusDto {
    status_in(registry(), scope)
}

fn status_in(registry: &SharedRegistry, scope: &GenerationScope) -> NarrativeGenerationStatusDto {
    let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
    registry.prune(Instant::now());
    registry
        .entries
        .get(scope)
        .map(|entry| entry.status.clone())
        .unwrap_or_else(|| scope.idle_status())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };

    fn scope(db: &str, worldbook_id: i64, branch_id: i64) -> GenerationScope {
        GenerationScope {
            database_path: PathBuf::from(db),
            worldbook_id,
            branch_id,
        }
    }

    #[test]
    fn narrative_transports_share_one_lease_before_any_mock_call() {
        // Exercise both entry orders, holding the mock response until the other
        // transport has attempted entry. No model/network/runtime is needed.
        for (first, second) in [("stream", "sync"), ("sync", "stream")] {
            let registry = Arc::new(Mutex::new(Registry::default()));
            let calls = Arc::new(AtomicUsize::new(0));
            let key = scope("same.sqlite", 1, 2);
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let worker_registry = registry.clone();
            let worker_calls = calls.clone();
            let worker_key = key.clone();
            let worker = std::thread::spawn(move || {
                let lease = acquire_in(worker_registry, worker_key, Some(first.into())).unwrap();
                worker_calls.fetch_add(1, Ordering::SeqCst);
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                lease.succeed(42, NarrativeTurnOutcome::Completed);
            });
            entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(acquire_in(registry.clone(), key.clone(), Some(second.into())).is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            release_tx.send(()).unwrap();
            worker.join().unwrap();
            let receipt = status_in(&registry, &key);
            assert!(!receipt.running);
            assert_eq!(receipt.stage, NarrativeGenerationStage::Succeeded);
            assert_eq!(receipt.result_node_id, Some(42));
            assert_eq!(receipt.request_id.as_deref(), Some(first));
            assert!(acquire_in(registry, key, Some(second.into())).is_ok());
        }
    }

    #[test]
    fn narrative_lease_isolated_by_database_world_and_branch() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let keys = [
            scope("a.sqlite", 1, 2),
            scope("a.sqlite", 1, 3),
            scope("b.sqlite", 1, 2),
            scope("a.sqlite", 2, 2),
        ];
        let leases: Vec<_> = keys
            .iter()
            .map(|key| acquire_in(registry.clone(), key.clone(), None).unwrap())
            .collect();
        for key in &keys {
            assert!(status_in(&registry, key).running);
            assert!(acquire_in(registry.clone(), key.clone(), None).is_err());
        }
        drop(leases);
        for key in &keys {
            assert!(!status_in(&registry, key).running);
        }
    }

    #[test]
    fn saved_turn_outcome_is_distinct_from_success_and_cleared_on_new_or_failed_requests() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let key = scope("outcomes.sqlite", 1, 2);
        assert_eq!(status_in(&registry, &key).outcome, None);
        for (outcome, serialized) in [
            (NarrativeTurnOutcome::Completed, "COMPLETED"),
            (NarrativeTurnOutcome::NotExecuted, "NOT_EXECUTED"),
        ] {
            let lease = acquire_in(registry.clone(), key.clone(), Some("saved".into())).unwrap();
            assert_eq!(status_in(&registry, &key).outcome, None);
            lease.mark_streaming();
            assert_eq!(status_in(&registry, &key).outcome, None);
            lease.succeed(42, outcome);
            drop(lease);
            let receipt = status_in(&registry, &key);
            assert_eq!(receipt.stage, NarrativeGenerationStage::Succeeded);
            assert_eq!(receipt.result_node_id, Some(42));
            assert_eq!(receipt.outcome, Some(outcome));
            assert_eq!(receipt.failure_kind, None);
            assert_eq!(
                serde_json::to_value(receipt).unwrap()["outcome"],
                serialized
            );

            let failed = acquire_in(registry.clone(), key.clone(), Some("failed".into())).unwrap();
            assert_eq!(status_in(&registry, &key).outcome, None);
            failed.fail_with_error("an unrelated provider failure");
            drop(failed);
            let receipt = status_in(&registry, &key);
            assert_eq!(receipt.stage, NarrativeGenerationStage::Failed);
            assert_eq!(receipt.result_node_id, None);
            assert_eq!(receipt.outcome, None);
            assert!(serde_json::to_value(receipt).unwrap()["outcome"].is_null());
        }
        let abandoned = acquire_in(registry.clone(), key.clone(), None).unwrap();
        drop(abandoned);
        assert_eq!(status_in(&registry, &key).outcome, None);
        let invalid = acquire_in(registry.clone(), key.clone(), None).unwrap();
        invalid.succeed(0, NarrativeTurnOutcome::Completed);
        let receipt = status_in(&registry, &key);
        assert_eq!(receipt.stage, NarrativeGenerationStage::Failed);
        assert_eq!(receipt.result_node_id, None);
        assert_eq!(receipt.outcome, None);
    }

    #[test]
    fn narrative_failure_and_panic_release_without_false_success_or_stale_drop() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let key = scope("a.sqlite", 1, 2);
        let lease = acquire_in(registry.clone(), key.clone(), Some("failed".into())).unwrap();
        lease.mark_streaming();
        assert_eq!(
            status_in(&registry, &key).stage,
            NarrativeGenerationStage::Streaming
        );
        lease.fail();
        assert_eq!(
            status_in(&registry, &key).stage,
            NarrativeGenerationStage::Failed
        );
        assert_eq!(status_in(&registry, &key).result_node_id, None);
        let next = acquire_in(registry.clone(), key.clone(), Some("new".into())).unwrap();
        drop(lease);
        assert!(status_in(&registry, &key).running);
        next.succeed(43, NarrativeTurnOutcome::Completed);
        drop(next);
        assert_eq!(
            status_in(&registry, &key).stage,
            NarrativeGenerationStage::Succeeded
        );

        let result = std::panic::catch_unwind({
            let registry = registry.clone();
            let key = key.clone();
            move || {
                let _lease = acquire_in(registry, key, Some("panic".into())).unwrap();
                panic!("mock pipeline panic");
            }
        });
        assert!(result.is_err());
        let receipt = status_in(&registry, &key);
        assert_eq!(receipt.stage, NarrativeGenerationStage::Failed);
        assert_eq!(receipt.result_node_id, None);
        assert!(acquire_in(registry, key, None).is_ok());
    }

    #[test]
    fn read_only_recheck_release_does_not_relabel_saved_dialogue_failed_or_unlock_new_request() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let key = scope("recheck.sqlite", 1, 2);
        let check = acquire_in(registry.clone(), key.clone(), Some("recheck".into())).unwrap();
        assert!(status_in(&registry, &key).running);
        check.release_without_turn();
        assert_eq!(
            status_in(&registry, &key).stage,
            NarrativeGenerationStage::Idle
        );
        let next = acquire_in(registry.clone(), key.clone(), Some("new-turn".into())).unwrap();
        check.release_without_turn();
        drop(check);
        assert!(status_in(&registry, &key).running);
        next.succeed(30, NarrativeTurnOutcome::Completed);
        assert_eq!(status_in(&registry, &key).result_node_id, Some(30));
    }

    #[test]
    fn narrative_failure_receipts_keep_only_known_kinds_and_reset_for_the_next_turn() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let key = scope("a.sqlite", 1, 2);
        for (message, kind, serialized) in [
            (
                "世界技能返回无效 JSON，本轮结果未保存。",
                NarrativeGenerationFailureKind::ModelOutputInvalid,
                "MODEL_OUTPUT_INVALID",
            ),
            (
                "世界技能返回无效 JSON：模型输出中没有可解析的 JSON（原始输出前 500 字符：secret-token）",
                NarrativeGenerationFailureKind::ModelOutputInvalid,
                "MODEL_OUTPUT_INVALID",
            ),
            (
                "世界技能流式返回无效 JSON：secret-token",
                NarrativeGenerationFailureKind::ModelOutputInvalid,
                "MODEL_OUTPUT_INVALID",
            ),
            (
                "AI 旁白未通过事实验收，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型",
                NarrativeGenerationFailureKind::FactReviewRejected,
                "FACT_REVIEW_REJECTED",
            ),
            (
                "AI 旁白的事实核验信心不足，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型",
                NarrativeGenerationFailureKind::FactReviewLowConfidence,
                "FACT_REVIEW_LOW_CONFIDENCE",
            ),
            (
                "provider body: AI 旁白的事实核验信心不足 secret-token",
                NarrativeGenerationFailureKind::Unknown,
                "UNKNOWN",
            ),
            (
                "AI 旁白的事实验收未能完成，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型",
                NarrativeGenerationFailureKind::FactReviewUnavailable,
                "FACT_REVIEW_UNAVAILABLE",
            ),
            (
                "provider body: AI 旁白未通过事实验收 secret-token",
                NarrativeGenerationFailureKind::Unknown,
                "UNKNOWN",
            ),
            ("AUTHORING_REVIEW_REJECTED:IDENTITY_UNSUPPORTED,SOURCE_ATTRIBUTION_LOST",
                NarrativeGenerationFailureKind::AuthoringReviewRejected,"AUTHORING_REVIEW_REJECTED"),
            ("AUTHORING_REVIEW_UNAVAILABLE",
                NarrativeGenerationFailureKind::AuthoringReviewUnavailable,"AUTHORING_REVIEW_UNAVAILABLE"),
            ("CONTINUATION_STRUCTURE_REJECTED",
                NarrativeGenerationFailureKind::ContinuationStructureRejected,"CONTINUATION_STRUCTURE_REJECTED"),
            ("CONTINUATION_STRUCTURE_REJECTED:private output",
                NarrativeGenerationFailureKind::Unknown,"UNKNOWN"),
            ("AUTHORING_REVIEW_REJECTED:provider secret-token",
                NarrativeGenerationFailureKind::Unknown,"UNKNOWN"),
            (
                "provider body: 世界技能返回无效 JSON：secret-token",
                NarrativeGenerationFailureKind::Unknown,
                "UNKNOWN",
            ),
            (
                "世界技能返回无效 JSONP：secret-token",
                NarrativeGenerationFailureKind::Unknown,
                "UNKNOWN",
            ),
        ] {
            let lease = acquire_in(registry.clone(), key.clone(), Some("failed".into())).unwrap();
            assert_eq!(status_in(&registry, &key).failure_kind, None);
            lease.fail_with_error(message);
            drop(lease); // The fallback Drop must not replace a known failure.
            let status = status_in(&registry, &key);
            assert_eq!(status.stage, NarrativeGenerationStage::Failed);
            assert_eq!(status.failure_kind, Some(kind));
            assert_eq!(status.result_node_id, None);
            assert_eq!(status.outcome, None);
            let value = serde_json::to_value(&status).unwrap();
            assert_eq!(value["failureKind"], serialized);
            assert!(value.get("rawError").is_none());
            assert!(!value.to_string().contains("secret-token"));
            assert!(!value.to_string().contains("原始输出"));
            assert_eq!(status_in(&registry, &scope("a.sqlite", 1, 3)).failure_kind, None);

            let next = acquire_in(registry.clone(), key.clone(), Some("retry".into())).unwrap();
            assert_eq!(status_in(&registry, &key).failure_kind, None);
            next.succeed(44, NarrativeTurnOutcome::Completed);
            assert_eq!(status_in(&registry, &key).failure_kind, None);
        }
    }

    #[test]
    fn narrative_abandoned_generation_has_unknown_failure_without_a_false_fact_verdict() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let key = scope("a.sqlite", 1, 2);
        let lease = acquire_in(registry.clone(), key.clone(), None).unwrap();
        drop(lease);
        let status = status_in(&registry, &key);
        assert_eq!(status.stage, NarrativeGenerationStage::Failed);
        assert_eq!(
            status.failure_kind,
            Some(NarrativeGenerationFailureKind::Unknown)
        );
        assert_eq!(status.result_node_id, None);
    }

    #[test]
    fn narrative_finished_receipts_are_bounded_but_active_requests_never_expire() {
        let registry = Arc::new(Mutex::new(Registry::default()));
        let active_key = scope("a.sqlite", 1, 999);
        let active = acquire_in(registry.clone(), active_key.clone(), None).unwrap();
        for branch in 0..(MAX_FINISHED_RECEIPTS as i64 + 3) {
            acquire_in(registry.clone(), scope("a.sqlite", 1, branch), None)
                .unwrap()
                .succeed(branch + 1, NarrativeTurnOutcome::Completed);
        }
        assert_eq!(
            registry.lock().unwrap().entries.len(),
            MAX_FINISHED_RECEIPTS + 1
        );
        assert!(status_in(&registry, &active_key).running);
        registry
            .lock()
            .unwrap()
            .prune(Instant::now() + RECEIPT_TTL + Duration::from_secs(1));
        assert_eq!(registry.lock().unwrap().entries.len(), 1);
        assert!(status_in(&registry, &active_key).running);
        drop(active);
    }

    #[test]
    fn narrative_scope_read_is_strict_read_only_and_resolves_database_aliases() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "yidian-generation-scope-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        let path = dir.join("scope.sqlite");
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch("CREATE TABLE Worldbook(id INTEGER PRIMARY KEY, activeBranchId INTEGER); CREATE TABLE NarrativeBranch(id INTEGER PRIMARY KEY, worldbookId INTEGER); INSERT INTO Worldbook VALUES(1,2),(3,4),(5,NULL); INSERT INTO NarrativeBranch VALUES(2,1),(4,3);").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let resolved = resolve_generation_scope(&path, 1, None).unwrap();
        assert_eq!(resolved.branch_id, 2);
        assert_eq!(
            resolved,
            resolve_generation_scope(&dir.join("nested/../scope.sqlite"), 1, Some(2)).unwrap()
        );
        assert!(resolve_generation_scope(&path, 1, Some(4)).is_err());
        assert!(resolve_generation_scope(&path, 0, Some(2)).is_err());
        assert!(resolve_generation_scope(&path, 5, None).is_err());
        assert!(resolve_generation_scope(&dir.join("missing.sqlite"), 1, None).is_err());
        assert!(!dir.join("missing.sqlite").exists());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
