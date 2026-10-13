use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskContractDiagnostic {
    pub task_key: String,
    pub name: String,
    pub status: String,
    pub summary: Option<String>,
    pub contract_state: String,
    pub repairable: bool,
    pub reason: Option<String>,
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskContinuationDiagnostic {
    pub allowed: bool,
    pub blockers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAuthorTarget {
    pub entity_key: String,
    pub name: String,
    pub entity_type: String,
    pub known_facts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchTaskDiagnosticsDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub world_name: String,
    pub branch_name: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub current_task_name: String,
    pub read_only: bool,
    pub read_only_reason: Option<String>,
    pub continuation: TaskContinuationDiagnostic,
    pub tasks: Vec<TaskContractDiagnostic>,
    pub targets: Vec<TaskAuthorTarget>,
    pub tool_actions: Vec<Value>,
}

/// Shape is validated by the shared authoring validator; unknown fields fail there.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LegacyTaskPlanInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub task_key: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub activate: bool,
    pub plan: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposeLegacyTaskPlanInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub task_key: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub activate: bool,
    pub direction: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyTaskPlanPreviewDto {
    #[serde(flatten)]
    pub input: LegacyTaskPlanInput,
    pub task_name: String,
    pub preview_revision: String,
    pub checks: Vec<String>,
    pub steps: Vec<TaskAuthorStep>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAuthorStep {
    pub objective_id: String,
    pub action_id: String,
    pub action_label: String,
    pub costs: Vec<String>,
}
