//! One paid suggestion, followed by explicit confirmation through the ordinary
//! turn transaction. Receipts are bounded, short-lived and never permissions.
use super::{
    graph::{load_entities, load_relations},
    interaction::build_scene_interactions,
    schema::get_world_state_schema,
};
use crate::{
    app_state::{AppPaths, AppState},
    llm::{
        call_openai_compatible_model, extract_json_payload, interactive_json_params,
        ResolvedModelConfig,
    },
    models::{
        ActionMatchCandidate, CurrentActionMatchDto, EntityTypeDefinition,
        GenerateNarrativeTurnInput, MatchCurrentActionInput, RelationTypeDefinition,
        SceneInteractionModelDto, TransitionRules,
    },
    services::{
        action_match::{
            catalog, input_guard, public_request, validate_response, Candidate, MATCH_PROMPT,
        },
        narrative_call_audit::{CallFailure, CallMetadata, NarrativeCallAudit},
        narrative_generation::{generation_status, resolve_generation_scope},
        state_machine::RuntimeActionResolverContext,
        world_runtime::load_default_chat_model,
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::State;

const EXPIRED: &str = "行动匹配已失效或场景有变化；原文已保留，请重新匹配后确认";
const TTL: Duration = Duration::from_secs(15 * 60);

struct Snapshot {
    baseline: Value,
    context: RuntimeActionResolverContext,
    scene: SceneInteractionModelDto,
    version_id: Option<i64>,
    head: i64,
}

fn load(db: &Connection, world: i64, branch: i64) -> Result<Snapshot, String> {
    if world <= 0 || branch <= 0 {
        return Err("请选择有效世界和时间线".into());
    }
    let (active,head,branch_key,world_raw,world_rules):(Option<i64>,Option<i64>,String,String,Option<String>)=db.query_row(
        "SELECT w.activeBranchId,b.headNodeId,b.key,w.rawDefinition,w.rules FROM Worldbook w JOIN NarrativeBranch b ON b.worldbookId=w.id WHERE w.id=?1 AND b.id=?2",
        params![world,branch],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))
        .optional().map_err(|_|"读取行动时间线失败")?.ok_or("世界或时间线不存在")?;
    if active != Some(branch) {
        return Err("请先继续此时间线，再匹配行动".into());
    }
    let head = head.ok_or("请先生成开场，再匹配行动")?;
    let valid:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM NarrativeNode n WHERE n.id=?1 AND n.worldbookId=?2 AND (n.branchId=?3 OR EXISTS(SELECT 1 FROM NarrativeBranch b JOIN WorldbookSnapshot s ON s.id=b.sourceSnapshotId AND s.worldbookId=b.worldbookId WHERE b.id=?3 AND b.worldbookId=?2 AND s.sourceNodeId=n.id)))",params![head,world,branch],|r|r.get(0)).map_err(|_|"读取行动头节点失败")?;
    if !valid {
        return Err("时间线头节点来源不合法，不能匹配行动".into());
    }
    let state_text:String=db.query_row("SELECT json_object('id',id,'versionId',worldbookVersionId,'scene',currentScene,'task',currentTask,'time',currentTime,'global',globalState,'resources',resourceState,'updatedAt',updatedAt) FROM SimulationState WHERE worldbookId=?1 AND (branchId=?2 OR (?3='main' AND branchId IS NULL)) ORDER BY CASE WHEN branchId=?2 THEN 0 ELSE 1 END,createdAt DESC,id DESC LIMIT 1",params![world,branch,branch_key],|r|r.get(0)).optional().map_err(|_|"读取行动状态失败")?.ok_or("当前时间线没有状态")?;
    let state: Value = serde_json::from_str(&state_text).map_err(|_| "行动状态格式异常")?;
    let version_id = state["versionId"].as_i64();
    let author: Option<(String, Option<String>)> = match version_id {
        Some(version) => Some(
            db.query_row(
                "SELECT rawDefinition,rules FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
                params![version, world],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| "读取行动作者版本失败")?
            .ok_or("行动作者版本不属于此世界")?,
        ),
        None => None,
    };
    let schema_raw:Option<(String,String,String)>=match version_id {
        Some(version)=>db.query_row("SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",[version],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_|"读取行动规则失败")?,None=>None,
    };
    if let Some((entities, relations, rules)) = &schema_raw {
        serde_json::from_str::<Vec<EntityTypeDefinition>>(entities)
            .map_err(|_| "实体规则格式异常")?;
        serde_json::from_str::<Vec<RelationTypeDefinition>>(relations)
            .map_err(|_| "关系规则格式异常")?;
        serde_json::from_str::<TransitionRules>(rules).map_err(|_| "行动规则格式异常")?;
    }
    let schema = get_world_state_schema(db, version_id.unwrap_or(0))?;
    let mut stmt = db
        .prepare("SELECT id,profile FROM Actor WHERE worldbookId=?1 AND isPlayable=1 ORDER BY id")
        .map_err(|_| "读取主控角色失败")?;
    let actors = stmt
        .query_map([world], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|_| "读取主控角色失败")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "读取主控角色失败")?;
    if actors.len() != 1 {
        return Err("当前世界缺少唯一主控角色".into());
    }
    let entities = load_entities(db, world, branch)?;
    let relations = load_relations(db, world, branch)?;
    if entities.iter().any(|e| !e.payload.is_object())
        || relations.iter().any(|r| !r.payload.is_object())
    {
        return Err("行动图谱资料格式异常".into());
    }
    let sources:String=db.query_row("SELECT json_object('entities',(SELECT json_group_array(json_object('id',id,'sourceNodeId',sourceNodeId)) FROM (SELECT id,sourceNodeId FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 ORDER BY id)),'relations',(SELECT json_group_array(json_object('id',id,'sourceNodeId',sourceNodeId)) FROM (SELECT id,sourceNodeId FROM SimulationRelation WHERE worldbookId=?1 AND branchId=?2 ORDER BY id)))",params![world,branch],|r|r.get(0)).map_err(|_|"读取图谱来源基线失败")?;
    let baseline = json!({"world":world,"branch":branch,"active":active,"head":head,"state":state,"author":author,"worldAuthor":world_raw,"worldRules":world_rules,"schema":schema_raw,"actors":actors,"entities":entities,"relations":relations,"sources":sources});
    let context = RuntimeActionResolverContext {
        entities,
        relations,
        player_entity_key: format!("actor-{}", actors[0].0),
        current_scene: state["scene"].as_str().unwrap_or("").into(),
        current_task: state["task"].as_str().unwrap_or("").into(),
        known_regions: vec![],
        property_schemas: crate::services::world_properties::schema_map(&schema.entity_types)?,
        transition_rules: schema.transition_rules,
    };
    let scene = build_scene_interactions(db, world, Some(branch))?;
    Ok(Snapshot {
        baseline,
        context,
        scene,
        version_id,
        head,
    })
}

#[derive(Clone)]
struct Receipt {
    token: String,
    path: PathBuf,
    at: Instant,
    world: i64,
    branch: i64,
    head: i64,
    original: String,
    baseline: Value,
    candidate: Candidate,
    call_id: i64,
}
static RECEIPTS: OnceLock<Mutex<Vec<Receipt>>> = OnceLock::new();
static RUNNING: OnceLock<Mutex<HashSet<(PathBuf, i64, i64)>>> = OnceLock::new();
struct MatchLease((PathBuf, i64, i64));
impl MatchLease {
    fn acquire(path: &Path, world: i64, branch: i64) -> Result<Self, String> {
        let scope = (path.to_path_buf(), world, branch);
        if !RUNNING
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| "行动匹配锁不可用")?
            .insert(scope.clone())
        {
            return Err("此时间线正在匹配行动，请等待这一次返回".into());
        }
        Ok(Self(scope))
    }
}
impl Drop for MatchLease {
    fn drop(&mut self) {
        if let Ok(mut running) = RUNNING.get_or_init(Default::default).lock() {
            running.remove(&self.0);
        }
    }
}

fn issue(
    path: &Path,
    input: &MatchCurrentActionInput,
    snapshot: &Snapshot,
    candidate: Candidate,
    call_id: i64,
) -> Result<String, String> {
    let mut bytes = [0_u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| "无法生成行动确认收据")?;
    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut receipts = RECEIPTS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "行动确认存储不可用")?;
    receipts.retain(|entry| entry.at.elapsed() < TTL);
    if receipts.len() >= 128 {
        receipts.remove(0);
    }
    receipts.push(Receipt {
        token: token.clone(),
        path: path.to_path_buf(),
        at: Instant::now(),
        world: input.worldbook_id,
        branch: input.branch_id,
        head: snapshot.head,
        original: input.input_text.clone(),
        baseline: snapshot.baseline.clone(),
        candidate,
        call_id,
    });
    Ok(token)
}

fn check_confirmation(
    receipt: &Receipt,
    input: &GenerateNarrativeTurnInput,
    snapshot: &Snapshot,
) -> Result<Value, String> {
    let candidate = &receipt.candidate.display;
    let target_type = if candidate.target_entity_type == "SELF" {
        None
    } else {
        Some(candidate.target_entity_type.as_str())
    };
    if receipt.at.elapsed() >= TTL
        || input.worldbook_id != receipt.world
        || input.branch_id != Some(receipt.branch)
        || receipt.head != snapshot.head
        || receipt.baseline != snapshot.baseline
        || input.mode != "CHOICE"
        || input.interaction_mode.as_deref() != Some("FREE_ROAM")
        || input.custom_input.as_deref() != Some(receipt.original.as_str())
        || input.selected_choice.as_deref() != Some(candidate.label.as_str())
        || input.action_id.as_deref() != Some(candidate.action_id.as_str())
        || input.target_entity_type.as_deref() != target_type
        || input.target_entity_key != candidate.target_entity_key
    {
        return Err(EXPIRED.into());
    }
    input_guard(&receipt.original)?;
    let fresh = catalog(&snapshot.context, &snapshot.scene)?
        .into_iter()
        .filter(|fresh| {
            fresh.display == *candidate
                && fresh.effects == receipt.candidate.effects
                && fresh.action.to_prompt_value() == receipt.candidate.action.to_prompt_value()
        })
        .collect::<Vec<_>>();
    if fresh.len() != 1 {
        return Err(EXPIRED.into());
    }
    Ok(
        json!({"source":"AI_ACTION_MATCH","sourceCallId":receipt.call_id,"actionId":candidate.action_id,"kind":candidate.kind,"targetEntityType":candidate.target_entity_type,"targetEntityKey":candidate.target_entity_key}),
    )
}

/// Call before provider work and again inside the final existing Immediate
/// transaction. Successful head changes invalidate reuse; failed turns may be
/// explicitly retried while unchanged. Restart/expiry always require rematching.
pub(crate) fn validate_action_match_confirmation(
    db: &Connection,
    database_path: &Path,
    input: &GenerateNarrativeTurnInput,
) -> Result<Option<Value>, String> {
    let Some(confirmation) = input.intent_match_confirmation.as_ref() else {
        return Ok(None);
    };
    let receipt = RECEIPTS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "行动确认存储不可用")?
        .iter()
        .find(|entry| entry.token == confirmation.revision && entry.path == database_path)
        .cloned()
        .ok_or(EXPIRED)?;
    let snapshot = load(db, receipt.world, receipt.branch)?;
    check_confirmation(&receipt, input, &snapshot).map(Some)
}

fn response(
    input: &MatchCurrentActionInput,
    status: &str,
    message: &str,
    revision: String,
    candidate: Option<ActionMatchCandidate>,
) -> CurrentActionMatchDto {
    CurrentActionMatchDto {
        worldbook_id: input.worldbook_id,
        branch_id: input.branch_id,
        expected_head_node_id: input.expected_head_node_id,
        input_text: input.input_text.clone(),
        revision,
        status: status.into(),
        message: message.into(),
        candidate,
    }
}

#[tauri::command]
pub async fn match_current_action(
    state: State<'_, AppState>,
    input: MatchCurrentActionInput,
) -> Result<CurrentActionMatchDto, String> {
    // Use the same canonical, independent path view as narrative generation.
    // On Windows the settings path and its canonical `\\?\` form are unequal;
    // signing the former would reject every subsequent exact confirmation.
    let request_state = state.freeze_paths_for_request()?;
    let paths = request_state.current_paths()?;
    match_current_action_with_paths(&paths, input).await
}

#[cfg(test)]
pub(crate) async fn match_current_action_for_test(
    paths: &AppPaths,
    input: MatchCurrentActionInput,
) -> Result<CurrentActionMatchDto, String> {
    match_current_action_with_paths(paths, input).await
}

async fn match_current_action_with_paths(
    paths: &AppPaths,
    input: MatchCurrentActionInput,
) -> Result<CurrentActionMatchDto, String> {
    let _lease = MatchLease::acquire(&paths.database_path, input.worldbook_id, input.branch_id)?;
    if generation_status(&resolve_generation_scope(
        &paths.database_path,
        input.worldbook_id,
        Some(input.branch_id),
    )?)
    .running
    {
        return Err("剧情正在生成，请完成后再匹配行动".into());
    }
    let (snapshot, candidates, model, request) = {
        let mut db = Connection::open(&paths.database_path).map_err(|_| "打开行动数据库失败")?;
        let tx = db.transaction().map_err(|_| "读取行动快照失败")?;
        let snapshot = load(&tx, input.worldbook_id, input.branch_id)?;
        if snapshot.head != input.expected_head_node_id {
            return Err(EXPIRED.into());
        }
        let candidates = catalog(&snapshot.context, &snapshot.scene)?;
        if let Err(message) = input_guard(&input.input_text) {
            return Ok(response(&input, "NO_MATCH", &message, String::new(), None));
        }
        if candidates.is_empty() {
            return Ok(response(
                &input,
                "NO_MATCH",
                "当前没有可匹配的公开行动，请使用场景明确选项",
                String::new(),
                None,
            ));
        }
        let request = public_request(
            &snapshot.scene,
            &snapshot.context.current_task,
            &input.input_text,
            &candidates,
        )?;
        let model = load_default_chat_model(&tx)?.ok_or("匹配行动需要启用默认文字模型")?;
        tx.commit().map_err(|_| "读取行动快照失败")?;
        (snapshot, candidates, model, request)
    };
    execute_match(paths, &input, snapshot, candidates, model, request).await
}

async fn execute_match(
    paths: &AppPaths,
    input: &MatchCurrentActionInput,
    snapshot: Snapshot,
    candidates: Vec<Candidate>,
    model: ResolvedModelConfig,
    request: Value,
) -> Result<CurrentActionMatchDto, String> {
    let messages = vec![
        json!({"role":"system","content":MATCH_PROMPT}),
        json!({"role":"user","content":request.to_string()}),
    ];
    let prompt = serde_json::to_string(&messages).map_err(|_| "构造行动匹配请求失败")?;
    let max_tokens = crate::services::support::gemini_output_budget(&model, 2048, 8192);
    let parameters = interactive_json_params(
        &model,
        Some(json!({"temperature":0,"max_tokens":max_tokens})),
        max_tokens,
    )?;
    let mut audit = NarrativeCallAudit::default();
    audit.worldbook_version_id = snapshot.version_id;
    let attempt = audit.begin(CallMetadata::decision(
        &model,
        "action.match",
        "ACTION_MATCH",
        prompt.clone(),
    ));
    let start = Instant::now();
    let result = match call_openai_compatible_model(
        &model,
        messages,
        parameters,
        &paths.encryption_key_path,
    )
    .await
    {
        Ok(result) => {
            audit.response(
                attempt,
                &result.content,
                result.prompt_tokens,
                result.completion_tokens,
                None,
            );
            result
        }
        Err(error) => {
            audit.provider_failure(attempt, &error);
            audit.flush(paths, input.worldbook_id, input.branch_id, false)?;
            return Err("行动匹配调用未成功，原文已保留；未自动重试".into());
        }
    };
    let value = match extract_json_payload(&result.content) {
        Ok(value) => value,
        Err(_) => {
            audit.fail(attempt, CallFailure::Json);
            audit.flush(paths, input.worldbook_id, input.branch_id, false)?;
            return Err("行动匹配返回无效 JSON，未执行任何行动".into());
        }
    };
    let (status, selected) = match validate_response(value, &candidates, &input.input_text) {
        Ok(value) => value,
        Err(message) => {
            audit.fail(attempt, CallFailure::Output);
            audit.flush(paths, input.worldbook_id, input.branch_id, false)?;
            return Err(message);
        }
    };
    let mut db = Connection::open(&paths.database_path).map_err(|_| "打开行动审计失败")?;
    // This success receipt is audit-only. A late state change can invalidate the
    // suggestion, but must not erase the already paid provider response.
    db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,skillVersion,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs) VALUES(?1,?2,?3,'ACTION_MATCH','action.match',1,?4,?5,?6,?7,?8,?9,?10)",params![input.worldbook_id,snapshot.version_id,input.branch_id,model.name,model.provider,prompt,bounded(&result.content),result.prompt_tokens,result.completion_tokens,start.elapsed().as_millis() as i64]).map_err(|_|"保存行动匹配审计失败，未签发确认；请勿自动重发")?;
    let call_id = db.last_insert_rowid();
    let tx = db.transaction().map_err(|_| "读取最新行动快照失败")?;
    let fresh = load(&tx, input.worldbook_id, input.branch_id)?;
    if fresh.baseline != snapshot.baseline {
        return Err(EXPIRED.into());
    }
    let candidate = selected.as_ref().map(|candidate| candidate.display.clone());
    let revision = if let Some(selected) = selected {
        issue(&paths.database_path, input, &fresh, selected, call_id)?
    } else {
        String::new()
    };
    tx.commit().map_err(|_| "读取最新行动快照失败")?;
    let message = match status.as_str() {
        "MATCHED" => "已找到一个当前行动。请核对完整原文、目标和成本，明确确认后才会执行。",
        "AMBIGUOUS" => "这段话可能对应多个行动，请明确对象或改写为一项行动。",
        _ => "当前没有覆盖整段原文及限制的行动；输入已保留，没有执行任何内容。",
    };
    Ok(response(input, &status, message, revision, candidate))
}

fn bounded(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(64_000).collect();
    if chars.next().is_some() {
        result.push_str("\n[审计内容已截断]");
    }
    result
}

#[cfg(test)]
#[path = "action_match_tests.rs"]
mod tests;
