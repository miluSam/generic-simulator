//! A fixed author's public opening setup, usable only before this branch has
//! any history. Never read globalState or a world's newer mutable definition.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::services::world_runtime::RuntimeExecutionResult;

pub(super) const FALLBACK_NOTICE: &str =
    "以下为作者设定的起始处境；AI 开场未获确认，任务尚未推进。";

#[derive(Clone, Debug, PartialEq)]
struct OpeningState {
    id: i64,
    version_id: Option<i64>,
    scene: Option<String>,
    task: Option<String>,
    time: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct InitialPublicSetup {
    world_id: i64,
    branch_id: i64,
    state: OpeningState,
    raw_definition: String,
    projection: Value,
}

impl InitialPublicSetup {
    pub(super) fn projection(&self) -> Value {
        self.projection.clone()
    }

    /// Present the already captured public source, never the rejected candidate.
    /// This only decorates an existing no-op fallback; it grants no commit path.
    pub(super) fn present_fallback(
        &self,
        fallback: &mut RuntimeExecutionResult,
    ) -> Result<(), String> {
        let data = &mut fallback.data;
        let marker = &data["mechanicalFallback"];
        if fallback.model_name != "local-mechanical-fallback"
            || fallback.provider_name.as_deref() != Some("local")
            || marker["source"] != "LOCAL_MECHANICAL_REVIEW_FALLBACK"
            || marker["actionCompleted"] != false
            || marker["objectiveEvidence"] != false
            || marker["review"]["accepted"] != false
            || marker["review"]["fallback"] != true
            || data["stateProposal"] != json!({"entities":[],"relations":[]})
            || data["currentScene"].as_str() != self.state.scene.as_deref()
            || data["currentTask"].as_str() != self.state.task.as_deref()
        {
            return Err("开场资料只能呈现在已确认未执行的本地回退中".into());
        }
        let scene = self.state.scene.as_deref().unwrap_or("");
        let text = self.projection["text"]
            .as_str()
            .ok_or("开场公开资料缺少原文")?;
        data["prose"] = json!(format!(
            "起始处境（作者设定）\n\n{text}\n\n当前位置：{scene}。可从当前可用行动继续。"
        ));
        data["summary"] = json!(format!(
            "显示作者设定的起始处境；当前位置为{scene}，未执行新的行动，任务未推进。"
        ));
        data["mechanicalFallback"]["initialPublicSetup"] = json!({
            "version":1,"text":text,"source":self.projection["source"],
            "phase":self.projection["phase"],"claimScope":self.projection["claimScope"],
            "isActionResult":false,
        });
        // The local audit must describe the same local result that is saved.
        // The remote writer's raw response remains in its separate call audit.
        fallback.raw_content = data.to_string();
        Ok(())
    }

    pub(super) fn validate_baseline(&self, db: &Connection) -> Result<(), String> {
        let current = load(
            db,
            self.world_id,
            self.branch_id,
            self.state.version_id,
            self.state.scene.as_deref().unwrap_or(""),
            self.state.task.as_deref().unwrap_or(""),
        )?;
        if current.as_ref() != Some(self) {
            return Err("开场公开资料或初始状态已变化，本轮未保存".into());
        }
        Ok(())
    }
}

pub(super) fn load(
    db: &Connection,
    world_id: i64,
    branch_id: i64,
    expected_version: Option<i64>,
    current_scene: &str,
    current_task: &str,
) -> Result<Option<InitialPublicSetup>, String> {
    let (head, snapshot): (Option<i64>, Option<i64>) = db.query_row(
        "SELECT headNodeId, sourceSnapshotId FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2",
        params![branch_id, world_id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(|_| "读取开场分支来源失败")?
        .ok_or("开场分支不存在或归属不符")?;
    let has_history: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM NarrativeNode WHERE branchId=?1
            OR (worldbookId=?2 AND branchId IS NULL))",
            params![branch_id, world_id],
            |row| row.get(0),
        )
        .map_err(|_| "读取开场历史边界失败")?;
    if head.is_some() || snapshot.is_some() || has_history {
        return Ok(None);
    }
    // Legacy branchless state is not proof that this branch is at the opening.
    // Multiple states without a node are also insufficient to claim initial time.
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM SimulationState WHERE worldbookId=?1 AND branchId=?2",
            params![world_id, branch_id],
            |row| row.get(0),
        )
        .map_err(|_| "读取开场状态边界失败")?;
    if count != 1 {
        return Ok(None);
    }
    let state = db
        .query_row(
            "SELECT id,worldbookVersionId,currentScene,currentTask,currentTime FROM SimulationState
         WHERE worldbookId=?1 AND branchId=?2",
            params![world_id, branch_id],
            |row| {
                Ok(OpeningState {
                    id: row.get(0)?,
                    version_id: row.get(1)?,
                    scene: row.get(2)?,
                    task: row.get(3)?,
                    time: row.get(4)?,
                })
            },
        )
        .map_err(|_| "读取开场状态失败")?;
    if state.version_id != expected_version
        || state.scene.as_deref().map(str::trim) != Some(current_scene.trim())
        || state.task.as_deref().map(str::trim) != Some(current_task.trim())
    {
        return Err("读取期间开场状态已变化，请重新确认当前进度".into());
    }
    let Some(version_id) = state.version_id else {
        return Ok(None);
    };
    let raw: Option<String> = db
        .query_row(
            "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
            params![version_id, world_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| "读取开场固定作者版本失败")?
        .ok_or("开场固定作者版本不存在或归属不符")?;
    let Some(raw_definition) = raw else {
        return Ok(None);
    };
    // Old imports without a structured public setup receive no invented value.
    let Ok(definition) = serde_json::from_str::<Value>(&raw_definition) else {
        return Ok(None);
    };
    let initial = &definition["initialState"];
    let Some(text) = initial["taskContext"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
    else {
        return Ok(None);
    };
    if initial["location"].as_str().map(str::trim) != Some(current_scene.trim())
        || initial["task"].as_str().map(str::trim) != Some(current_task.trim())
    {
        return Ok(None);
    }
    // The same initial time policy as creation; no old setup after clock changes.
    let initial_time = definition["world"]["timeScale"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("按场景推进");
    if state.time.as_deref().map(str::trim) != Some(initial_time) {
        return Ok(None);
    }
    let projection = json!({
        "text":text, "phase":"INITIAL_OPENING", "claimScope":"PUBLIC_AUTHOR_INITIAL_SETUP",
        "mechanicalAuthority":false, "isActionResult":false,
        "source":{"worldbookId":world_id,"branchId":branch_id,"worldbookVersionId":version_id,
            "stateId":state.id,"path":"/initialState/taskContext"},
        "boundary":"作者指定的初始公开处境可支持其中的开场道具和处境描写，保留条件与未知；不得覆盖明确的当前状态、持有关系与授权效果，也不代表已执行调查或完成目标。"
    });
    Ok(Some(InitialPublicSetup {
        world_id,
        branch_id,
        state,
        raw_definition,
        projection,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        let db = crate::db::open_ephemeral_database().unwrap();
        db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'档案室','TEMPLATE_JSON','{\"initialState\":{\"taskContext\":\"MUTABLE_NEW_WORLD\"}}')",[]).unwrap();
        db.execute(
            "INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(7,1,'main','主线')",
            [],
        )
        .unwrap();
        let definition = json!({"world":{"timeScale":"上午","worldSecrets":["PRIVATE_SECRET"]},
            "initialState":{"location":"整理桌","task":"查编号",
                "taskContext":"  眼前有一盒旧录音带，但编号尚未读出。先问同事。\n不要提前翻柜。  "},
            "initialQuest":{"chapter":{"resolution":"FUTURE_ANSWER"}}});
        for (id, world, version, raw) in [
            (11, 1, 1, definition.to_string()),
            (
                12,
                1,
                2,
                json!({"initialState":{"taskContext":"NEW_VERSION"}}).to_string(),
            ),
            (
                13,
                2,
                1,
                json!({"initialState":{"taskContext":"FOREIGN_WORLD"}}).to_string(),
            ),
        ] {
            db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(?1,?2,?3,'档案室','TEMPLATE_JSON',?4)",params![id,world,version,raw]).unwrap();
        }
        db.execute("INSERT INTO SimulationState(id,worldbookId,branchId,worldbookVersionId,currentScene,currentTask,currentTime,globalState) VALUES(31,1,7,11,'整理桌','查编号','上午','{\"taskContext\":\"STALE_GLOBAL_SETUP\",\"worldSecrets\":[\"GLOBAL_SECRET\"]}')",[]).unwrap();
        db
    }

    fn source(db: &Connection) -> Result<Option<InitialPublicSetup>, String> {
        load(db, 1, 7, Some(11), "整理桌", "查编号")
    }

    fn local_fallback(kind: &str) -> RuntimeExecutionResult {
        let mut data = crate::services::narrative_mechanics::safe_local_fallback(
            None,
            &Default::default(),
            "整理桌",
            "查编号",
            "上午",
            false,
        )
        .unwrap();
        data["mechanicalFallback"]["review"] = json!({
            "accepted":false,"decisionKind":kind,"fallback":true,"contract":"MECHANICAL_REVIEW"
        });
        RuntimeExecutionResult {
            raw_content: data.to_string(),
            data,
            rendered_system_prompt: "本地未执行回退".into(),
            rendered_user_prompt: "宿主核验结果".into(),
            skill_key: "story.mechanical_fallback".into(),
            skill_version: 1,
            model_name: "local-mechanical-fallback".into(),
            provider_name: Some("local".into()),
            input_tokens: Some(0),
            output_tokens: Some(0),
            latency_ms: 0,
            error_type: None,
            error_message: None,
            world_skill_pack_id: None,
            world_skill_module_key: Some("LOCAL_MECHANICAL_REVIEW_FALLBACK".into()),
            world_skill_module_version_id: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        }
    }

    #[test]
    fn rejected_uncertain_and_unavailable_openings_keep_exact_source_and_noop_contract() {
        let db = fixture();
        let setup = source(&db).unwrap().unwrap();
        let changes: i64 = db
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap();
        for kind in ["REPORTED_VIOLATION", "LOW_CONFIDENCE", "UNAVAILABLE"] {
            let mut local = local_fallback(kind);
            let original = local.data.clone();
            setup.present_fallback(&mut local).unwrap();
            assert!(local.data["prose"]
                .as_str()
                .unwrap()
                .contains(setup.projection["text"].as_str().unwrap()));
            assert!(local.data["prose"]
                .as_str()
                .unwrap()
                .ends_with("当前位置：整理桌。可从当前可用行动继续。"));
            for secret in [
                "PRIVATE_SECRET",
                "FUTURE_ANSWER",
                "GLOBAL_SECRET",
                "NEW_VERSION",
                "FOREIGN_WORLD",
            ] {
                assert!(!local.raw_content.contains(secret));
            }
            for key in [
                "currentScene",
                "currentTask",
                "currentTime",
                "stateProposal",
                "stateDelta",
                "choiceSet",
            ] {
                assert_eq!(local.data[key], original[key], "{kind}/{key}");
            }
            assert_eq!(
                local.data["mechanicalFallback"]["review"],
                original["mechanicalFallback"]["review"]
            );
            assert_eq!(local.data["mechanicalFallback"]["actionCompleted"], false);
            assert_eq!(local.data["mechanicalFallback"]["objectiveEvidence"], false);
            assert_eq!(
                local.data["mechanicalFallback"]["initialPublicSetup"]["source"],
                setup.projection["source"]
            );
            assert_eq!(
                serde_json::from_str::<Value>(&local.raw_content).unwrap(),
                local.data
            );
            assert_eq!(local.model_name, "local-mechanical-fallback");
            assert_eq!(local.input_tokens, Some(0));
            setup.validate_baseline(&db).unwrap();
        }
        assert_eq!(
            db.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            changes
        );
    }

    #[test]
    fn initial_presentation_cannot_convert_remote_or_executed_results_into_local_setup() {
        let db = fixture();
        let setup = source(&db).unwrap().unwrap();
        for variant in 0..6 {
            let mut local = local_fallback("LOW_CONFIDENCE");
            match variant {
                0 => local.model_name = "writer".into(),
                1 => local.data["mechanicalFallback"]["review"]["accepted"] = json!(true),
                2 => local.data["mechanicalFallback"]["actionCompleted"] = json!(true),
                3 => local.data["currentScene"] = json!("另一地点"),
                4 => local.data["currentTask"] = json!("下一任务"),
                5 => local.data["stateProposal"]["entities"] = json!([{"entityKey":"player"}]),
                _ => unreachable!(),
            }
            let before = local.data.clone();
            assert!(setup.present_fallback(&mut local).is_err(), "{variant}");
            assert_eq!(local.data, before);
        }
    }

    #[test]
    fn opening_setup_is_one_whole_public_leaf_from_the_pinned_version() {
        let db = fixture();
        let before: i64 = db
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap();
        let setup = source(&db).unwrap().unwrap();
        let projected = setup.projection();
        assert_eq!(
            projected["text"],
            "  眼前有一盒旧录音带，但编号尚未读出。先问同事。\n不要提前翻柜。  "
        );
        assert_eq!(
            projected["source"],
            json!({"worldbookId":1,"branchId":7,"worldbookVersionId":11,"stateId":31,"path":"/initialState/taskContext"})
        );
        assert_eq!(projected["phase"], "INITIAL_OPENING");
        assert_eq!(projected["mechanicalAuthority"], false);
        for secret in [
            "PRIVATE_SECRET",
            "GLOBAL_SECRET",
            "FUTURE_ANSWER",
            "MUTABLE_NEW_WORLD",
            "NEW_VERSION",
            "FOREIGN_WORLD",
            "STALE_GLOBAL_SETUP",
        ] {
            assert!(!projected.to_string().contains(secret));
        }
        setup.validate_baseline(&db).unwrap();
        assert_eq!(
            db.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            before
        );
    }

    #[test]
    fn history_restoration_and_changed_initial_state_never_reenable_setup() {
        for mutation in [
            "UPDATE NarrativeBranch SET headNodeId=999",
            "UPDATE NarrativeBranch SET sourceSnapshotId=20",
            "INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode) VALUES(1,7,'START','MIXED')",
            "INSERT INTO NarrativeNode(worldbookId,nodeType,mode) VALUES(1,'START','MIXED')",
            "UPDATE SimulationState SET currentTime='次日'",
            "UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.initialState.location','别处') WHERE id=11",
            "INSERT INTO SimulationState(worldbookId,branchId,worldbookVersionId,currentScene,currentTask,currentTime) VALUES(1,7,11,'整理桌','查编号','上午')",
        ] {
            let db=fixture(); let setup=source(&db).unwrap().unwrap();
            db.execute_batch(mutation).unwrap();
            assert!(source(&db).unwrap().is_none(),"{mutation}");
            assert!(setup.validate_baseline(&db).is_err(),"{mutation}");
        }
    }

    #[test]
    fn opening_setup_checks_exact_scope_version_and_complete_author_baseline() {
        let db = fixture();
        let setup = source(&db).unwrap().unwrap();
        assert!(load(&db, 2, 7, Some(11), "整理桌", "查编号").is_err());
        db.execute("UPDATE SimulationState SET worldbookVersionId=13", [])
            .unwrap();
        assert!(load(&db, 1, 7, Some(13), "整理桌", "查编号").is_err());
        assert!(setup.validate_baseline(&db).is_err());
        db.execute("UPDATE SimulationState SET worldbookVersionId=11", [])
            .unwrap();
        db.execute("UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.world.worldSecrets','changed') WHERE id=11",[]).unwrap();
        // Even a private author edit invalidates the captured fixed version;
        // no part of its private value is projected to either model.
        assert!(setup.validate_baseline(&db).is_err());
    }

    #[test]
    fn opening_setup_commit_rechecks_in_place_state_edits_not_only_its_id() {
        for edit in [
            "currentScene='别处'",
            "currentTask='下一任务'",
            "currentTime='次日'",
            "worldbookVersionId=12",
            "id=32",
        ] {
            let db = fixture();
            let setup = source(&db).unwrap().unwrap();
            db.execute_batch(&format!("UPDATE SimulationState SET {edit}"))
                .unwrap();
            assert!(setup.validate_baseline(&db).is_err(), "{edit}");
        }
    }

    #[test]
    fn legacy_missing_public_setup_is_not_invented_or_copied_from_global_state() {
        for raw in [
            "{}",
            "legacy text",
            r#"{"initialState":{"location":"整理桌","task":"查编号","taskContext":null}}"#,
        ] {
            let db = fixture();
            db.execute(
                "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=11",
                [raw],
            )
            .unwrap();
            assert!(source(&db).unwrap().is_none());
        }
        let db = fixture();
        db.execute("UPDATE SimulationState SET branchId=NULL", [])
            .unwrap();
        assert!(source(&db).unwrap().is_none());
    }
}
