//! A fixed author's public opening setup, usable only before this branch has
//! any history. Never read globalState or a world's newer mutable definition.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::services::world_runtime::RuntimeExecutionResult;

pub(super) const FALLBACK_NOTICE: &str =
    "以下为作者设定的起始处境；AI 开场未获确认，任务尚未推进。";
pub(super) const READY_NOTICE: &str = "作者设定的起始处境已显示，可选择当前行动。";

/// This flag chooses presentation only. It never creates an action capability.
pub(super) fn ai_requested(
    mode: Option<&str>,
    has_action: bool,
    continuing: bool,
) -> Result<bool, String> {
    match mode {
        None => Ok(false),
        Some("AUTHOR" | "AI") if !has_action && !continuing => Ok(mode == Some("AI")),
        Some("AUTHOR" | "AI") => Err("开场呈现不能与行动、输入或续章一起提交".into()),
        Some(_) => Err("开场呈现方式无效，只能选择 AUTHOR 或 AI".into()),
    }
}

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
    state_payload: Value,
    projection: Value,
    expansion: Option<Value>,
}

impl InitialPublicSetup {
    pub(super) fn projection(&self) -> Value {
        self.projection.clone()
    }

    pub(super) fn local_result(&self) -> Result<RuntimeExecutionResult, String> {
        let text = self.projection["text"]
            .as_str()
            .ok_or("开场公开资料缺少原文")?;
        let scene = self.state.scene.as_deref().unwrap_or("");
        let mut source = self.projection();
        source["version"] = json!(1);
        source["presentation"] = json!("AUTHOR");
        let data = json!({
            "prose":text,
            "summary":format!("作者设定的起始处境已显示；当前位置为{scene}，尚未执行玩家行动。"),
            "currentScene":scene,"currentTask":self.state.task.as_deref().unwrap_or(""),
            "currentTime":self.state.time.as_deref().unwrap_or(""),
            "choiceSet":[],"stateProposal":{"entities":[],"relations":[]},
            "stateDelta":{"sceneChanged":false,"taskChanged":false,"roundAdvanced":false},
            "initialPublicSetup":source,
        });
        Ok(RuntimeExecutionResult {
            raw_content: data.to_string(),
            data,
            rendered_system_prompt: "直接呈现固定版本作者公开开场；没有模型请求或玩家行动。".into(),
            rendered_user_prompt: self.projection.to_string(),
            skill_key: "story.initial_public_setup".into(),
            skill_version: 1,
            model_name: "local-initial-public-setup".into(),
            provider_name: Some("local".into()),
            input_tokens: Some(0),
            output_tokens: Some(0),
            latency_ms: 0,
            error_type: None,
            error_message: None,
            world_skill_pack_id: None,
            world_skill_module_key: Some("LOCAL_INITIAL_PUBLIC_SETUP".into()),
            world_skill_module_version_id: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        })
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
        let current = if self.expansion.is_some() {
            load_for_expansion(
                db,
                self.world_id,
                self.branch_id,
                self.state.version_id,
                self.state.scene.as_deref().unwrap_or(""),
                self.state.task.as_deref().unwrap_or(""),
            )?
        } else {
            load(
                db,
                self.world_id,
                self.branch_id,
                self.state.version_id,
                self.state.scene.as_deref().unwrap_or(""),
                self.state.task.as_deref().unwrap_or(""),
            )?
        };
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
    from_state(
        db,
        world_id,
        branch_id,
        expected_version,
        current_scene,
        current_task,
        state,
    )
}

pub(super) fn require_first_opening(
    db: &Connection,
    world_id: i64,
    branch_id: i64,
) -> Result<(), String> {
    let valid: bool = db.query_row("SELECT headNodeId IS NULL AND sourceSnapshotId IS NULL
        AND NOT EXISTS(SELECT 1 FROM NarrativeNode WHERE branchId=?1 OR (worldbookId=?2 AND branchId IS NULL))
        AND (SELECT COUNT(*) FROM SimulationState WHERE worldbookId=?2 AND branchId=?1)=1
        FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2", params![branch_id,world_id], |r|r.get(0))
        .optional().map_err(|_| "读取开场边界失败")?.unwrap_or(false);
    if valid {
        Ok(())
    } else {
        Err("当前分支不是尚未开始的开场，不能重放开场或跳过已有历史".into())
    }
}

fn from_state(
    db: &Connection,
    world_id: i64,
    branch_id: i64,
    expected_version: Option<i64>,
    current_scene: &str,
    current_task: &str,
    state: OpeningState,
) -> Result<Option<InitialPublicSetup>, String> {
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
    let state_payload = db.query_row("SELECT globalState,resourceState FROM SimulationState WHERE id=?1 AND worldbookId=?2 AND branchId=?3",
        params![state.id,world_id,branch_id], |r| Ok(json!({"globalState":r.get::<_,Option<String>>(0)?,"resourceState":r.get::<_,Option<String>>(1)?})))
        .map_err(|_| "读取开场状态内容失败")?;
    Ok(Some(InitialPublicSetup {
        world_id,
        branch_id,
        state,
        raw_definition,
        state_payload,
        projection,
        expansion: None,
    }))
}

/// A later expansion is only allowed for the untouched, sole local START. All
/// source data comes from this branch's two states and its pinned author version.
/// No snapshot/ancestor lookup or rejected writer text can qualify.
pub(super) fn load_for_expansion(
    db: &Connection,
    world_id: i64,
    branch_id: i64,
    expected_version: Option<i64>,
    current_scene: &str,
    current_task: &str,
) -> Result<Option<InitialPublicSetup>, String> {
    let (head, snapshot): (Option<i64>, Option<i64>) = db.query_row(
        "SELECT headNodeId,sourceSnapshotId FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2",
        params![branch_id,world_id], |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional().map_err(|_| "读取开场扩写来源失败")?.ok_or("开场分支不存在或归属不符")?;
    if head.is_none() || snapshot.is_some() {
        return Ok(None);
    }
    let count: i64 = db.query_row("SELECT COUNT(*) FROM NarrativeNode WHERE branchId=?1 OR (worldbookId=?2 AND branchId IS NULL)",
        params![branch_id,world_id], |r| r.get(0)).map_err(|_| "读取开场扩写历史失败")?;
    if count != 1 {
        return Ok(None);
    }
    let mut statement = db.prepare("SELECT id,worldbookVersionId,currentScene,currentTask,currentTime,globalState,resourceState FROM SimulationState WHERE worldbookId=?1 AND branchId=?2 ORDER BY id")
        .map_err(|_| "读取开场扩写状态失败")?;
    let states = statement
        .query_map(params![world_id, branch_id], |r| {
            Ok((
                OpeningState {
                    id: r.get(0)?,
                    version_id: r.get(1)?,
                    scene: r.get(2)?,
                    task: r.get(3)?,
                    time: r.get(4)?,
                },
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })
        .map_err(|_| "读取开场扩写状态失败")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "读取开场扩写状态失败")?;
    if states.len() != 2 {
        return Ok(None);
    }
    let (first, global, resources) = &states[0];
    let (current, current_global, current_resources) = &states[1];
    let same_json = |left: &Option<String>, right: &Option<String>, missing: Value| -> bool {
        let parse = |text: &Option<String>| {
            text.as_deref()
                .map(serde_json::from_str::<Value>)
                .transpose()
        };
        match (parse(left), parse(right)) {
            (Ok(left), Ok(right)) => {
                left.unwrap_or_else(|| missing.clone()) == right.unwrap_or(missing)
            }
            _ => false,
        }
    };
    if first.version_id != current.version_id
        || first.scene != current.scene
        || first.task != current.task
        || first.time != current.time
        || !same_json(global, current_global, json!({}))
        || !same_json(resources, current_resources, json!([]))
    {
        return Ok(None);
    }
    let Some(mut setup) = from_state(
        db,
        world_id,
        branch_id,
        expected_version,
        current_scene,
        current_task,
        first.clone(),
    )?
    else {
        return Ok(None);
    };
    let node: Option<Value> = db.query_row("SELECT n.parentId,n.nodeType,n.status,n.inputText,n.selectedChoice,n.planningData,n.stateDelta,s.prose,s.structured,n.worldbookVersionId FROM NarrativeNode n JOIN NarrativeSegment s ON s.nodeId=n.id WHERE n.id=?1 AND n.worldbookId=?2 AND n.branchId=?3",
        params![head,world_id,branch_id], |r| Ok(json!({"head":head,"parent":r.get::<_,Option<i64>>(0)?,
            "nodeType":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"input":r.get::<_,Option<String>>(3)?,
            "choice":r.get::<_,Option<String>>(4)?,"planning":r.get::<_,Option<String>>(5)?,"delta":r.get::<_,Option<String>>(6)?,
            "prose":r.get::<_,String>(7)?,"structured":r.get::<_,Option<String>>(8)?,"version":r.get::<_,Option<i64>>(9)?})))
        .optional().map_err(|_| "读取本地作者开场失败")?;
    let Some(node) = node else {
        return Ok(None);
    };
    let planning: Value =
        serde_json::from_str(node["planning"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let delta: Value =
        serde_json::from_str(node["delta"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let structured: Value =
        serde_json::from_str(node["structured"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let local = setup.local_result()?;
    if node["nodeType"] != "START"
        || node["status"] != "COMPLETED"
        || !node["parent"].is_null()
        || !node["input"].is_null()
        || !node["choice"].is_null()
        || node["version"] != json!(expected_version)
        || planning["outcome"] != "COMPLETED"
        || planning["initialPublicSetup"] != local.data["initialPublicSetup"]
        || planning["actionEffects"] != json!([])
        || planning["objectiveEvidence"] != json!([])
        || planning.get("mechanicalFallback").is_some()
        || planning.get("mechanicalReview").is_some()
        || node["prose"] != local.data["prose"]
        || structured["summary"] != local.data["summary"]
        || structured["currentScene"] != local.data["currentScene"]
        || structured["currentTask"] != local.data["currentTask"]
        || delta != local.data["stateDelta"]
    {
        return Ok(None);
    }
    setup.expansion = Some(
        json!({"node":node,"currentStateId":current.id,"globalState":global,"resourceState":resources,
        "currentGlobalState":current_global,"currentResourceState":current_resources}),
    );
    Ok(Some(setup))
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

    struct PlayFixture {
        paths: crate::app_state::AppPaths,
    }
    impl Drop for PlayFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.paths.database_path);
            let _ = std::fs::remove_dir(&self.paths.app_data_dir);
        }
    }
    fn playable_fixture() -> PlayFixture {
        let db = fixture();
        db.execute("UPDATE Worldbook SET activeBranchId=7", [])
            .unwrap();
        db.execute(
            "INSERT INTO Actor(id,worldbookId,name,isPlayable) VALUES(3,1,'整理员',1)",
            [],
        )
        .unwrap();
        crate::commands::state_machine::graph::sync_narrative_state_entities(
            &db,
            1,
            7,
            0,
            3,
            "整理员",
            "整理桌",
            "查编号",
            "初始设定",
            "已有公开状态",
        )
        .unwrap();
        // A malformed old task does not turn pure presentation into settlement.
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.progression','old-invalid-contract') WHERE entityType='TASK'",[]).unwrap();
        // Windows 时钟精度粗，并行测试可能拿到同一纳秒值；加进程内计数保证目录唯一
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "local-author-opening-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("test.sqlite");
        db.execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        PlayFixture {
            paths: crate::app_state::AppPaths {
                app_data_dir: dir.clone(),
                database_path: path,
                vector_dir: dir.join("unused-vector"),
                vector_model_dir: dir.join("unused-model"),
                log_dir: dir.join("unused-log"),
                settings_path: dir.join("unused-settings"),
                clean_uninstall_script_path: dir.join("unused-script"),
                encryption_key_path: dir.join("no-key-created"),
                legacy_database_path: None,
            },
        }
    }
    fn input(mode: Option<&str>) -> crate::models::GenerateNarrativeTurnInput {
        serde_json::from_value(
            json!({"worldbookId":1,"branchId":7,"mode":"DIALOGUE","openingMode":mode}),
        )
        .unwrap()
    }
    fn run(
        fixture: &PlayFixture,
        input: crate::models::GenerateNarrativeTurnInput,
        streaming: bool,
    ) -> (Result<crate::models::NarrativeTurnResultDto, String>, Value) {
        let mut audit = crate::services::narrative_call_audit::NarrativeCallAudit::default();
        let result = tauri::async_runtime::block_on(super::super::run_narrative_turn_audited(
            &fixture.paths,
            input,
            streaming,
            |_| {},
            &mut audit,
            false,
        ));
        (result, audit.observed_calls())
    }
    fn graph_rows(db: &Connection) -> Vec<String> {
        [
            "SimulationEntity",
            "SimulationRelation",
            "SimulationEntityState",
            "Actor",
        ]
        .into_iter()
        .map(|table| {
            let mut statement = db
                .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
                .unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| {
                    Ok((0..columns)
                        .map(|i| format!("{:?}", row.get_ref(i).unwrap()))
                        .collect::<Vec<_>>()
                        .join("|"))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
                .join("\n")
        })
        .collect()
    }

    #[test]
    fn default_author_opening_commits_locally_and_its_exact_saved_start_can_expand() {
        for streaming in [false, true] {
            let fixture = playable_fixture();
            let db = Connection::open(&fixture.paths.database_path).unwrap();
            let before = graph_rows(&db);
            let expected = source(&db).unwrap().unwrap().local_result().unwrap();
            let (result, calls) = run(&fixture, input(None), streaming);
            let result = result.unwrap();
            assert_eq!(calls, json!([]));
            assert_eq!(serde_json::to_value(result.outcome).unwrap(), "COMPLETED");
            assert_eq!(result.model_name, "local-initial-public-setup");
            assert_eq!(result.provider_name.as_deref(), Some("local"));
            assert_eq!(result.prose, expected.data["prose"].as_str().unwrap());
            assert_eq!(result.summary, expected.data["summary"].as_str().unwrap());
            assert_eq!(result.current_time, "上午");
            assert!(!result.choice_set.is_empty());
            assert!(result.task_ids.is_empty());
            assert!(result.error_type.is_none());
            let progress = result.progress.unwrap();
            assert_eq!(progress.changes.len(), 1);
            assert_eq!(progress.changes[0].kind, "INITIAL_PUBLIC_SETUP_READY");
            assert_eq!(progress.changes[0].label, READY_NOTICE);
            assert_eq!(graph_rows(&db), before);
            let (kind, planning): (String, String) = db
                .query_row(
                    "SELECT nodeType,planningData FROM NarrativeNode WHERE id=?1",
                    [result.node_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(kind, "START");
            let planning: Value = serde_json::from_str(&planning).unwrap();
            assert_eq!(
                planning["initialPublicSetup"],
                expected.data["initialPublicSetup"]
            );
            assert_eq!(planning["actionEffects"], json!([]));
            assert_eq!(planning["objectiveEvidence"], json!([]));
            assert!(planning.get("mechanicalReview").is_none());
            assert!(planning.get("mechanicalFallback").is_none());
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM AsyncTask", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(db.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE providerName='local' AND inputTokens=0 AND outputTokens=0 AND errorType IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),1);
            let expansion = load_for_expansion(&db, 1, 7, Some(11), "整理桌", "查编号")
                .unwrap()
                .unwrap();
            expansion.validate_baseline(&db).unwrap();
            assert_eq!(
                expansion.projection(),
                expected.data["initialPublicSetup"]
                    .as_object()
                    .map(|o| {
                        let mut o = o.clone();
                        o.remove("version");
                        o.remove("presentation");
                        Value::Object(o)
                    })
                    .unwrap()
            );
            assert!(run(&fixture, input(Some("AUTHOR")), false).0.is_err());
            for mutation in [
                "UPDATE NarrativeBranch SET sourceSnapshotId=10 WHERE id=7",
                "UPDATE NarrativeNode SET status='FAILED'",
                "UPDATE NarrativeNode SET planningData=json_set(planningData,'$.initialPublicSetup.source.worldbookId',2)",
                "UPDATE NarrativeSegment SET prose='forged candidate prose'",
                "UPDATE SimulationState SET resourceState='{\"battery\":0}' WHERE id=(SELECT MAX(id) FROM SimulationState)",
                "INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode) VALUES(1,7,'DIALOGUE','DIALOGUE')",
            ] {
                db.execute_batch("SAVEPOINT invalid_expansion").unwrap();db.execute_batch(mutation).unwrap();
                assert!(expansion.validate_baseline(&db).is_err(),"{mutation}");
                assert!(load_for_expansion(&db,1,7,Some(11),"整理桌","查编号").unwrap().is_none(),"{mutation}");
                db.execute_batch("ROLLBACK TO invalid_expansion; RELEASE invalid_expansion").unwrap();
            }
        }
    }

    #[test]
    fn opening_mode_is_explicit_and_cannot_hide_actions_or_legacy_history() {
        assert!(!ai_requested(None, false, false).unwrap());
        assert!(!ai_requested(Some("AUTHOR"), false, false).unwrap());
        assert!(ai_requested(Some("AI"), false, false).unwrap());
        for mode in ["AI", "AUTHOR"] {
            assert!(ai_requested(Some(mode), true, false).is_err());
            assert!(ai_requested(Some(mode), false, true).is_err());
        }
        assert!(ai_requested(Some("auto"), false, false).is_err());
        let fixture = playable_fixture();
        for field in [
            "customInput",
            "selectedChoice",
            "actionId",
            "targetEntityType",
            "targetEntityKey",
            "interactionMode",
        ] {
            let mut request =
                json!({"worldbookId":1,"branchId":7,"mode":"DIALOGUE","openingMode":"AI"});
            request[field] = json!("explicit-action");
            let (result, calls) = run(&fixture, serde_json::from_value(request).unwrap(), false);
            assert!(result.is_err(), "{field}");
            assert_eq!(calls, json!([]));
        }
        let db = Connection::open(&fixture.paths.database_path).unwrap();
        db.execute(
            "UPDATE WorldbookVersion SET rawDefinition='{}' WHERE id=11",
            [],
        )
        .unwrap();
        let (result, calls) = run(&fixture, input(None), false);
        assert!(result.unwrap_err().contains("可明确选择 AI"));
        assert_eq!(calls, json!([]));
        db.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode) VALUES(1,7,'START','MIXED')",[]).unwrap();
        assert!(require_first_opening(&db, 1, 7).is_err());
        assert!(run(&fixture, input(Some("AI")), false).0.is_err());
    }

    // The same small loopback HTTP shape as mechanical_review's mock; two
    // sequential responses exercise the real writer and review, without keys.
    fn expansion_http(accepted: bool) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let writer = json!({"prose":"眼前有一盒旧录音带，编号尚未读出。","summary":"等待玩家选择。",
                "currentScene":"整理桌","currentTask":"查编号","currentTime":"次日",
                "stateDelta":{"sceneChanged":true,"taskChanged":true,"roundAdvanced":true},
                "stateProposal":{"entities":[],"relations":[]},"choiceSet":[]});
            let review = json!({"consistent":accepted,"confidence":0.99,"violations":if accepted{json!([])}else{
                json!([{"kind":"GROUNDING","evidence":"眼前有一盒旧录音带"}])}});
            let mut requests = vec![];
            for content in [writer, review] {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < deadline =>
                        {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(error) => panic!("opening HTTP accept: {error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buffer = [0u8; 4096];
                    let count = socket.read(&mut buffer).unwrap();
                    assert!(count > 0, "incomplete opening HTTP request");
                    bytes.extend_from_slice(&buffer[..count]);
                    if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        let length = String::from_utf8_lossy(&bytes[..end])
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if bytes.len() >= end + 4 + length {
                            requests.push(
                                serde_json::from_slice(&bytes[end + 4..end + 4 + length]).unwrap(),
                            );
                            break;
                        }
                    }
                }
                let body=json!({"choices":[{"message":{"content":content.to_string()},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":10,"completion_tokens":12}}).to_string();
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
            std::thread::sleep(Duration::from_millis(25));
            assert!(listener.accept().is_err(), "opening must not retry/cascade");
            requests
        });
        (url, worker)
    }

    #[test]
    fn explicit_ai_expansion_commits_once_and_rejection_never_replaces_the_author_start() {
        for accepted in [true, false] {
            let fixture = playable_fixture();
            let db = Connection::open(&fixture.paths.database_path).unwrap();
            db.execute("UPDATE SimulationEntity SET payload=json_remove(payload,'$.progression') WHERE entityType='TASK'",[]).unwrap();
            let start = run(&fixture, input(None), false).0.unwrap();
            let before = graph_rows(&db);
            let original: String=db.query_row("SELECT json_object('node',n.planningData,'delta',n.stateDelta,'prose',s.prose,'structured',s.structured,'updatedAt',n.updatedAt) FROM NarrativeNode n JOIN NarrativeSegment s ON s.nodeId=n.id WHERE n.id=?1",[start.node_id],|r|r.get(0)).unwrap();
            let state = |db: &Connection| {
                db.query_row("SELECT currentScene,currentTask,currentTime,globalState,resourceState FROM SimulationState WHERE branchId=7 ORDER BY id DESC LIMIT 1",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))).unwrap()
            };
            let before_state = state(&db);
            let (url, worker) = expansion_http(accepted);
            db.execute("INSERT INTO ModelConfig(name,provider,apiUrl,modelType,isActive,isDefaultChat,callMethod,networkMode) VALUES('local-writer','loopback',?1,'CHAT',1,1,'openai-chat','DIRECT')",[url]).unwrap();
            let (result, calls) = run(&fixture, input(Some("AI")), false);
            let result = result.unwrap();
            let requests = worker.join().unwrap();
            assert_eq!(requests.len(), 2);
            assert_eq!(calls.as_array().unwrap().len(), 2);
            assert_eq!(
                serde_json::to_value(result.outcome).unwrap(),
                if accepted {
                    "COMPLETED"
                } else {
                    "NOT_EXECUTED"
                }
            );
            assert_eq!(graph_rows(&db), before);
            assert_eq!(state(&db), before_state);
            assert!(result.task_ids.is_empty());
            assert_eq!(result.current_time, "上午");
            let (kind, parent, planning): (String, i64, String) = db
                .query_row(
                    "SELECT nodeType,parentId,planningData FROM NarrativeNode WHERE id=?1",
                    [result.node_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(kind, "OPENING_EXPANSION");
            assert_eq!(parent, start.node_id);
            let planning: Value = serde_json::from_str(&planning).unwrap();
            assert_eq!(
                planning["openingPresentation"]["originalOpeningNodeId"],
                start.node_id
            );
            assert_eq!(planning["actionEffects"], json!([]));
            assert_eq!(planning["objectiveEvidence"], json!([]));
            assert_eq!(planning["mechanicalReview"]["accepted"], accepted);
            let after: String=db.query_row("SELECT json_object('node',n.planningData,'delta',n.stateDelta,'prose',s.prose,'structured',s.structured,'updatedAt',n.updatedAt) FROM NarrativeNode n JOIN NarrativeSegment s ON s.nodeId=n.id WHERE n.id=?1",[start.node_id],|r|r.get(0)).unwrap();
            assert_eq!(after, original);
            let review_input: Value =
                serde_json::from_str(requests[1]["messages"][1]["content"].as_str().unwrap())
                    .unwrap();
            assert_eq!(
                review_input["mechanicalAuthority"]["timeContract"]["mode"],
                "PRESERVE"
            );
            assert_eq!(review_input["proposedCurrentTime"], "上午");
            assert!(load_for_expansion(&db, 1, 7, Some(11), "整理桌", "查编号")
                .unwrap()
                .is_none());
            let (again, calls) = run(&fixture, input(Some("AI")), false);
            assert!(again.is_err());
            assert_eq!(calls, json!([]));
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM AsyncTask", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
    }
}
