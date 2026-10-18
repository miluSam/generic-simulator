//! A continuation's private answer plan belongs to its pinned world version.
//! It is never loaded from mutable Worldbook or copied to a player projection.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

#[derive(Clone, Debug)]
pub(crate) struct ChapterAnswerSource {
    worldbook_id: i64,
    version_id: i64,
    raw_definition: String,
    plan: Option<Value>,
}

fn read_definition(db: &Connection, world: i64, version: i64) -> Result<String, String> {
    db.query_row(
        "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
        params![version, world],
        |row| row.get(0),
    )
    .optional()
    .map_err(|_| "读取续章解答作者版本失败")?
    .ok_or_else(|| "续章缺少本世界的有效作者版本".into())
}

impl ChapterAnswerSource {
    pub(crate) fn plan(&self) -> Option<&Value> {
        self.plan.as_ref()
    }

    pub(crate) fn validate_baseline(&self, db: &Connection) -> Result<(), String> {
        if read_definition(db, self.worldbook_id, self.version_id)? != self.raw_definition {
            return Err("续章生成期间作者版本已变化，本轮未保存".into());
        }
        Ok(())
    }
}

pub(crate) fn load(
    db: &Connection,
    worldbook_id: i64,
    version_id: Option<i64>,
) -> Result<Option<ChapterAnswerSource>, String> {
    // Legacy states without a pinned version retain their old no-plan behavior.
    // Never fall back to the current Worldbook row or borrow another version.
    let Some(version_id) = version_id else {
        return Ok(None);
    };
    if worldbook_id <= 0 || version_id <= 0 {
        return Err("续章作者版本来源无效".into());
    }
    let raw_definition = read_definition(db, worldbook_id, version_id)?;
    let raw: Value = serde_json::from_str(&raw_definition).map_err(|_| "续章作者版本原稿无效")?;
    if !raw.is_object() || raw.get("world").is_some_and(|world| !world.is_object()) {
        return Err("续章作者版本原稿无效".into());
    }
    let plan = crate::services::world_answer_plan::parse_answer_plan(&raw)?;
    Ok(Some(ChapterAnswerSource {
        worldbook_id,
        version_id,
        raw_definition,
        plan,
    }))
}

/// 解答计划里被本分支续章核验否决过的固定内容：章节必须逐字沿用的调查材料原文或答案值，核验却
/// 指它越界（白鸥角灯塔：材料「字迹是鲁伯的」、固定答案「撕页的人：鲁伯」，第二章两次、第三章一次
/// 被拒，每次一百多秒）。固定内容改不了，再写多少遍都会被拒；这个问题此后不再交给作者，章节按自己
/// 的调查材料写，仍经完整核验。作者版本本身不变。
impl ChapterAnswerSource {
    pub(crate) fn without_rejected_questions(mut self, db: &Connection, branch_id: i64) -> Result<Self, String> {
        let Some(plan) = self.plan.as_mut() else { return Ok(self) };
        let mut statement = db
            .prepare(
                "SELECT response FROM LlmCallLog WHERE worldbookId=?1 AND worldbookVersionId=?2 AND branchId=?3
                 AND worldSkillModuleKey='AUTHORING_REVIEW' AND skillKey='story.authoring_evidence_review'
                 AND errorType='AUTHORING_REVIEW_REJECTED' AND response IS NOT NULL",
            )
            .map_err(|_| "读取续章核验记录失败")?;
        let quotes = statement
            .query_map(params![self.worldbook_id, self.version_id, branch_id], |row| row.get::<_, String>(0))
            .map_err(|_| "读取续章核验记录失败")?
            .filter_map(Result::ok)
            .filter_map(|response| serde_json::from_str::<Value>(&response).ok())
            .flat_map(|verdict| verdict["issues"].as_array().cloned().unwrap_or_default())
            .filter_map(|issue| {
                let path = issue["path"].as_str()?;
                let fixed = path.ends_with("/authoredFinding/content")
                    || (path.contains("/chapter/answer/values/") && path.ends_with("/value"));
                fixed.then(|| issue["quote"].as_str().map(|quote| quote.trim().to_string())).flatten()
            })
            .filter(|quote| quote.chars().count() >= 2)
            .collect::<Vec<_>>();
        if quotes.is_empty() {
            return Ok(self);
        }
        let rejected = |question: &Value| {
            quotes.iter().any(|quote| {
                question["materials"].as_array().into_iter().flatten()
                    .any(|material| quote.chars().count() >= 4 && material["content"].as_str().is_some_and(|text| text.contains(quote.as_str())))
                    || question["values"].as_array().into_iter().flatten()
                        .any(|value| value["value"].as_str() == Some(quote.as_str()))
            })
        };
        if let Some(questions) = plan["questions"].as_array_mut() {
            questions.retain(|question| !rejected(question));
            if questions.is_empty() {
                self.plan = None;
            }
        }
        Ok(self)
    }
}

pub(crate) fn append_private_plan(context: &mut Value, plan: Option<&Value>) -> Result<(), String> {
    if let Some(plan) = plan {
        context
            .as_object_mut()
            .ok_or("续章作者资料格式无效")?
            .insert("authorPrivateAnswerPlan".into(), plan.clone());
    }
    Ok(())
}

#[cfg(test)]
#[path = "chapter_answer_source_tests.rs"]
mod tests;
