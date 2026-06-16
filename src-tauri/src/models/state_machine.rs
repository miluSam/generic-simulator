use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryDto {
    pub id: i64,
    pub project_id: i64,
    pub key: String,
    pub name: String,
    pub source_snapshot_id: Option<i64>,
    pub head_node_id: Option<i64>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSummaryDto {
    pub id: i64,
    pub project_id: i64,
    pub branch_id: i64,
    pub source_node_id: Option<i64>,
    pub source_state_id: Option<i64>,
    pub title: String,
    pub description: Option<String>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSnapshotInput {
    pub project_id: i64,
    pub branch_id: Option<i64>,
    pub title: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBranchFromSnapshotInput {
    pub snapshot_id: i64,
    pub key: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractiveEntitySummaryDto {
    pub id: i64,
    pub project_id: i64,
    pub branch_id: i64,
    pub entity_type: String,
    pub entity_key: String,
    pub name: String,
    pub summary: Option<String>,
    pub status: String,
    pub payload: Value,
    pub last_state_kind: Option<String>,
    pub last_state_label: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractiveRelationDto {
    pub id: i64,
    pub from_entity_id: i64,
    pub to_entity_id: i64,
    pub relation_type: String,
    pub status: String,
    pub payload: Value,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationStateGraphDto {
    pub project_id: i64,
    pub branch_id: i64,
    pub entities: Vec<InteractiveEntitySummaryDto>,
    pub relations: Vec<InteractiveRelationDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCompressionInput {
    pub project_id: i64,
    pub branch_id: Option<i64>,
}
