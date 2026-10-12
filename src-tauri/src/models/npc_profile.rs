use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchNpcProfileFields {
    pub personality: String,
    pub speech_style: String,
    pub agenda: String,
    pub reactivity: f64,
    pub forgiveness: f64,
    pub known_facts: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchNpcProfileDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub world_name: String,
    pub branch_name: String,
    pub entity_key: String,
    pub npc_name: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub fields: BranchNpcProfileFields,
    pub locked_fact_indices: Vec<usize>,
    pub read_only_fields: Vec<String>,
    pub read_only_reasons: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveBranchNpcProfileInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub entity_key: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub fields: BranchNpcProfileFields,
}
