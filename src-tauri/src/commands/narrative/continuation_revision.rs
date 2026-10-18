//! Explicit re-authoring of an immutable rejected plan. Reading this endpoint
//! never calls a model; revision still uses the normal review and commit CAS.
use crate::services::narrative_call_audit::ContinuationStructureIssue;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{GenerateNarrativeTurnInput, StoryContinuationRevisionDto},
    services::authoring_review::{recover_rejected_review, RejectedAuthoringReview},
};

const INVALID: &str = "这份续章预案不完整或不属于当前时间线，请重新读取";
const STALE: &str = "这份预案的进度或创作依据已变化，请重新开启下一段剧情";
pub(super) const STRUCTURE_REJECTED: &str = "CONTINUATION_STRUCTURE_REJECTED";
pub(super) fn structure_issue(error: &str) -> ContinuationStructureIssue {
    if error == "该人物的这条完整信息已通过交谈取得，不能再次设为续章目标"
    {
        ContinuationStructureIssue::RepeatsEarnedInformation
    } else {
        ContinuationStructureIssue::Invalid
    }
}
const SOURCE_KEYS: &[&str] = &[
    "currentScene",
    "player",
    "locations",
    "routes",
    "npcs",
    "toolActions",
    "completedTasks",
    "toolActionBoundary",
    "confirmedFindings",
    "chapterResolutions",
    "heardNpcStatements",
    "interpretationBoundary",
    "locationVisitContext",
];

/// This is written by the host into the actual writer input, never read from
/// model output. Keep only pointers to already-present, exact review sources.
pub(super) fn bind_writer_basis(
    prepared: &mut crate::services::world_runtime::PreparedWorldRuntimeSkill,
    sources: &Value,
) -> Result<(), String> {
    let (prefix, last) = prepared
        .rendered_user_prompt
        .rsplit_once('\n')
        .ok_or(INVALID)?;
    let mut input: Value = serde_json::from_str(last).map_err(|_| INVALID)?;
    if !input.as_object().is_some_and(|value| {
        value.len() == 2
            && value.contains_key("continuationContext")
            && value.contains_key("direction")
    }) {
        return Err(INVALID.into());
    }
    let mut keys = SOURCE_KEYS.to_vec();
    if input["continuationContext"]
        .get("authorPrivateAnswerPlan")
        .is_some()
    {
        keys.push("authorPrivateAnswerPlan");
    }
    input["continuationRevisionBasis"] =
        json!({"version":1,"origin":sources["origin"],"sourceKeys":keys});
    if basis_sources(&input)? != *sources {
        return Err("续章修订依据与本轮创作来源不一致".into());
    }
    prepared.rendered_user_prompt = format!("{prefix}\n{input}");
    Ok(())
}

fn basis_sources(input: &Value) -> Result<Value, String> {
    let basis = input["continuationRevisionBasis"]
        .as_object()
        .ok_or(INVALID)?;
    if basis.len() != 3 || basis.get("version") != Some(&json!(1)) {
        return Err(INVALID.into());
    }
    let context = input["continuationContext"].as_object().ok_or(INVALID)?;
    let mut keys = SOURCE_KEYS.to_vec();
    if context.contains_key("authorPrivateAnswerPlan") {
        keys.push("authorPrivateAnswerPlan");
    }
    if basis.get("sourceKeys") != Some(&json!(keys)) {
        return Err(INVALID.into());
    }
    let origin = basis
        .get("origin")
        .and_then(Value::as_object)
        .ok_or(INVALID)?;
    if origin.len() != 5 + usize::from(origin.contains_key("revisionOfReviewCallId"))
        || origin.get("purpose") != Some(&json!("CONTINUE_STORY"))
        || !["worldbookId", "branchId", "headNodeId"].iter().all(|key| {
            origin
                .get(*key)
                .and_then(Value::as_i64)
                .is_some_and(|id| id > 0)
        })
        || !origin
            .get("worldbookVersionId")
            .is_some_and(|v| v.is_null() || v.as_i64().is_some_and(|id| id > 0))
        || origin
            .get("revisionOfReviewCallId")
            .is_some_and(|v| !v.as_i64().is_some_and(|id| id > 0))
    {
        return Err(INVALID.into());
    }
    let mut sources = serde_json::Map::new();
    for key in keys {
        let value = context.get(key).filter(|v| !v.is_null()).ok_or(INVALID)?;
        sources.insert(key.into(), value.clone());
    }
    sources.insert("origin".into(), Value::Object(origin.clone()));
    Ok(Value::Object(sources))
}

fn recover_structure(
    prompt: &str,
    response: &str,
    issue: ContinuationStructureIssue,
    specific: Option<&str>,
) -> Result<RejectedAuthoringReview, String> {
    if [prompt, response]
        .iter()
        .any(|text| text.contains("[审计内容已截断]") || text.chars().count() > 64_000)
    {
        return Err(INVALID.into());
    }
    let input: Value =
        serde_json::from_str(prompt.rsplit_once('\n').ok_or(INVALID)?.1).map_err(|_| INVALID)?;
    if !input
        .as_object()
        .is_some_and(|v| v.len() == 3 && v.contains_key("direction"))
    {
        return Err(INVALID.into());
    }
    let sources = basis_sources(&input)?;
    // Recovery is intentionally narrower than runtime JSON extraction: a full,
    // untruncated object is required. No repairing JSON or inventing old basis.
    let plan: Value = serde_json::from_str(response).map_err(|_| INVALID)?;
    if !plan.as_object().is_some_and(|v| !v.is_empty()) {
        return Err(INVALID.into());
    }
    Ok(RejectedAuthoringReview {
        plan,
        sources,
        issues: json!([{"path":"/plan","code":issue.code(),"reason":match specific {
            Some(specific) => format!("{}具体原因：{specific}", issue.message()),
            None => issue.message().to_string(),
        }}]),
        issue_codes: vec![issue.code().into()],
    })
}

/// The raw audit remains outside model input. Recheck exact bytes at commit,
/// in addition to the existing parsed-plan/source/version/head CAS.
pub(super) fn raw_candidate(
    db: &Connection,
    id: i64,
    world: i64,
    branch: i64,
) -> Result<(String, String), String> {
    db.query_row(
        "SELECT skill,response FROM LlmCallLog WHERE id=?1 AND worldbookId=?2 AND branchId=?3",
        params![id, world, branch],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .map_err(|_| INVALID.into())
}

pub(super) fn validate_input(input: &GenerateNarrativeTurnInput) -> Result<(), String> {
    if let Some(id) = input.continuation_revision_call_id {
        if id <= 0 || !super::story_continuation::is_continuation(input) {
            return Err("修订预案只能用于明确的续章请求".into());
        }
    }
    Ok(())
}

pub(super) fn origin(
    world: i64,
    version: Option<i64>,
    branch: i64,
    head: Option<i64>,
    revision: Option<i64>,
) -> Value {
    let mut value = json!({"purpose":"CONTINUE_STORY","worldbookId":world,
        "worldbookVersionId":version,"branchId":branch,"headNodeId":head});
    if let Some(id) = revision {
        value["revisionOfReviewCallId"] = json!(id);
    }
    value
}

pub(super) fn branch_scope(
    db: &Connection,
    world: i64,
    branch: i64,
) -> Result<(Option<i64>, Option<i64>), String> {
    db.query_row("SELECT nb.headNodeId,wb.activeBranchId FROM NarrativeBranch nb JOIN Worldbook wb ON wb.id=nb.worldbookId WHERE wb.id=?1 AND nb.id=?2",
        params![world,branch], |row| Ok((row.get(0)?,row.get(1)?)))
        .map_err(|_| "读取续章时间线失败".into())
}

struct Candidate {
    id: i64,
    version: Option<i64>,
    head: i64,
    created_at: String,
    review: RejectedAuthoringReview,
    structural: bool,
}

impl Candidate {
    fn same_sources(&self, current: &Value) -> bool {
        if !self.structural {
            return same_sources(&self.review.sources, current);
        }
        let mut saved = self.review.sources.clone();
        let mut current = current.clone();
        for value in [&mut saved, &mut current] {
            let Some(origin) = value.get_mut("origin").and_then(Value::as_object_mut) else {
                return false;
            };
            if let Some(id) = origin.remove("revisionOfReviewCallId") {
                if !id.as_i64().is_some_and(|id| id > 0) {
                    return false;
                }
            }
        }
        saved == current
    }
}

fn candidate(db: &Connection, id: i64, world: i64, branch: i64) -> Result<Candidate, String> {
    let (version, prompt, response, created_at, error, detail): (Option<i64>, String, String, String, String, Option<String>) = db.query_row(
        "SELECT worldbookVersionId,skill,response,createdAt,errorType,errorMessage FROM LlmCallLog
         WHERE id=?1 AND worldbookId=?2 AND branchId=?3 AND
         ((worldSkillModuleKey='AUTHORING_REVIEW' AND skillKey='story.authoring_evidence_review'
           AND skillVersion=1 AND errorType='AUTHORING_REVIEW_REJECTED')
          OR (worldSkillModuleKey='STORY_CONTINUATION' AND skillVersion>0 AND errorType='CONTINUATION_STRUCTURE_REJECTED'))",
        params![id,world,branch], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)))
        .map_err(|_| INVALID)?;
    let structural = error == STRUCTURE_REJECTED;
    let review = if structural {
        let issue = [
            ContinuationStructureIssue::Invalid,
            ContinuationStructureIssue::RepeatsEarnedInformation,
        ]
        .into_iter()
        .find(|issue| detail.as_deref().is_some_and(|text| text.starts_with(issue.message())))
        .ok_or(INVALID)?;
        let specific = detail.as_deref().and_then(|text| text.strip_prefix(issue.message()))
            .and_then(|rest| rest.strip_prefix("（")).and_then(|rest| rest.strip_suffix("）"));
        recover_structure(&prompt, &response, issue, specific)?
    } else {
        recover_rejected_review(&prompt, &response).map_err(|_| INVALID)?
    };
    let saved_origin = &review.sources["origin"];
    let head = saved_origin["headNodeId"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or(INVALID)?;
    if saved_origin["worldbookId"] != json!(world)
        || saved_origin["branchId"] != json!(branch)
        || saved_origin["worldbookVersionId"] != json!(version)
        || review.sources.get("legacyTask").is_some()
        || review.sources.get("worldName").is_some()
        || (!structural
            && !review.plan.as_object().is_some_and(|plan| {
                plan.len() == 5
                    && ["title", "prose", "summary", "chapter", "objectives"]
                        .iter()
                        .all(|key| plan.contains_key(*key))
            }))
    {
        return Err(INVALID.into());
    }
    Ok(Candidate {
        id,
        version,
        head,
        created_at,
        review,
        structural,
    })
}

/// Old audits predate the visit projection, purpose and excerpt coverage markers.
/// Never ignore arbitrary fields or the whole origin.
/// This proves the *recorded public sources* agree, not unrecorded old raw state.
fn same_sources(saved: &Value, current: &Value) -> bool {
    let mut saved = saved.clone();
    let mut current = current.clone();
    if !saved.is_object() || !current.is_object() {
        return false;
    }
    let legacy = saved["origin"].get("purpose").is_none();
    for sources in [&mut saved, &mut current] {
        let Some(origin) = sources.get_mut("origin").and_then(Value::as_object_mut) else {
            return false;
        };
        if let Some(lineage) = origin.remove("revisionOfReviewCallId") {
            if !lineage.as_i64().is_some_and(|id| id > 0) {
                return false;
            }
        }
        if let Some(purpose) = origin.get("purpose") {
            if purpose != "CONTINUE_STORY" {
                return false;
            }
        }
    }
    if current["origin"]["purpose"] != "CONTINUE_STORY" {
        return false;
    }
    if legacy {
        saved["origin"]["purpose"] = json!("CONTINUE_STORY");
        if saved.get("locationVisitContext").is_none() {
            let Some(visits) = current.get("locationVisitContext") else {
                return false;
            };
            saved["locationVisitContext"] = visits.clone();
        }
    }
    if !normalize_legacy_excerpt_coverage(&saved, &mut current) {
        return false;
    }
    saved == current
}

/// New completeness warnings do not change an old saved excerpt. Only remove
/// the exact derived LEGACY_UNKNOWN marker, never a COMPLETE claim or changed
/// text/source. Recalculate its recorded size rather than ignoring the budget.
fn normalize_legacy_excerpt_coverage(saved: &Value, current: &mut Value) -> bool {
    let Some(old) = saved["heardNpcStatements"]["records"].as_array() else {
        return true;
    };
    let Some(now) = current["heardNpcStatements"]["records"].as_array() else {
        return false;
    };
    if old.len() != now.len() {
        return false;
    }
    let size = |records: &[Value]| {
        records
            .iter()
            .map(|v| v.to_string().chars().count())
            .sum::<usize>()
    };
    let original_size = size(now);
    let mut normalized = now.clone();
    let mut changed = false;
    for (old, now) in old.iter().zip(&mut normalized) {
        if old.get("textCoverage").is_some() || now.get("textCoverage").is_none() {
            continue;
        }
        let Some(text) = now["text"].as_str().filter(|s| !s.trim().is_empty()) else {
            return false;
        };
        let expected = crate::services::story_progression::public_npc_reply_coverage(
            &json!({"source":"NPC_REPLY","claimScope":"NPC_SAID","text":text}),
        );
        if now["claimScope"] != "NPC_SAID" || now["textCoverage"] != expected {
            return false;
        }
        now.as_object_mut().unwrap().remove("textCoverage");
        changed = true;
    }
    if changed {
        let normalized_size = size(&normalized);
        if current["heardNpcStatements"]["retrieval"]["selectedChars"] != json!(original_size)
            || saved["heardNpcStatements"]["retrieval"]["selectedChars"] != json!(normalized_size)
        {
            return false;
        }
        current["heardNpcStatements"]["records"] = json!(normalized);
        current["heardNpcStatements"]["retrieval"]["selectedChars"] = json!(normalized_size);
    }
    true
}

pub(super) fn prepare_revision(
    db: &Connection,
    id: i64,
    world: i64,
    branch: i64,
    version: Option<i64>,
    sources: &Value,
    active: bool,
) -> Result<Value, String> {
    let saved = candidate(db, id, world, branch)?;
    if !active || saved.version != version || !saved.same_sources(sources) {
        return Err(STALE.into());
    }
    Ok(
        json!({"reviewCallId":saved.id,"originalPlan":saved.review.plan,"issues":saved.review.issues,
        "scope":"未发布的作者预案和审核反馈，仅供此次明确修订；不是已发生事实或已执行行动"}),
    )
}

// Same readers and source projection as generation, in a read snapshot. This
// small preview does not allocate a generation lease or alter branch selection.
fn current_sources_for_version(
    db: &Connection,
    world: i64,
    branch: i64,
    requested_version: Option<i64>,
) -> Result<(Value, bool), String> {
    let branch_context = super::load_branch_context(db, world, Some(branch))?;
    let actor = super::load_playable_actor(db, world)?;
    let state = super::load_latest_state(db, world, branch, branch_context.include_legacy)?
        .ok_or("缺少当前剧情状态")?;
    let version = requested_version.or(state.worldbook_version_id);
    if version != state.worldbook_version_id {
        crate::services::world_runtime_versions::capture_activation(
            db,
            world,
            state.worldbook_version_id.ok_or(STALE)?,
            version.ok_or(STALE)?,
        )?;
        crate::services::world_runtime_versions::validate_graph_compatibility(
            db,
            world,
            branch,
            version.ok_or(STALE)?,
        )?;
    }
    let world_context = super::load_world_context(db, world, version)?;
    let wb = super::WorldbookContext {
        name: world_context.name.clone(),
        genre: world_context.genre.clone(),
        default_mode: "MIXED".to_string(),
    };
    let context = super::build_narrative_context(&wb, &world_context, &actor, &state);
    super::load_turn_schema_baseline(db, version)?;
    let schema = version.and_then(|id| super::get_world_state_schema(db, id).ok());
    let transition_rules = schema
        .as_ref()
        .map(|s| s.transition_rules.clone())
        .unwrap_or_else(super::default_transition_rules);
    super::validate_turn_transition_rules(db, version, &transition_rules)?;
    let action_context = super::RuntimeActionResolverContext {
        property_schemas: schema
            .as_ref()
            .and_then(|s| crate::services::world_properties::schema_map(&s.entity_types).ok())
            .unwrap_or_default(),
        entities: super::load_entities(db, world, branch)?,
        relations: super::load_relations(db, world, branch)?,
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: context.current_scene,
        current_task: context.current_task,
        known_regions: context.regions,
        transition_rules,
    };
    let (head, active) = branch_scope(db, world, branch)?;
    let sources = super::story_continuation::authoring_sources(
        &action_context,
        origin(world, version, branch, head, None),
        crate::commands::narrative::chapter_answer_source::load(db, world, version)?
            .map(|source| source.without_rejected_questions(db, branch)).transpose()?
            .as_ref()
            .and_then(|source| source.plan()),
    )?;
    Ok((sources, active == Some(branch)))
}

fn read_preview(
    db: &Connection,
    world: i64,
    branch: i64,
) -> Result<Option<StoryContinuationRevisionDto>, String> {
    // Read only the latest eligible rejection. Never silently revive an older plan
    // after an unreadable newer one. A successful chapter moves the branch head.
    let id: Option<i64> = db
        .query_row(
            "SELECT id FROM LlmCallLog WHERE worldbookId=?1 AND branchId=?2
        AND ((worldSkillModuleKey='AUTHORING_REVIEW' AND skillKey='story.authoring_evidence_review'
          AND errorType='AUTHORING_REVIEW_REJECTED') OR (worldSkillModuleKey='STORY_CONTINUATION'
          AND errorType='CONTINUATION_STRUCTURE_REJECTED')) ORDER BY id DESC LIMIT 1",
            params![world, branch],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| "读取续章预案失败")?;
    let Some(id) = id else {
        return Ok(None);
    };
    let Ok(saved) = candidate(db, id, world, branch) else {
        return Ok(None);
    };
    // A rejected chapter may have used an unapplied stage. Rebuild sources
    // under that exact valid child version, never silently revise it using
    // the currently running parent's rules. Stale drafts remain non-revisable.
    let current = current_sources_for_version(db, world, branch, saved.version);
    let can_revise = current.is_ok_and(|(sources, active)| active && saved.same_sources(&sources));
    Ok(Some(StoryContinuationRevisionDto {
        review_call_id: id,
        worldbook_id: world,
        branch_id: branch,
        worldbook_version_id: saved.version,
        source_node_id: saved.head,
        can_revise,
        candidate_kind: if saved.structural {
            "STRUCTURE_REJECTED"
        } else {
            "AUTHORING_REVIEW_REJECTED"
        }
        .into(),
        issue_codes: saved.review.issue_codes,
        created_at: saved.created_at,
    }))
}

#[cfg(test)]
pub(super) fn preview_for_test(
    db: &Connection,
    world: i64,
    branch: i64,
) -> Result<Option<StoryContinuationRevisionDto>, String> {
    read_preview(db, world, branch)
}

#[tauri::command]
pub fn get_story_continuation_revision(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Option<StoryContinuationRevisionDto>, String> {
    if worldbook_id <= 0 || branch_id <= 0 {
        return Err("请选择有效世界和时间线".into());
    }
    let paths = state.current_paths()?;
    let mut db =
        Connection::open_with_flags(&paths.database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "打开续章预案数据库失败")?;
    let transaction = db.transaction().map_err(|_| "读取续章预案快照失败")?;
    branch_scope(&transaction, worldbook_id, branch_id)?;
    read_preview(&transaction, worldbook_id, branch_id)
}

#[cfg(test)]
#[path = "continuation_revision_tests.rs"]
mod tests;
