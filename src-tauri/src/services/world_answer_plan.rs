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
                // 只点出内部 key，帮助修订定位，不回显答案或材料（与章节答案校验一致）
                return Err(format!(
                    "解答计划具体答案必须在至少一份揭示材料中逐字出现（{}：value 需直接摘自材料原文，材料没写明的内容不能作为答案）",
                    value["key"].as_str().unwrap_or("?")
                ));
            }
        }
        questions.push(json!({"id":id,"question":text(question,"question",300)?,"values":values,"materials":materials}));
    }
    Ok(Some(json!({"version":1,"questions":questions})))
}

/// 章节答案的 value 不是 quote 里的原文（作者写成自己的概括，灯塔：「三月十六和三月十八中间那一天」），
/// 而 quote 确实逐字出自草案里的调查材料时，把 value 换成 quote 本身——材料原句一定符合「值逐字
/// 出自引用」，也不新增任何说法。答案挂着计划问题时，计划里同 key 的值若也不在任何材料里，一并换成
/// 同一句。返回改动的条数。
pub(crate) fn align_chapter_values_to_quotes(draft: &mut Value) -> usize {
    let mut materials = Vec::new();
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(content) = map.get("authoredFinding").and_then(|f| f["content"].as_str()) {
                    out.push(content.to_string());
                }
                map.values().for_each(|item| collect(item, out));
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
            _ => {}
        }
    }
    collect(draft, &mut materials);
    let plan_materials = draft.pointer("/world/answerPlan/questions").and_then(Value::as_array).into_iter().flatten()
        .flat_map(|question| question["materials"].as_array().into_iter().flatten())
        .filter_map(|material| material["content"].as_str().map(str::to_string)).collect::<Vec<_>>();
    materials.extend(plan_materials.iter().cloned());
    let mut path = String::from("/initialQuest");
    let mut changed = 0;
    let mut plan_updates = Vec::new();
    while draft.pointer(&path).is_some_and(Value::is_object) {
        let question = draft.pointer(&format!("{path}/chapter/answer/questionId")).and_then(Value::as_str).map(str::to_string);
        if let Some(values) = draft.pointer_mut(&format!("{path}/chapter/answer/values")).and_then(Value::as_array_mut) {
            for entry in values {
                let (Some(value), Some(quote)) = (entry["value"].as_str(), entry["quote"].as_str()) else { continue };
                if quote.trim().is_empty() || quote.contains(value) || !materials.iter().any(|content| content.contains(quote)) {
                    continue;
                }
                let quote = quote.to_string();
                if let (Some(question), Some(key)) = (&question, entry["key"].as_str()) {
                    plan_updates.push((question.clone(), key.to_string(), quote.clone()));
                }
                entry["value"] = json!(quote);
                changed += 1;
            }
        }
        path.push_str("/nextQuest");
    }
    for (question, key, quote) in plan_updates {
        let Some(questions) = draft.pointer_mut("/world/answerPlan/questions").and_then(Value::as_array_mut) else { break };
        for planned in questions.iter_mut().filter(|q| q["id"] == question.as_str())
            .flat_map(|q| q["values"].as_array_mut().into_iter().flatten())
            .filter(|v| v["key"] == key.as_str())
        {
            if planned["value"].as_str().is_some_and(|text| !plan_materials.iter().any(|content| content.contains(text))) {
                planned["value"] = json!(quote);
            }
        }
    }
    changed
}

/// 共创作者常把答案值轻微改写（标点「，」写成「、」，或「靠近水的一圈」缩成「近水一圈」），
/// 但同一字段的章节答案已逐字摘了材料原句作 quote（真实调用 584）。仅当：该值不在本问题任何材料中、
/// 引用它的每个章节答案值都与计划一致、quote 一致且逐字出现在 findingId 指向的本问题材料里时，
/// 才把计划值与这些章节值统一换成 quote。换后答案就是材料原文，没有放宽「逐字出现」规则；
/// 其余情况保持原样交给正常校验报错。返回对齐的字段数。
pub(crate) fn align_answer_values_to_quotes(draft: &mut Value) -> usize {
    let mut chapters = Vec::new();
    let mut quest = draft.pointer("/initialQuest").cloned();
    let mut path = String::from("/initialQuest");
    while let Some(current) = quest.filter(Value::is_object) {
        chapters.push(format!("{path}/chapter/answer"));
        path.push_str("/nextQuest");
        quest = current.get("nextQuest").cloned();
    }
    let Some(questions) = draft.pointer("/world/answerPlan/questions").and_then(Value::as_array).cloned() else {
        return 0;
    };
    let mut replacements = Vec::new();
    for (qi, question) in questions.iter().enumerate() {
        let (Some(id), Some(values), Some(materials)) = (
            question["id"].as_str(),
            question["values"].as_array(),
            question["materials"].as_array(),
        ) else {
            continue;
        };
        let content_of = |finding: &Value| {
            materials
                .iter()
                .find(|material| material["id"] == *finding)
                .and_then(|material| material["content"].as_str())
        };
        for (vi, value) in values.iter().enumerate() {
            let (Some(key), Some(planned)) = (value["key"].as_str(), value["value"].as_str()) else {
                continue;
            };
            if materials.iter().any(|m| m["content"].as_str().is_some_and(|c| c.contains(planned))) {
                continue;
            }
            let mut uses = Vec::new();
            let mut quote: Option<&str> = None;
            let mut consistent = true;
            for answer_path in &chapters {
                let Some(answer) = draft.pointer(answer_path) else { continue };
                if answer["questionId"].as_str() != Some(id) {
                    continue;
                }
                for (ai, entry) in answer["values"].as_array().into_iter().flatten().enumerate() {
                    if entry["key"].as_str() != Some(key) {
                        continue;
                    }
                    let entry_quote = entry["quote"].as_str().map(str::trim).filter(|q| !q.is_empty());
                    let grounded = entry_quote
                        .zip(content_of(&entry["findingId"]))
                        .is_some_and(|(q, content)| content.contains(q));
                    if entry["value"].as_str() != Some(planned) || !grounded
                        || quote.is_some_and(|q| Some(q) != entry_quote)
                    {
                        consistent = false;
                    }
                    quote = quote.or(entry_quote);
                    uses.push(format!("{answer_path}/values/{ai}/value"));
                }
            }
            if let (true, false, Some(quote)) = (consistent, uses.is_empty(), quote) {
                uses.push(format!("/world/answerPlan/questions/{qi}/values/{vi}/value"));
                replacements.push((uses, quote.to_string()));
            }
        }
    }
    for (paths, quote) in &replacements {
        for path in paths {
            if let Some(slot) = draft.pointer_mut(path) {
                *slot = json!(quote);
            }
        }
    }
    replacements.len()
}

/// 章节答案的 quote 抄错了字（真实：材料「不像放了好几天的样子」，quote 写成「好几年」），
/// 而 value 本身逐字出现在 findingId 指向的材料里。此时把 quote 换成 value：quote 仍是材料原文、
/// 仍包含 value，两条逐字规则都不放宽。材料取自本草案各章的 authoredFinding 与 answerPlan。
/// 返回修正的个数；value 也不在材料里时不动，交给正常校验报错。
pub(crate) fn repair_quotes_from_values(draft: &mut Value) -> usize {
    let mut contents: Vec<(String, String)> = Vec::new();
    for question in draft.pointer("/world/answerPlan/questions").and_then(Value::as_array).into_iter().flatten() {
        for material in question["materials"].as_array().into_iter().flatten() {
            if let (Some(id), Some(content)) = (material["id"].as_str(), material["content"].as_str()) {
                contents.push((id.into(), content.into()));
            }
        }
    }
    let mut paths = Vec::new();
    let mut path = String::from("/initialQuest");
    while let Some(quest) = draft.pointer(&path).filter(|q| q.is_object()) {
        for objective in quest["objectives"].as_array().into_iter().flatten() {
            let finding = &objective["authoredFinding"];
            if let (Some(id), Some(content)) = (finding["id"].as_str(), finding["content"].as_str()) {
                contents.push((id.into(), content.into()));
            }
        }
        paths.push(format!("{path}/chapter/answer/values"));
        path.push_str("/nextQuest");
    }
    let mut repaired = 0;
    for values_path in paths {
        for entry in draft.pointer_mut(&values_path).and_then(Value::as_array_mut).into_iter().flatten() {
            let (Some(id), Some(value), Some(quote)) =
                (entry["findingId"].as_str(), entry["value"].as_str(), entry["quote"].as_str())
            else {
                continue;
            };
            let mut sources = contents.iter().filter(|(cid, _)| cid == id).map(|(_, c)| c.as_str());
            let Some(content) = sources.next() else { continue };
            // 同一 id 有不同原文时不猜
            if sources.any(|other| other != content) || content.contains(quote) || value.trim().is_empty() || !content.contains(value) {
                continue;
            }
            entry["quote"] = json!(value);
            repaired += 1;
        }
    }
    repaired
}

/// 草案根本没有 answerPlan 时，章节答案上的 questionId 指向不存在的东西（真实调用 535、587），
/// 合同已写明此时不写 questionId 但模型仍会写。去掉它后章节答案仍按自己的调查材料逐字校验，
/// 不会少验任何东西；有 answerPlan 时一律不动，引用错误照常报错。返回去掉的个数。
pub(crate) fn drop_question_ids_without_plan(draft: &mut Value) -> usize {
    if draft.pointer("/world/answerPlan").is_some_and(|plan| !plan.is_null()) {
        return 0;
    }
    let mut removed = 0;
    let mut quest = draft.get_mut("initialQuest");
    while let Some(current) = quest.filter(|q| q.is_object()) {
        if let Some(answer) = current.pointer_mut("/chapter/answer").and_then(Value::as_object_mut) {
            removed += usize::from(answer.remove("questionId").is_some());
        }
        quest = current.get_mut("nextQuest");
    }
    removed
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
    let question_id = chapter
        .get("answer")
        .and_then(|answer| answer.get("questionId"));
    // 章节挂上的解答问题要靠后面章节的材料才答得了时，两条引用规则会轮流报错，作者在两边来回改
    // （风脊站：第一章挂了「空白是哪几天」，计划指定的记录本材料第二章才查到，连改五轮）。先把这件事说清。
    if let (Some(plan), Some(id)) = (plan, question_id.and_then(Value::as_str)) {
        if let Some(question) = plan["questions"].as_array().and_then(|questions| questions.iter().find(|q| q["id"] == id)) {
            let materials = question["materials"].as_array().map(Vec::as_slice).unwrap_or_default();
            let reachable = |material: &Value| {
                objectives.iter().any(|objective| objective["authoredFinding"]["id"] == material["id"])
                    || prior_findings.iter().any(|finding| finding["id"] == material["id"])
            };
            if !materials.is_empty() && !materials.iter().any(reachable) {
                let ids = materials.iter().filter_map(|material| material["id"].as_str()).collect::<Vec<_>>().join("、");
                return Err(format!("本章挂了解答问题 {id}，但解答计划为它指定的材料（{ids}）既不在本章调查里，也没在前面的章节取得，本章答不了这个问题：把这个问题和解答放到调查这些材料的那一章；本章去掉 questionId，改问本章材料能回答的问题"));
            }
        }
    }
    super::story_answers::validate_answer_bindings_with_prior(chapter, objectives, prior_findings)?;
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
        // 只说「不一致」时作者猜了两轮。问题文字是作者自己写的，原样给出两边
        return Err(format!("章节问题与解答计划 {id} 不一致，两边要逐字相同：解答计划写「{}」，本章写「{}」；把本章 question 改成计划里的写法，或同时修改解答计划的 question",
            question["question"].as_str().unwrap_or_default(), chapter["question"].as_str().unwrap_or_default()));
    }
    let answer = &chapter["answer"];
    let values = answer["values"].as_array().ok_or("章节具体答案无效")?;
    let fixed_values = question["values"]
        .as_array()
        .ok_or("解答计划答案字段无效")?;
    if answer["status"] == "ANSWERED" && values.len() != fixed_values.len() {
        return Err("章节仍缺固定答案字段，不能标记已回答".into());
    }
    // 计划字段全给了却标「部分解答」，说明问题问的比计划能答的多（真实 624/625：问题含「往哪儿赶」，
    // 计划只有痕迹新旧与去向）。作者核验会在「算不算答完」之间反复推理，两次都耗尽 32768 输出没有结论。
    if answer["status"] == "PARTIAL" && !fixed_values.is_empty() && values.len() == fixed_values.len() {
        return Err("章节已给出解答计划的全部答案字段，却标为部分解答；问题若还有答不上的部分，请收窄问题，或在解答计划里补上对应字段与材料".into());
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
            .ok_or_else(|| {
                // 只说「未引用固定揭示材料」时作者来回改了四轮（风脊站）。点出是哪个字段、引用了什么、
                // 计划允许哪些材料；只用内部 id，不回显材料原文
                let allowed = question["materials"].as_array().unwrap().iter()
                    .filter_map(|material| material["id"].as_str()).collect::<Vec<_>>().join("、");
                format!("章节答案「{}」引用的材料 {} 不是解答计划为这个问题指定的材料（计划指定：{allowed}）；请改为引用计划里的材料，或修改解答计划",
                    value["key"].as_str().unwrap_or_default(), value["findingId"].as_str().unwrap_or("（空）"))
            })?;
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
    // 计划里的字段本章材料已经写明，答案却漏了它还标部分解答（风脊站第二章漏了「字迹换了个人写」）：
    // 核验在「算不算答完」上推理到输出上限两次都没有结论。本地直接点出漏的字段。
    let reachable_text = objectives.iter().map(|o| &o["authoredFinding"]["content"])
        .chain(prior_findings.iter().map(|finding| &finding["content"]))
        .filter_map(Value::as_str).collect::<Vec<_>>();
    if let Some(missed) = fixed_values.iter().find(|fixed| {
        !values.iter().any(|value| value["key"] == fixed["key"])
            && fixed["value"].as_str().is_some_and(|text| !text.trim().is_empty()
                && reachable_text.iter().any(|content| content.contains(text)))
    }) {
        return Err(format!("解答计划的「{}」在本章材料里已经写明，本章答案却没写：把它写进 values（引用写明它的材料）；问题里材料答不了的部分请收窄问题",
            missed["key"].as_str().unwrap_or_default()));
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
        // 书名就写在本章材料里，却说「尚未取得」：点出漏写的字段（风脊站核验为此推理到输出上限）
        let error = validate_plan_chapter(Some(&plan), &partial, &objectives, &locations).unwrap_err();
        assert!(error.contains("「book」在本章材料里已经写明"), "{error}");
        // 字段全给了还标部分解答：问题问多了，本地先拦下，不送去核验
        let mut overasked = chapter.clone();
        overasked["answer"]["status"] = json!("PARTIAL");
        overasked["answer"]["remainingUnknowns"] = json!(["今天往哪儿赶还没定"]);
        let error = validate_plan_chapter(Some(&plan), &overasked, &objectives, &locations).unwrap_err();
        assert!(error.contains("收窄问题"), "{error}");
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
        // 计划指定的材料这一章没调查、前面也没取得：直接说本章答不了，把问题挪到调查那份材料的章节
        let mut elsewhere = objectives.clone();
        elsewhere[0]["authoredFinding"]["id"] = json!("other-site");
        let error = validate_plan_chapter(Some(&plan), &chapter, &elsewhere, &locations).unwrap_err();
        assert!(error.contains("本章答不了这个问题") && error.contains("本章去掉 questionId"), "{error}");
    }

    /// 真实调用 584 的两种改写：标点不同、轻微缩写；quote 是材料原句。
    fn drifted_draft() -> Value {
        let material = "靠东边石墙下有一只半大的羊羔趴着不动，耳朵耷拉。靠近水的一圈泥地被踩得稀烂。";
        let answer = |quote_lamb: &str| json!({"version":1,"questionId":"pen","status":"ANSWERED","remainingUnknowns":[],"values":[
            {"key":"lamb","label":"羊羔","value":"一只半大的羊羔趴着不动、耳朵耷拉","findingId":"pen-check","quote":quote_lamb},
            {"key":"mud","label":"泥地","value":"近水一圈泥地被踩得稀烂","findingId":"pen-check","quote":"靠近水的一圈泥地被踩得稀烂"}]});
        json!({
            "locations":[{"name":"羊圈"}],
            "world":{"answerPlan":{"version":1,"questions":[{"id":"pen","question":"羊圈怎么样？",
                "values":[{"key":"lamb","label":"羊羔","value":"一只半大的羊羔趴着不动、耳朵耷拉"},
                          {"key":"mud","label":"泥地","value":"近水一圈泥地被踩得稀烂"}],
                "materials":[{"id":"pen-check","title":"羊圈","content":material,"locationName":"羊圈"}]}]}},
            "initialQuest":{"chapter":{"answer":answer("有一只半大的羊羔趴着不动，耳朵耷拉")},
                "nextQuest":{"chapter":{"answer":answer("有一只半大的羊羔趴着不动，耳朵耷拉")},"nextQuest":null}}
        })
    }

    #[test]
    fn drifted_values_align_to_their_verbatim_quotes_everywhere() {
        let mut d = drifted_draft();
        assert!(parse_answer_plan(&d).is_err());
        assert_eq!(align_answer_values_to_quotes(&mut d), 2);
        parse_answer_plan(&d).unwrap();
        let lamb = "有一只半大的羊羔趴着不动，耳朵耷拉";
        assert_eq!(d["world"]["answerPlan"]["questions"][0]["values"][0]["value"], lamb);
        for chapter in ["/initialQuest/chapter", "/initialQuest/nextQuest/chapter"] {
            assert_eq!(d.pointer(chapter).unwrap()["answer"]["values"][0]["value"], lamb);
            assert_eq!(d.pointer(chapter).unwrap()["answer"]["values"][1]["value"], "靠近水的一圈泥地被踩得稀烂");
        }
        assert_eq!(align_answer_values_to_quotes(&mut d), 0, "already verbatim values are untouched");
    }

    #[test]
    fn alignment_refuses_ungrounded_or_conflicting_quotes() {
        // quote 不在材料里：不改
        let mut d = drifted_draft();
        d["initialQuest"]["nextQuest"]["chapter"]["answer"]["values"][0]["quote"] = json!("羊羔已经病了");
        d["initialQuest"]["chapter"]["answer"]["values"][0]["quote"] = json!("羊羔已经病了");
        assert_eq!(align_answer_values_to_quotes(&mut d), 1);
        assert_eq!(d["world"]["answerPlan"]["questions"][0]["values"][0]["value"], "一只半大的羊羔趴着不动、耳朵耷拉");
        assert!(parse_answer_plan(&d).is_err());
        // 两章 quote 不一致：不改
        let mut d = drifted_draft();
        d["initialQuest"]["nextQuest"]["chapter"]["answer"]["values"][0]["quote"] = json!("耳朵耷拉");
        assert_eq!(align_answer_values_to_quotes(&mut d), 1);
        assert!(parse_answer_plan(&d).is_err());
        // 章节值与计划值不一致：不改
        let mut d = drifted_draft();
        d["initialQuest"]["chapter"]["answer"]["values"][1]["value"] = json!("泥地很烂");
        assert_eq!(align_answer_values_to_quotes(&mut d), 1);
        assert_eq!(d["world"]["answerPlan"]["questions"][0]["values"][1]["value"], "近水一圈泥地被踩得稀烂");
        // 没有任何章节引用：不改
        let mut d = drifted_draft();
        d["initialQuest"] = Value::Null;
        assert_eq!(align_answer_values_to_quotes(&mut d), 0);
    }

    #[test]
    fn a_mistyped_quote_is_replaced_by_its_verbatim_value() {
        let mut d = json!({
            "world":{},
            "initialQuest":{"objectives":[{"authoredFinding":{"id":"grass","content":"草叶还带着一点湿气，不像放了好几天的样子。"}}],
                "chapter":{"answer":{"values":[
                    {"key":"when","value":"不像放了好几天的样子","findingId":"grass","quote":"不像放了好几年的样子"},
                    {"key":"ok","value":"湿气","findingId":"grass","quote":"还带着一点湿气"},
                    {"key":"bad","value":"放了三天","findingId":"grass","quote":"放了三天了"}]}},
                "nextQuest":null}
        });
        assert_eq!(repair_quotes_from_values(&mut d), 1);
        let values = &d["initialQuest"]["chapter"]["answer"]["values"];
        assert_eq!(values[0]["quote"], "不像放了好几天的样子");
        assert_eq!(values[1]["quote"], "还带着一点湿气", "a correct quote is untouched");
        assert_eq!(values[2]["quote"], "放了三天了", "a value missing from the material is left for validation to reject");
    }

    #[test]
    fn dangling_question_ids_are_dropped_only_when_there_is_no_plan() {
        let answer = json!({"version":1,"questionId":"lamb-trail","status":"PARTIAL","values":[],"remainingUnknowns":["去向未知"]});
        let mut d = json!({"world":{},"initialQuest":{"chapter":{"answer":answer},"nextQuest":{"chapter":{"answer":answer},"nextQuest":null}}});
        assert_eq!(drop_question_ids_without_plan(&mut d), 2);
        assert!(d.pointer("/initialQuest/chapter/answer/questionId").is_none());
        assert!(d.pointer("/initialQuest/nextQuest/chapter/answer/questionId").is_none());
        assert_eq!(d["initialQuest"]["chapter"]["answer"]["status"], "PARTIAL");
        let mut planned = drifted_draft();
        assert_eq!(drop_question_ids_without_plan(&mut planned), 0);
        assert_eq!(planned["initialQuest"]["chapter"]["answer"]["questionId"], "pen");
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
