use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRunSummaryDto {
    pub id: i64,
    pub suite_name: String,
    pub target_type: String,
    pub target_key: String,
    pub total_cases: i64,
    pub passed_cases: i64,
    pub status: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunWorldbookEvalInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
}
