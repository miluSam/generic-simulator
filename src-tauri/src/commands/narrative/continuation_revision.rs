//! Explicit re-authoring of an immutable rejected plan. Reading this endpoint
//! never calls a model; revision still uses the normal review and commit CAS.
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
}

fn candidate(db: &Connection, id: i64, world: i64, branch: i64) -> Result<Candidate, String> {
    let (version, prompt, response, created_at): (Option<i64>, String, String, String) = db.query_row(
        "SELECT worldbookVersionId,skill,response,createdAt FROM LlmCallLog
         WHERE id=?1 AND worldbookId=?2 AND branchId=?3 AND worldSkillModuleKey='AUTHORING_REVIEW'
         AND skillKey='story.authoring_evidence_review' AND skillVersion=1 AND errorType='AUTHORING_REVIEW_REJECTED'",
        params![id,world,branch], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)))
        .map_err(|_| INVALID)?;
    let review = recover_rejected_review(&prompt, &response).map_err(|_| INVALID)?;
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
        || !review.plan.as_object().is_some_and(|plan| {
            plan.len() == 5
                && ["title", "prose", "summary", "chapter", "objectives"]
                    .iter()
                    .all(|key| plan.contains_key(*key))
        })
    {
        return Err(INVALID.into());
    }
    Ok(Candidate {
        id,
        version,
        head,
        created_at,
        review,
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
    if !active || saved.version != version || !same_sources(&saved.review.sources, sources) {
        return Err(STALE.into());
    }
    Ok(
        json!({"reviewCallId":saved.id,"originalPlan":saved.review.plan,"issues":saved.review.issues,
        "scope":"未发布的作者预案和审核反馈，仅供此次明确修订；不是已发生事实或已执行行动"}),
    )
}

// Same readers and source projection as generation, in a read snapshot. This
// small preview does not allocate a generation lease or alter branch selection.
fn current_sources(db: &Connection, world: i64, branch: i64) -> Result<(Value, bool), String> {
    let wb = super::load_worldbook_context(db, world)?;
    let branch_context = super::load_branch_context(db, world, Some(branch))?;
    let actor = super::load_playable_actor(db, world)?;
    let world_context = super::load_world_context(db, world)?;
    let state = super::load_latest_state(db, world, branch, branch_context.include_legacy)?
        .ok_or("缺少当前剧情状态")?;
    let context = super::build_narrative_context(&wb, &world_context, &actor, &state);
    super::load_turn_schema_baseline(db, state.worldbook_version_id)?;
    let schema = state
        .worldbook_version_id
        .and_then(|id| super::get_world_state_schema(db, id).ok());
    let transition_rules = schema
        .as_ref()
        .map(|s| s.transition_rules.clone())
        .unwrap_or_else(super::default_transition_rules);
    super::validate_turn_transition_rules(db, state.worldbook_version_id, &transition_rules)?;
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
        origin(world, state.worldbook_version_id, branch, head, None),
        crate::commands::narrative::chapter_answer_source::load(
            db,
            world,
            state.worldbook_version_id,
        )?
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
    // Read only the latest rejected review. Never silently revive an older plan
    // after an unreadable newer one. A successful chapter moves the branch head.
    let id: Option<i64> = db
        .query_row(
            "SELECT id FROM LlmCallLog WHERE worldbookId=?1 AND branchId=?2
        AND worldSkillModuleKey='AUTHORING_REVIEW' AND skillKey='story.authoring_evidence_review'
        AND errorType='AUTHORING_REVIEW_REJECTED' ORDER BY id DESC LIMIT 1",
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
    let (sources, active) = current_sources(db, world, branch)?;
    Ok(Some(StoryContinuationRevisionDto {
        review_call_id: id,
        worldbook_id: world,
        branch_id: branch,
        worldbook_version_id: saved.version,
        source_node_id: saved.head,
        can_revise: active && same_sources(&saved.review.sources, &sources),
        issue_codes: saved.review.issue_codes,
        created_at: saved.created_at,
    }))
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
