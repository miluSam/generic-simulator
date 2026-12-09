//! Explicit recovery of a saved utterance. No dialogue, NPC transition, action
//! effects or background jobs are replayed. Only a new, checked goal receipt is
//! committed; the utterance keeps its original node as its source.
use std::hash::{Hash, Hasher};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::{AppPaths, AppState},
    commands::state_machine::{
        graph::{apply_state_change_proposal, load_entities, load_relations},
        schema::get_world_state_schema,
    },
    llm::ResolvedModelConfig,
    models::{
        EntityTypeDefinition, NarrativeProgressChangeDto, NarrativeProgressDto,
        NarrativeTurnOutcome, NpcClueRecheckDto, NpcClueRecheckInput, NpcClueRecheckResultDto,
        RelationTypeDefinition, TransitionRules,
    },
    services::{
        narrative_call_audit::NarrativeCallAudit,
        narrative_generation::{acquire_generation, generation_status, resolve_generation_scope},
        state_machine::{
            resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
        },
        story_progression::{
            pending_npc_clue_request, prepare_npc_clue_recheck_progression, NpcClueDecision,
            NpcClueRequest,
        },
        world_runtime::{load_default_chat_model, RuntimeExecutionResult},
    },
};

const STALE: &str = "原话、任务或时间线已变化，请重新查看复核内容；本次未推进";

struct Stored {
    world: i64,
    branch: i64,
    source: i64,
    head: i64,
    actor: i64,
    state_id: i64,
    version: Option<i64>,
    context: RuntimeActionResolverContext,
    action: RuntimeResolvedAction,
    request: NpcClueRequest,
    baseline: Value,
}

fn parse(raw: &str) -> Result<Value, String> {
    serde_json::from_str(raw).map_err(|_| "已保存的复核来源格式异常".into())
}

fn rows(db: &Connection, sql: &str, world: i64, branch: i64) -> Result<Value, String> {
    let mut statement = db.prepare(sql).map_err(|_| "读取复核基线失败")?;
    let result = statement
        .query_map(params![world, branch], |r| r.get::<_, String>(0))
        .map_err(|_| "读取复核基线失败")?
        .map(|r| parse(&r.map_err(|_| "读取复核基线失败")?))
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!(result))
}

fn revision(stored: &Stored) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    stored.baseline.to_string().hash(&mut hasher);
    format!("npc-clue-recheck-v1-{:016x}", hasher.finish())
}

/// This context is only for goal re-verification, never action execution. A
/// saved local settlement can waive its own already-paid cost, not an unrelated
/// resource gate. The unmodified schema/graph remain in the commit CAS.
fn paid_dialogue_context(
    context: &RuntimeActionResolverContext,
    planning: &Value,
    action_id: &str,
    owner: &str,
) -> Result<RuntimeActionResolverContext, String> {
    use crate::models::{ActionEffectType, ActionTemplateKind, PreconditionType};
    let mut result = context.clone();
    let matching: Vec<_> = result
        .transition_rules
        .action_templates
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            t.kind == ActionTemplateKind::Interact
                && t.target_entity_type.as_deref().unwrap_or("ACTOR") == "ACTOR"
                && t.id
                    .replace("{targetKey}", owner)
                    .replace("{itemKey}", owner)
                    == action_id
        })
        .map(|(i, _)| i)
        .collect();
    if matching.len() != 1 {
        return Ok(result);
    }
    let template = &mut result.transition_rules.action_templates[matching[0]];
    if template.effects.is_empty() {
        return Ok(result);
    }
    // Mixed recovery, grants or other action effects are not inferred as paid.
    if template
        .effects
        .iter()
        .any(|e| e.effect_type != ActionEffectType::ConsumeResource)
    {
        return Ok(result);
    }
    let Some(schema) = context.property_schemas.get("ACTOR") else {
        return Ok(result);
    };
    let Some(receipts) = planning["actionEffects"].as_array() else {
        return Ok(result);
    };
    let mut costs = std::collections::HashMap::<String, i64>::new();
    for (index, effect) in template.effects.iter().enumerate() {
        let Some(amount) = effect.amount.filter(|a| *a > 0) else {
            return Ok(result);
        };
        let Some(property) = effect.resource.as_deref().and_then(|key| {
            crate::services::world_properties::resolve_property_definition(schema, key)
        }) else {
            return Ok(result);
        };
        let matches = receipts
            .iter()
            .filter(|r| {
                r["kind"] == "RESOURCE_CONSUMED"
                    && r["entityKey"] == context.player_entity_key
                    && r["source"]["source"] == "LOCAL_ACTION_EFFECT"
                    && r["source"]["templateId"] == template.id
                    && r["source"]["effectIndex"].as_u64() == Some(index as u64)
                    && r["source"]["effectType"] == "CONSUME_RESOURCE"
                    && r["source"]["entityType"] == "ACTOR"
                    && r["source"]["propertyKey"] == property.key
                    && r["before"].as_f64().zip(r["after"].as_f64()).is_some_and(
                        |(before, after)| {
                            before.is_finite()
                                && after.is_finite()
                                && before - after == amount as f64
                        },
                    )
            })
            .count();
        if matches != 1 {
            return Ok(result);
        }
        let total = costs.entry(property.key.clone()).or_default();
        *total = total.checked_add(amount).ok_or("原交谈成本超出有效范围")?;
    }
    template.effects.clear();
    template.preconditions.retain(|condition| {
        if condition.condition_type != PreconditionType::PlayerResourceGte {
            return true;
        }
        let paid = condition
            .resource
            .as_deref()
            .and_then(|key| {
                crate::services::world_properties::resolve_property_definition(schema, key)
            })
            .and_then(|property| costs.get(&property.key));
        !paid.is_some_and(|amount| {
            condition.value.as_ref().and_then(|n| n.as_i64()) == Some(*amount)
        })
    });
    Ok(result)
}

fn load(db: &Connection, world: i64, branch: i64, source: i64) -> Result<Stored, String> {
    if world <= 0 || branch <= 0 || source <= 0 {
        return Err("请选择本时间线已保存的 NPC 原话".into());
    }
    let (active, head, branch_key, world_author, world_rules):(Option<i64>,Option<i64>,String,String,Option<String>) = db.query_row(
        "SELECT w.activeBranchId,b.headNodeId,b.key,w.rawDefinition,w.rules FROM Worldbook w JOIN NarrativeBranch b ON b.worldbookId=w.id WHERE w.id=?1 AND b.id=?2",
        params![world,branch], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))
        .optional().map_err(|_| "读取复核时间线失败")?.ok_or("世界或时间线不存在")?;
    if active != Some(branch) {
        return Err("请先继续此时间线，再复核原话".into());
    }
    let head = head.ok_or("此时间线尚未生成开场")?;
    let reachable:bool=db.query_row("WITH RECURSIVE history(id,parentId) AS (SELECT id,parentId FROM NarrativeNode WHERE id=?1 AND worldbookId=?2 AND branchId=?3 UNION ALL SELECT n.id,n.parentId FROM NarrativeNode n JOIN history h ON n.id=h.parentId WHERE n.worldbookId=?2 AND n.branchId=?3 LIMIT 10000) SELECT EXISTS(SELECT 1 FROM history WHERE id=?4)",params![head,world,branch,source],|r|r.get(0)).map_err(|_|"核对原话时间线失败")?;
    if !reachable {
        return Err("原对白不在当前时间线已经历的历史中".into());
    }
    let state_raw:String = db.query_row("SELECT json_object('id',id,'versionId',worldbookVersionId,'scene',currentScene,'task',currentTask,'time',currentTime,'global',globalState,'resources',resourceState,'updatedAt',updatedAt) FROM SimulationState WHERE worldbookId=?1 AND (branchId=?2 OR (?3='main' AND branchId IS NULL)) ORDER BY CASE WHEN branchId=?2 THEN 0 ELSE 1 END,createdAt DESC,id DESC LIMIT 1",params![world,branch,branch_key],|r|r.get(0)).optional().map_err(|_| "读取复核状态失败")?.ok_or("此时间线没有当前状态")?;
    let state = parse(&state_raw)?;
    let version = state["versionId"].as_i64();
    let author: Option<(String, Option<String>)> = match version {
        Some(version) => Some(
            db.query_row(
                "SELECT rawDefinition,rules FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
                params![version, world],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| "读取复核作者版本失败")?
            .ok_or("作者版本不属于当前世界")?,
        ),
        None => None,
    };
    let schema_raw:Option<(String,String,String)> = db.query_row("SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",[version.unwrap_or(0)],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_| "读取复核规则失败")?;
    if let Some((entities, relations, rules)) = &schema_raw {
        serde_json::from_str::<Vec<EntityTypeDefinition>>(entities)
            .map_err(|_| "实体规则异常，不能复核")?;
        serde_json::from_str::<Vec<RelationTypeDefinition>>(relations)
            .map_err(|_| "关系规则异常，不能复核")?;
        serde_json::from_str::<TransitionRules>(rules).map_err(|_| "行动规则异常，不能复核")?;
    }
    let schema = get_world_state_schema(db, version.unwrap_or(0))?;
    let actors = rows(db,"SELECT json_object('id',id,'profile',profile) FROM Actor WHERE worldbookId=?1 AND isPlayable=1 AND ?2>0 ORDER BY id",world,branch)?;
    let actors_array = actors.as_array().ok_or("角色资料无效")?;
    if actors_array.len() != 1 {
        return Err("复核需要唯一主控角色".into());
    }
    let actor = actors_array[0]["id"].as_i64().ok_or("主控角色标识无效")?;
    let regions_raw: Option<String> = db
        .query_row("SELECT regions FROM Worldbook WHERE id=?1", [world], |r| {
            r.get(0)
        })
        .map_err(|_| "读取世界区域失败")?;
    let known_regions = regions_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .map(|value| super::generation::value_to_string_array(&value))
        .unwrap_or_default();
    let context = RuntimeActionResolverContext {
        entities: load_entities(db, world, branch)?,
        relations: load_relations(db, world, branch)?,
        player_entity_key: format!("actor-{actor}"),
        current_scene: state["scene"].as_str().unwrap_or("").into(),
        current_task: state["task"].as_str().unwrap_or("").into(),
        known_regions,
        property_schemas: crate::services::world_properties::schema_map(&schema.entity_types)?,
        transition_rules: schema.transition_rules,
    };
    let (node_version,planning_raw,prose):(Option<i64>,String,String) = db.query_row(
        "SELECT n.worldbookVersionId,COALESCE(n.planningData,'{}'),s.prose FROM NarrativeNode n JOIN NarrativeSegment s ON s.nodeId=n.id WHERE n.id=?1 AND n.worldbookId=?2 AND n.branchId=?3 AND n.status='COMPLETED' AND n.nodeType<>'NPC_CLUE_RECHECK'",
        params![source,world,branch],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|_| "读取原对白失败")?.ok_or("原对白不属于本时间线，或尚未保存")?;
    if node_version != version {
        return Err("原对白与当前作者版本不同，不能重新解释旧线索".into());
    }
    let planning = parse(&planning_raw)?;
    let canonical_source =
        super::generation::narrative_provenance::ScopedNarrativeProvenance::load(
            db, world, branch,
        )?
        .canonical_node_id(Some(source))
        .ok_or("原话来源无效")?;
    let frozen_snapshot: Option<Value> = if canonical_source != source {
        let raw:(i64,i64,String,String)=db.query_row("SELECT s.id,s.branchId,s.graphSnapshot,s.memorySnapshot FROM NarrativeBranch b JOIN WorldbookSnapshot s ON s.id=b.sourceSnapshotId AND s.worldbookId=b.worldbookId WHERE b.id=?1 AND b.worldbookId=?2 AND length(s.graphSnapshot)<=16777216 AND length(s.memorySnapshot)<=16777216",params![branch,world],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_|"读取原话冻结资料失败")?.ok_or("原话快照没有完整冻结资料")?;
        Some(json!({"id":raw.0,"branch":raw.1,"graph":parse(&raw.2)?,"memories":parse(&raw.3)?}))
    } else {
        None
    };
    if planning["outcome"] == "NOT_EXECUTED"
        || planning["mechanicalReview"]["fallback"] == true
        || !planning["mechanicalFallback"].is_null()
    {
        return Err("未执行回合不能作为 NPC 原话复核".into());
    }
    let mut statement=db.prepare("SELECT id,content FROM MemoryEntry WHERE worldbookId=?1 AND branchId=?2 AND nodeId=?3 AND type='NPC_EPISODE' ORDER BY id LIMIT 2").map_err(|_| "读取原话来源失败")?;
    let memories = statement
        .query_map(params![world, branch, canonical_source], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|_| "读取原话来源失败")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "读取原话来源失败")?;
    if memories.len() != 1 {
        return Err("原节点没有唯一可核对的人物发言记录".into());
    }
    let memory = parse(&memories[0].1)?;
    let owner = memory["ownerEntityKey"]
        .as_str()
        .ok_or("人物发言缺少归属")?;
    let reply = memory["npcReply"]["text"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or("原人物发言为空")?;
    if memory["version"] != 1
        || memory["worldbookId"] != world
        || memory["branchId"] != branch
        || memory["sourceNodeId"] != canonical_source
        || memory["speakerEntityKey"] != context.player_entity_key
        || memory["npcReply"]["kind"] != "NPC_UTTERANCE"
        || memory["npcReply"]["isWorldFact"] != false
        || reply.chars().count() > 20_000
        || !prose.trim_start().starts_with(reply.trim())
    {
        return Err("原话、人物归属与保存正文不一致".into());
    }
    if let Some(snapshot) = &frozen_snapshot {
        let original = snapshot["memories"]["memories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry["type"] == "NPC_EPISODE"
                    && entry["nodeId"] == canonical_source
                    && entry["content"]["ownerEntityKey"] == owner
            })
            .collect::<Vec<_>>();
        if original.len() != 1
            || snapshot["memories"]["worldbookId"] != world
            || snapshot["memories"]["branchId"] != snapshot["branch"]
        {
            return Err("冻结原话归属不唯一或范围不一致".into());
        }
        let mut restored = original[0]["content"].clone();
        if restored["branchId"] != snapshot["branch"] || restored["worldbookId"] != world {
            return Err("冻结原话与快照来源不一致".into());
        }
        restored["branchId"] = json!(branch);
        if restored != memory {
            return Err("恢复的人物原话与冻结存档不一致".into());
        }
    }
    let action_id = planning["selectedActionId"]
        .as_str()
        .ok_or("旧节点未保存明确交谈行动，不能猜测复核对象")?;
    let context = paid_dialogue_context(&context, &planning, action_id, owner)?;
    let candidates: Vec<_> = resolve_dynamic_actions(&context)
        .into_iter()
        .filter(|a| {
            a.id == action_id
                && a.target_actor_key.as_deref() == Some(owner)
                && a.availability.available
        })
        .collect();
    if candidates.len() != 1 {
        return Err("原交谈行动目前不可用或不唯一，请保持人物与当前目标一致".into());
    }
    let action = candidates.into_iter().next().unwrap();
    // 玩家那句话取自宿主当时保存的待复核绑定，与当时判定用的上下文一致
    let request = pending_npc_clue_request(&context, Some(&action), reply)
        .ok_or("当前下一目标不再是这位人物的待核验线索")?
        .with_player_line(planning["npcCluePending"]["request"]["playerLine"].as_str());
    let task = context
        .entities
        .iter()
        .find(|e| e.entity_type == "TASK" && e.entity_key == request.task_key)
        .ok_or("当前任务不存在")?;
    let frozen = if let Some(snapshot) = &frozen_snapshot {
        let tasks: Vec<_> = snapshot["graph"]["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["entityType"] == "TASK" && e["entityKey"] == task.entity_key)
            .collect();
        if tasks.len() != 1 {
            return Err("快照没有唯一原任务资料".into());
        }
        tasks[0]["payload"].clone()
    } else {
        let frozen_raw:String=db.query_row("SELECT payload FROM SimulationEntityState WHERE worldbookId=?1 AND branchId=?2 AND nodeId=?3 AND entityId=?4 AND stateKind='TASK_RUNTIME' ORDER BY id DESC LIMIT 1",params![world,branch,source,task.id],|r|r.get(0)).optional().map_err(|_| "读取原目标冻结记录失败")?.ok_or("旧对白没有冻结任务来源，不能猜测原线索")?;
        parse(&frozen_raw)?
    };
    let current_objective = task.payload["progression"]["objectives"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["id"] == request.objective_id))
        .ok_or("当前目标不存在")?;
    let frozen_objective = frozen["progression"]["objectives"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["id"] == request.objective_id))
        .ok_or("原对白没有这个目标")?;
    let frozen_next = frozen["progression"]["objectives"]
        .as_array()
        .and_then(|a| {
            a.iter().find(|o| {
                !frozen["progression"]["completedObjectiveIds"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&o["id"]))
            })
        });
    if frozen_objective != current_objective || frozen_next != Some(frozen_objective) {
        return Err("原目标已变化或当时不是待完成目标".into());
    }
    let origin = if let Some(binding) = planning.get("npcCluePending") {
        if binding["version"] != 1
            || binding["request"] != serde_json::to_value(&request).map_err(|_| "线索来源无效")?
            || binding["action"] != action.to_prompt_value()
            || !matches!(
                binding["status"].as_str(),
                Some("NOT_CONFIRMED" | "UNAVAILABLE" | "LEXICAL_UNCONFIRMED")
            )
        {
            return Err("已保存线索与当前原话、人物或事实不一致".into());
        }
        binding.clone()
    } else {
        if frozen_snapshot.is_some() {
            return Err("旧存档未保留完整待复核绑定，不能读取祖先实时资料补猜".into());
        }
        // Legacy compatibility requires an exact request body, never nearest log/time.
        let mut logs=db.prepare("SELECT id,skill FROM LlmCallLog WHERE worldbookId=?1 AND branchId=?2 AND worldbookVersionId IS ?3 AND worldSkillModuleKey='NPC_CLUE' AND skillKey='npc.clue.jev'").map_err(|_|"读取旧线索审计失败")?;
        let rows = logs
            .query_map(params![world, branch, version], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|_| "读取旧线索审计失败")?;
        let mut matching = vec![];
        for row in rows {
            let (id, prompt) = row.map_err(|_| "读取旧线索审计失败")?;
            if let Some((_, body)) = prompt.split_once("\n\n") {
                if let Ok(value) = serde_json::from_str::<Value>(body) {
                    if value == super::generation::npc_clue_decision::clue_state(&request) {
                        matching.push(json!({"id":id,"prompt":prompt}));
                    }
                }
            }
        }
        if matching.len() != 1 {
            return Err("旧对白缺少唯一且完整匹配的线索审计，不能猜测复核来源".into());
        }
        matching.remove(0)
    };
    let entities=rows(db,"SELECT json_object('id',id,'key',entityKey,'type',entityType,'name',name,'status',status,'summary',summary,'payload',payload,'source',sourceNodeId,'updatedAt',updatedAt) FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 ORDER BY id",world,branch)?;
    let relations=rows(db,"SELECT json_object('id',id,'from',fromEntityId,'to',toEntityId,'type',relationType,'status',status,'payload',payload,'source',sourceNodeId,'updatedAt',updatedAt) FROM SimulationRelation WHERE worldbookId=?1 AND branchId=?2 ORDER BY id",world,branch)?;
    let baseline = json!({"world":world,"branch":branch,"source":source,"active":active,"head":head,"state":state,
        "author":author,"worldAuthor":world_author,"worldRules":world_rules,"regions":regions_raw,"schema":schema_raw,"actors":actors,
        "entities":entities,"relations":relations,"planning":planning,"prose":prose,"episode":memories[0],"taskAtSource":frozen,"origin":origin,"frozenSnapshot":frozen_snapshot,"canonicalDialogueNodeId":canonical_source});
    Ok(Stored {
        world,
        branch,
        source,
        head,
        actor,
        state_id: state["id"].as_i64().ok_or("当前状态无效")?,
        version,
        context,
        action,
        request,
        baseline,
    })
}

fn describe(stored: &Stored) -> NpcClueRecheckDto {
    let task = stored
        .context
        .entities
        .iter()
        .find(|e| e.entity_key == stored.request.task_key)
        .unwrap();
    let npc = stored
        .context
        .entities
        .iter()
        .find(|e| e.entity_key == stored.request.target_key)
        .unwrap();
    let objective = task.payload["progression"]["objectives"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == stored.request.objective_id)
        .unwrap();
    NpcClueRecheckDto {
        worldbook_id: stored.world,
        branch_id: stored.branch,
        source_node_id: stored.source,
        expected_head_node_id: stored.head,
        revision: revision(stored),
        npc_name: npc.name.clone(),
        task_name: task.name.clone(),
        objective_text: objective["description"]
            .as_str()
            .unwrap_or("交谈目标")
            .into(),
        npc_reply: stored.request.npc_reply.clone(),
        available: true,
        reason: None,
    }
}

#[tauri::command]
pub fn get_npc_clue_recheck(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
    source_node_id: i64,
) -> Result<NpcClueRecheckDto, String> {
    let paths = state.current_paths()?;
    let scope = resolve_generation_scope(&paths.database_path, worldbook_id, Some(branch_id))?;
    let mut db =
        Connection::open_with_flags(&paths.database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|_| "读取原话复核失败")?;
    let tx = db.transaction().map_err(|_| "读取原话复核快照失败")?;
    match load(&tx, worldbook_id, branch_id, source_node_id) {
        Ok(stored) => {
            let mut dto = describe(&stored);
            if generation_status(&scope).running {
                dto.available = false;
                dto.reason = Some("剧情或复核仍在进行，请等待完成".into());
            }
            Ok(dto)
        }
        Err(reason) => Ok(NpcClueRecheckDto {
            worldbook_id,
            branch_id,
            source_node_id,
            expected_head_node_id: 0,
            revision: String::new(),
            npc_name: String::new(),
            task_name: String::new(),
            objective_text: String::new(),
            npc_reply: String::new(),
            available: false,
            reason: Some(reason),
        }),
    }
}

fn check(stored: &Stored, input: &NpcClueRecheckInput) -> Result<(), String> {
    if stored.head != input.expected_head_node_id || revision(stored) != input.revision {
        return Err(STALE.into());
    }
    Ok(())
}

fn model(db: &Connection) -> Result<ResolvedModelConfig, String> {
    let decision=db.query_row("SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE modelType='DECISION' AND isActive=1 AND callMethod='jev-systemone' AND TRIM(COALESCE(apiUrl,''))<>'' ORDER BY id DESC LIMIT 1",[],|r|Ok(ResolvedModelConfig{name:r.get(0)?,provider:r.get(1)?,api_url:r.get(2)?,api_key:r.get(3)?,protocol:r.get(4)?,network_mode:r.get(5)?,max_tokens:None,thinking_mode:None})).optional().map_err(|_|"读取线索核验模型失败")?;
    decision
        .or(load_default_chat_model(db)?)
        .ok_or_else(|| "复核需要启用 Jev 或默认文字模型".to_string())
}

fn save_call(
    db: &Connection,
    stored: &Stored,
    result: &RuntimeExecutionResult,
) -> Result<i64, String> {
    db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,skillVersion,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs) VALUES(?1,?2,?3,'NPC_CLUE_RECHECK',?4,1,?5,?6,?7,?8,?9,?10,?11)",params![stored.world,stored.version,stored.branch,result.skill_key,result.model_name,result.provider_name,format!("{}\n\n{}",result.rendered_system_prompt,result.rendered_user_prompt),result.raw_content,result.input_tokens,result.output_tokens,result.latency_ms]).map_err(|_|"保存原话复核审计失败；未自动重发")?;
    Ok(db.last_insert_rowid())
}

fn response(stored: &Stored, status: &str, message: &str) -> NpcClueRecheckResultDto {
    NpcClueRecheckResultDto {
        worldbook_id: stored.world,
        branch_id: stored.branch,
        source_node_id: stored.source,
        status: status.into(),
        node_id: None,
        message: message.into(),
        progress: None,
    }
}

#[tauri::command]
pub async fn recheck_npc_clue(
    state: State<'_, AppState>,
    input: NpcClueRecheckInput,
) -> Result<NpcClueRecheckResultDto, String> {
    let frozen = state.freeze_paths_for_request()?;
    let paths = frozen.current_paths()?;
    execute_recheck(&paths, input).await
}

async fn execute_recheck(
    paths: &AppPaths,
    input: NpcClueRecheckInput,
) -> Result<NpcClueRecheckResultDto, String> {
    let scope = resolve_generation_scope(
        &paths.database_path,
        input.worldbook_id,
        Some(input.branch_id),
    )?;
    let lease = acquire_generation(scope, None)?;
    let outcome = async {
        let (stored, model) = {
            let mut db =
                Connection::open(&paths.database_path).map_err(|_| "打开复核数据库失败")?;
            let tx = db.transaction().map_err(|_| "读取复核快照失败")?;
            let stored = load(
                &tx,
                input.worldbook_id,
                input.branch_id,
                input.source_node_id,
            )?;
            check(&stored, &input)?;
            let model = model(&tx)?;
            (stored, model)
        };
        let mut audit = NarrativeCallAudit::default();
        audit.worldbook_version_id = stored.version;
        let result = super::generation::npc_clue_decision::verify_saved_npc_clue(
            &paths,
            &model,
            &stored.request,
            &mut audit,
        )
        .await;
        let (decision, call) = match result {
            Ok(value) => value,
            Err(_) => {
                audit.flush(&paths, stored.world, stored.branch, false)?;
                return Ok(response(
                    &stored,
                    "UNAVAILABLE",
                    "原话核验未能完成；对话和进度保持，可稍后显式复核，没有自动重试",
                ));
            }
        };
        let mut db = Connection::open(&paths.database_path).map_err(|_| "保存复核审计失败")?;
        let call_id = save_call(&db, &stored, &call)?;
        if decision.probability < decision.request.acceptance_threshold() {
            return Ok(response(
                &stored,
                "NOT_CONFIRMED",
                "本次判定尚未确认原话满足目标；未改变进度，也未重演对白",
            ));
        }
        commit(&mut db, &input, &decision, call_id, &stored.baseline)
    }
    .await;
    match &outcome {
        Ok(result) if result.node_id.is_some() => {
            lease.succeed(result.node_id.unwrap(), NarrativeTurnOutcome::Completed)
        }
        _ => lease.release_without_turn(),
    };
    outcome
}

fn commit(
    db: &mut Connection,
    input: &NpcClueRecheckInput,
    decision: &NpcClueDecision,
    call_id: i64,
    expected_baseline: &Value,
) -> Result<NpcClueRecheckResultDto, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| "开始原话复核提交失败")?;
    let stored = load(
        &tx,
        input.worldbook_id,
        input.branch_id,
        input.source_node_id,
    )?;
    check(&stored, input)?;
    if decision.request != stored.request || &stored.baseline != expected_baseline {
        return Err(STALE.into());
    }
    let dto = describe(&stored);
    let prose=format!("重新核对了与{}的对话，已满足「{}」这一步的交谈目标。",dto.npc_name,dto.task_name);
    tx.execute("INSERT INTO NarrativeNode(worldbookId,worldbookVersionId,parentId,actorId,branchId,nodeType,mode,status,choiceSet,planningData,stateDelta,idempotencyKey) VALUES(?1,?2,?3,?4,?5,'NPC_CLUE_RECHECK','NPC_CLUE_RECHECK','COMPLETED','[]','{}','{}',?6)",params![stored.world,stored.version,stored.head,stored.actor,stored.branch,format!("clue-recheck:{}:{}:{}:{}",stored.branch,stored.source,stored.request.task_key,stored.request.objective_id)]).map_err(|_|"原话已复核或节点保存失败；未重复推进")?;
    let node = tx.last_insert_rowid();
    let outcome = prepare_npc_clue_recheck_progression(
        &stored.context,
        &stored.action,
        decision,
        stored.source,
        node,
        call_id,
    )?;
    let applied = apply_state_change_proposal(
        &tx,
        stored.world,
        stored.branch,
        node,
        stored.version,
        &outcome.state_proposal,
    )?;
    if !applied.rejected.is_empty() {
        return Err("复核进度不符合当前世界规则，本次未提交".into());
    }
    let current_task = outcome
        .next_task_name
        .as_deref()
        .unwrap_or(&stored.context.current_task);
    if let Some(next) = outcome.next_task_name.as_deref() {
        let next = stored
            .context
            .entities
            .iter()
            .find(|e| e.entity_type == "TASK" && e.name == next)
            .ok_or("后续任务不存在")?;
        let player = stored
            .context
            .entities
            .iter()
            .find(|e| e.entity_type == "ACTOR" && e.entity_key == stored.context.player_entity_key)
            .ok_or("主控实体不存在")?;
        tx.execute("UPDATE SimulationRelation SET status='INACTIVE',updatedAt=CURRENT_TIMESTAMP WHERE worldbookId=?1 AND branchId=?2 AND fromEntityId=?3 AND relationType='ACTOR_FOCUS_ON' AND status='ACTIVE'",params![stored.world,stored.branch,player.id]).map_err(|_|"更新任务焦点失败")?;
        let existing:Option<i64>=tx.query_row("SELECT id FROM SimulationRelation WHERE worldbookId=?1 AND branchId=?2 AND fromEntityId=?3 AND toEntityId=?4 AND relationType='ACTOR_FOCUS_ON' ORDER BY id LIMIT 1",params![stored.world,stored.branch,player.id,next.id],|r|r.get(0)).optional().map_err(|_|"读取任务焦点失败")?;
        if let Some(id) = existing {
            tx.execute("UPDATE SimulationRelation SET status='ACTIVE',sourceNodeId=?1,updatedAt=CURRENT_TIMESTAMP WHERE id=?2",params![node,id]).map_err(|_|"更新任务焦点失败")?;
        } else {
            tx.execute("INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload,sourceNodeId) VALUES(?1,?2,?3,?4,'ACTOR_FOCUS_ON','ACTIVE','{}',?5)",params![stored.world,stored.branch,player.id,next.id,node]).map_err(|_|"保存任务焦点失败")?;
        }
    }
    let progress = NarrativeProgressDto {
        summary: "原话复核确认，目标进度已更新".into(),
        changes: outcome
            .changes
            .iter()
            .map(|c| NarrativeProgressChangeDto {
                kind: c.kind.clone(),
                label: c.description.clone(),
            })
            .collect(),
        current_objective: outcome.current_objective.clone(),
    };
    let planning = json!({"summary":progress.summary,"outcome":"COMPLETED","claimScope":"NPC_SAID_RECHECK_NOT_NEW_DIALOGUE","progress":progress,"objectiveEvidence":outcome.changes,"actionEffects":[],
        "npcClueRecheck":{"version":1,"originalDialogueNodeId":stored.source,"canonicalDialogueNodeId":stored.baseline["canonicalDialogueNodeId"],"reviewCallId":call_id,"request":stored.request,"action":stored.action.to_prompt_value()}});
    let full_prose = match outcome.narrative_addendum {
        Some(addendum) => format!("{prose}\n\n{addendum}"),
        None => prose,
    };
    tx.execute("UPDATE NarrativeNode SET planningData=?1,stateDelta=?2 WHERE id=?3",params![planning.to_string(),json!({"sceneChanged":false,"taskChanged":current_task!=stored.context.current_task,"roundAdvanced":false}).to_string(),node]).map_err(|_|"保存复核来源失败")?;
    tx.execute("INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(?1,?2,?3)",params![node,full_prose,json!({"summary":progress.summary,"currentScene":stored.context.current_scene,"currentTask":current_task,"currentTime":stored.baseline["state"]["time"],"outcome":"COMPLETED"}).to_string()]).map_err(|_|"保存复核说明失败")?;
    tx.execute("INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) SELECT worldbookId,worldbookVersionId,?1,currentScene,?2,currentTime,globalState,resourceState FROM SimulationState WHERE id=?3",params![stored.branch,current_task,stored.state_id]).map_err(|_|"保存复核状态失败")?;
    let changed=tx.execute("UPDATE NarrativeBranch SET headNodeId=?1,updatedAt=CURRENT_TIMESTAMP WHERE id=?2 AND worldbookId=?3 AND headNodeId=?4",params![node,stored.branch,stored.world,stored.head]).map_err(|_|"保存复核时间线失败")?;
    if changed != 1 {
        return Err(STALE.into());
    }
    tx.commit().map_err(|_| "提交原话复核失败")?;
    let mut result = response(
        &stored,
        "CONFIRMED",
        "原话已确认，已更新任务进度；没有重新生成对白",
    );
    result.node_id = Some(node);
    result.progress = Some(progress);
    Ok(result)
}

#[cfg(test)]
#[path = "npc_clue_recheck_tests.rs"]
mod tests;
