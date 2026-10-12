use serde::{Deserialize, Serialize};

use super::KnowledgeEntry;

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeNpcOption {
    pub entity_key: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchWorldKnowledgeDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub world_name: String,
    pub branch_name: String,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub entries: Vec<KnowledgeEntry>,
    pub npc_options: Vec<KnowledgeNpcOption>,
    pub read_only: bool,
    pub read_only_reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveBranchWorldKnowledgeInput {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub revision: String,
    pub expected_head_node_id: Option<i64>,
    pub entries: Vec<KnowledgeEntry>,
}
