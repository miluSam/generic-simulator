//! 多视角世界合成器（`synthesizer.rs`）：复用 `mergedKnowledgeJson`（0 重抽）合成标准 `WorldDraft`，
//! 执行秘密马甲防剧透硬审计、本地 `draft::check_draft`（含 `chapter::simulate` 可达性预演 + ≤2 轮自动自修），
//! 再经统一创作核验管线（`review_with_repair_scoped`）与 `create_model_world_with_initial_locks` 原子建库！

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::commands::world_modeling::worldbook::authoring_pipeline::{
    review_with_repair_scoped, PipelineOutcome,
};
use crate::commands::world_modeling::worldbook::model_worldbuilding::{
    build_contract, create_model_world_with_initial_locks, ModelSubject,
};
use crate::llm::{
    call_openai_compatible_model_observed, extract_json_payload, worldbuilding_json_params,
    ResolvedModelConfig,
};
use crate::services::support::{apply_gemini_low_thinking_default, gemini_output_budget};
use crate::services::world_model::draft::{check_draft, issue_lines, MODEL_VERSION};
use crate::services::world_model::modules::{EnabledModulesMask, LockTarget};

use super::extractor::log_novel_llm_call;
use super::merger::{collect_forbidden_secret_aliases, MergedNovelKnowledge};

const SYNTH_SKILL_KEY: &str = "novel_import.synthesize_world";
const AUTO_FIX_ROUNDS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum EntryPerspectiveMode {
    /// 代入原作主角
    CanonProtagonist,
    /// 代入原作重要配角（原作主角自动转为高活性幕后 NPC）
    CanonSupporting,
    /// 自创同人角色空降切入舞台
    OriginalCharacter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OriginalCharacterSpec {
    pub name: String,
    pub role: String,
    #[serde(default)]
    pub biography: String,
    #[serde(default)]
    pub motivation: String,
    #[serde(default)]
    pub starting_perk: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NovelEntryConfig {
    pub mode: EntryPerspectiveMode,
    /// 当 mode 为 CANON_PROTAGONIST 或 CANON_SUPPORTING 时指定的人物暂存 ID 或名称
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_character_id: Option<String>,
    /// 当 mode 为 ORIGINAL_CHARACTER 时的自创角色设定
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_character: Option<OriginalCharacterSpec>,
    /// 启用的可插拔模块掩码
    #[serde(default)]
    pub enabled_modules: EnabledModulesMask,
    /// 是否启用幕后导演（将切入章之后的危机编译为 DirectorArcDef & NpcRoutineDef）
    #[serde(default = "default_true")]
    pub enable_director: bool,
    /// 是否启用 Layer 2 轻量 AI 导演
    #[serde(default)]
    pub enable_ai_director: bool,
    /// 可选自定义世界名
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_world_name: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SynthesizeResult {
    pub created: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worldbook_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub initial_locks_applied: usize,
    pub auto_fix_rounds: usize,
    pub review_repaired: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Value>,
}

/// 确定性马甲防剧透后置审计：扫描合成后草案的所有公开字段，若包含任何秘密马甲词立即返回违规列表。
pub(crate) fn audit_secret_identity_leaks(draft: &Value, forbidden_aliases: &[String]) -> Vec<String> {
    if forbidden_aliases.is_empty() {
        return Vec::new();
    }
    let mut leaks = Vec::new();
    let mut check_text = |path: &str, text: &str| {
        for alias in forbidden_aliases {
            if !alias.is_empty() && text.contains(alias.as_str()) {
                leaks.push(format!(
                    "{path}：公开字段泄露了未揭晓的秘密马甲「{alias}」（只能放入 world.secrets 或 NPC 的 profile.agenda）"
                ));
            }
        }
    };

    if let Some(world_info) = draft.get("world") {
        for field in ["name", "summary", "background"] {
            if let Some(s) = world_info.get(field).and_then(Value::as_str) {
                check_text(&format!("world.{field}"), s);
            }
        }
    }
    if let Some(opening) = draft.pointer("/chapter/opening").and_then(Value::as_str) {
        check_text("chapter.opening", opening);
    }
    if let Some(entities) = draft.pointer("/model/entities").and_then(Value::as_array) {
        for (i, ent) in entities.iter().enumerate() {
            if let Some(s) = ent.get("name").and_then(Value::as_str) {
                check_text(&format!("model.entities[{i}].name"), s);
            }
            if let Some(s) = ent.get("description").and_then(Value::as_str) {
                check_text(&format!("model.entities[{i}].description"), s);
            }
            if let Some(aliases) = ent.get("aliases").and_then(Value::as_array) {
                for (j, a) in aliases.iter().enumerate() {
                    if let Some(s) = a.as_str() {
                        check_text(&format!("model.entities[{i}].aliases[{j}]"), s);
                    }
                }
            }
            if let Some(role) = ent.pointer("/profile/role").and_then(Value::as_str) {
                check_text(&format!("model.entities[{i}].profile.role"), role);
            }
            if let Some(bio) = ent.pointer("/profile/biography").and_then(Value::as_str) {
                check_text(&format!("model.entities[{i}].profile.biography"), bio);
            }
        }
    }
    if let Some(stmts) = draft.pointer("/model/statements").and_then(Value::as_array) {
        for (i, st) in stmts.iter().enumerate() {
            if let Some(s) = st.get("text").and_then(Value::as_str) {
                check_text(&format!("model.statements[{i}].text"), s);
            }
        }
    }
    leaks
}

/// 从已通过本地检查的草案与用户勾选的暂存锁定项推导合法的初始 `LockTarget` 列表。
pub(crate) fn derive_initial_locks(draft: &Value, knowledge: &MergedNovelKnowledge) -> Vec<LockTarget> {
    let mut locks = Vec::new();
    let mut seen = BTreeSet::new();

    // 1. 若用户锁定了自定义扩展表的某些行，映射为 LockTarget::SheetRow
    if let Some(sheets) = draft.pointer("/model/modules/sheets/defs").and_then(Value::as_array) {
        for staged_row in &knowledge.custom_sheets {
            if !staged_row.included || !staged_row.locked {
                continue;
            }
            for sheet in sheets {
                let Some(sheet_key) = sheet.get("key").and_then(Value::as_str) else {
                    continue;
                };
                if sheet_key != staged_row.sheet_key {
                    continue;
                }
                let row_exists = sheet
                    .get("initialRows")
                    .and_then(Value::as_array)
                    .is_some_and(|rows| {
                        rows.iter()
                            .any(|r| r.get("id").and_then(Value::as_str) == Some(staged_row.id.as_str()))
                    });
                if row_exists {
                    let target = LockTarget::SheetRow {
                        sheet: sheet_key.to_string(),
                        row_id: staged_row.id.clone(),
                    };
                    if seen.insert(target.clone()) {
                        locks.push(target);
                    }
                }
            }
        }
    }

    // 2. 若用户锁定了力量与模块表，则锁定全部初始属性（防止开局自由行动或导演覆写核心初始属性）
    if knowledge.power_system.included && knowledge.power_system.locked {
        if let Some(attrs) = draft.pointer("/model/modules/attributes/defs").and_then(Value::as_array) {
            for attr in attrs {
                if let Some(key) = attr.get("key").and_then(Value::as_str) {
                    let target = LockTarget::Attribute { key: key.to_string() };
                    if seen.insert(target.clone()) {
                        locks.push(target);
                    }
                }
            }
        }
    }

    locks
}

/// 构造发给合成大模型的紧凑设定简报（仅包含玩家勾选 `included == true` 的暂存项，秘密马甲清晰分离）。
pub(crate) fn build_synthesis_brief(knowledge: &MergedNovelKnowledge, entry: &NovelEntryConfig) -> Value {
    let active_chars = knowledge
        .characters
        .iter()
        .filter(|c| c.included)
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "role": c.role,
                "description": c.description,
                "publicAliases": c.public_aliases,
                "secretIdentitiesOnlyForSecretsAndAgenda": c.secret_identities.iter().map(|s| &s.alias).collect::<Vec<_>>(),
                "agenda": c.agenda,
                "initialLocation": c.initial_location,
                "isProtagonistCandidate": c.is_protagonist_candidate,
            })
        })
        .collect::<Vec<_>>();
    let active_locs = knowledge
        .locations
        .iter()
        .filter(|l| l.included)
        .map(|l| json!({"name": l.name, "description": l.description, "connectedTo": l.connected_to}))
        .collect::<Vec<_>>();
    let active_items = knowledge
        .items
        .iter()
        .filter(|i| i.included)
        .map(|i| json!({"name": i.name, "description": i.description, "holderOrLocation": i.holder_or_location, "category": i.category}))
        .collect::<Vec<_>>();
    let background_events = knowledge
        .plot_arcs
        .iter()
        .filter(|a| a.included && a.phase == "BACKGROUND")
        .map(|a| json!({"title": a.title, "summary": a.summary}))
        .collect::<Vec<_>>();
    let director_crises = knowledge
        .plot_arcs
        .iter()
        .filter(|a| a.included && a.phase == "DIRECTOR_ARC")
        .map(|a| json!({"title": a.title, "summary": a.summary, "involvedActors": a.involved_actors}))
        .collect::<Vec<_>>();
    let active_sheets = knowledge
        .custom_sheets
        .iter()
        .filter(|r| r.included)
        .collect::<Vec<_>>();

    json!({
        "bookTitle": knowledge.book_title,
        "customWorldName": entry.custom_world_name,
        "summary": knowledge.summary,
        "entryChapterIndex": knowledge.entry_chapter_index,
        "entryMode": entry.mode,
        "selectedCharacterId": entry.selected_character_id,
        "originalCharacter": entry.original_character,
        "enabledModules": entry.enabled_modules,
        "enableDirector": entry.enable_director,
        "enableAiDirector": entry.enable_ai_director,
        "powerSystem": if knowledge.power_system.included { json!(knowledge.power_system) } else { Value::Null },
        "characters": active_chars,
        "locations": active_locs,
        "items": active_items,
        "backgroundEvents": background_events,
        "upcomingCrisesForDirectorArcs": director_crises,
        "customSheetRows": active_sheets,
    })
}

/// 合成标准 `WorldDraft` → 秘密马甲防剧透硬检 → `draft::check_draft`（≤2 轮自修）→ 统一核验管线 → 原子建库。
pub(crate) async fn synthesize_and_create_world(
    db_path: &Path,
    job_id: i64,
    entry: &NovelEntryConfig,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) -> Result<SynthesizeResult, String> {
    let knowledge: MergedNovelKnowledge = {
        let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let raw_merged: Option<String> = conn
            .query_row(
                "SELECT mergedKnowledgeJson FROM NovelImportJob WHERE id=?1",
                [job_id],
                |r| r.get(0),
            )
            .map_err(|e| format!("读取小说归并设定失败：{e}"))?;
        let text = raw_merged
            .filter(|s| !s.trim().is_empty())
            .ok_or("该拆解任务尚未完成分块归并，无法合成世界")?;
        let knowledge: MergedNovelKnowledge =
            serde_json::from_str(&text).map_err(|e| format!("归并设定 JSON 格式损坏：{e}"))?;
        let entry_json = serde_json::to_string(entry).unwrap_or_else(|_| "{}".into());
        let _ = conn.execute(
            "UPDATE NovelImportJob SET status='SYNTHESIZING', entryConfigJson=?2, lastError=NULL, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![job_id, entry_json],
        );
        knowledge
    };

    let forbidden_aliases = collect_forbidden_secret_aliases(&knowledge);
    let brief = build_synthesis_brief(&knowledge, entry);
    let contract = build_contract(&entry.enabled_modules);
    let director_clause = if entry.enable_director {
        "\n- 幕后导演（model.director）：请把 upcomingCrisesForDirectorArcs 提炼为 1–2 条 DirectorArcDef（maxSegments 2..=6，visibility 用 VISIBLE 或 HIDDEN）及 0–2 条 NpcRoutineDef（不得导致首章步骤软锁），设置 aiEnabled 与 enableAiDirector 一致。"
    } else {
        "\n- 未启用幕后导演：不要在 model 中写 director 键。"
    };
    let system_prompt = format!(
        "{contract}{director_clause}\n\n## 小说拆解合成额外铁律\n\
         1. 只输出一个完整严格 JSON 对象（含 modelVersion: {MODEL_VERSION}, meta, world, model, answerPlan, chapter），不要加 Markdown 代码块外的文字；\n\
         2. 秘密马甲绝对禁止泄露：secretIdentitiesOnlyForSecretsAndAgenda 中的所有称呼严禁出现在任何 EntityDef.name / aliases / description、ActorProfile.role / biography、world.summary / background、chapter.opening 或 statements 中，只能写入 world.secrets 与对应 NPC 的 profile.agenda；\n\
         3. 按 entryMode 设置 model.player：CANON_PROTAGONIST 用主角、CANON_SUPPORTING 用所选配角并保留原作主角为带 agenda 的高活性 NPC、ORIGINAL_CHARACTER 用 originalCharacter 新建玩家 Actor 投入舞台；玩家 Actor 不可有 statements；\n\
         4. 第一章 chapter.additions 必须为空，chapter.steps 为 2–3 个严格可达步骤，且不要在 model.initial.resources 中重复填写已由 modules.vitals/economy 管理的资源。"
    );

    let max_tokens = gemini_output_budget(model, 4_096, 12_288);
    let params = worldbuilding_json_params(model, Some(json!({"max_tokens": max_tokens})))
        .map(|p| apply_gemini_low_thinking_default(model, p))?;

    on_phase("synthesizing");
    let first_messages = vec![
        json!({"role": "system", "content": system_prompt}),
        json!({"role": "user", "content": format!("{brief}\n\n请合成可直接游玩的标准 WorldDraft JSON。")}),
    ];
    let mut raw_draft = call_synth_llm(db_path, model, encryption_key_path, first_messages, params.clone()).await?;
    ensure_draft_meta(&mut raw_draft, &knowledge, entry);

    let mut auto_fix_rounds = 0usize;
    let mut check = check_draft(&raw_draft);
    let mut secret_leaks = audit_secret_identity_leaks(&check.normalized, &forbidden_aliases);
    let mut combined_issues = issue_lines(&check.issues);
    combined_issues.extend(secret_leaks.clone());

    while !combined_issues.is_empty() && auto_fix_rounds < AUTO_FIX_ROUNDS {
        auto_fix_rounds += 1;
        on_phase("local_fix");
        let fix_messages = vec![
            json!({"role": "system", "content": system_prompt}),
            json!({
                "role": "user",
                "content": format!(
                    "你刚合成的 WorldDraft：{}\n\n本地结构检查与马甲防剧透审计发现以下问题：\n{}\n\n请逐条修正并输出完整 WorldDraft JSON，其余已通过部分保持不变。",
                    check.normalized,
                    serde_json::to_string(&combined_issues).unwrap_or_default()
                )
            }),
        ];
        raw_draft = call_synth_llm(db_path, model, encryption_key_path, fix_messages, params.clone()).await?;
        ensure_draft_meta(&mut raw_draft, &knowledge, entry);
        check = check_draft(&raw_draft);
        secret_leaks = audit_secret_identity_leaks(&check.normalized, &forbidden_aliases);
        combined_issues = issue_lines(&check.issues);
        combined_issues.extend(secret_leaks.clone());
    }

    if !combined_issues.is_empty() {
        let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let _ = conn.execute(
            "UPDATE NovelImportJob SET status='READY_PREVIEW', draftJson=?2, lastError=?3, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![job_id, check.normalized.to_string(), combined_issues.join("；")],
        );
        return Ok(SynthesizeResult {
            created: false,
            worldbook_id: None,
            version_id: None,
            branch_id: None,
            title: None,
            initial_locks_applied: 0,
            auto_fix_rounds,
            review_repaired: 0,
            issues: combined_issues,
            draft: Some(check.normalized),
        });
    }

    // 统一创作核验管线（不走特权后门）
    on_phase("reviewing");
    let mut verified_draft = check.normalized;
    let review_outcome = {
        let mut conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let _ = conn.execute(
            "UPDATE NovelImportJob SET status='REVIEWING', draftJson=?2, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![job_id, verified_draft.to_string()],
        );
        review_with_repair_scoped(
            &mut conn,
            None,
            model,
            encryption_key_path,
            &mut verified_draft,
            None,
            &ModelSubject,
            on_phase,
        )
        .await
    };

    let (review_call_id, review_repaired) = match review_outcome {
        PipelineOutcome::Approved { call_id, repaired } => (call_id, repaired),
        PipelineOutcome::Rejected { messages, repaired, .. } => {
            let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
            let _ = conn.execute(
                "UPDATE NovelImportJob SET status='READY_PREVIEW', draftJson=?2, lastError=?3, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                params![job_id, verified_draft.to_string(), messages.join("；")],
            );
            return Ok(SynthesizeResult {
                created: false,
                worldbook_id: None,
                version_id: None,
                branch_id: None,
                title: None,
                initial_locks_applied: 0,
                auto_fix_rounds,
                review_repaired: repaired,
                issues: messages,
                draft: Some(verified_draft),
            });
        }
        PipelineOutcome::Blocked(issues) => {
            let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
            let _ = conn.execute(
                "UPDATE NovelImportJob SET status='READY_PREVIEW', draftJson=?2, lastError=?3, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                params![job_id, verified_draft.to_string(), issues.join("；")],
            );
            return Ok(SynthesizeResult {
                created: false,
                worldbook_id: None,
                version_id: None,
                branch_id: None,
                title: None,
                initial_locks_applied: 0,
                auto_fix_rounds,
                review_repaired: 0,
                issues,
                draft: Some(verified_draft),
            });
        }
    };

    // 核验修订后再次执行确定性秘密马甲终审，确保零穿帮
    let final_leaks = audit_secret_identity_leaks(&verified_draft, &forbidden_aliases);
    if !final_leaks.is_empty() {
        return Ok(SynthesizeResult {
            created: false,
            worldbook_id: None,
            version_id: None,
            branch_id: None,
            title: None,
            initial_locks_applied: 0,
            auto_fix_rounds,
            review_repaired,
            issues: final_leaks,
            draft: Some(verified_draft),
        });
    }

    on_phase("creating");
    let initial_locks = derive_initial_locks(&verified_draft, &knowledge);
    let draft_str = serde_json::to_string(&verified_draft).map_err(|e| format!("序列化最终草案失败：{e}"))?;
    let mut conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    let (version_id, worldbook_id, branch_id) =
        create_model_world_with_initial_locks(&mut conn, &draft_str, Some(review_call_id), &initial_locks)?;
    let title = verified_draft
        .pointer("/world/name")
        .and_then(Value::as_str)
        .unwrap_or(&knowledge.book_title)
        .to_string();
    conn.execute(
        "UPDATE NovelImportJob SET status='COMPLETED', draftJson=?2, createdWorldbookId=?3, lastError=NULL, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
        params![job_id, draft_str, worldbook_id],
    )
    .map_err(|e| format!("更新拆解完成状态失败：{e}"))?;

    Ok(SynthesizeResult {
        created: true,
        worldbook_id: Some(worldbook_id),
        version_id: Some(version_id),
        branch_id: Some(branch_id),
        title: Some(title),
        initial_locks_applied: initial_locks.len(),
        auto_fix_rounds,
        review_repaired,
        issues: Vec::new(),
        draft: Some(verified_draft),
    })
}

fn ensure_draft_meta(draft: &mut Value, knowledge: &MergedNovelKnowledge, entry: &NovelEntryConfig) {
    if let Some(obj) = draft.as_object_mut() {
        obj.insert("modelVersion".into(), json!(MODEL_VERSION));
        let meta = obj.entry("meta").or_insert_with(|| json!({}));
        if let Some(meta_obj) = meta.as_object_mut() {
            meta_obj.insert("sourceKind".into(), json!("NOVEL_IMPORT"));
            meta_obj.insert("entryMode".into(), json!(entry.mode));
            if !meta_obj.contains_key("genre") {
                meta_obj.insert("genre".into(), json!(knowledge.power_system.genre_preset));
            }
        }
    }
}

async fn call_synth_llm(
    db_path: &Path,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    messages: Vec<Value>,
    params: Option<Value>,
) -> Result<Value, String> {
    let prompt_str = serde_json::to_string(&messages).unwrap_or_default();
    let started = Instant::now();
    let res = call_openai_compatible_model_observed(model, messages, params, encryption_key_path).await;
    let latency_ms = started.elapsed().as_millis() as i64;
    let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    match res {
        Ok(ok) => {
            let _ = log_novel_llm_call(
                &conn,
                SYNTH_SKILL_KEY,
                model,
                &prompt_str,
                Some(&ok.content),
                ok.prompt_tokens,
                ok.completion_tokens,
                latency_ms,
                None,
            );
            extract_json_payload(&ok.content)
                .map_err(|e| format!("世界合成器返回的不是有效 JSON：{e}"))
        }
        Err(err) => {
            let _ = log_novel_llm_call(
                &conn,
                SYNTH_SKILL_KEY,
                model,
                &prompt_str,
                err.response.as_ref().map(|r| r.content.as_str()),
                err.response.as_ref().and_then(|r| r.prompt_tokens),
                err.response.as_ref().and_then(|r| r.completion_tokens),
                latency_ms,
                Some(("PROVIDER_CALL_FAILED", &err.message)),
            );
            Err(format!("调用世界合成模型失败：{}", err.message))
        }
    }
}
