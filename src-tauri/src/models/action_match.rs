use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MatchCurrentActionInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub expected_head_node_id: i64,
    pub input_text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntentMatchConfirmation {
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionMatchCandidate {
    pub action_id: String,
    pub kind: String,
    pub intent: String,
    pub label: String,
    pub target_entity_type: String,
    pub target_entity_key: Option<String>,
    pub target_name: String,
    pub costs: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentActionMatchDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub expected_head_node_id: i64,
    pub input_text: String,
    pub revision: String,
    pub status: String,
    pub message: String,
    pub candidate: Option<ActionMatchCandidate>,
}
