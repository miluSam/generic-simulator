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
