use serde::{Deserialize, Serialize};

/// The saved turn's action result, separate from transport completion and task
/// progress. A normal observation with no state changes is still COMPLETED.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NarrativeTurnOutcome {
    Completed,
    NotExecuted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NarrativeGenerationStage {
    Idle,
    Generating,
    Streaming,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NarrativeGenerationFailureKind {
    ModelOutputInvalid,
    FactReviewRejected,
    FactReviewLowConfidence,
    FactReviewUnavailable,
    AuthoringReviewRejected,
    AuthoringReviewUnavailable,
    ContinuationStructureRejected,
    Unknown,
}

/// A bounded, process-local receipt. IDLE is not evidence that a turn succeeded.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeGenerationStatusDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub running: bool,
    pub request_id: Option<String>,
    pub started_at_ms: Option<u64>,
    pub stage: NarrativeGenerationStage,
    pub result_node_id: Option<i64>,
    /// Present only for a successfully saved turn, including a local no-op.
    pub outcome: Option<NarrativeTurnOutcome>,
    pub failure_kind: Option<NarrativeGenerationFailureKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeChoiceDto {
    pub id: String,
    pub label: String,
    pub intent: String,
    pub difficulty: String,
    #[serde(default = "default_true")]
    pub available: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeProgressChangeDto {
    pub kind: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeProgressDto {
    pub summary: String,
    pub changes: Vec<NarrativeProgressChangeDto>,
    pub current_objective: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeNodeSummaryDto {
    pub id: i64,
    pub outcome: NarrativeTurnOutcome,
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
    pub node_type: String,
    pub mode: String,
    pub current_scene: Option<String>,
    pub current_task: Option<String>,
    pub prose_preview: String,
    pub selected_choice: Option<String>,
    pub input_text: Option<String>,
    pub choice_set: Vec<NarrativeChoiceDto>,
    pub created_at: Option<String>,
    pub progress: Option<NarrativeProgressDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeNodePageDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub nodes: Vec<NarrativeNodeSummaryDto>,
    pub next_before_node_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaskObjectiveSourceKind {
    BranchNode,
    FrozenSnapshot,
    SavedExcerpt,
    Unavailable,
}

/// Public task evidence and the narrative containing it remain separate. A
/// node can append a chapter conclusion after an NPC's actual reply.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskObjectiveSourceDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub task_key: String,
    pub objective_id: String,
    pub kind: String,
    pub target_key: String,
    pub source_node_id: i64,
    pub source_kind: TaskObjectiveSourceKind,
    pub text: Option<String>,
    pub claim_scope: String,
    pub evidence_text: String,
    pub evidence_claim_scope: String,
    pub npc_reply: Option<String>,
    pub created_at: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeTurnResultDto {
    pub node_id: i64,
    pub outcome: NarrativeTurnOutcome,
    pub branch_id: i64,
    pub prose: String,
    pub summary: String,
    pub current_scene: String,
    pub current_task: String,
    pub current_time: String,
    pub choice_set: Vec<NarrativeChoiceDto>,
    pub task_ids: Vec<i64>,
    pub model_name: String,
    pub provider_name: Option<String>,
    pub error_type: Option<String>,
    pub error_message: Option<String>,
    pub progress: Option<NarrativeProgressDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateNarrativeTurnInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
    pub mode: String,
    pub selected_choice: Option<String>,
    pub custom_input: Option<String>,
    pub target_entity_type: Option<String>,
    pub target_entity_key: Option<String>,
    pub action_id: Option<String>,
    pub interaction_mode: Option<String>,
    #[serde(default)]
    pub intent_match_confirmation: Option<super::IntentMatchConfirmation>,
    #[serde(default)]
    pub continuation_revision_call_id: Option<i64>,
    /// Explicitly adopt this prepared runtime draft only with a saved new chapter.
    #[serde(default)]
    pub continuation_worldbook_version_id: Option<i64>,
    /// An explicit AI opening request; omission uses the saved author's setup.
    #[serde(default)]
    pub opening_mode: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamNarrativeTurnInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
    pub mode: String,
    pub selected_choice: Option<String>,
    pub custom_input: Option<String>,
    pub target_entity_type: Option<String>,
    pub target_entity_key: Option<String>,
    pub action_id: Option<String>,
    pub interaction_mode: Option<String>,
    #[serde(default)]
    pub intent_match_confirmation: Option<super::IntentMatchConfirmation>,
    #[serde(default)]
    pub continuation_revision_call_id: Option<i64>,
    #[serde(default)]
    pub continuation_worldbook_version_id: Option<i64>,
    #[serde(default)]
    pub opening_mode: Option<String>,
    pub request_id: String,
    pub progress_event_name: String,
}

/// Revision availability only. An unpublished plan and its future discoveries
/// stay in the authoring audit, never in the ordinary play UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryContinuationRevisionDto {
    pub review_call_id: i64,
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub worldbook_version_id: Option<i64>,
    pub source_node_id: i64,
    pub can_revise: bool,
    pub candidate_kind: String,
    pub issue_codes: Vec<String>,
    pub created_at: String,
}
