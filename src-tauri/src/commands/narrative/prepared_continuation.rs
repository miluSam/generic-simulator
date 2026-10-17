//! 后台预备下一章：章节结束后先按默认路线（不写想法、不换阶段玩法、当前时间线）生成并核验下一章，
//! 但不提交；玩家点击「开启下一段」时，若这次实际要发出的写作请求与预备时逐字相同，就复用预备结果，
//! 跳过写作与作者核验两次调用，其余结构校验、基线核对与提交事务照常执行。
//!
//! 是否匹配不靠列举“哪些输入可能变化”，而是比较完整写作请求（系统与用户提示、参数、模型、
//! 作者来源与方向、阶段版本）。玩家写了想法、换了阶段玩法、继续探索改变了时间线、读档或切换时间线，
//! 请求都会不同，于是照常重新生成；预备结果只会被同一请求取用，不会出现在别的路线上。

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    models::GenerateNarrativeTurnInput,
    services::world_runtime::{PreparedWorldRuntimeSkill, RuntimeExecutionResult},
};

/// 预备运行在提交前停下时返回的内部标记；只在预备命令内部识别，不会显示给玩家。
pub(super) const PREPARED: &str = "CONTINUATION_PREPARED";

/// 预备只走默认路线：带想法、阶段玩法或修订的续章本来就要等玩家明确选择。
pub(super) fn validate_preparation_input(input: &GenerateNarrativeTurnInput) -> Result<(), String> {
    if !super::story_continuation::is_continuation(input) {
        return Err("只能预备下一章".into());
    }
    if input.custom_input.as_deref().is_some_and(|direction| !direction.trim().is_empty())
        || input.continuation_worldbook_version_id.is_some()
        || input.continuation_revision_call_id.is_some()
    {
        return Err("预备下一章只用默认路线，不带想法、阶段玩法或修订".into());
    }
    Ok(())
}

/// 本次实际要发给写手的完整请求。两次运行得到相同文本，说明写手看到的一切都相同。
pub(super) fn writer_request(
    prepared: &PreparedWorldRuntimeSkill,
    origin: &Value,
    input: &GenerateNarrativeTurnInput,
) -> String {
    let model = prepared.selected_model.as_ref();
    json!({
        "system": prepared.rendered_system_prompt,
        "user": prepared.rendered_user_prompt,
        "params": prepared.params,
        "skill": [prepared.skill_key.as_str(), &prepared.skill_version.to_string()],
        "module": [prepared.world_skill_module_key.as_str(), &prepared.world_skill_module_version_id.to_string()],
        "model": model.map(|m| json!([m.name, m.api_url, m.provider, m.protocol])),
        "origin": origin,
        "direction": input.custom_input.as_deref().map(str::trim).unwrap_or_default(),
        "stage": input.continuation_worldbook_version_id,
    })
    .to_string()
}

fn result_value(result: &RuntimeExecutionResult) -> Value {
    json!({
        "data": result.data, "rawContent": result.raw_content,
        "system": result.rendered_system_prompt, "user": result.rendered_user_prompt,
        "skillKey": result.skill_key, "skillVersion": result.skill_version,
        "modelName": result.model_name, "providerName": result.provider_name,
        "packId": result.world_skill_pack_id, "moduleKey": result.world_skill_module_key,
        "moduleVersionId": result.world_skill_module_version_id,
        "metaSkillKey": result.generated_from_meta_skill_key, "metaSkillVersion": result.generated_from_meta_skill_version,
    })
}

fn result_from(value: &Value, writer_call_id: i64) -> Option<RuntimeExecutionResult> {
    let text = |key: &str| value[key].as_str().map(str::to_string);
    Some(RuntimeExecutionResult {
        data: value.get("data")?.clone(),
        raw_content: text("rawContent")?,
        // 结果里的 error_message 会作为本轮提示显示给玩家；复用说明只写进调用记录的提示文本
        rendered_system_prompt: format!(
            "[复用后台预备的下一章（调用记录 {writer_call_id}），本次未再调用模型]\n{}", text("system")?),
        rendered_user_prompt: text("user")?,
        skill_key: text("skillKey")?,
        skill_version: value["skillVersion"].as_i64()?,
        model_name: text("modelName")?,
        provider_name: text("providerName"),
        // 用量已记在预备时那条调用记录上；提交时的记录不再重复计数
        input_tokens: None,
        output_tokens: None,
        latency_ms: 0,
        error_type: None,
        error_message: None,
        world_skill_pack_id: value["packId"].as_i64(),
        world_skill_module_key: text("moduleKey"),
        world_skill_module_version_id: value["moduleVersionId"].as_i64(),
        generated_from_meta_skill_key: text("metaSkillKey"),
        generated_from_meta_skill_version: value["metaSkillVersion"].as_i64(),
    })
}

pub(super) struct Reused {
    pub result: RuntimeExecutionResult,
    pub review_call_id: i64,
}

/// 只取与本次请求逐字相同的那一份，取出即删除；不同就留着（可能是另一条路线的），由下次预备覆盖。
pub(super) fn take(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    request: &str,
) -> Result<Option<Reused>, String> {
    let row: Option<(String, i64, i64)> = connection
        .query_row(
            "SELECT result, reviewCallId, writerCallId FROM PreparedContinuation
             WHERE branchId=?1 AND worldbookId=?2 AND writerRequest=?3",
            params![branch_id, worldbook_id, request],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| "读取预备的下一章失败")?;
    let Some((result, review_call_id, writer_call_id)) = row else {
        return Ok(None);
    };
    connection
        .execute("DELETE FROM PreparedContinuation WHERE branchId=?1", [branch_id])
        .map_err(|_| "清除已取用的预备章节失败")?;
    let value: Value = serde_json::from_str(&result).map_err(|_| "预备的下一章记录已损坏")?;
    Ok(result_from(&value, writer_call_id).map(|result| Reused { result, review_call_id }))
}

/// 保存预备结果，并把这次写作调用照常记入调用日志（它确实发生并计费了）。
#[allow(clippy::too_many_arguments)]
pub(super) fn store(
    connection: &mut Connection,
    worldbook_id: i64,
    worldbook_version_id: Option<i64>,
    branch_id: i64,
    head_node_id: Option<i64>,
    request: &str,
    result: &RuntimeExecutionResult,
    review_call_id: i64,
) -> Result<(), String> {
    let transaction = connection.transaction().map_err(|_| "保存预备章节失败")?;
    transaction
        .execute(
            r#"INSERT INTO LlmCallLog (
                worldbookId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
                skillKey, skillVersion, modelName, providerName, skill, response,
                inputTokens, outputTokens, latencyMs, errorType, errorMessage,
                generatedFromMetaSkillKey, generatedFromMetaSkillVersion, branchId, createdAt
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,NULL,?15,?16,?17,?18,CURRENT_TIMESTAMP)"#,
            params![
                worldbook_id, worldbook_version_id, result.world_skill_pack_id,
                result.world_skill_module_key.as_deref(), result.world_skill_module_version_id,
                result.skill_key.as_str(), result.skill_version, result.model_name.as_str(),
                result.provider_name.as_deref(),
                format!("{}\n\n{}", result.rendered_system_prompt, result.rendered_user_prompt),
                result.raw_content.as_str(), result.input_tokens, result.output_tokens, result.latency_ms,
                "后台预备的下一章：已通过作者核验，等玩家开启时复用；未提交剧情",
                result.generated_from_meta_skill_key.as_deref(), result.generated_from_meta_skill_version,
                branch_id,
            ],
        )
        .map_err(|_| "记录预备章节的写作调用失败")?;
    let writer_call_id = transaction.last_insert_rowid();
    transaction
        .execute(
            "INSERT OR REPLACE INTO PreparedContinuation
             (branchId, worldbookId, headNodeId, writerRequest, result, reviewCallId, writerCallId)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![branch_id, worldbook_id, head_node_id, request,
                result_value(result).to_string(), review_call_id, writer_call_id],
        )
        .map_err(|_| "保存预备章节失败")?;
    transaction.commit().map_err(|_| "保存预备章节失败")?;
    Ok(())
}

/// 当前时间线是否有一份可直接用的预备章节（只看头节点；真正能否复用仍由点击时的请求比对决定）。
pub(super) fn ready_for_head(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    head_node_id: Option<i64>,
) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT 1 FROM PreparedContinuation WHERE branchId=?1 AND worldbookId=?2 AND headNodeId IS ?3",
            params![branch_id, worldbook_id, head_node_id],
            |_| Ok(()),
        )
        .optional()
        .map(|found| found.is_some())
        .map_err(|_| "读取预备章节状态失败".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> GenerateNarrativeTurnInput {
        serde_json::from_value(json!({"worldbookId":1,"branchId":2,"mode":"CONTINUE_STORY"})).unwrap()
    }

    fn prepared() -> PreparedWorldRuntimeSkill {
        PreparedWorldRuntimeSkill {
            world_skill_pack_id: 0, world_skill_module_key: "STORY_CONTINUATION".into(), world_skill_module_version_id: 0,
            skill_key: "story.continuation".into(), skill_version: 1,
            rendered_system_prompt: "作者系统".into(), rendered_user_prompt: "当前分支资料".into(),
            params: Some(json!({"max_tokens":8192})), selected_model: None,
            generated_from_meta_skill_key: None, generated_from_meta_skill_version: None,
        }
    }

    fn result() -> RuntimeExecutionResult {
        RuntimeExecutionResult {
            data: json!({"prose":"新的一章"}), raw_content: "{\"prose\":\"新的一章\"}".into(),
            rendered_system_prompt: "作者系统".into(), rendered_user_prompt: "当前分支资料".into(),
            skill_key: "story.continuation".into(), skill_version: 1, model_name: "m".into(), provider_name: None,
            input_tokens: Some(12000), output_tokens: Some(900), latency_ms: 38000, error_type: None, error_message: None,
            world_skill_pack_id: None, world_skill_module_key: Some("STORY_CONTINUATION".into()),
            world_skill_module_version_id: None, generated_from_meta_skill_key: None, generated_from_meta_skill_version: None,
        }
    }

    #[test]
    fn only_the_default_route_is_prepared() {
        validate_preparation_input(&input()).unwrap();
        for (key, value) in [("customInput", json!("想去北坡")), ("continuationWorldbookVersionId", json!(3)),
            ("continuationRevisionCallId", json!(9)), ("mode", json!("CHOICE"))] {
            let mut raw = json!({"worldbookId":1,"branchId":2,"mode":"CONTINUE_STORY"});
            raw[key] = value;
            assert!(validate_preparation_input(&serde_json::from_value(raw).unwrap()).is_err(), "{key}");
        }
        let mut blank: GenerateNarrativeTurnInput = input();
        blank.custom_input = Some("   ".into());
        validate_preparation_input(&blank).unwrap();
    }

    #[test]
    fn any_difference_in_what_the_writer_would_see_changes_the_request() {
        let origin = json!({"headNodeId":420});
        let base = writer_request(&prepared(), &origin, &input());
        assert_eq!(base, writer_request(&prepared(), &origin, &input()));
        let mut moved = prepared();
        moved.rendered_user_prompt = "玩家又走了一步后的资料".into();
        assert_ne!(base, writer_request(&moved, &origin, &input()));
        assert_ne!(base, writer_request(&prepared(), &json!({"headNodeId":421}), &input()));
        let mut idea = input();
        idea.custom_input = Some("想去北坡".into());
        assert_ne!(base, writer_request(&prepared(), &origin, &idea));
        let mut stage = input();
        stage.continuation_worldbook_version_id = Some(3);
        assert_ne!(base, writer_request(&prepared(), &origin, &stage));
    }

    #[test]
    fn a_stored_chapter_is_reused_once_and_only_for_the_identical_request() {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        store(&mut db, 1, Some(5), 2, Some(420), "请求A", &result(), 77).unwrap();
        let logged: (Option<i64>, Option<String>) = db.query_row(
            "SELECT outputTokens, errorType FROM LlmCallLog ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(logged, (Some(900), None), "the real call is logged once, at preparation");
        assert!(ready_for_head(&db, 1, 2, Some(420)).unwrap());
        assert!(!ready_for_head(&db, 1, 2, Some(421)).unwrap());
        assert!(take(&db, 1, 2, "请求B").unwrap().is_none(), "a different route never gets the prepared chapter");
        assert!(take(&db, 1, 3, "请求A").unwrap().is_none(), "another timeline never gets it");
        let reused = take(&db, 1, 2, "请求A").unwrap().unwrap();
        assert_eq!(reused.review_call_id, 77);
        assert_eq!(reused.result.data, json!({"prose":"新的一章"}));
        assert_eq!((reused.result.input_tokens, reused.result.output_tokens, reused.result.latency_ms), (None, None, 0));
        assert!(reused.result.error_message.is_none(), "nothing extra is shown to the player");
        assert!(reused.result.rendered_system_prompt.starts_with("[复用后台预备的下一章"));
        assert!(take(&db, 1, 2, "请求A").unwrap().is_none(), "used once");
        // 新的预备覆盖旧的
        store(&mut db, 1, Some(5), 2, Some(430), "请求C", &result(), 78).unwrap();
        store(&mut db, 1, Some(5), 2, Some(431), "请求D", &result(), 79).unwrap();
        assert!(take(&db, 1, 2, "请求C").unwrap().is_none());
        assert_eq!(take(&db, 1, 2, "请求D").unwrap().unwrap().review_call_id, 79);
    }
}
