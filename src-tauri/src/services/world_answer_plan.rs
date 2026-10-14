//! Version-pinned author material. Never copy this plan to runtime WORLD state
//! or NPC knowledge; only an earned finding may enter a public projection.
use std::collections::HashSet;

use serde_json::{json, Value};

fn fields(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("解答计划必须是对象")?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("解答计划含未支持的字段".into());
    }
    Ok(())
}

fn text(value: &Value, key: &str, max: usize) -> Result<String, String> {
    let value = value[key]
        .as_str()
        .ok_or_else(|| format!("解答计划 {key} 必须是文字"))?
        .trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(format!("解答计划 {key} 为空或过长"));
    }
    Ok(value.into())
}

fn list<'a>(value: &'a Value, key: &str, max: usize) -> Result<&'a Vec<Value>, String> {
    value[key]
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= max)
        .ok_or_else(|| format!("解答计划 {key} 数量无效"))
}

// Match the finding identity/content comparison used by continuation authoring.
// Preserve authored text in the plan; normalization only prevents unrevealable
// punctuation-only material and collisions that runtime would reject later.
fn normalized_material(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Absence is legacy-compatible. A present but corrupt plan is never ignored.
pub(crate) fn parse_answer_plan(definition: &Value) -> Result<Option<Value>, String> {
    let Some(plan) = definition
        .get("world")
        .and_then(|world| world.get("answerPlan"))
    else {
        return Ok(None);
    };
    fields(plan, &["version", "questions"])?;
    if plan["version"].as_u64() != Some(1) {
        return Err("解答计划版本无效".into());
    }
    let locations: HashSet<_> = definition["locations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|location| location["name"].as_str())
        .map(str::trim)
        .collect();
    let mut question_ids = HashSet::new();
    let mut material_ids = HashSet::new();
    let mut material_contents = HashSet::new();
    let mut questions = Vec::new();
    for question in list(plan, "questions", 8)? {
        fields(question, &["id", "question", "values", "materials"])?;
        let id = text(question, "id", 80)?;
        if !question_ids.insert(id.clone()) {
            return Err("解答计划问题标识重复".into());
        }
        let mut keys = HashSet::new();
        let mut values = Vec::new();
        for value in list(question, "values", 8)? {
            fields(value, &["key", "label", "value"])?;
            let key = text(value, "key", 80)?;
            if !keys.insert(key.clone()) {
                return Err("解答计划答案字段重复".into());
            }
            values.push(json!({"key":key,"label":text(value,"label",100)?,"value":text(value,"value",500)?}));
        }
        let mut materials = Vec::new();
        for material in list(question, "materials", 12)? {
            fields(material, &["id", "title", "content", "locationName"])?;
            let id = text(material, "id", 80)?;
            let normalized_id = normalized_material(&id);
            if normalized_id.is_empty() || !material_ids.insert(normalized_id) {
                return Err("解答计划材料标识重复或缺少有效文字".into());
            }
            let content = text(material, "content", 1200)?;
            let normalized_content = normalized_material(&content);
            if normalized_content.is_empty() || !material_contents.insert(normalized_content) {
                return Err("解答计划材料内容重复或缺少有效文字".into());
            }
            let location = text(material, "locationName", 160)?;
            if !locations.contains(location.as_str()) {
                return Err("解答计划材料必须绑定已有地点".into());
            }
            materials.push(json!({"id":id,"title":text(material,"title",120)?,
                "content":content,"locationName":location}));
        }
        for value in &values {
            if !materials.iter().any(|material| {
                material["content"]
                    .as_str()
                    .unwrap()
                    .contains(value["value"].as_str().unwrap())
            }) {
                return Err("解答计划具体答案必须在至少一份揭示材料中逐字出现".into());
            }
        }
        questions.push(json!({"id":id,"question":text(question,"question",300)?,"values":values,"materials":materials}));
    }
    Ok(Some(json!({"version":1,"questions":questions})))
}

/// Bind a chapter to a private question without making private material public.
/// Unlinked side chapters remain possible after all planned questions are used.
/// The author review also checks semantic contradictions and misleading scope.
pub(crate) fn validate_plan_chapter(
    plan: Option<&Value>,
    chapter: &Value,
    objectives: &[Value],
    locations: &[(String, String)],
) -> Result<(), String> {
    validate_plan_chapter_with_prior(plan, chapter, objectives, locations, &[])
}

/// Prior material must be host-projected confirmed_story_findings from this
/// branch, never an author/model field. It can complete an answer without asking
/// the player to repeat the old investigation or republishing that finding.
pub(crate) fn validate_plan_chapter_with_prior(
    plan: Option<&Value>,
    chapter: &Value,
    objectives: &[Value],
    locations: &[(String, String)],
    prior_findings: &[Value],
) -> Result<(), String> {
    super::story_answers::validate_answer_bindings_with_prior(chapter, objectives, prior_findings)?;
    let question_id = chapter
        .get("answer")
        .and_then(|answer| answer.get("questionId"));
    let Some(plan) = plan else {
        return if question_id.is_some() {
            Err("章节引用的解答计划不存在".into())
        } else {
            Ok(())
        };
    };
    let questions = plan["questions"].as_array().ok_or("解答计划问题列表无效")?;
    // A known material identifier cannot be repurposed in an unlinked chapter.
    for objective in objectives {
        let Some(finding) = objective.get("authoredFinding") else {
            continue;
        };
        if let Some(material) = questions
            .iter()
            .flat_map(|q| q["materials"].as_array().into_iter().flatten())
            .find(|m| m["id"] == finding["id"])
        {
            check_material(objective, material, locations)?;
        }
    }
    let Some(id) = question_id.and_then(Value::as_str) else {
        return Ok(());
    };
    let question = questions
        .iter()
        .find(|q| q["id"] == id)
        .ok_or("章节引用的解答问题不存在")?;
    if chapter["question"] != question["question"] {
        return Err("章节问题与固定解答计划不一致".into());
    }
    let answer = &chapter["answer"];
    let values = answer["values"].as_array().ok_or("章节具体答案无效")?;
    let fixed_values = question["values"]
        .as_array()
        .ok_or("解答计划答案字段无效")?;
    if answer["status"] == "ANSWERED" && values.len() != fixed_values.len() {
        return Err("章节仍缺固定答案字段，不能标记已回答".into());
    }
    for value in values {
        let fixed = fixed_values
            .iter()
            .find(|fixed| fixed["key"] == value["key"])
            .ok_or("章节答案字段不属于该固定问题")?;
        if value["value"] != fixed["value"] || value["label"] != fixed["label"] {
            return Err("章节答案改变了版本固定的具体值".into());
        }
        let material = question["materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|material| material["id"] == value["findingId"])
            .ok_or("章节答案未引用该问题的固定揭示材料")?;
        let current = objectives
            .iter()
            .filter(|o| o["authoredFinding"]["id"] == material["id"])
            .collect::<Vec<_>>();
        let prior = prior_findings
            .iter()
            .filter(|finding| finding["id"] == material["id"])
            .collect::<Vec<_>>();
        match (current.as_slice(), prior.as_slice()) {
            ([objective], []) => check_material(objective, material, locations)?,
            ([], [finding]) => check_prior_material(finding, material, locations)?,
            _ => return Err("章节答案必须唯一引用本章调查或已实际取得的固定材料".into()),
        }
    }
    Ok(())
}

fn check_prior_material(
    finding: &Value,
    material: &Value,
    locations: &[(String, String)],
) -> Result<(), String> {
    let place = finding["locationKey"].as_str().and_then(|key| {
        locations
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, name)| name.as_str())
    });
    if finding["id"] != material["id"]
        || finding["title"] != material["title"]
        || finding["content"] != material["content"]
        || place != material["locationName"].as_str()
    {
        return Err("已取得材料与版本固定的原文或地点不一致".into());
    }
    Ok(())
}

fn check_material(
    objective: &Value,
    material: &Value,
    locations: &[(String, String)],
) -> Result<(), String> {
    let finding = &objective["authoredFinding"];
    let place = objective["targetName"].as_str().or_else(|| {
        let key = objective["targetKey"].as_str()?;
        locations
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, name)| name.as_str())
    });
    if objective["kind"] != "INSPECT"
        || finding["title"] != material["title"]
        || finding["content"] != material["content"]
        || place != material["locationName"].as_str()
    {
        return Err("章节改写或错置了版本固定的揭示材料".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Value {
        json!({"locations":[{"name":"收件柜"}],"world":{"answerPlan":{"version":1,"questions":[{
            "id":"receive","question":"接收簿这一行的编号和书名是什么？",
            "values":[{"key":"number","label":"收件编号","value":"2024-0712-06"},{"key":"book","label":"书名","value":"地方志卷三"}],
            "materials":[{"id":"register-line","title":"七月十二日的接收记录","content":"七月十二日，收件编号2024-0712-06，书名地方志卷三。","locationName":"收件柜"}]
        }]}}})
    }

    fn chapter() -> (Value, Vec<Value>) {
        (
            json!({"question":"接收簿这一行的编号和书名是什么？","resolution":"簿上记录的编号为2024-0712-06，书名地方志卷三。","nextHook":"记录是否对应页片仍待核对。",
            "answer":{"version":1,"questionId":"receive","status":"ANSWERED","remainingUnknowns":[],"values":[
                {"key":"number","label":"收件编号","value":"2024-0712-06","findingId":"register-line","quote":"收件编号2024-0712-06"},
                {"key":"book","label":"书名","value":"地方志卷三","findingId":"register-line","quote":"书名地方志卷三"}]}}),
            vec![
                json!({"id":"read","kind":"INSPECT","targetKey":"cabinet","authoredFinding":{"id":"register-line","title":"七月十二日的接收记录","content":"七月十二日，收件编号2024-0712-06，书名地方志卷三。"}}),
            ],
        )
    }

    #[test]
    fn legacy_absence_is_not_a_plan_but_present_invalid_data_fails() {
        assert_eq!(parse_answer_plan(&json!({})).unwrap(), None);
        for invalid in [
            Value::Null,
            json!({"version":2,"questions":[]}),
            json!({"version":1,"questions":[]}),
        ] {
            let mut d = draft();
            d["world"]["answerPlan"] = invalid;
            assert!(parse_answer_plan(&d).is_err());
        }
        let mut d = draft();
        d["world"]["answerPlan"]["questions"][0]["values"][0]["value"] = json!("不存在的号码");
        assert!(parse_answer_plan(&d).is_err());
        let mut d = draft();
        d["world"]["answerPlan"]["questions"][0]["materials"][0]["locationName"] = json!("远方");
        assert!(parse_answer_plan(&d).is_err());
    }

    #[test]
    fn planned_materials_follow_runtime_normalized_identity_and_content_rules() {
        for field in ["id", "content"] {
            let mut d = draft();
            d["world"]["answerPlan"]["questions"][0]["materials"][0][field] = json!("--- ！？");
            assert!(parse_answer_plan(&d).unwrap_err().contains("缺少有效文字"));
        }
        let mut d = draft();
        let materials = d["world"]["answerPlan"]["questions"][0]["materials"]
            .as_array_mut()
            .unwrap();
        materials[0]["id"] = json!("a-b");
        let mut duplicate = materials[0].clone();
        duplicate["id"] = json!("AB");
        duplicate["content"] = json!("另页写有不同材料。");
        materials.push(duplicate);
        assert!(parse_answer_plan(&d).unwrap_err().contains("材料标识重复"));

        for in_another_question in [false, true] {
            let mut d = draft();
            let mut duplicate = d["world"]["answerPlan"]["questions"][0]["materials"][0].clone();
            duplicate["id"] = json!("other-line");
            duplicate["content"] = json!("七月十二日， 收件编号2024-0712-06， 书名地方志卷三！");
            if in_another_question {
                let mut question = d["world"]["answerPlan"]["questions"][0].clone();
                question["id"] = json!("other-question");
                question["materials"] = json!([duplicate]);
                d["world"]["answerPlan"]["questions"]
                    .as_array_mut()
                    .unwrap()
                    .push(question);
            } else {
                d["world"]["answerPlan"]["questions"][0]["materials"]
                    .as_array_mut()
                    .unwrap()
                    .push(duplicate);
            }
            assert!(parse_answer_plan(&d).unwrap_err().contains("材料内容重复"));
        }
        let d = draft();
        assert_eq!(
            parse_answer_plan(&d).unwrap().unwrap(),
            d["world"]["answerPlan"],
            "normalization never rewrites authored evidence"
        );
    }

    #[test]
    fn a_later_chapter_completes_partial_answers_with_earned_material_without_repeating_it() {
        let mut d = draft();
        d["world"]["answerPlan"]["questions"][0]["materials"] = json!([
            {"id":"number-line","title":"编号栏","content":"收件编号2024-0712-06。","locationName":"收件柜"},
            {"id":"book-line","title":"书名栏","content":"书名地方志卷三。","locationName":"收件柜"}
        ]);
        let plan = parse_answer_plan(&d).unwrap().unwrap();
        let (mut final_chapter, _) = chapter();
        final_chapter["answer"]["values"][0]["findingId"] = json!("number-line");
        final_chapter["answer"]["values"][1]["findingId"] = json!("book-line");
        let objectives: Vec<Value> = plan["questions"][0]["materials"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                json!({"id":m["id"],"kind":"INSPECT","targetKey":"cabinet",
                "authoredFinding":{"id":m["id"],"title":m["title"],"content":m["content"]}})
            })
            .collect();
        let locations = vec![
            ("cabinet".into(), "收件柜".into()),
            ("reading-room".into(), "阅览间".into()),
        ];
        let mut first_chapter = final_chapter.clone();
        first_chapter["answer"]["status"] = json!("PARTIAL");
        first_chapter["answer"]["values"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        first_chapter["answer"]["remainingUnknowns"] = json!(["书名还未取得。"]);
        validate_plan_chapter(Some(&plan), &first_chapter, &objectives[..1], &locations).unwrap();

        // Obtain prior evidence through the real public provenance reader,
        // matching the completed objective and its local action receipt.
        let mut observed = objectives[0]["authoredFinding"].clone();
        for (key, value) in [
            ("taskKey", json!("first-task")),
            ("objectiveId", json!("number-line")),
            ("locationKey", json!("cabinet")),
            ("sourceNodeId", json!(41)),
            ("claimScope", json!("OBSERVED_ARTIFACT")),
        ] {
            observed[key] = value;
        }
        let payload = json!({"progression":{"objectives":[objectives[0].clone()],"completedObjectiveIds":["number-line"],
            "confirmedFindings":[observed],"objectiveEvidence":{"number-line":{"kind":"INSPECT","targetKey":"cabinet","sourceNodeId":41,
                "evidence":{"source":"ACTION","actionId":"inspect-cabinet"}}}}});
        let prior = super::super::story_progression::confirmed_story_findings(&payload);
        assert_eq!(prior.len(), 1);
        let before = prior.clone();
        assert!(
            validate_plan_chapter(Some(&plan), &final_chapter, &objectives[1..], &locations)
                .is_err()
        );
        validate_plan_chapter_with_prior(
            Some(&plan),
            &final_chapter,
            &objectives[1..],
            &locations,
            &prior,
        )
        .unwrap();
        assert_eq!(
            prior, before,
            "validating cumulative answers never republishes or mutates the old finding"
        );
        assert!(
            validate_plan_chapter_with_prior(
                Some(&plan),
                &final_chapter,
                &objectives,
                &locations,
                &prior
            )
            .is_err(),
            "the same material cannot count as both a new objective and earned evidence"
        );
        for (field, value) in [
            ("id", json!("wrong")),
            ("title", json!("改写标题")),
            ("content", json!("收件编号2024-0712-06，另加新规则。")),
            ("locationKey", json!("reading-room")),
            ("claimScope", json!("NPC_SAID")),
            ("sourceNodeId", json!(0)),
        ] {
            let mut wrong = prior.clone();
            wrong[0][field] = value;
            assert!(
                validate_plan_chapter_with_prior(
                    Some(&plan),
                    &final_chapter,
                    &objectives[1..],
                    &locations,
                    &wrong
                )
                .is_err(),
                "{field}"
            );
        }
        assert!(validate_plan_chapter_with_prior(
            Some(&plan),
            &final_chapter,
            &objectives[1..],
            &locations,
            &[prior[0].clone(), prior[0].clone()]
        )
        .is_err());
        assert!(validate_plan_chapter_with_prior(
            Some(&plan),
            &final_chapter,
            &objectives[1..],
            &[],
            &prior
        )
        .is_err());
    }

    #[test]
    fn bound_values_and_materials_cannot_drift_or_claim_missing_fields() {
        let plan = parse_answer_plan(&draft()).unwrap().unwrap();
        let (chapter, objectives) = chapter();
        let locations = vec![("cabinet".into(), "收件柜".into())];
        validate_plan_chapter(Some(&plan), &chapter, &objectives, &locations).unwrap();
        assert!(validate_plan_chapter(None, &chapter, &objectives, &locations).is_err());
        let mut partial = chapter.clone();
        partial["answer"]["values"].as_array_mut().unwrap().pop();
        assert!(validate_plan_chapter(Some(&plan), &partial, &objectives, &locations).is_err());
        partial["answer"]["status"] = json!("PARTIAL");
        partial["answer"]["remainingUnknowns"] = json!(["书名尚未取得"]);
        validate_plan_chapter(Some(&plan), &partial, &objectives, &locations).unwrap();
        for (field, value) in [
            ("value", "2024-0712-99"),
            ("label", "实际收件事实"),
            ("key", "other"),
        ] {
            let mut wrong = chapter.clone();
            wrong["answer"]["values"][0][field] = json!(value);
            assert!(validate_plan_chapter(Some(&plan), &wrong, &objectives, &locations).is_err());
        }
        let mut changed = objectives.clone();
        changed[0]["authoredFinding"]["content"] = json!("编号写全，但没有实际给出数字。");
        assert!(validate_plan_chapter(Some(&plan), &chapter, &changed, &locations).is_err());
        assert!(validate_plan_chapter(Some(&plan), &chapter, &objectives, &[]).is_err());
    }

    #[test]
    fn side_chapters_do_not_borrow_or_rewrite_fixed_materials() {
        let plan = parse_answer_plan(&draft()).unwrap().unwrap();
        let (mut chapter, mut objectives) = chapter();
        chapter.as_object_mut().unwrap().remove("answer");
        let locations = vec![("cabinet".into(), "收件柜".into())];
        validate_plan_chapter(Some(&plan), &chapter, &objectives, &locations).unwrap();
        objectives[0]["authoredFinding"]["title"] = json!("篡改标题");
        assert!(validate_plan_chapter(Some(&plan), &chapter, &objectives, &locations).is_err());
    }
}
