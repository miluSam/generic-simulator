use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeNodeSummaryDto {
    pub id: i64,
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeTurnResultDto {
    pub node_id: i64,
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
    pub request_id: String,
    pub progress_event_name: String,
}
