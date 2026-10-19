use super::*;

pub(crate) const PASTURE: &str = include_str!("examples/pasture.json");
pub(crate) const MILL: &str = include_str!("examples/mill.json");

fn example(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn fields(check: &DraftCheck) -> Vec<String> {
    check.issues.iter().map(|found| found.field.clone()).collect()
}

#[test]
fn both_built_in_examples_pass_without_fixes() {
    for text in [PASTURE, MILL] {
        let check = check_draft(&example(text));
        assert_eq!(issue_lines(&check.issues), Vec::<String>::new());
        assert!(check.fixes.is_empty(), "{:?}", check.fixes);
        let draft = check.draft.unwrap();
        // 一条路线展开成去程与回程
        assert_eq!(draft.model.routes.len(), example(text)["model"]["routes"].as_array().unwrap().len() * 2);
    }
    // 磨坊：非解谜，状态目标；预演出拿柴刀、砍树枝、拉闸门的顺序
    let mill = check_draft(&example(MILL)).draft.unwrap();
    let world = chapter::with_standard_actions(&mill.model);
    let plans = chapter::simulate(&world, &WorldState::initial(&world), &mill.chapter.steps).unwrap();
    assert_eq!(plans, vec![
        vec!["go:millroom".to_string(), "talk:zhoubo".into()],
        vec!["go:yard".into(), "take-sickle".into()],
        vec!["go:sluice".into(), "clear-branches".into()],
        vec!["raise-gate".into()],
    ]);
}

#[test]
fn a_locked_route_only_locks_the_way_in() {
    let mut raw = example(MILL);
    raw["model"]["routes"][1]["locked"] = json!(true);
    raw["model"]["actions"].as_array_mut().unwrap().push(json!({"id": "unlock", "verb": "USE", "target": "sickle", "label": "撬开闸口的门",
        "effects": [{"type": "UNLOCK", "location": "sluice"}]}));
    let draft = check_draft(&raw).draft.unwrap();
    let way_in = draft.model.routes.iter().find(|r| r.from == "yard" && r.to == "sluice").unwrap();
    let way_out = draft.model.routes.iter().find(|r| r.from == "sluice" && r.to == "yard").unwrap();
    assert!(way_in.locked && !way_out.locked);
}

#[test]
fn parse_errors_name_the_item_and_read_in_chinese() {
    let mut raw = example(PASTURE);
    raw["model"]["entities"][7]["kind"] = json!("PROP");
    raw["model"]["actions"][1].as_object_mut().unwrap().remove("label");
    let check = check_draft(&raw);
    let lines = issue_lines(&check.issues);
    assert!(lines.iter().any(|line| line.starts_with("model.entities[7]：不支持的取值 PROP")), "{lines:?}");
    assert!(lines.iter().any(|line| line == "model.actions[1]：缺少字段 label"), "{lines:?}");
    assert!(check.draft.is_none());
}

#[test]
fn lowercase_enums_are_tidied_and_noted() {
    let mut raw = example(MILL);
    raw["model"]["entities"][0]["kind"] = json!("actor");
    raw["model"]["actions"][0]["verb"] = json!("take");
    let check = check_draft(&raw);
    assert_eq!(check.issues, vec![]);
    assert_eq!(check.fixes, ["模型里的枚举值改为大写"]);
    assert_eq!(check.normalized["model"]["entities"][0]["kind"], "ACTOR");
}

#[test]
fn world_level_problems_say_what_to_change() {
    // 走不到的地点、人物缺资料、玩家说的陈述、章节写进 additions
    let mut raw = example(MILL);
    raw["model"]["entities"].as_array_mut().unwrap().push(json!({"key": "cellar", "kind": "LOCATION", "name": "地窖", "description": "黑。"}));
    raw["model"]["entities"][1].as_object_mut().unwrap().remove("profile");
    raw["model"]["statements"].as_array_mut().unwrap().push(json!({"id": "me", "actor": "xiaoman", "text": "我来了。"}));
    raw["chapter"]["additions"] = json!({"materials": [{"id": "x", "title": "x", "content": "x", "holder": "yard"}]});
    let found = fields(&check_draft(&raw));
    for field in ["model.routes", "model.entities[1].profile", "model.statements[1].actor", "chapter.additions"] {
        assert!(found.contains(&field.to_string()), "{field} 不在 {found:?}");
    }
}

#[test]
fn chapter_problems_come_back_with_the_chapter_prefix() {
    // 一步就完、第一步已经成立（玩家开场就在院子）
    let mut raw = example(MILL);
    raw["chapter"]["steps"] = json!([{"id": "s", "goal": {"type": "AT", "location": "yard"}, "description": "在院子"}]);
    let found = fields(&check_draft(&raw));
    assert!(found.contains(&"chapter.steps".to_string()) && found.contains(&"chapter.steps[0].goal".to_string()), "{found:?}");
}

#[test]
fn answers_must_match_the_plan_and_the_material_text() {
    // 计划的引文不在材料里
    let mut raw = example(PASTURE);
    raw["answerPlan"][0]["values"][1]["quote"] = json!("老松树后面躺着小羊");
    assert_eq!(fields(&check_draft(&raw)), ["answerPlan[0].values[1].quote"]);
    // 章节答案的值和计划不一致
    let mut raw = example(PASTURE);
    raw["chapter"]["answer"]["values"][0]["value"] = json!("东边");
    assert_eq!(fields(&check_draft(&raw)), ["chapter.answer.values[0]"]);
    // 还没答全却标完整
    let mut raw = example(PASTURE);
    raw["chapter"]["answer"]["status"] = json!("ANSWERED");
    raw["chapter"]["answer"]["remainingUnknowns"] = json!([]);
    assert_eq!(fields(&check_draft(&raw)), ["chapter.answer.status"]);
    // 问题没有原样沿用计划
    let mut raw = example(PASTURE);
    raw["chapter"]["question"] = json!("小羊去哪了？");
    assert_eq!(fields(&check_draft(&raw)), ["chapter.question"]);
    // 用人物的陈述当答案依据：说清楚是陈述、该怎么改
    let mut raw = example(PASTURE);
    raw["answerPlan"][0]["values"][0]["material"] = json!("bashu-whistle");
    let check = check_draft(&raw);
    assert!(check.issues[0].message.starts_with("「bashu-whistle」是人物的陈述，不是材料"), "{:?}", check.issues);
    // 关联了不存在的问题
    let mut raw = example(PASTURE);
    raw["chapter"]["questionId"] = json!("ghost");
    assert_eq!(fields(&check_draft(&raw)), ["chapter.questionId"]);
}

#[test]
fn span_edits_touch_only_text_fields() {
    let mut raw = example(PASTURE);
    // 「溪边」既是地点名（key 与 name 不改）也出现在描述与材料里
    let changed = replace_in_texts(&mut raw, "溪对岸", "对岸");
    assert_eq!(changed, 2); // 材料标题与原文
    assert_eq!(raw["model"]["materials"][0]["content"], "吹响铜哨后，对岸传来一声细细的羊叫，叫了两声就停了。");
    let mut raw = example(PASTURE);
    replace_in_texts(&mut raw, "creek", "brook");
    assert_eq!(raw["model"]["entities"][4]["key"], "creek");
    assert!(text_paths(&raw).contains(&"/chapter/answer/values/0/quote".to_string()));
}

#[test]
fn a_replacement_that_repeats_the_words_just_before_the_quote_is_not_doubled() {
    let mut raw = example(MILL);
    raw["chapter"]["resolution"] = json!("炉火生起来了；电台的指示灯亮稳，跟山下报了个平安。");
    replace_in_texts(&mut raw, "跟山下报了个平安", "电台的指示灯亮稳，看样子能跟山下通话了");
    assert_eq!(raw["chapter"]["resolution"], "炉火生起来了；电台的指示灯亮稳，看样子能跟山下通话了。");
    // 没有重复时照常替换（含多处）
    raw["chapter"]["resolution"] = json!("灯亮了。灯亮了。");
    replace_in_texts(&mut raw, "灯亮了", "灯像是亮了");
    assert_eq!(raw["chapter"]["resolution"], "灯像是亮了。灯像是亮了。");
}
