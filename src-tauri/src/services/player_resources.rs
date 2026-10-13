//! Explicit read projection of one branch's player properties.
//!
//! `SimulationState.resourceState` predates entity properties and may contain
//! world resources or an item list. It is deliberately not an input here. This
//! projection neither migrates those records nor changes an entity or schema.
use serde::Serialize;
use serde_json::{json, Value};

use crate::models::{InteractiveEntitySummaryDto, PayloadSchema};

use super::world_properties::{project_current_attributes, validate_property_schema};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PlayerResourceSource {
    Current,
    Legacy,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CurrentPlayerResources {
    pub version: u8,
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub player_entity_key: String,
    pub source: PlayerResourceSource,
    pub attributes: Value,
}

/// The caller supplies the already selected player's stable key and this
/// branch's property schema. Values come only from that exact scoped entity;
/// no global actor template, item payload or schema default supplies a value.
/// A legacy source is explicitly marked and uses the existing property reader's
/// compatibility rules only when the entire canonical container is absent.
pub(crate) fn project_current_player_resources(
    worldbook_id: i64,
    branch_id: i64,
    player_entity_key: &str,
    entities: &[InteractiveEntitySummaryDto],
    actor_schema: Option<&PayloadSchema>,
) -> Result<CurrentPlayerResources, String> {
    if worldbook_id <= 0
        || branch_id <= 0
        || player_entity_key.trim().is_empty()
        || player_entity_key != player_entity_key.trim()
    {
        return Err("当前人物资源的世界、时间线或人物标识无效".into());
    }
    let mut matching = entities.iter().filter(|entity| {
        entity.worldbook_id == worldbook_id
            && entity.branch_id == branch_id
            && entity.entity_type == "ACTOR"
            && entity.entity_key == player_entity_key
    });
    let player = matching.next().ok_or("本时间线缺少指定的主控人物")?;
    if matching.next().is_some() {
        return Err("本时间线的主控人物标识不唯一".into());
    }
    // Earlier branch records can omit the marker. The caller's exact player
    // key still identifies them, but an explicitly non-player actor cannot.
    if player.payload.get("isPlayable") == Some(&Value::Bool(false)) {
        return Err("指定人物不是本时间线的主控人物".into());
    }

    let mut projection = CurrentPlayerResources {
        version: 1,
        worldbook_id,
        branch_id,
        player_entity_key: player.entity_key.clone(),
        source: PlayerResourceSource::Unavailable,
        attributes: json!({}),
    };
    let Some(schema) = actor_schema.filter(|schema| validate_property_schema(schema).is_ok())
    else {
        return Ok(projection);
    };
    projection.attributes = project_current_attributes(schema, &player.payload);
    projection.source = match player.payload.get("attributes") {
        Some(Value::Object(_)) => PlayerResourceSource::Current,
        Some(_) => PlayerResourceSource::Unavailable,
        None if projection
            .attributes
            .as_object()
            .is_some_and(|attributes| !attributes.is_empty()) =>
        {
            PlayerResourceSource::Legacy
        }
        None => PlayerResourceSource::Unavailable,
    };
    Ok(projection)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> PayloadSchema {
        serde_json::from_value(json!({"attributes":[
            {"key":"battery","name":"电量","type":"number","min":0,"max":100,"default":100},
            {"key":"ready","name":"准备就绪","type":"boolean","default":true},
            {"key":"note","name":"标记","type":"text"},
            {"key":"condition","name":"状态","type":"enum","values":["待查","已查"]}
        ]}))
        .unwrap()
    }

    fn actor(payload: Value) -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id: 1,
            worldbook_id: 20,
            branch_id: 58,
            entity_type: "ACTOR".into(),
            entity_key: "actor-47".into(),
            name: "周砚".into(),
            summary: None,
            status: "ACTIVE".into(),
            payload,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }

    fn project(entities: &[InteractiveEntitySummaryDto]) -> CurrentPlayerResources {
        project_current_player_resources(20, 58, "actor-47", entities, Some(&schema())).unwrap()
    }

    #[test]
    fn settled_actor_value_wins_without_importing_other_branch_or_item_properties() {
        let player = actor(json!({"isPlayable":true,"attributes":{"battery":18},
            "profile":{"stats":{"battery":20},"secrets":["private"]}}));
        let mut other_branch = actor(json!({"attributes":{"battery":20}}));
        other_branch.branch_id = 59;
        let mut other_world = actor(json!({"attributes":{"battery":90}}));
        other_world.worldbook_id = 21;
        let mut item = actor(json!({"attributes":{"battery":365},"quantity":1}));
        item.entity_type = "ITEM".into();
        let result = project(&[other_branch, item, other_world, player]);
        assert_eq!(result.attributes, json!({"battery":18}));
        assert_eq!(result.source, PlayerResourceSource::Current);
        let serialized = serde_json::to_value(result).unwrap();
        assert_eq!(serialized["worldbookId"], 20);
        assert_eq!(serialized["branchId"], 58);
        assert_eq!(serialized["playerEntityKey"], "actor-47");
        assert_eq!(serialized["source"], "CURRENT");
        assert!(serialized.get("profile").is_none());
    }

    #[test]
    fn typed_zero_false_and_strings_remain_exact_without_unknown_fields() {
        let result = project(&[actor(json!({"attributes":{
            "battery":0,"ready":false,"note":"","condition":"待查","secret":"hidden"
        }}))]);
        assert_eq!(
            result.attributes,
            json!({"battery":0,"ready":false,"note":"","condition":"待查"})
        );
        let invalid = project(&[actor(json!({"attributes":{
            "battery":"18","ready":0,"note":{},"condition":"不存在"
        }}))]);
        assert_eq!(invalid.attributes, json!({}));
    }

    #[test]
    fn empty_or_malformed_canonical_container_never_revives_legacy_values() {
        for canonical in [json!({}), Value::Null, json!([]), json!("old")] {
            let result = project(&[actor(json!({"attributes":canonical,
                "battery":20,"stats":{"battery":30},"profile":{"stats":{"battery":40}}
            }))]);
            assert_eq!(result.attributes, json!({}));
            assert_eq!(
                result.source,
                if canonical.is_object() {
                    PlayerResourceSource::Current
                } else {
                    PlayerResourceSource::Unavailable
                }
            );
        }
    }

    #[test]
    fn legacy_branch_values_remain_explicitly_legacy_and_are_not_written_back() {
        let player = actor(json!({"battery":18,"profile":{"stats":{"battery":20}}}));
        let before = player.payload.clone();
        let result = project(std::slice::from_ref(&player));
        assert_eq!(result.attributes, json!({"battery":18}));
        assert_eq!(result.source, PlayerResourceSource::Legacy);
        assert_eq!(player.payload, before);
        assert_eq!(serde_json::to_value(result).unwrap()["source"], "LEGACY");
    }

    #[test]
    fn missing_or_invalid_schema_and_missing_values_never_copy_creation_defaults() {
        let player = actor(json!({"attributes":{"battery":18}}));
        let no_schema = project_current_player_resources(
            20,
            58,
            "actor-47",
            std::slice::from_ref(&player),
            None,
        )
        .unwrap();
        assert_eq!(no_schema.source, PlayerResourceSource::Unavailable);
        assert_eq!(no_schema.attributes, json!({}));
        let mut bad_schema = schema();
        bad_schema.attributes[0].default = Some(json!("not a number"));
        let invalid_schema =
            project_current_player_resources(20, 58, "actor-47", &[player], Some(&bad_schema))
                .unwrap();
        assert_eq!(invalid_schema.source, PlayerResourceSource::Unavailable);
        assert_eq!(invalid_schema.attributes, json!({}));
        assert_eq!(project(&[actor(json!({}))]).attributes, json!({}));
        assert_eq!(
            project(&[actor(json!({}))]).source,
            PlayerResourceSource::Unavailable
        );
    }

    #[test]
    fn wrong_scope_non_player_or_ambiguous_identity_cannot_supply_resources() {
        let player = actor(json!({"attributes":{"battery":18}}));
        for (world, branch, key) in [
            (21, 58, "actor-47"),
            (20, 59, "actor-47"),
            (20, 58, "actor-48"),
            (20, 58, " actor-47"),
        ] {
            assert!(project_current_player_resources(
                world,
                branch,
                key,
                std::slice::from_ref(&player),
                Some(&schema())
            )
            .is_err());
        }
        let mut npc = player.clone();
        npc.payload["isPlayable"] = json!(false);
        assert!(
            project_current_player_resources(20, 58, "actor-47", &[npc], Some(&schema())).is_err()
        );
        assert!(project_current_player_resources(
            20,
            58,
            "actor-47",
            &[player.clone(), player],
            Some(&schema())
        )
        .is_err());
    }
}
