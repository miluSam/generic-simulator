use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStateDto {
    pub product_name: String,
    pub app_data_dir: String,
    pub database_path: String,
    pub vector_dir: String,
    pub vector_model_key: String,
    pub vector_model_dimension: i64,
    pub vector_model_dir: String,
    pub vector_model_ready: bool,
    pub log_dir: String,
    pub settings_path: String,
    pub clean_uninstall_script_path: String,
    pub database_exists: bool,
    pub vector_dir_exists: bool,
    pub legacy_database_path: Option<String>,
    pub needs_onboarding: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardOverviewDto {
    pub worldbook_count: i64,
    pub model_count: i64,
    pub skill_count: i64,
    pub published_skill_version_count: i64,
    pub world_skill_pack_count: i64,
    pub world_skill_module_count: i64,
    pub runtime_log_count: i64,
    pub active_task_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLogSummaryDto {
    pub id: i64,
    pub created_at: Option<String>,
    pub worldbook_id: Option<i64>,
    pub model_name: String,
    pub provider_name: Option<String>,
    pub skill_key: Option<String>,
    pub skill_version: Option<i64>,
    pub latency_ms: Option<i64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub error_type: Option<String>,
    pub error_message: Option<String>,
    pub branch_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageByModelDto {
    pub model_name: String,
    pub provider_name: Option<String>,
    pub call_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageSummaryDto {
    pub call_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub total_tokens: i64,
    pub avg_latency_ms: Option<i64>,
    pub last_call_at: Option<String>,
    pub by_model: Vec<TokenUsageByModelDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsyncTaskSummaryDto {
    pub id: i64,
    pub task_type: String,
    pub status: String,
    pub worldbook_id: Option<i64>,
    pub branch_id: Option<i64>,
    pub actor_id: Option<i64>,
    pub worldbook_version_id: Option<i64>,
    pub retry_count: i64,
    pub dedupe_key: String,
    pub last_error: Option<String>,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamProgressDto {
    pub request_id: String,
    pub stage: String,
    pub chunk: Option<String>,
    pub content: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsDto {
    pub database_path: String,
    pub vector_dir: String,
    pub log_dir: String,
    pub copy_legacy_data_on_first_run: bool,
    #[serde(default = "default_vector_model_key")]
    pub vector_model_key: String,
    #[serde(default = "default_vector_model_dimension")]
    pub vector_model_dimension: i64,
    #[serde(default)]
    pub has_completed_onboarding: bool,
}

fn default_vector_model_key() -> String {
    "bge-small-zh-v1.5".to_string()
}

fn default_vector_model_dimension() -> i64 {
    512
}
