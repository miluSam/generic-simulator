use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryDto {
    pub id: i64,
    pub worldbook_id: i64,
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
    pub worldbook_id: i64,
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
    pub worldbook_id: i64,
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
    pub worldbook_id: i64,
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
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub entities: Vec<InteractiveEntitySummaryDto>,
    pub relations: Vec<InteractiveRelationDto>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneInteractionsInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneInteractionModelDto {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub mode: String,
    pub location: Option<InteractionEntityDto>,
    pub visible_actors: Vec<InteractionEntityDto>,
    pub active_events: Vec<InteractionEntityDto>,
    pub exits: Vec<InteractionEntityDto>,
    pub usable_items: Vec<InteractionEntityDto>,
    pub free_input_allowed: bool,
    pub locked_reason: Option<String>,
    pub action_groups: Vec<InteractionActionGroupDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionEntityDto {
    pub entity_type: String,
    pub entity_key: String,
    pub name: String,
    pub summary: Option<String>,
    pub status: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionActionGroupDto {
    pub target_type: String,
    pub target_key: Option<String>,
    pub target_name: String,
    pub actions: Vec<InteractionActionDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionActionDto {
    pub id: String,
    pub label: String,
    pub intent: String,
    pub difficulty: String,
    pub kind: String,
    pub available: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryCompressionInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePermanentMemoryInput {
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
    pub title: String,
    pub content: String,
    pub actor_id: Option<i64>,
    pub node_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteToPermanentMemoryInput {
    pub worldbook_id: i64,
    pub memory_id: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntrySummaryDto {
    pub id: i64,
    pub worldbook_id: i64,
    pub branch_id: Option<i64>,
    pub memory_type: String,
    pub memory_key: String,
    pub content: serde_json::Value,
    pub importance: i64,
    pub is_compressed: bool,
    pub is_permanent: bool,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldStateSchemaInput {
    pub worldbook_version_id: i64,
    pub entity_types: Vec<EntityTypeDefinition>,
    pub relation_types: Vec<RelationTypeDefinition>,
    #[serde(default)]
    pub transition_rules: TransitionRules,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityTypeDefinition {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub statuses: Vec<String>,
    pub payload_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationTypeDefinition {
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub from_entity_type: Option<String>,
    pub to_entity_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldStateSchemaDto {
    pub id: i64,
    pub worldbook_version_id: i64,
    pub entity_types: Vec<EntityTypeDefinition>,
    pub relation_types: Vec<RelationTypeDefinition>,
    pub transition_rules: TransitionRules,
    pub created_at: Option<String>,
}

// ─── 动态状态机：属性体系 ───

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadSchema {
    #[serde(default)]
    pub attributes: Vec<PayloadSchemaAttribute>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub inventory_enabled: bool,
    #[serde(default)]
    pub inventory_slots: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadSchemaAttribute {
    pub key: String,
    pub name: String,
    #[serde(rename = "type")]
    pub attr_type: PayloadAttributeType,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PayloadAttributeType {
    #[serde(rename = "number")]
    Number,
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "enum")]
    Enum,
    #[serde(rename = "boolean")]
    Boolean,
}

// ─── 动态状态机：动作模板体系 ───

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TransitionRules {
    #[serde(default)]
    pub action_templates: Vec<ActionTemplate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionTemplate {
    pub id: String,
    pub name: String,
    pub intent: String,
    pub kind: ActionTemplateKind,
    #[serde(default)]
    pub preconditions: Vec<Precondition>,
    pub label_template: String,
    #[serde(default = "default_difficulty")]
    pub difficulty: String,
    #[serde(default)]
    pub effects: Vec<ActionEffect>,
    #[serde(default)]
    pub is_dialogue_action: bool,
    pub target_entity_type: Option<String>,
}

fn default_difficulty() -> String {
    "中".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ActionTemplateKind {
    #[serde(rename = "SELF")]
    ActionSelf,
    #[serde(rename = "INTERACT")]
    Interact,
    #[serde(rename = "LOCATION")]
    Location,
    #[serde(rename = "ITEM")]
    Item,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Precondition {
    #[serde(rename = "type")]
    pub condition_type: PreconditionType,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default)]
    pub value: Option<serde_json::Number>,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default)]
    pub item_key: Option<String>,
    #[serde(default)]
    pub desc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum PreconditionType {
    #[serde(rename = "PLAYER_FREE")]
    PlayerFree,
    #[serde(rename = "PLAYER_STATUS_IS")]
    PlayerStatusIs,
    #[serde(rename = "PLAYER_STATUS_NOT")]
    PlayerStatusNot,
    #[serde(rename = "PLAYER_RESOURCE_GTE")]
    PlayerResourceGte,
    #[serde(rename = "PLAYER_ATTRIBUTE_IS")]
    PlayerAttributeIs,
    #[serde(rename = "PLAYER_HAS_ITEM")]
    PlayerHasItem,
    #[serde(rename = "TARGET_ITEM_IS")]
    TargetItemIs,
    #[serde(rename = "SAME_LOCATION")]
    SameLocation,
    #[serde(rename = "TARGET_VISIBLE")]
    TargetVisible,
    #[serde(rename = "TARGET_STATUS_IS")]
    TargetStatusIs,
    #[serde(rename = "TARGET_STATUS_NOT")]
    TargetStatusNot,
    #[serde(rename = "TARGET_HAS_TAG")]
    TargetHasTag,
    #[serde(rename = "LOCATION_REACHABLE")]
    LocationReachable,
    #[serde(rename = "LOCATION_STATUS_IS")]
    LocationStatusIs,
    #[serde(rename = "LOCATION_STATUS_NOT")]
    LocationStatusNot,
    #[serde(rename = "LOCATION_HAS_TAG")]
    LocationHasTag,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionEffect {
    #[serde(rename = "type")]
    pub effect_type: ActionEffectType,
    pub resource: Option<String>,
    pub amount: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ActionEffectType {
    #[serde(rename = "CONSUME_RESOURCE")]
    ConsumeResource,
    #[serde(rename = "RESTORE_RESOURCE")]
    RestoreResource,
    #[serde(rename = "CONSUME_ITEM")]
    ConsumeItem,
}
