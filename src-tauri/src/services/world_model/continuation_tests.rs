use super::*;
use crate::services::world_model::chapter::with_standard_actions;
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::play::act;

/// 磨坊第一章玩完：水轮转着，玩家在上游闸口，柴刀在身上
pub(crate) fn after_first_chapter() -> (WorldDef, Vec<Event>) {
    let draft = check_draft(&serde_json::from_str(include_str!("examples/mill.json")).unwrap()).draft.unwrap();
    let world = draft.model;
    let playable = with_standard_actions(&world);
    let mut state = WorldState::initial(&playable);
    let mut events = Vec::new();
    for id in ["go:millroom", "talk:zhoubo", "go:yard", "take-sickle", "go:sluice", "clear-branches", "raise-gate"] {
        let produced = act(&playable, &state, id).unwrap();
        for event in &produced {
            state.apply(event);
        }
        events.extend(produced);
    }
    (world, events)
}

/// 第二章：把磨好的面粉送到村口李婶家（新地点、新人物、新物品、新动作、新陈述）
pub(crate) fn second_chapter() -> Value {
    serde_json::from_str(include_str!("examples/mill_chapter2.json")).unwrap()
}

#[test]
fn a_next_chapter_from_the_current_state_passes_and_its_routes_go_both_ways() {
    let (world, events) = after_first_chapter();
    // 枚举写成小写也认
    let mut raw = second_chapter();
    raw["chapter"]["additions"]["entities"][0]["kind"] = json!("location");
    let check = check_chapter(&world, &events, &[], &raw);
    assert!(check.issues.is_empty(), "{:?}", check.issues);
    assert!(check.fixes.iter().any(|fix| fix.contains("大写")));
    let chapter = check.chapter.unwrap();
    assert!(chapter.additions.routes.iter().any(|route| route.from == "village" && route.to == "yard"));
    // 新物品的位置写在实体上：挪到 additions.items
    let mut placed = second_chapter();
    placed["chapter"]["additions"]["entities"][2]["location"] = json!("millroom");
    placed["chapter"]["additions"].as_object_mut().unwrap().remove("items");
    let check = check_chapter(&world, &events, &[], &placed);
    assert!(check.issues.is_empty(), "{:?}", check.issues);
    assert_eq!(check.normalized["chapter"]["additions"]["items"]["flour"], json!({"type": "AT", "key": "millroom"}));
    // 作者直接交回章节本身也认
    let bare = check_chapter(&world, &events, &[], &second_chapter()["chapter"]);
    assert!(bare.issues.is_empty(), "{:?}", bare.issues);
}

#[test]
fn an_opening_that_contradicts_the_state_or_a_step_already_done_is_sent_back() {
    let (world, events) = after_first_chapter();
    // 闸门此刻是拉起的，开场却写放下
    let mut wrong = second_chapter();
    wrong["chapter"]["opening"] = json!("你站在闸口，闸门放下了，渠里没有水。周伯说面粉得送去村口。");
    let issues = check_chapter(&world, &events, &[], &wrong).issues;
    assert!(issues.iter().any(|found| found.field == "chapter.opening" && found.message.contains("拉起")), "{issues:?}");
    // 第一步此刻已经成立
    let mut done = second_chapter();
    done["chapter"]["steps"][0]["goal"] = json!({"type": "SLOT", "entity": "wheel", "slot": "状态", "value": "转着"});
    let issues = check_chapter(&world, &events, &[], &done).issues;
    assert!(issues.iter().any(|found| found.message.contains("一开始就已经成立")), "{issues:?}");
    // 后面的步骤也一样（真实：护林站第三章「让炉火重新旺起来」，炉火第一章就生着了）
    let mut later = second_chapter();
    later["chapter"]["steps"][1]["goal"] = json!({"type": "SLOT", "entity": "gate", "slot": "位置", "value": "拉起"});
    let issues = check_chapter(&world, &events, &[], &later).issues;
    assert!(issues.iter().any(|found| found.message.contains("第 2 步一开始就已经成立")), "{issues:?}");
}

#[test]
fn additions_only_add_new_things_that_the_player_can_reach() {
    let (world, events) = after_first_chapter();
    let mut redefined = second_chapter();
    redefined["chapter"]["additions"]["entities"][0]["key"] = json!("sluice");
    let issues = check_chapter(&world, &events, &[], &redefined).issues;
    assert!(issues.iter().any(|found| found.message.contains("已经在世界里")), "{issues:?}");
    let mut stranded = second_chapter();
    stranded["chapter"]["additions"]["routes"] = json!([]);
    let issues = check_chapter(&world, &events, &[], &stranded).issues;
    assert!(issues.iter().any(|found| found.message.contains("走不到新地点「村口」")), "{issues:?}");
}

#[test]
fn an_existing_fixture_can_gain_a_new_state_but_not_redefine_one() {
    let (world, events) = after_first_chapter();
    let mut tidy = second_chapter();
    let chapter = &mut tidy["chapter"];
    chapter["additions"]["slots"] = json!({"toolrack": {"摆放": {"values": ["乱着", "整齐"], "initial": "乱着", "visibility": "VISIBLE"}}});
    chapter["additions"]["actions"].as_array_mut().unwrap().push(json!({"id": "tidy-rack", "verb": "OPERATE", "target": "toolrack",
        "label": "把工具架收拾整齐", "effects": [{"type": "SET_SLOT", "entity": "toolrack", "slot": "摆放", "value": "整齐"}]}));
    chapter["steps"].as_array_mut().unwrap().insert(0, json!({"id": "s0", "goal": {"type": "SLOT", "entity": "toolrack", "slot": "摆放", "value": "整齐"},
        "description": "先把院子里的工具架收拾整齐"}));
    let check = check_chapter(&world, &events, &[], &tidy);
    assert!(check.issues.is_empty(), "{:?}", check.issues);
    let mut redefined = tidy.clone();
    redefined["chapter"]["additions"]["slots"] = json!({"gate": {"位置": {"values": ["放下", "拉起"], "initial": "放下", "visibility": "VISIBLE"}}});
    let issues = check_chapter(&world, &events, &[], &redefined).issues;
    assert!(issues.iter().any(|found| found.message.contains("已经有状态「位置」")), "{issues:?}");
}

#[test]
fn span_edits_reach_the_new_material_and_statement_texts_only() {
    let mut raw = second_chapter();
    let paths = text_paths(&raw);
    assert!(paths.contains(&"/chapter/opening".to_string()));
    assert!(paths.contains(&"/chapter/additions/statements/0/text".to_string()));
    assert!(paths.contains(&"/chapter/additions/actions/1/label".to_string()));
    assert!(!paths.iter().any(|path| path.ends_with("/key") || path.ends_with("/id")));
    assert_eq!(replace_in_texts(&mut raw, "晚饭能蒸馒头了", "晚上能吃上面条了"), 1);
    assert_eq!(raw["chapter"]["additions"]["statements"][0]["text"], "多亏你跑这一趟，晚上能吃上面条了。");
    // 开场提前写了玩家还不知道的事：整句删掉；不是完整的一句不能删
    let edits = json!({"edits": [{"quote": "周伯说磨好的一袋面粉得赶在天黑前送到村口李婶家。", "replacement": ""}, {"quote": "闸门拉起", "replacement": ""}]});
    let applied = crate::commands::world_modeling::worldbook::authoring_span_repair::apply_span_edits_with(&mut raw, &edits, &replace_in_texts);
    assert_eq!(applied, 1);
    assert_eq!(raw["chapter"]["opening"], "水轮又吱呀吱呀地转起来了，闸门拉起，渠水哗哗往下流。");
}

#[test]
fn the_author_sees_where_everything_is_now() {
    let (world, events) = after_first_chapter();
    let state = WorldState::replay(&with_standard_actions(&world), &events);
    let now = world_now(&world, &state);
    assert_eq!(now["playerAt"], "上游闸口");
    assert!(now["slots"].as_array().unwrap().iter().any(|slot| slot["name"] == "水轮" && slot["value"] == "转着" && slot["initial"] == "停着"));
    assert!(now["items"].as_array().unwrap().iter().any(|item| item["name"] == "柴刀" && item["place"] == "在玩家身上"));
    assert_eq!(now["heardStatements"], json!(["zhoubo-sluice"]));
}
