//! Public narrator projections. Stored audit receipts and seed values stay intact;
//! they are not repeated as current world facts in the writer's context.
use serde_json::{json, Map, Value};

use crate::{
    models::InteractiveEntitySummaryDto,
    services::{
        story_progression::sanitize_story_payload, world_knowledge::strip_authored_knowledge,
    },
};

pub(super) const FACT_AUTHORITY: &str = "\n## 叙述与世界事实的边界\n\
    currentPlayerAttributes、sceneGraph 中当前持有物品的 attributes、allowedActions 的可用性与行动条件是本轮机械状态依据。\
    NPC_SAID 只证明指定人物在 sourceNodeId 说过这段话，不证明话中内容为真，也不增加世界规则。\
    旧旁白、人物建议、任务证据中的台词都不能自行变成新的工具要求、尺寸不合、资源消耗或禁行条件。\
    只有明确写入世界设定或当前行动条件的限制才可阻止行动；缺少明确条件时，不得把猜测叙述成强制障碍。\
    ACTION_COMPLETED 只确认该动作执行过，具体调查发现以 confirmedFindings 为准。";

pub(super) fn stable_identity_profile(profile: &Value) -> Map<String, Value> {
    let mut stable = strip_authored_knowledge(profile)
        .as_object()
        .cloned()
        .unwrap_or_default();
    // These are creation seeds or mutable state, supplied separately from the
    // branch graph. Keeping them in rawProfile makes old values look current.
    for key in [
        "stats",
        "initialStats",
        "initialStatus",
        "initialResources",
        "initialInventory",
        "resources",
        "attributes",
        "inventory",
        "npcState",
        "npcRelationship",
    ] {
        stable.remove(key);
    }
    stable
}

pub(super) fn task_reference(entity: &InteractiveEntitySummaryDto) -> Value {
    json!({"entityKey":entity.entity_key,"entityType":"TASK","name":entity.name,
        "status":entity.status,"contextRef":"currentTaskState"})
}

pub(super) fn task_context(entity: &InteractiveEntitySummaryDto) -> Value {
    let mut payload = strip_authored_knowledge(&sanitize_story_payload(&entity.payload));
    if let Some(progression) = payload
        .get_mut("progression")
        .and_then(Value::as_object_mut)
    {
        let objectives = progression
            .get("objectives")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let completed = progression
            .get("completedObjectiveIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut evidence = Map::new();
        if let Some(records) = progression
            .get("objectiveEvidence")
            .and_then(Value::as_object)
        {
            for (id, record) in records {
                let Some(objective) = objectives
                    .iter()
                    .find(|o| o["id"].as_str() == Some(id.as_str()))
                else {
                    continue;
                };
                if !completed.iter().any(|v| v.as_str() == Some(id.as_str()))
                    || record["objectiveId"] != *id
                    || record["kind"] != objective["kind"]
                    || record["targetKey"] != objective["targetKey"]
                    || !record["sourceNodeId"].as_i64().is_some_and(|v| v > 0)
                {
                    continue;
                }
                let source = &record["evidence"];
                let public = match (record["kind"].as_str(), source["source"].as_str()) {
                    (Some("TALK"), Some("NPC_REPLY"))
                        if source["claimScope"] == "NPC_SAID"
                            && source["text"]
                                .as_str()
                                .is_some_and(|s| !s.trim().is_empty()) =>
                    {
                        json!({"source":"NPC_REPLY","claimScope":"NPC_SAID","text":source["text"]})
                    }
                    (Some("INSPECT"), Some("ACTION"))
                        if source["actionId"].as_str().is_some_and(|s| !s.is_empty()) =>
                    {
                        json!({"source":"ACTION","claimScope":"ACTION_COMPLETED","actionId":source["actionId"]})
                    }
                    (Some("TRAVEL"), Some("ARRIVAL"))
                        if source["locationKey"] == record["targetKey"] =>
                    {
                        json!({"source":"ARRIVAL","locationKey":source["locationKey"]})
                    }
                    _ => continue,
                };
                evidence.insert(id.clone(), json!({"objectiveId":id,"kind":record["kind"],
                    "targetKey":record["targetKey"],"sourceNodeId":record["sourceNodeId"],"evidence":public}));
            }
        }
        // The semantic receipt remains in the DB for audit. Its prompt and
        // matching anchors are private completion rules, not new narrator facts.
        progression.insert("objectiveEvidence".into(), Value::Object(evidence));
    }
    json!({"entityKey":entity.entity_key,"entityType":"TASK","name":entity.name,
        "status":entity.status,"summary":entity.summary,"payload":payload})
}

pub(super) fn append_value_once(system: &str, user: &mut String, name: &str, value: &Value) {
    if value.is_null() {
        return;
    }
    let compact = value.to_string();
    let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| compact.clone());
    if ![system, user.as_str()]
        .iter()
        .any(|prompt| prompt.contains(&compact) || prompt.contains(&pretty))
    {
        user.push_str(&format!("\n{name} = {compact}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id: 1,
            worldbook_id: 1,
            branch_id: 2,
            entity_type: "TASK".into(),
            entity_key: "repair".into(),
            name: "维修".into(),
            status: "ACTIVE".into(),
            summary: None,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
            payload: json!({"customWorldAttribute":"保留世界差异","progression":{"version":1,
                "objectives":[{"id":"ask","kind":"TALK","targetKey":"npc-1","requiredReplyText":"PRIVATE_ANCHOR"},
                    {"id":"look","kind":"INSPECT","targetKey":"workshop","authoredFinding":{"content":"UNSEEN"}}],
                "completedObjectiveIds":["ask"],"objectiveEvidence":{"ask":{"objectiveId":"ask","kind":"TALK",
                    "targetKey":"npc-1","sourceNodeId":108,"evidence":{"source":"NPC_REPLY","claimScope":"NPC_SAID",
                    "text":"工具可能不合尺寸","anchorMatch":{"request":{"npcReply":"工具可能不合尺寸","requiredInformation":"PRIVATE_FACT"}}}}}}}),
        }
    }

    #[test]
    fn task_claim_has_one_quote_no_private_receipt_and_preserves_storage() {
        let task = task();
        let original = task.payload.clone();
        let projected = task_context(&task);
        let text = projected.to_string();
        assert_eq!(text.matches("工具可能不合尺寸").count(), 1);
        for private in ["PRIVATE_ANCHOR", "PRIVATE_FACT", "UNSEEN", "anchorMatch"] {
            assert!(!text.contains(private));
        }
        assert_eq!(projected["payload"]["customWorldAttribute"], "保留世界差异");
        assert_eq!(
            projected["payload"]["progression"]["objectiveEvidence"]["ask"]["evidence"]
                ["claimScope"],
            "NPC_SAID"
        );
        assert_eq!(task.payload, original);
    }

    #[test]
    fn incomplete_mismatched_or_unsourced_evidence_is_not_narrator_knowledge() {
        for (field, value) in [
            ("sourceNodeId", json!(null)),
            ("targetKey", json!("another-npc")),
            ("kind", json!("INSPECT")),
        ] {
            let mut task = task();
            task.payload["progression"]["objectiveEvidence"]["ask"][field] = value;
            assert_eq!(
                task_context(&task)["payload"]["progression"]["objectiveEvidence"],
                json!({})
            );
        }
        let mut task = task();
        task.payload["progression"]["completedObjectiveIds"] = json!([]);
        assert_eq!(
            task_context(&task)["payload"]["progression"]["objectiveEvidence"],
            json!({})
        );
    }

    #[test]
    fn stable_identity_keeps_nonhuman_and_custom_traits_without_seed_state() {
        let identity = stable_identity_profile(
            &json!({"species":"机械狐","desiredForm":"人类","voice":"缓慢",
            "initialResources":{"battery":62},"stats":{"battery":62},"initialStatus":{"hurt":true},"attributes":{"battery":62}}),
        );
        assert_eq!(
            identity,
            json!({"species":"机械狐","desiredForm":"人类","voice":"缓慢"})
                .as_object()
                .unwrap()
                .clone()
        );
    }

    #[test]
    fn marker_words_do_not_replace_data_and_rendered_data_is_not_duplicated() {
        let value = json!({"species":"机械狐","name":"狐一"});
        let mut user = "请遵守 playableActorIdentity".to_string();
        append_value_once("", &mut user, "playableActorIdentity", &value);
        append_value_once("", &mut user, "playableActorIdentity", &value);
        assert_eq!(user.matches("机械狐").count(), 1);
        let mut user = String::new();
        append_value_once(
            &serde_json::to_string_pretty(&value).unwrap(),
            &mut user,
            "identity",
            &value,
        );
        assert!(user.is_empty());
    }

    #[test]
    fn actor_projection_preserves_biography_and_form_without_copying_profile_into_self_concept() {
        let actor = super::super::ActorContext {
            id: 1,
            name: "陆迟".into(),
            role: Some("机械狐".into()),
            biography: Some("想成为人类的机械狐，仍保留尾巴。".into()),
            profile: json!({"species":"机械狐","desiredForm":"人类","stats":{"battery":62},
                "initialResources":{"battery":62},"voice":"缓慢"}),
        };
        let identity = super::super::build_playable_actor_identity(&actor);
        assert_eq!(identity["desiredForm"], "人类");
        assert_eq!(identity["additionalIdentity"]["voice"], "缓慢");
        assert_eq!(identity["biography"], actor.biography.unwrap());
        assert!(identity.get("selfConcept").is_none());
        assert!(identity.get("rawProfile").is_none());
        assert!(!identity.to_string().contains("battery"));
    }
}
