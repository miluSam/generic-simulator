use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldbookVersionSummaryDto {
    pub id: i64,
    pub worldbook_id: i64,
    pub worldbook_name: String,
    pub version_number: i64,
    pub version_name: String,
    pub source_type: String,
    pub summary: Option<String>,
    pub playable_actor_name: Option<String>,
    pub module_count: i64,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorldbookInput {
    pub mode: String,
    pub template_json: Option<String>,
    #[serde(default)]
    pub authoring_review_id: Option<i64>,
    pub world_name: Option<String>,
    pub world_summary: Option<String>,
    pub world_tone: Option<String>,
    pub world_background: Option<String>,
    pub current_location: Option<String>,
    pub current_task: Option<String>,
    pub playable_actor_name: Option<String>,
    pub playable_actor_role: Option<String>,
    pub playable_actor_biography: Option<String>,
    pub source_brief: Option<String>,
    pub genre: Option<String>,
    pub time_scale: Option<String>,
    pub geography_text: Option<String>,
    pub factions_text: Option<String>,
    pub rules_text: Option<String>,
    pub actor_tags_text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamWorldbookGenerationInput {
    pub brief: String,
    pub request_id: String,
    pub progress_event_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldbuildingDialogueMessageDto {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateWorldbuildingDialogueTurnInput {
    pub history: Vec<WorldbuildingDialogueMessageDto>,
    pub user_message: String,
    pub current_draft_json: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamWorldbuildingDialogueTurnInput {
    pub history: Vec<WorldbuildingDialogueMessageDto>,
    pub user_message: String,
    pub current_draft_json: Option<String>,
    pub request_id: String,
    pub progress_event_name: String,
    /// 用新模型建世界（架构重设计第 3 阶段，开发中；默认关）。当前草案已是新模型时总走新模型。
    #[serde(default)]
    pub world_model: bool,
    /// 本次共创启用的可插拔模块掩码（全关或省略时零额外提示词）
    #[serde(default)]
    pub enabled_modules: Option<crate::services::world_model::modules::EnabledModulesMask>,
    /// 本次共创选中的题材预设标识（如 XIANXIA_CULTIVATION / ELDRITCH_HORROR / MYSTERY_DETECTIVE）
    #[serde(default)]
    pub genre_preset: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldbuildingDialogueTurnDto {
    pub assistant_reply: String,
    pub ready_to_create: bool,
    pub missing_fields: Vec<String>,
    pub world_draft: Value,
    pub authoring_review_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSkillSummaryDto {
    pub id: i64,
    pub pack_id: i64,
    pub worldbook_version_id: Option<i64>,
    pub module_key: String,
    pub module_status: String,
    pub pack_status: String,
    pub active_version: Option<i64>,
    pub selected_model_name: Option<String>,
    pub generated_from_meta_skill_key: Option<String>,
    pub worldbook_name: Option<String>,
    pub worldbook_version_name: Option<String>,
    pub worldbook_version_number: Option<i64>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSkillVersionDetailDto {
    pub id: i64,
    pub version: i64,
    pub system_prompt: Option<String>,
    pub user_prompt: String,
    pub input_params: Option<String>,
    pub params: Option<String>,
    pub output_schema: Option<String>,
    pub selected_model_id: Option<i64>,
    pub selected_model_name: Option<String>,
    pub generated_from_meta_skill_key: Option<String>,
    pub generated_from_meta_skill_version: Option<i64>,
    pub generation_error: Option<String>,
    pub is_published: bool,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldSkillModuleDetailDto {
    pub id: i64,
    pub pack_id: i64,
    pub worldbook_version_id: i64,
    pub module_key: String,
    pub module_status: String,
    pub pack_status: String,
    pub active_version: Option<i64>,
    pub worldbook_name: Option<String>,
    pub worldbook_version_name: Option<String>,
    pub worldbook_version_number: Option<i64>,
    pub versions: Vec<WorldSkillVersionDetailDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateWorldSkillInput {
    pub worldbook_version_id: i64,
    pub module_key: String,
    pub force: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorldSkillVersionInput {
    pub module_id: i64,
    pub selected_model_id: Option<i64>,
    pub system_prompt: Option<String>,
    pub user_prompt: String,
    pub input_params: Option<String>,
    pub params: Option<String>,
    pub output_schema: Option<String>,
}
