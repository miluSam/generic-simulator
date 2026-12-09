use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSummaryDto {
    pub id: i64,
    pub name: String,
    pub provider: Option<String>,
    pub api_url: Option<String>,
    pub auth_type: Option<String>,
    pub call_method: Option<String>,
    pub network_mode: String,
    pub max_tokens: Option<u32>,
    pub thinking_mode: String,
    pub model_version: Option<String>,
    pub region: Option<String>,
    pub model_type: String,
    pub is_active: bool,
    pub is_default_chat: bool,
    pub has_api_key: bool,
    pub has_access_key_id: bool,
    pub has_secret_access_key: bool,
    pub updated_at: Option<String>,
    pub skill_ref_count: i64,
    pub world_skill_ref_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveModelInput {
    pub id: Option<i64>,
    pub name: String,
    pub provider: Option<String>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub auth_type: Option<String>,
    pub call_method: Option<String>,
    pub network_mode: Option<String>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub thinking_mode: Option<String>,
    pub model_version: Option<String>,
    pub region: Option<String>,
    pub model_type: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConnectionTestResultDto {
    pub model_id: i64,
    pub model_name: String,
    pub latency_ms: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummaryDto {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub scope: String,
    pub category: Option<String>,
    pub active_version: Option<i64>,
    pub published_version_count: i64,
    pub selected_model_name: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTemplateDetailDto {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub scope: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub active_version: Option<i64>,
    pub selected_model_id: Option<i64>,
    pub selected_model_name: Option<String>,
    pub versions: Vec<SkillVersionDetailDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillVersionDetailDto {
    pub id: i64,
    pub version: i64,
    pub system_prompt: Option<String>,
    pub user_prompt: String,
    pub input_params: Option<String>,
    pub params: Option<String>,
    pub output_schema: Option<String>,
    pub enable_thinking: bool,
    pub enable_search: bool,
    pub streaming: bool,
    pub top_p: Option<f64>,
    pub is_published: bool,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillTemplateInput {
    pub key: String,
    pub name: String,
    pub scope: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub selected_model_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSkillTemplateInput {
    pub template_id: i64,
    pub name: String,
    pub scope: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub selected_model_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSkillVersionInput {
    pub template_id: i64,
    pub system_prompt: Option<String>,
    pub user_prompt: String,
    pub input_params: Option<String>,
    pub params: Option<String>,
    pub output_schema: Option<String>,
    pub enable_thinking: bool,
    pub enable_search: bool,
    pub streaming: bool,
    pub top_p: Option<f64>,
}
