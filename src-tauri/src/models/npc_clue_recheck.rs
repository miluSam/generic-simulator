use serde::{Deserialize, Serialize};

use super::NarrativeProgressDto;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcClueRecheckDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub source_node_id: i64,
    pub expected_head_node_id: i64,
    pub revision: String,
    pub npc_name: String,
    pub task_name: String,
    pub objective_text: String,
    pub npc_reply: String,
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NpcClueRecheckInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub source_node_id: i64,
    pub expected_head_node_id: i64,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcClueRecheckResultDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub source_node_id: i64,
    pub status: String,
    pub node_id: Option<i64>,
    pub message: String,
    pub progress: Option<NarrativeProgressDto>,
}
