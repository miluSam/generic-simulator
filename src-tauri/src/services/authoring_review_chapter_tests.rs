use super::*;
use crate::services::world_model::continuation::tests::{after_first_chapter, second_chapter};
use crate::services::world_model::continuation::check_chapter;

fn first_chapter_of(world: &WorldDef) -> Chapter {
    let draft = crate::services::world_model::draft::check_draft(&serde_json::from_str(include_str!("world_model/examples/mill.json")).unwrap()).draft.unwrap();
    assert_eq!(&draft.model, world);
    draft.chapter
}

#[test]
fn the_next_chapter_is_reviewed_against_the_world_as_it_is_now() {
    let (world, events) = after_first_chapter();
    let earlier = vec![first_chapter_of(&world)];
    let plan = check_chapter(&world, &events, &[], &second_chapter()).normalized;
    let sources = ChapterSources { before: &world, events: &events, earlier: &earlier };
    let request = AuthoringReviewRequest::next_chapter(plan, &sources).unwrap();
    let paths = request.claim_paths();
    assert!(paths.contains(&"/plan/chapter/opening".to_string()));
    assert!(paths.contains(&"/plan/chapter/additions/actions/0/label".to_string()));
    // 人物描述不审（外貌与身份），地点与物品描述审
    assert!(!paths.contains(&"/plan/chapter/additions/entities/1/description".to_string()));
    assert!(paths.contains(&"/plan/chapter/additions/entities/0/description".to_string()));
    let context = &request.input["materialContext"];
    assert_eq!(context["worldNow"]["playerAt"], "上游闸口");
    assert!(context["worldNow"]["slots"].as_array().unwrap().iter().any(|slot| slot["name"] == "水轮" && slot["value"] == "转着"));
    assert_eq!(context["earlierChapters"][0]["title"], earlier[0].title);
    let heard = context["statements"].as_array().unwrap().iter().find(|s| s["id"] == "zhoubo-sluice").unwrap();
    assert_eq!(heard["heardBefore"], true);
    // 判定细则与建世界核验逐字共用
    let system = request.messages[0]["content"].as_str().unwrap();
    let shared = &super::super::model::PROMPT[super::super::model::PROMPT.find(SHARED_RULES).unwrap()..];
    assert!(system.ends_with(shared) && system.contains("worldNow"));
}

#[test]
fn a_recheck_after_fixing_one_material_only_reviews_that_material() {
    let (world, events) = after_first_chapter();
    let earlier = vec![first_chapter_of(&world)];
    let sources = ChapterSources { before: &world, events: &events, earlier: &earlier };
    let mut raw = second_chapter();
    raw["chapter"]["additions"]["materials"] = json!([{"id": "note", "title": "门上的字条", "content": "字条上写着：面粉放门口就行。", "holder": "village"}]);
    let base = check_chapter(&world, &events, &[], &raw).normalized;
    let full = AuthoringReviewRequest::next_chapter(base.clone(), &sources).unwrap();
    let mut fixed = base.clone();
    fixed["chapter"]["additions"]["materials"][0]["content"] = json!("字条上写着：面粉放门口。");
    let seeds = recheck_seeds(&full.claim_paths(), &base, &fixed, &BTreeSet::new()).unwrap();
    let recheck = AuthoringReviewRequest::next_chapter_recheck(fixed.clone(), &sources, 7, &seeds).unwrap();
    assert_eq!(recheck.input["requiredPaths"], json!(["/plan/chapter/additions/materials/0/content"]));
    // 改了开场：章节文字一起复核
    let mut reopened = base.clone();
    reopened["chapter"]["opening"] = json!("水轮转起来了。周伯让你把面粉送去村口。");
    let seeds = recheck_seeds(&full.claim_paths(), &base, &reopened, &BTreeSet::new()).unwrap();
    let recheck = AuthoringReviewRequest::next_chapter_recheck(reopened, &sources, 7, &seeds).unwrap();
    let required = recheck.input["requiredPaths"].as_array().unwrap();
    assert!(required.contains(&json!("/plan/chapter/resolution")) && !required.contains(&json!("/plan/chapter/additions/materials/0/content")));
}
