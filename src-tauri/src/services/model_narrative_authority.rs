//! Ordinary prose is not authority to mutate the canonical world graph.
//! Apply this only to the model response, before protection or persistence;
//! locally prepared action, story, NPC and continuation plans remain separate.
use serde_json::Value;

const INVALID_FORMAT: &str =
    "叙事模型返回的状态格式不符合本地协议，本轮未保存；无需修改你的世界或模型配置";
const UNAUTHORIZED_CHANGE: &str =
    "叙事模型尝试改写未获本地授权的人物、物品或世界状态，本轮未保存；无需修改你的世界或模型配置";

pub(crate) fn validate_model_narrative_proposal(proposal: Option<&Value>) -> Result<(), String> {
    let Some(proposal) = proposal else {
        return Ok(());
    };
    let object = proposal.as_object().ok_or(INVALID_FORMAT)?;
    for (field, value) in object {
        match field.as_str() {
            "entities" | "relations" | "transitions" => {
                let items = value.as_array().ok_or(INVALID_FORMAT)?;
                if !items.is_empty() {
                    return Err(UNAUTHORIZED_CHANGE.into());
                }
            }
            "flags" => {
                let flags = value.as_object().ok_or(INVALID_FORMAT)?;
                if !flags.is_empty() {
                    return Err(UNAUTHORIZED_CHANGE.into());
                }
            }
            _ => return Err(INVALID_FORMAT.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_absent_or_empty_model_work_without_granting_state_authority() {
        assert!(validate_model_narrative_proposal(None).is_ok());
        for proposal in [
            json!({}),
            json!({"entities":[]}),
            json!({"relations":[]}),
            json!({"entities":[],"relations":[]}),
            json!({"entities":[],"relations":[],"transitions":[],"flags":{}}),
        ] {
            assert!(validate_model_narrative_proposal(Some(&proposal)).is_ok());
        }
    }

    #[test]
    fn rejects_bad_containers_and_unknown_fields_even_when_they_look_empty() {
        for proposal in [
            Value::Null,
            json!([]),
            json!("{}"),
            json!({"entities":null}),
            json!({"entities":{}}),
            json!({"relations":false}),
            json!({"transitions":{}}),
            json!({"flags":[]}),
            json!({"flags":null}),
            json!({"resourceDelta":[]}),
            json!({"unexpected":{}}),
        ] {
            assert_eq!(
                validate_model_narrative_proposal(Some(&proposal)).unwrap_err(),
                INVALID_FORMAT,
                "{proposal}"
            );
        }
    }

    #[test]
    fn rejects_all_nonempty_graph_work_including_descriptions_and_mirrors() {
        for proposal in [
            json!({"entities":[{}]}),
            json!({"entities":[{"entityType":"ACTOR","entityKey":"player","name":"玩家","status":"ACTIVE","payload":{"attributes":{"oxygen":70}}}]}),
            json!({"entities":[{"entityType":"ITEM","entityKey":"tool","name":"工具","status":"AVAILABLE","payload":{"quantity":2}}]}),
            json!({"entities":[{"entityType":"LOCATION","entityKey":"room","name":"房间","summary":"模型新描述","payload":{"description":"模型新描述"}}]}),
            json!({"entities":[{"entityType":"WORLD","entityKey":"world","name":"世界","payload":null}]}),
            json!({"entities":[{"entityType":"TASK","entityKey":"task","name":"任务","status":"COMPLETED"}]}),
            json!({"relations":[{"relationType":"ACTOR_OWNS_ITEM","fromEntityKey":"player","toEntityKey":"tool"}]}),
            json!({"relations":[{"relationType":"LOCATION_CONNECTS","status":"ACTIVE"}]}),
            json!({"transitions":[{}]}),
            json!({"flags":{"inspected":true}}),
        ] {
            assert_eq!(
                validate_model_narrative_proposal(Some(&proposal)).unwrap_err(),
                UNAUTHORIZED_CHANGE,
                "{proposal}"
            );
        }
    }

    #[test]
    fn empty_or_absent_model_patch_allows_real_local_cost_and_inspection_progress() {
        use crate::commands::state_machine::{
            graph::{
                apply_state_change_proposal, load_entities, load_relations,
                sync_narrative_state_entities,
            },
            schema::{default_entity_types_with_payload, default_transition_rules},
        };
        use crate::services::{
            action_effects::prepare_action_effects,
            state_machine::{resolve_dynamic_actions, RuntimeActionResolverContext},
            story_progression::{
                finalize_story_progression_source, prepare_story_progression, StoryTurnEvidence,
            },
            world_properties::parse_property_schema,
        };
        use std::collections::HashMap;

        // This tests the actual pure planners and graph persistence, not a mock
        // generation pipeline. The new guard is never applied to trusted plans.
        for model_patch in [None, Some(json!({"entities":[],"relations":[]}))] {
            let mut db = crate::db::open_ephemeral_database().unwrap();
            let actor_schema = json!({"attributes":[
                {"key":"oxygen","name":"氧气","type":"number","min":0,"max":100}
            ]});
            let types =
                default_entity_types_with_payload(&json!({"payloadSchema":{"ACTOR":actor_schema}}))
                    .unwrap();
            db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(1,?1,'[]','{}')",
                [serde_json::to_string(&types).unwrap()]).unwrap();
            sync_narrative_state_entities(
                &db,
                1,
                1,
                1,
                7,
                "学徒",
                "值班台",
                "核对记录",
                "开场",
                "值班中",
            )
            .unwrap();
            db.execute("UPDATE SimulationEntity SET payload=json_patch(payload,'{\"attributes\":{\"oxygen\":70}}') WHERE entityKey='actor-7'", []).unwrap();
            let task_key: String = db
                .query_row(
                    "SELECT entityKey FROM SimulationEntity WHERE entityType='TASK'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let location_key: String = db
                .query_row(
                    "SELECT entityKey FROM SimulationEntity WHERE entityType='LOCATION' AND name='值班台'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let progression = json!({"progression":{"version":1,"objectives":[
                {"id":"inspect","kind":"INSPECT","targetKey":location_key,"description":"调查值班台"}
            ],"completedObjectiveIds":[],"objectiveEvidence":{}}});
            db.execute(
                "UPDATE SimulationEntity SET payload=?1 WHERE entityType='TASK'",
                [progression.to_string()],
            )
            .unwrap();
            let mut rules = default_transition_rules();
            rules
                .action_templates
                .iter_mut()
                .find(|template| template.intent == "inspect_location")
                .unwrap()
                .effects = serde_json::from_value(
                json!([{"type":"CONSUME_RESOURCE","resource":"oxygen","amount":5}]),
            )
            .unwrap();
            let context = RuntimeActionResolverContext {
                property_schemas: HashMap::from([(
                    "ACTOR".into(),
                    parse_property_schema(&actor_schema).unwrap(),
                )]),
                entities: load_entities(&db, 1, 1).unwrap(),
                relations: load_relations(&db, 1, 1).unwrap(),
                player_entity_key: "actor-7".into(),
                current_scene: "值班台".into(),
                current_task: "核对记录".into(),
                known_regions: vec![],
                transition_rules: rules,
            };
            let action = resolve_dynamic_actions(&context)
                .into_iter()
                .find(|action| {
                    action.intent == "inspect_location"
                        && action.target_location_key.as_deref() == Some(location_key.as_str())
                        && action.availability.available
                })
                .unwrap();
            validate_model_narrative_proposal(model_patch.as_ref()).unwrap();
            let effects = prepare_action_effects(&context, Some(&action)).unwrap();
            let mut progress = prepare_story_progression(
                &context,
                &StoryTurnEvidence {
                    selected_action: Some(&action),
                    npc_reply: None,
                    npc_clue_decision: None,
                    narrative_prose: "你核对了眼前的记录。",
                    destination_location_key: None,
                },
            )
            .unwrap();
            assert_eq!(effects.changes.len(), 1);
            assert!(progress
                .changes
                .iter()
                .any(|change| change.kind == "OBJECTIVE_COMPLETED"));
            let tx = db.transaction().unwrap();
            tx.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode,status) VALUES(1,1,'CHOICE','CHOICE','COMPLETED')", []).unwrap();
            let node_id = tx.last_insert_rowid();
            finalize_story_progression_source(&mut progress, node_id).unwrap();
            for plan in [&effects.state_proposal, &progress.state_proposal] {
                let applied =
                    apply_state_change_proposal(&tx, 1, 1, node_id, Some(1), plan).unwrap();
                assert!(applied.rejected.is_empty(), "{:?}", applied.rejected);
            }
            tx.commit().unwrap();
            let entities = load_entities(&db, 1, 1).unwrap();
            let player = entities
                .iter()
                .find(|entity| entity.entity_key == "actor-7")
                .unwrap();
            assert_eq!(player.payload["attributes"]["oxygen"], 65);
            let task = entities
                .iter()
                .find(|entity| entity.entity_key == task_key)
                .unwrap();
            assert_eq!(task.status, "COMPLETED");
            assert_eq!(
                task.payload["progression"]["completedObjectiveIds"],
                json!(["inspect"])
            );
            let evidence = &task.payload["progression"]["objectiveEvidence"]["inspect"];
            assert_eq!(evidence["sourceNodeId"], node_id);
            assert_eq!(evidence["targetKey"], location_key);
            assert_eq!(evidence["evidence"]["source"], "ACTION");
            assert_eq!(evidence["evidence"]["actionId"], action.id);
        }
    }
}
