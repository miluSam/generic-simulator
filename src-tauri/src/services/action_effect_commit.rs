//! Remove model predictions that would overwrite a locally settled effect.
//! This runs before applying the model proposal and does not write any state.
use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{json, Map, Value};

use super::{action_effects::ActionEffectPlan, world_properties::resolve_property_definition};
use crate::models::PayloadSchema;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtectedActionProposal {
    pub proposal: Value,
    pub ignored_fields: Vec<Value>,
}

#[derive(Clone)]
struct SettledProperty {
    value: Value,
    source: Value,
}

type EntityProperties = HashMap<(String, String), HashMap<String, SettledProperty>>;

pub(crate) fn protect_action_effects(
    proposal: &Value,
    plan: &ActionEffectPlan,
    schemas: &HashMap<String, PayloadSchema>,
) -> Result<ProtectedActionProposal, String> {
    let mut proposal = proposal
        .as_object()
        .cloned()
        .ok_or("叙事状态提案必须是对象")?;
    let mut settled = EntityProperties::new();
    for change in &plan.changes {
        let entity_type = change
            .source
            .get("entityType")
            .and_then(Value::as_str)
            .filter(|kind| matches!(*kind, "ACTOR" | "ITEM"))
            .ok_or("本地效果缺少合法实体类型，不能保护提交")?;
        let key = change
            .source
            .get("propertyKey")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty())
            .ok_or("本地效果缺少属性来源，不能保护提交")?;
        settled
            .entry((entity_type.into(), change.entity_key.clone()))
            .or_default()
            .insert(
                key.into(),
                SettledProperty {
                    value: change.after.clone(),
                    source: change.source.clone(),
                },
            );
    }
    let plan_entities = plan
        .state_proposal
        .get("entities")
        .and_then(Value::as_array)
        .ok_or("本地效果缺少实体变更计划")?;
    let consumed = plan_entities
        .iter()
        .filter(|entity| {
            text(entity, "entityType").eq_ignore_ascii_case("ITEM")
                && text(entity, "status").eq_ignore_ascii_case("CONSUMED")
        })
        .map(|entity| text(entity, "entityKey").to_string())
        .collect::<HashSet<_>>();
    let affected_items = settled
        .keys()
        .filter(|(kind, _)| kind == "ITEM")
        .map(|(_, key)| key.clone())
        .chain(consumed.iter().cloned())
        .collect::<HashSet<_>>();
    let mut ignored = Vec::new();
    if let Some(entities) = proposal.get_mut("entities") {
        let entities = entities.as_array_mut().ok_or("叙事实体提案必须是数组")?;
        for (index, entity) in entities.iter_mut().enumerate() {
            let entity_type = text(entity, "entityType").to_uppercase();
            let entity_key = text(entity, "entityKey").to_string();
            let entity = entity.as_object_mut().ok_or("叙事实体提案必须是对象")?;
            let properties = settled.get(&(entity_type.clone(), entity_key.clone()));
            let base = format!("/entities/{index}");
            if entity_type == "ITEM" && consumed.contains(&entity_key) {
                let before = entity.get("status").cloned();
                if before.as_ref().and_then(Value::as_str) != Some("CONSUMED") {
                    audit(
                        &mut ignored,
                        &entity_type,
                        &entity_key,
                        &format!("{base}/status"),
                        "SETTLED_ITEM_STATUS",
                        before.as_ref(),
                        Some(&json!("CONSUMED")),
                        None,
                    );
                }
                // Missing status would otherwise default to ACTIVE in graph upsert.
                entity.insert("status".into(), json!("CONSUMED"));
            }
            if entity_type != "ACTOR" && properties.is_none() {
                continue;
            }
            let Some(payload) = entity.get_mut("payload") else {
                continue;
            };
            if !payload.is_object() {
                audit(
                    &mut ignored,
                    &entity_type,
                    &entity_key,
                    &format!("{base}/payload"),
                    "PROTECTED_CONTAINER_REPLACEMENT",
                    Some(payload),
                    None,
                    None,
                );
                // {} is a no-op under graph's JSON merge-patch semantics.
                *payload = json!({});
                continue;
            }
            let payload = payload.as_object_mut().expect("checked object");
            if entity_type == "ACTOR" {
                for marker in ["inventoryInitialized", "isPlayable"] {
                    if let Some(value) = payload.remove(marker) {
                        audit(
                            &mut ignored,
                            &entity_type,
                            &entity_key,
                            &format!("{base}/payload/{marker}"),
                            "LOCAL_ACTOR_MARKER",
                            Some(&value),
                            None,
                            None,
                        );
                    }
                }
            }
            let Some(properties) = properties else {
                continue;
            };
            let schema = schemas.get(&entity_type);
            strip_properties(
                payload,
                properties,
                schema,
                &mut ignored,
                &entity_type,
                &entity_key,
                &format!("{base}/payload"),
            );
            for field in ["attributes", "stats"] {
                protect_container(
                    payload,
                    field,
                    properties,
                    schema,
                    &mut ignored,
                    &entity_type,
                    &entity_key,
                    &format!("{base}/payload"),
                );
            }
            // Old worlds may still mirror root stats inside the character card.
            // Keep unrelated card fields; protect only the affected properties.
            if let Some(profile) = payload.get_mut("profile") {
                if let Some(profile) = profile.as_object_mut() {
                    for field in ["attributes", "stats"] {
                        protect_container(
                            profile,
                            field,
                            properties,
                            schema,
                            &mut ignored,
                            &entity_type,
                            &entity_key,
                            &format!("{base}/payload/profile"),
                        );
                    }
                } else {
                    let removed = payload.remove("profile").expect("present profile");
                    audit(
                        &mut ignored,
                        &entity_type,
                        &entity_key,
                        &format!("{base}/payload/profile"),
                        "PROTECTED_CONTAINER_REPLACEMENT",
                        Some(&removed),
                        None,
                        None,
                    );
                }
            }
        }
    }
    if let Some(relations) = proposal.get_mut("relations") {
        let relations = relations.as_array_mut().ok_or("叙事关系提案必须是数组")?;
        let mut kept = Vec::new();
        for (index, relation) in relations.iter().enumerate() {
            if !relation.is_object() {
                return Err("叙事关系提案必须是对象".into());
            }
            let protected_item = [
                ("fromEntityType", "fromEntityKey"),
                ("toEntityType", "toEntityKey"),
            ]
            .into_iter()
            .find_map(|(kind, key)| {
                let entity_type = text(relation, kind);
                let entity_key = text(relation, key);
                ((entity_type.is_empty() || entity_type.eq_ignore_ascii_case("ITEM"))
                    && affected_items.contains(entity_key))
                .then_some(entity_key)
            });
            if text(relation, "relationType").eq_ignore_ascii_case("ACTOR_OWNS_ITEM") {
                if let Some(item) = protected_item {
                    audit(
                        &mut ignored,
                        "ITEM",
                        item,
                        &format!("/relations/{index}"),
                        "SETTLED_ITEM_OWNERSHIP",
                        Some(relation),
                        None,
                        None,
                    );
                    continue;
                }
            }
            kept.push(relation.clone());
        }
        *relations = kept;
    }
    Ok(ProtectedActionProposal {
        proposal: Value::Object(proposal),
        ignored_fields: ignored,
    })
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn property<'a>(
    key: &str,
    properties: &'a HashMap<String, SettledProperty>,
    schema: Option<&PayloadSchema>,
) -> Option<&'a SettledProperty> {
    properties.get(key).or_else(|| {
        // A display-name alias must not turn a structural container into one
        // scalar property and discard its unrelated nested fields.
        if matches!(
            key,
            "attributes" | "stats" | "profile" | "inventoryInitialized" | "isPlayable"
        ) {
            return None;
        }
        let canonical = resolve_property_definition(schema?, key)?;
        properties.get(&canonical.key)
    })
}

fn strip_properties(
    object: &mut Map<String, Value>,
    properties: &HashMap<String, SettledProperty>,
    schema: Option<&PayloadSchema>,
    ignored: &mut Vec<Value>,
    entity_type: &str,
    entity_key: &str,
    path: &str,
) {
    let keys = object
        .keys()
        .filter(|key| property(key, properties, schema).is_some())
        .cloned()
        .collect::<Vec<_>>();
    for key in keys {
        let value = object.remove(&key).expect("selected key");
        let settled = property(&key, properties, schema).expect("settled key");
        audit(
            ignored,
            entity_type,
            entity_key,
            &format!("{path}/{}", pointer_key(&key)),
            "SETTLED_PROPERTY",
            Some(&value),
            Some(&settled.value),
            Some(&settled.source),
        );
    }
}

fn protect_container(
    object: &mut Map<String, Value>,
    field: &str,
    properties: &HashMap<String, SettledProperty>,
    schema: Option<&PayloadSchema>,
    ignored: &mut Vec<Value>,
    entity_type: &str,
    entity_key: &str,
    path: &str,
) {
    let Some(container) = object.get_mut(field) else {
        return;
    };
    if let Some(container) = container.as_object_mut() {
        strip_properties(
            container,
            properties,
            schema,
            ignored,
            entity_type,
            entity_key,
            &format!("{path}/{field}"),
        );
    } else {
        let value = object.remove(field).expect("present container");
        audit(
            ignored,
            entity_type,
            entity_key,
            &format!("{path}/{field}"),
            "PROTECTED_CONTAINER_REPLACEMENT",
            Some(&value),
            None,
            None,
        );
    }
}

fn pointer_key(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn audit(
    ignored: &mut Vec<Value>,
    entity_type: &str,
    entity_key: &str,
    path: &str,
    reason: &str,
    before: Option<&Value>,
    after: Option<&Value>,
    effect_source: Option<&Value>,
) {
    ignored.push(
        json!({"source":"LOCAL_ACTION_EFFECT_PROTECTION","entityType":entity_type,
        "entityKey":entity_key,"path":path,"reason":reason,"wasPresent":before.is_some(),
        "ignoredValue":before,"localValue":after,"effectSource":effect_source}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{
        action_effects::ActionEffectChange, world_properties::parse_property_schema,
    };

    fn schemas() -> HashMap<String, PayloadSchema> {
        HashMap::from([(
            "ACTOR".into(),
            parse_property_schema(&json!({"attributes":[
            {"key":"energy","name":"灵力","type":"number","min":0},
            {"key":"mood","name":"心境","type":"text"}]}))
            .unwrap(),
        )])
    }
    fn plan() -> ActionEffectPlan {
        ActionEffectPlan {
            state_proposal: json!({"entities":[
                {"entityType":"ACTOR","entityKey":"player","status":"FREE","payload":{"attributes":{"energy":5,"mood":"平静"}}},
                {"entityType":"ITEM","entityKey":"tea","status":"CONSUMED","payload":{"quantity":0}}
            ]}),
            changes: vec![
                ActionEffectChange {
                    kind: "RESOURCE_CONSUMED".into(),
                    entity_key: "player".into(),
                    label: "灵力10→5".into(),
                    before: json!(10),
                    after: json!(5),
                    source: json!({"source":"LOCAL_ACTION_EFFECT","entityType":"ACTOR","propertyKey":"energy","templateId":"drink","effectIndex":0}),
                },
                ActionEffectChange {
                    kind: "ITEM_CONSUMED".into(),
                    entity_key: "tea".into(),
                    label: "茶1→0".into(),
                    before: json!(1),
                    after: json!(0),
                    source: json!({"source":"LOCAL_ACTION_EFFECT","entityType":"ITEM","propertyKey":"quantity","templateId":"drink","effectIndex":1}),
                },
            ],
            prompt_facts: json!([]),
        }
    }

    #[test]
    fn repeated_predictions_cannot_double_charge_or_undo_a_cost_and_keep_other_properties() {
        for predicted in [json!(0), json!(5), json!(10), Value::Null] {
            let input = json!({"entities":[{"entityType":"actor","entityKey":" player ","name":"旅人","status":"FREE",
                "payload":{"attributes":{"energy":predicted,"mood":"警觉"},"energy":0,"灵力":999,
                    "stats":{"灵力":0,"mood":"平静"},"profile":{"personality":"谨慎","stats":{"energy":20,"mood":"平静"}}}}]});
            let protected = protect_action_effects(&input, &plan(), &schemas()).unwrap();
            let payload = &protected.proposal["entities"][0]["payload"];
            assert_eq!(payload["attributes"], json!({"mood":"警觉"}));
            assert_eq!(payload["stats"], json!({"mood":"平静"}));
            assert_eq!(
                payload["profile"],
                json!({"personality":"谨慎","stats":{"mood":"平静"}})
            );
            assert!(payload.get("energy").is_none());
            assert!(payload.get("灵力").is_none());
            assert_eq!(protected.ignored_fields.len(), 5);
            assert_eq!(protected.ignored_fields[0]["localValue"], 5);
            // The post-effect value is already 5; a merge-patch has no resource field left to apply.
            assert_eq!(
                input["entities"][0]["payload"]["attributes"]["energy"],
                predicted
            );
        }
    }

    #[test]
    fn null_or_non_object_containers_cannot_delete_settled_properties() {
        for replacement in [Value::Null, json!([]), json!("replace")] {
            let protected=protect_action_effects(&json!({"entities":[
                {"entityType":"ACTOR","entityKey":"player","payload":replacement},
                {"entityType":"ACTOR","entityKey":"player","payload":{"attributes":replacement,"stats":replacement,"profile":replacement,"unrelated":true}}
            ]}),&plan(),&schemas()).unwrap();
            assert_eq!(protected.proposal["entities"][0]["payload"], json!({}));
            assert_eq!(
                protected.proposal["entities"][1]["payload"],
                json!({"unrelated":true})
            );
        }
        let empty = json!({"entities":[{"entityType":"ACTOR","entityKey":"player","payload":{"attributes":{}}}]});
        assert_eq!(
            protect_action_effects(&empty, &plan(), &schemas())
                .unwrap()
                .proposal,
            empty
        );
    }

    #[test]
    fn consumed_status_quantity_and_ownership_cannot_be_restored_by_model_proposals() {
        let input = json!({"entities":[
            {"entityType":"ITEM","entityKey":"tea","payload":{"quantity":8,"description":"空茶包","attributes":{"quality":"普通"}}},
            {"entityType":"ITEM","entityKey":"tea","status":"AVAILABLE","payload":{"quantity":null}},
            {"entityType":"ITEM","entityKey":"other","status":"AVAILABLE","payload":{"quantity":2}}
        ],"relations":[
            {"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"player","toEntityType":"ITEM","toEntityKey":"tea","status":"INACTIVE"},
            {"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"npc","toEntityType":"ITEM","toEntityKey":"tea","status":"ACTIVE"},
            {"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"player","toEntityType":"ITEM","toEntityKey":"other","status":"ACTIVE"}
        ]});
        let result = protect_action_effects(&input, &plan(), &schemas()).unwrap();
        assert_eq!(result.proposal["entities"][0]["status"], "CONSUMED");
        assert_eq!(
            result.proposal["entities"][0]["payload"],
            json!({"description":"空茶包","attributes":{"quality":"普通"}})
        );
        assert_eq!(result.proposal["entities"][1]["status"], "CONSUMED");
        assert_eq!(result.proposal["entities"][1]["payload"], json!({}));
        assert_eq!(result.proposal["entities"][2], input["entities"][2]);
        assert_eq!(result.proposal["relations"], json!([input["relations"][2]]));
    }

    #[test]
    fn all_actor_local_markers_are_protected_even_without_action_effects() {
        let input = json!({"entities":[
            {"entityType":"ACTOR","entityKey":"player","payload":{"isPlayable":false,"inventoryInitialized":null,"attributes":{"energy":12}}},
            {"entityType":"ACTOR","entityKey":"npc","payload":{"isPlayable":true,"inventoryInitialized":false,"description":"门边"}}
        ]});
        let protected =
            protect_action_effects(&input, &ActionEffectPlan::default(), &schemas()).unwrap();
        assert_eq!(
            protected.proposal["entities"][0]["payload"],
            json!({"attributes":{"energy":12}})
        );
        assert_eq!(
            protected.proposal["entities"][1]["payload"],
            json!({"description":"门边"})
        );
        assert_eq!(protected.ignored_fields.len(), 4);
        assert!(protected
            .ignored_fields
            .iter()
            .all(|field| field["reason"] == "LOCAL_ACTOR_MARKER"));
    }

    #[test]
    fn invalid_shapes_fail_closed_and_reapplying_the_filter_is_idempotent() {
        for input in [
            Value::Null,
            json!([]),
            json!({"entities":null}),
            json!({"entities":[null]}),
            json!({"relations":{}}),
        ] {
            assert!(protect_action_effects(&input, &plan(), &schemas()).is_err());
        }
        let input = json!({"entities":[{"entityType":"ITEM","entityKey":"tea","status":"AVAILABLE","payload":{"quantity":1}}]});
        let first = protect_action_effects(&input, &plan(), &schemas()).unwrap();
        let second = protect_action_effects(&first.proposal, &plan(), &schemas()).unwrap();
        assert_eq!(second.proposal, first.proposal);
        assert!(second.ignored_fields.is_empty());
    }
}
