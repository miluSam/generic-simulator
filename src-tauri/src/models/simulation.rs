use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummaryDto {
    pub id: i64,
    pub name: String,
    pub slug: String,
    pub genre: String,
    pub status: String,
    pub default_mode: String,
    pub description: Option<String>,
    pub updated_at: Option<String>,
    pub worldbook_count: i64,
    pub actor_count: i64,
    pub narrative_node_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectInput {
    pub name: String,
    pub genre: String,
    pub description: Option<String>,
    pub default_mode: String,
}
