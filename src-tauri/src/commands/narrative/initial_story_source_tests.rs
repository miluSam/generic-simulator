use super::*;
use crate::commands::state_machine::{graph, schema};
use crate::services::{
    action_effects::ActionEffectPlan,
    state_machine::resolve_dynamic_actions,
    story_answers::{frozen_prior_findings, prepare_initial_answer_payload},
    story_progression::{
        completed_story_resolution, confirmed_story_findings, finalize_story_progression_source,
        prepare_story_progression, sanitize_story_payload, StoryTurnEvidence,
    },
    world_seed::{prepare_world_seed, validate_seed_runtime_actions},
};

fn draft() -> Value {
    let a = json!({"id":"record-a","title":"编号栏","content":"编号栏写着：A-17。"});
    let b = json!({"id":"record-b","title":"名称栏","content":"名称栏写着：青册。"});
    let av = json!({"key":"number","label":"登记编号","value":"A-17","findingId":"record-a","quote":"编号栏写着：A-17。"});
    let bv = json!({"key":"name","label":"登记名称","value":"青册","findingId":"record-b","quote":"名称栏写着：青册。"});
    json!({
        "world":{"answerPlan":{"version":1,"questions":[{"id":"record","question":"记录的编号与名称是什么？",
            "values":[{"key":"number","label":"登记编号","value":"A-17"},{"key":"name","label":"登记名称","value":"青册"}],
            "materials":[{"id":a["id"],"title":a["title"],"content":a["content"],"locationName":"阅览室"},
                {"id":b["id"],"title":b["title"],"content":b["content"],"locationName":"阅览室"}]}]}},
        "locations":[{"name":"阅览室","description":"桌上放有两份记录。","connections":[]}],
        "playableActor":{"name":"读者"},"supportingActors":[],
        "initialState":{"location":"阅览室","task":"核对编号"},
        "initialQuest":{"name":"核对编号","description":"查看编号栏。",
            "chapter":{"question":"记录的编号与名称是什么？","resolution":"材料记有编号，名称仍未知。","nextHook":"查看另一份材料。",
                "answer":{"version":1,"questionId":"record","status":"PARTIAL","values":[av.clone()],"remainingUnknowns":["名称尚未取得。"]}},
            "objectives":[{"id":" inspect-a ","kind":"INSPECT","targetName":"阅览室","description":"查看编号栏。","authoredFinding":a}],
            "nextQuest":{"name":"核对名称","description":"查看名称栏并汇总已取得的记录。",
                "chapter":{"question":"记录的编号与名称是什么？","resolution":"两份材料分别记有编号与名称。","nextHook":"记录是否真实仍需另行核对。",
                    "answer":{"version":1,"questionId":"record","status":"ANSWERED","values":[av,bv],"remainingUnknowns":[]}},
                "objectives":[{"id":"inspect-b","kind":"INSPECT","targetName":"阅览室","description":"查看名称栏。","authoredFinding":b}]}}
    })
}

fn context(db: &Connection, branch: i64, task: &str) -> RuntimeActionResolverContext {
    RuntimeActionResolverContext {
        entities: graph::load_entities(db, 1, branch).unwrap(),
        relations: graph::load_relations(db, 1, branch).unwrap(),
        player_entity_key: "actor-1".into(),
        current_scene: "阅览室".into(),
        current_task: task.into(),
        known_regions: vec!["阅览室".into()],
        transition_rules: schema::default_transition_rules(),
        property_schemas: std::collections::HashMap::new(),
    }
}

fn initialized(value: &Value) -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    let seed = prepare_world_seed(value, "阅览室", true).unwrap();
    db.execute(
        "INSERT INTO Actor(id,worldbookId,isPlayable,name,profile) VALUES(1,1,1,'读者','{}')",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(7,1,1,'记录世界','TEMPLATE_JSON',?1)", [value.to_string()]).unwrap();
    graph::sync_world_state_entities(
        &db,
        1,
        7,
        1,
        1,
        "记录世界",
        "",
        "读者",
        "查阅者",
        "",
        "阅览室",
        "核对编号",
        &seed,
    )
    .unwrap();
    let runtime = context(&db, 1, "核对编号");
    let before = serde_json::to_value(&runtime.entities).unwrap();
    validate_seed_runtime_actions(&seed, &runtime).unwrap();
    assert_eq!(serde_json::to_value(&runtime.entities).unwrap(), before);
    db
}

fn task<'a>(
    runtime: &'a RuntimeActionResolverContext,
    name: &str,
) -> &'a crate::models::InteractiveEntitySummaryDto {
    runtime
        .entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.name == name)
        .unwrap()
}

fn inspect(runtime: &RuntimeActionResolverContext) -> RuntimeResolvedAction {
    resolve_dynamic_actions(runtime)
        .into_iter()
        .find(|action| action.availability.available && action.intent == "inspect_location")
        .unwrap()
}

fn turn<'a>(action: Option<&'a RuntimeResolvedAction>) -> StoryTurnEvidence<'a> {
    StoryTurnEvidence {
        selected_action: action,
        npc_reply: None,
        npc_clue_decision: None,
        narrative_prose: "你查看了指定记录。",
        destination_location_key: None,
    }
}

fn execute(db: &Connection, runtime: &RuntimeActionResolverContext) -> (i64, String) {
    let action = inspect(runtime);
    let source = load_initial_story_author(db, runtime, Some(&action), Some(7))
        .unwrap()
        .unwrap();
    let local = super::super::authored_turn::prepare_authored_turn(
        runtime,
        Some(&action),
        "",
        Some(&source),
        &ActionEffectPlan::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        local.data["authoredResult"]["authorSource"]["worldbookVersionId"],
        7
    );
    assert!(local.data["authoredResult"].get("authorNodeId").is_none());
    let mut outcome = prepare_story_progression(runtime, &turn(Some(&action))).unwrap();
    let (prose, _) = super::super::authored_turn::complete_authored_turn(&local, &outcome).unwrap();
    let branch = runtime.entities[0].branch_id;
    db.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode,status) VALUES(1,?1,'TURN','CHOICE','COMPLETED')", [branch]).unwrap();
    let node = db.last_insert_rowid();
    db.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose) VALUES(?1,?2)",
        params![node, prose],
    )
    .unwrap();
    finalize_story_progression_source(&mut outcome, node).unwrap();
    source.validate_baseline(db).unwrap();
    let applied =
        graph::apply_state_change_proposal(db, 1, branch, node, None, &outcome.state_proposal)
            .unwrap();
    assert!(applied.rejected.is_empty(), "{:?}", applied.rejected);
    (node, prose)
}

#[test]
fn initial_cumulative_answers_are_not_earned_at_creation_and_keep_real_sources_across_branches() {
    let value = draft();
    let db = initialized(&value);
    let initial = context(&db, 1, "核对编号");
    for entity in initial
        .entities
        .iter()
        .filter(|entity| entity.entity_type == "TASK")
    {
        assert!(confirmed_story_findings(&entity.payload).is_empty());
        assert!(completed_story_resolution(&entity.payload).is_none());
        assert!(entity.payload["progression"]
            .get("answerPriorEvidence")
            .is_none());
        let baseline: String = db.query_row("SELECT payload FROM SimulationEntityState WHERE entityId=?1 AND stateKind='TASK_BASELINE'", [entity.id], |row| row.get(0)).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&baseline).unwrap(),
            entity.payload
        );
        let public = sanitize_story_payload(&entity.payload).to_string();
        assert!(!public.contains("A-17") && !public.contains("青册"));
    }
    let (a_node, a_prose) = execute(&db, &initial);
    assert!(a_prose.contains("A-17") && a_prose.contains("名称尚未取得"));
    let after_a = context(&db, 1, "核对名称");
    let a_resolution = completed_story_resolution(&task(&after_a, "核对编号").payload).unwrap();
    assert_eq!(a_resolution["answer"]["status"], "PARTIAL");
    assert!(task(&after_a, "核对名称").payload["progression"]
        .get("answerPriorEvidence")
        .is_none());
    assert!(prepare_story_progression(&after_a, &turn(None))
        .unwrap()
        .changes
        .is_empty());

    // The persisted branch clone retains actual prior observations, not a live
    // lookup into the original branch. Complete B in that inherited branch.
    graph::clone_state_graph_to_branch(&db, 1, 1, 2).unwrap();
    let restored = context(&db, 2, "核对名称");
    let (b_node, b_prose) = execute(&db, &restored);
    assert!(b_node > a_node && b_prose.contains("A-17") && b_prose.contains("青册"));
    let completed = context(&db, 2, "核对名称");
    let payload = &task(&completed, "核对名称").payload;
    let resolution = completed_story_resolution(payload).unwrap();
    assert_eq!(resolution["answer"]["status"], "ANSWERED");
    assert_eq!(
        resolution["answer"]["values"][0]["evidence"]["sourceNodeId"],
        a_node
    );
    assert_eq!(
        resolution["answer"]["values"][1]["evidence"]["sourceNodeId"],
        b_node
    );
    assert_eq!(
        confirmed_story_findings(payload).len(),
        1,
        "old A is not earned a second time"
    );
    let proof = &payload["progression"]["answerPriorEvidence"];
    assert_eq!(proof["worldbookVersionId"], 7);
    assert!(proof.get("authorNodeId").is_none() && payload.get("sourceNodeId").is_none());
    assert_eq!(
        frozen_prior_findings(payload).unwrap()[0]["sourceNodeId"],
        a_node
    );
    let safe = sanitize_story_payload(payload);
    assert_eq!(
        safe["progression"]["chapterResolution"]["answer"],
        resolution["answer"]
    );
    assert!(safe["progression"].get("answerPriorEvidence").is_none());

    // JSON persistence and another branch clone keep the immutable observation
    // scope. Existing proof is validated, not restamped to the new branch.
    let roundtrip: Value = serde_json::from_str(&payload.to_string()).unwrap();
    assert_eq!(
        completed_story_resolution(&roundtrip),
        Some(resolution.clone())
    );
    graph::clone_state_graph_to_branch(&db, 1, 2, 3).unwrap();
    let clone = context(&db, 3, "核对名称");
    let inherited = task(&clone, "核对名称");
    assert_eq!(
        prepare_initial_answer_payload(&clone, inherited).unwrap(),
        inherited.payload
    );
    assert_eq!(
        completed_story_resolution(&inherited.payload),
        Some(resolution)
    );
    assert_eq!(
        task(&context(&db, 1, "核对名称"), "核对名称").status,
        "ACTIVE"
    );
}

#[test]
fn initial_answer_seed_rejects_future_npc_and_duplicate_material_dependencies() {
    prepare_world_seed(&draft(), "阅览室", true).unwrap();
    let mut future = draft();
    future["initialQuest"]["chapter"]["answer"] =
        future["initialQuest"]["nextQuest"]["chapter"]["answer"].clone();
    assert!(prepare_world_seed(&future, "阅览室", true).is_err());
    let mut npc = draft();
    npc["supportingActors"] =
        json!([{"name":"馆员","initialLocation":"阅览室","knownFacts":["A-17"]}]);
    npc["initialQuest"]["objectives"][0]["kind"] = json!("TALK");
    npc["initialQuest"]["objectives"][0]["targetName"] = json!("馆员");
    assert!(prepare_world_seed(&npc, "阅览室", true).is_err());
    let mut duplicate = draft();
    duplicate["initialQuest"]["nextQuest"]["objectives"][0]["authoredFinding"] =
        duplicate["initialQuest"]["objectives"][0]["authoredFinding"].clone();
    assert!(prepare_world_seed(&duplicate, "阅览室", true).is_err());
}

#[test]
fn initial_answer_requires_actual_completed_predecessor_but_unrelated_turns_remain_available() {
    let db = initialized(&draft());
    let mut before = context(&db, 1, "核对名称");
    // Even a malformed activation cannot turn the preceding author's future
    // definition into an earned observation.
    before
        .entities
        .iter_mut()
        .find(|entity| entity.name == "核对名称")
        .unwrap()
        .status = "ACTIVE".into();
    assert!(prepare_story_progression(&before, &turn(None))
        .unwrap()
        .changes
        .is_empty());
    assert!(prepare_initial_answer_payload(&before, task(&before, "核对名称")).is_err());
    execute(&db, &context(&db, 1, "核对编号"));
    let good = context(&db, 1, "核对名称");
    let a_key = task(&good, "核对编号").entity_key.clone();
    for mutation in 0..7 {
        let mut bad = good.clone();
        let previous = bad
            .entities
            .iter_mut()
            .find(|entity| entity.entity_key == a_key)
            .unwrap();
        match mutation {
            0 => previous.status = "ACTIVE".into(),
            1 => {
                previous.payload["progression"]["confirmedFindings"][0]["sourceNodeId"] =
                    Value::Null
            }
            2 => {
                previous.payload["progression"]["confirmedFindings"][0]["claimScope"] =
                    json!("NPC_SAID")
            }
            3 => previous.branch_id = 99,
            4 => previous.payload["worldbookVersionId"] = json!(8),
            5 => previous.payload["progression"]["nextTaskKey"] = json!("missing-middle"),
            _ => {
                previous.payload["progression"]["objectiveEvidence"]["inspect-a"]["evidence"]
                    ["source"] = json!("NPC_REPLY")
            }
        }
        assert!(
            prepare_initial_answer_payload(&bad, task(&bad, "核对名称")).is_err(),
            "mutation {mutation}"
        );
        assert!(prepare_story_progression(&bad, &turn(None))
            .unwrap()
            .changes
            .is_empty());
    }
}

#[test]
fn initial_prior_material_is_checked_against_pinned_author_and_not_only_self_consistent_proof() {
    let db = initialized(&draft());
    execute(&db, &context(&db, 1, "核对编号"));
    let good = context(&db, 1, "核对名称");
    let action = inspect(&good);
    let author = load_initial_story_author(&db, &good, Some(&action), Some(7))
        .unwrap()
        .unwrap();
    for mutation in 0..4 {
        let mut bad = good.clone();
        let previous = bad
            .entities
            .iter_mut()
            .find(|entity| entity.name == "核对编号")
            .unwrap();
        match mutation {
            0 => {
                // A locally self-consistent alteration is still not the pinned author's material.
                previous.payload["progression"]["objectives"][0]["authoredFinding"]["title"] =
                    json!("改写标题");
                previous.payload["progression"]["confirmedFindings"][0]["title"] =
                    json!("改写标题");
            }
            1 => previous.payload["progression"]["chapter"]["question"] = json!("另一个问题"),
            2 => previous.name = "伪造前章".into(),
            _ => previous.payload["progression"]["nextTaskKey"] = json!("another-task"),
        }
        assert!(
            load_initial_story_author(&db, &bad, Some(&action), Some(7)).is_err(),
            "mutation {mutation}"
        );
    }
    db.execute("UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.initialQuest.chapter.resolution','已被修改') WHERE id=7", []).unwrap();
    assert!(author.validate_baseline(&db).is_err());
    assert!(load_initial_story_author(&db, &good, Some(&action), Some(7)).is_err());
}

#[test]
fn initial_answer_supports_transitive_predecessors_without_skipping_the_authored_middle() {
    let mut value = draft();
    let last = value["initialQuest"]["nextQuest"].take();
    value["initialQuest"]["nextQuest"] = json!({"name":"核对书桌","description":"看清两份记录各在何处。",
        "objectives":[{"id":"look-desk","kind":"INSPECT","targetName":"阅览室","description":"查看书桌。"}],"nextQuest":last});
    let db = initialized(&value);
    execute(&db, &context(&db, 1, "核对编号"));
    let middle = context(&db, 1, "核对书桌");
    let action = inspect(&middle);
    let mut outcome = prepare_story_progression(&middle, &turn(Some(&action))).unwrap();
    db.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode,status) VALUES(1,1,'TURN','CHOICE','COMPLETED')", []).unwrap();
    let node = db.last_insert_rowid();
    finalize_story_progression_source(&mut outcome, node).unwrap();
    assert!(
        graph::apply_state_change_proposal(&db, 1, 1, node, None, &outcome.state_proposal)
            .unwrap()
            .rejected
            .is_empty()
    );
    let good = context(&db, 1, "核对名称");
    execute(&db, &good);
    assert!(
        completed_story_resolution(&task(&context(&db, 1, "核对名称"), "核对名称").payload)
            .is_some()
    );

    let mut skipped = good;
    let final_key = task(&skipped, "核对名称").entity_key.clone();
    skipped
        .entities
        .iter_mut()
        .find(|entity| entity.name == "核对编号")
        .unwrap()
        .payload["progression"]["nextTaskKey"] = json!(final_key);
    skipped
        .entities
        .iter_mut()
        .find(|entity| entity.name == "核对书桌")
        .unwrap()
        .payload["progression"]["nextTaskKey"] = Value::Null;
    let action = inspect(&skipped);
    assert!(load_initial_story_author(&db, &skipped, Some(&action), Some(7)).is_err());
}
