//! 新模型世界的游玩（架构重设计第 4 阶段）。
//!
//! 一回合：玩家点了动作（或输入对上了某个动作）→ 本地执行效果、写事件、按条件判定步骤；只是描写
//! 就不改变任何状态。叙述由模型写，只拿到玩家已知层与这一轮的结果，写出越界内容（没揭示的材料、
//! 没听到的话、写反的状态）就交回重写一次，仍越界就不采用、只显示结果。动作的结果不依赖叙述：
//! 叙述调用失败时照常结算，玩家不会卡住。
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use crate::app_state::{AppPaths, AppState};
use crate::llm::{call_openai_compatible_model_observed, extract_json_payload, worldbuilding_json_params, ResolvedModelConfig};
use crate::services::world_model::chapter::{extended_world, Additions, Chapter, Step};
use crate::services::npc_state::{NpcStimulus, NpcStimulusKind};
use crate::services::world_model::play::{
    actions_here, chapter_progress, input_scene, narration_violations, narrator_context,
    perform_with, repeats, result_lines, steps_done,
};
use crate::services::world_model::input::{interpret, Reading};
use crate::services::world_model::checkpoint;
use crate::services::world_model::director::{self, DirectorAuditEntry, DirectorLlmCallAudit};
use crate::services::world_model::known::{detect_missing_actors, step_known, ActorCertainty, Known};
use crate::services::world_model::modules::LockTarget;
use crate::services::world_model::recall;
use crate::services::world_model::{
    known_facts, npc, store, Condition, EntityKind, Event, Place, Verb, Visibility, WorldDef,
    WorldState, TIME_ENTITY, TIME_SLOT,
};

#[path = "model_dialogue.rs"]
mod dialogue;
#[path = "model_free_action.rs"]
pub mod free_action;
use crate::services::world_runtime::load_default_chat_model;

const SKILL_KEY: &str = "world_model.narration";
const RECENT_TURNS: usize = 3;

const NARRATOR: &str = r#"你是文字冒险的旁白，用中文第二人称写这一轮发生的事：2 到 5 句，不超过 220 字。
旁白契约：
1. 世界的事实只来自 context（玩家此刻已知的东西）与 thisTurn（宿主这一轮实际结算的结果）。不写这两者以外的事实：不新增物品、人物、痕迹、文字、声音线索或状态变化，不替玩家做别的动作，不预告以后会发现什么，也不断言「没有某样东西」。
2. thisTurn.results 原样承认，不改写取值。材料原文与人物原话会单独完整显示给玩家，旁白概述即可，不必逐字照抄。
3. results 里有 STATEMENT 时，只让那个人用自己的口吻说出本轮 results 里的这些新话，可以自然改写语气，但不能多说他没说的事实，也不要把 context.heardStatements 里以前早就听过的旧话再顺带重背一遍。本轮没有 STATEMENT 时，人物不开口说新事实；context.heardStatements 是以前听过的旧话，只作背景参考，绝不让人物再重复背诵刷屏（若是交谈回合且 talkFollowup=GENTLE_NO_REPEAT，只写对方按心情与当前场景简短温和承接一两句）。context.present 里人物的 mood 是他此刻的心情，神态照它写；results 里有 WITHHELD 表示他还有话没说，不替他说，也不猜是什么。
4. thisTurn.kind=NARRATION 表示玩家只是描写自己的动作、想法或说话：只写他的动作与感受、眼前已知的景象，世界不因此发生任何变化，也不发现新东西；他对人说的话，对方只能用已知的事回应或简单应答。玩家写的若与 context 不符（例如说手里拿着并不在身上的东西），不要当真：照事实写（他伸手一摸才想起东西还在原处，或只写他说了这句话）。
5. thisTurn.kind=FAILED 表示动作做不了，写清楚为什么做不了（reason）。
6. context.present 里带 descriptionBeforeChanges 的东西已经变了：那是它原来的样子。knownState 里带「原来」的状态已经从「原来」变成了「值」，描写这样东西时只写「值」的样子，不再写描述里与「原来」相符的情形（例如树枝已移开，就不能再写它横在线上）。
7. 玩家身上只有 context.playerHolding 里的东西（本轮 results 里拿到的也算）。看到过、翻到过但没拿的东西还留在原处，不能写成拿着、捏着、揣着或带走。
8. context.time 是此刻的时间段（启用时间的世界才有）：天色、光线按它写；results 里有 TIME 就是时间刚推进到那一段，不要自己推进时间。
9. stepsCompleted 里的事刚刚做成，可以自然带一句；chapterFinished 为 true 时停在这里，不写收尾总结（收尾另行显示）。
只输出一个 JSON 对象：{"narration":"……"}"#;

fn open(state: &State<'_, AppState>) -> Result<(Connection, std::path::PathBuf), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    Ok((connection, paths.encryption_key_path.clone()))
}

/// 一个新模型世界此刻的样子：世界定义（含各章新增与标准动作）、当前章节与之前各章、事件、状态
pub(crate) struct Loaded {
    pub branch_id: i64,
    /// 作者写定的世界（不含各章新增与标准动作）
    pub base: WorldDef,
    pub world: WorldDef,
    pub chapter: Chapter,
    /// 当前章节从第几个事件、第几个回合开始
    pub start_event: usize,
    pub start_turn: usize,
    /// 之前的各章（不含当前章）
    pub earlier: Vec<Chapter>,
    pub events: Vec<Event>,
    pub state: WorldState,
    pub known: Known,
    /// 存下的定义：world（公开信息与作者秘密）、answerPlan 等
    pub definition: Value,
}

fn collect_referenced_statements(base: &WorldDef, earlier: &[Chapter], current: &Chapter) -> BTreeSet<String> {
    let mut refs = BTreeSet::new();
    let mut scan = |conds: &[Condition]| {
        for cond in conds {
            if let Condition::Heard { statement } = cond {
                refs.insert(statement.clone());
            }
        }
    };
    for action in &base.actions {
        scan(&action.preconditions);
        for effect in &action.effects {
            scan(&effect.when);
        }
    }
    for stmt in &base.statements {
        scan(&stmt.when);
    }
    for ch in earlier.iter().chain(std::iter::once(current)) {
        for step in &ch.steps {
            scan(std::slice::from_ref(&step.goal));
        }
        for action in &ch.additions.actions {
            scan(&action.preconditions);
            for effect in &action.effects {
                scan(&effect.when);
            }
        }
        for stmt in &ch.additions.statements {
            scan(&stmt.when);
        }
    }
    refs
}

pub(crate) fn load(connection: &Connection, worldbook_id: i64) -> Result<Loaded, String> {
    let definition = store::load_definition(connection, worldbook_id)?.ok_or("这个世界不是新模型世界")?;
    let base: WorldDef = serde_json::from_value(definition["model"].clone()).map_err(|_| "世界模型格式无效")?;
    let branch_id: i64 = connection
        .query_row("SELECT activeBranchId FROM Worldbook WHERE id=?1", [worldbook_id], |row| row.get(0))
        .map_err(|_| "读取世界分支失败")?;
    let stored = store::load_chapters(connection, worldbook_id, branch_id)?;
    let current = stored.last().ok_or("世界还没有章节")?;
    let (start_event, start_turn) = (current.start_event, current.start_turn);
    let mut chapters = stored.iter().map(|stored| serde_json::from_value::<Chapter>(stored.chapter.clone()).map_err(|_| "章节格式无效".to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let chapter = chapters.pop().ok_or("世界还没有章节")?;
    let events = store::load_events(connection, worldbook_id, branch_id)?;
    let heard_ids = events
        .iter()
        .filter_map(|event| match event {
            Event::StatementHeard { statement, .. } => Some(statement.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let referenced = collect_referenced_statements(&base, &chapters, &chapter);
    // 各章新增的东西都留在世界里；已完结旧章里从未听过、无条件且不再被引用的过时陈述自动退场，避免跨章说出过时台词
    let mut additions = Additions::default();
    for (is_earlier, added) in chapters
        .iter()
        .map(|ch| (true, &ch.additions))
        .chain(std::iter::once((false, &chapter.additions)))
    {
        additions.entities.extend(added.entities.iter().cloned());
        additions.routes.extend(added.routes.iter().cloned());
        additions.actions.extend(added.actions.iter().cloned());
        additions.materials.extend(added.materials.iter().cloned());
        additions.statements.extend(
            added
                .statements
                .iter()
                .filter(|stmt| {
                    !is_earlier
                        || heard_ids.contains(&stmt.id)
                        || !stmt.when.is_empty()
                        || referenced.contains(&stmt.id)
                })
                .cloned(),
        );
        additions.items.extend(added.items.iter().map(|(item, place)| (item.clone(), place.clone())));
        for (key, slots) in &added.slots {
            additions.slots.entry(key.clone()).or_default().extend(slots.iter().map(|(slot, def)| (slot.clone(), def.clone())));
        }
        for ability in &added.abilities {
            if !additions.abilities.iter().any(|existing| existing.key == ability.key) {
                additions.abilities.push(ability.clone());
            }
        }
        for sheet in &added.sheets {
            if !additions.sheets.iter().any(|existing| existing.key == sheet.key) {
                additions.sheets.push(sheet.clone());
            }
        }
        for arc in &added.director_arcs {
            if !additions.director_arcs.iter().any(|existing| existing.id == arc.id) {
                additions.director_arcs.push(arc.clone());
            }
        }
        for routine in &added.director_routines {
            if !additions.director_routines.iter().any(|existing| existing.id == routine.id) {
                additions.director_routines.push(routine.clone());
            }
        }
    }
    let world = extended_world(&base, &additions);
    let (state, known, _) = checkpoint::load_state_and_known(connection, worldbook_id, branch_id, &world, &events);
    Ok(Loaded { branch_id, base, world, chapter, start_event, start_turn, earlier: chapters, events, state, known, definition })
}

fn name(world: &WorldDef, key: &str) -> String {
    world.entity(key).map_or(key.to_string(), |entity| entity.name.clone())
}

/// 只输出玩家已知且非 HIDDEN 的状态槽标签（未观测的 ON_LOOK 与任何 HIDDEN 槽绝不进入前端面板）
fn known_visible_slots(world: &WorldDef, known_slots: &BTreeMap<(String, String), String>, entity_key: &str) -> Vec<Value> {
    let Some(entity) = world.entity(entity_key) else { return Vec::new() };
    entity
        .slots
        .iter()
        .filter(|(_, def)| def.visibility != Visibility::Hidden)
        .filter_map(|(slot, _)| {
            known_slots
                .get(&(entity_key.to_string(), slot.clone()))
                .map(|value| json!({"slot": slot, "value": value}))
        })
        .collect()
}

fn entity_actions(world: &WorldDef, shown_actions: &[Value], entity_key: &str) -> Vec<Value> {
    shown_actions
        .iter()
        .filter(|action| {
            action["id"]
                .as_str()
                .and_then(|id| world.action(id))
                .is_some_and(|def| {
                    def.target.as_deref() == Some(entity_key) || def.object.as_deref() == Some(entity_key)
                })
        })
        .map(|action| {
            json!({
                "id": action["id"],
                "label": action["label"],
                "available": action["available"],
                "reason": action["reason"],
            })
        })
        .collect()
}

fn build_modules_view(world: &WorldDef, state: &WorldState, known: &crate::services::world_model::known::Known) -> Option<Value> {
    let modules = world.modules.as_ref().filter(|m| !m.is_empty())?;
    let mut out = serde_json::Map::new();

    if let Some(attributes) = &modules.attributes {
        let items = attributes
            .defs
            .iter()
            .map(|def| {
                let base = state.base_attribute(world, &def.key);
                let bonus = modules.attribute_bonus(state.progression.as_deref(), &def.key);
                let locked = state.is_locked(&LockTarget::Attribute { key: def.key.clone() });
                json!({
                    "key": def.key,
                    "name": def.name,
                    "description": def.description,
                    "base": base,
                    "bonus": bonus,
                    "effective": base + bonus,
                    "min": def.min,
                    "max": def.max,
                    "locked": locked,
                })
            })
            .collect::<Vec<_>>();
        out.insert("attributes".into(), json!({ "items": items }));
    }

    if let Some(vitals) = &modules.vitals {
        let items = vitals
            .defs
            .iter()
            .map(|def| {
                let value = state.resources.get(&def.key).copied().unwrap_or(def.initial);
                let max = state.effective_vital_max(world, &def.key).unwrap_or(def.max);
                let default_band_id = def.band_for(def.initial).map(|b| b.id.as_str());
                let band = def.band_for(value).map(|b| {
                    let is_default = default_band_id == Some(b.id.as_str()) && b.check_modifier == 0;
                    json!({
                        "id": b.id,
                        "label": b.label,
                        "checkModifier": b.check_modifier,
                        "isDefault": is_default,
                    })
                });
                json!({
                    "key": def.key,
                    "label": def.label,
                    "style": def.style,
                    "value": value,
                    "min": def.min,
                    "max": max,
                    "baseMax": def.max,
                    "band": band,
                })
            })
            .collect::<Vec<_>>();
        out.insert("vitals".into(), json!({ "items": items }));
    }

    if let Some(progression) = &modules.progression {
        let current_key = state
            .progression
            .as_deref()
            .unwrap_or(progression.initial.as_str());
        let current = modules.tier_def(current_key);
        let current_rank = current.map_or(0, |t| t.rank);
        let next_tier = progression
            .tiers
            .iter()
            .filter(|tier| tier.rank > current_rank)
            .min_by_key(|tier| tier.rank)
            .map(|tier| json!({ "key": tier.key, "name": tier.name, "rank": tier.rank }));
        out.insert(
            "progression".into(),
            json!({
                "label": progression.label,
                "currentKey": current_key,
                "currentName": current.map_or(current_key, |t| t.name.as_str()),
                "currentRank": current_rank,
                "nextTier": next_tier,
            }),
        );
    }

    if let Some(abilities) = &modules.abilities {
        let items = abilities
            .defs
            .iter()
            .filter_map(|def| {
                let level = state.ability_level(&def.key);
                if level <= 0 {
                    return None;
                }
                let cost = def
                    .cost
                    .iter()
                    .map(|(res_key, amount)| {
                        let label = modules
                            .vital_def(res_key)
                            .map(|v| v.label.as_str())
                            .or_else(|| modules.currency_def(res_key).map(|c| c.name.as_str()))
                            .unwrap_or(res_key.as_str());
                        json!({ "key": res_key, "label": label, "amount": amount })
                    })
                    .collect::<Vec<_>>();
                let scaling_name = def
                    .scaling_attribute
                    .as_deref()
                    .and_then(|k| modules.attribute_def(k))
                    .map(|a| a.name.as_str());
                Some(json!({
                    "key": def.key,
                    "name": def.name,
                    "category": def.category,
                    "description": def.description,
                    "level": level,
                    "maxLevel": def.max_level,
                    "cost": cost,
                    "scalingAttribute": def.scaling_attribute,
                    "scalingAttributeName": scaling_name,
                    "checkBonus": def.check_bonus,
                }))
            })
            .collect::<Vec<_>>();
        out.insert(
            "abilities".into(),
            json!({ "label": abilities.label, "items": items }),
        );
    }

    if let Some(economy) = &modules.economy {
        let currencies = economy
            .currencies
            .iter()
            .map(|def| {
                let amount = state.resources.get(&def.key).copied().unwrap_or(def.initial);
                json!({
                    "key": def.key,
                    "name": def.name,
                    "amount": amount,
                    "formatted": def.format_amount(amount),
                })
            })
            .collect::<Vec<_>>();
        out.insert("economy".into(), json!({ "currencies": currencies }));
    }

    if let Some(dice) = &modules.dice {
        out.insert(
            "dice".into(),
            json!({
                "system": dice.system,
                "modifierFormula": dice.modifier_formula,
                "allowAdvantage": dice.allow_advantage,
            }),
        );
    }

    if let Some(sheets) = &modules.sheets {
        let items = sheets
            .defs
            .iter()
            .filter(|def| known.visible_sheets.contains(&def.key))
            .map(|def| {
                let runtime_rows = state.sheets.get(&def.key);
                let mut rows = Vec::new();
                if let Some(map) = runtime_rows {
                    for (row_id, cells) in map {
                        let row_locked = state.is_locked(&LockTarget::SheetRow {
                            sheet: def.key.clone(),
                            row_id: row_id.clone(),
                        });
                        let locked_columns = def
                            .columns
                            .iter()
                            .filter(|col| {
                                state.locked_fields.contains(&LockTarget::SheetCell {
                                    sheet: def.key.clone(),
                                    row_id: row_id.clone(),
                                    column: col.key.clone(),
                                })
                            })
                            .map(|col| col.key.clone())
                            .collect::<Vec<_>>();
                        rows.push(json!({
                            "id": row_id,
                            "locked": row_locked,
                            "cells": cells,
                            "lockedColumns": locked_columns,
                        }));
                    }
                }
                let columns = def
                    .columns
                    .iter()
                    .map(|col| {
                        json!({
                            "key": col.key,
                            "label": col.label,
                            "kind": col.kind,
                            "options": col.options,
                        })
                    })
                    .collect::<Vec<_>>();
                json!({
                    "key": def.key,
                    "title": def.title,
                    "columns": columns,
                    "rows": rows,
                })
            })
            .collect::<Vec<_>>();
        out.insert("sheets".into(), json!({ "items": items }));
    }

    let status_tags = state
        .status_tags
        .get(&world.player)
        .cloned()
        .unwrap_or_default();
    out.insert("statusTags".into(), json!(status_tags));
    out.insert(
        "lockedFields".into(),
        json!(state.locked_fields.iter().collect::<Vec<_>>()),
    );

    Some(Value::Object(out))
}

pub(crate) fn view(connection: &Connection, worldbook_id: i64, loaded: &Loaded) -> Result<Value, String> {
    let Loaded { world, chapter, events, state, known, definition, branch_id, start_event, start_turn, earlier, .. } = loaded;
    let info = &definition["world"];
    let here = world.entity(&state.location);
    let held_keys = world
        .entities
        .iter()
        .filter(|e| e.kind == EntityKind::Item && state.items.get(&e.key) == Some(&Place::HeldBy(world.player.clone())))
        .map(|e| e.key.clone())
        .chain(
            state
                .items
                .iter()
                .filter(|(k, place)| *place == &Place::HeldBy(world.player.clone()) && world.entity(k).is_none())
                .map(|(k, _)| k.clone()),
        )
        .collect::<Vec<_>>();
    let held = held_keys.iter().map(|item| name(world, item)).collect::<Vec<_>>();
    let mut progress = chapter_progress(world, events, *start_event, chapter);
    progress["number"] = json!(earlier.len() + 1);
    let finished = progress["finished"] == true;
    let actions = if finished { Vec::new() } else { actions_here(world, state) };

    let all_turns = store::load_turns(connection, worldbook_id, *branch_id)?;
    let stored_chapters = store::load_chapters(connection, worldbook_id, *branch_id)?;
    // 只显示本章的回合；之前各章只留标题与收尾
    let turns = all_turns.iter().skip(*start_turn).cloned().map(|turn| {
        let label = turn.action_id.as_deref().and_then(|id| world.action(id)).map(|action| action.label.clone());
        let mut value = json!(turn);
        value["actionLabel"] = json!(label);
        value
    }).collect::<Vec<_>>();

    // 1. 玩家角色详情（仅公开描述、身份、玩家动机与已知非隐藏状态槽）
    let player_entity = world.entity(&world.player);
    let player_profile = player_entity.and_then(|e| e.profile.as_ref());
    let player_detail = json!({
        "key": world.player,
        "name": name(world, &world.player),
        "role": player_profile.map(|p| p.role.trim()).filter(|s| !s.is_empty()),
        "description": player_entity.map(|e| e.description.as_str()).unwrap_or_default(),
        "motivation": player_profile.map(|p| p.motivation.as_str()).unwrap_or_default(),
        "slots": known_visible_slots(world, &known.slots, &world.player),
    });

    // 2. 随身背包物品详情卡片（含已知非隐藏状态槽与当前可用/受阻动作）
    let inventory = held_keys
        .iter()
        .map(|item_key| {
            let entity = world.entity(item_key);
            json!({
                "key": item_key,
                "name": name(world, item_key),
                "description": entity.map(|e| e.description.as_str()).unwrap_or_default(),
                "slots": known_visible_slots(world, &known.slots, item_key),
                "actions": entity_actions(world, &actions, item_key),
            })
        })
        .collect::<Vec<_>>();

    // 3. 人物与跨章私聊档案（严格不输出 agenda、biography 与未听陈述）
    let done_steps = steps_done(world, events, *start_event, &chapter.steps);
    let current_goal = chapter.steps.get(done_steps).map(|step| &step.goal);
    let scene_for_nav = input_scene(world, state, known, current_goal);
    let chapter_seq_for_turn = |turn_idx: usize| -> i64 {
        stored_chapters
            .iter()
            .rfind(|ch| ch.start_turn <= turn_idx)
            .map(|ch| ch.seq)
            .unwrap_or(1)
    };
    let mut npcs = world
        .entities
        .iter()
        .enumerate()
        .filter(|(_, entity)| entity.kind == EntityKind::Actor && entity.key != world.player)
        .filter_map(|(order_idx, entity)| {
            let loc_key = state.location_of(world, &entity.key);
            let present = loc_key.as_deref() == Some(state.location.as_str());
            let intel = known.actor_intel.get(&entity.key);
            let met = intel.is_some();
            let chat_history = all_turns
                .iter()
                .enumerate()
                .filter_map(|(turn_idx, turn)| {
                    let act_id = turn.action_id.as_deref()?;
                    let targets_actor = act_id == format!("talk:{}", entity.key)
                        || world.action(act_id).is_some_and(|def| {
                            def.verb == Verb::Talk && def.target.as_deref() == Some(entity.key.as_str())
                        });
                    if !targets_actor {
                        return None;
                    }
                    let result_arr = turn.result.as_array();
                    if result_arr.is_some_and(|items| items.iter().any(|r| r["kind"] == "FAILED")) {
                        return None;
                    }
                    let statements = result_arr
                        .into_iter()
                        .flatten()
                        .filter(|r| {
                            r["kind"] == "STATEMENT"
                                && r["speaker"].as_str().is_none_or(|sp| sp == entity.name)
                        })
                        .filter_map(|r| r["text"].as_str().map(str::to_string))
                        .collect::<Vec<_>>();
                    let mood_changes = result_arr
                        .into_iter()
                        .flatten()
                        .filter(|r| {
                            r["kind"] == "MOOD"
                                && r["text"].as_str().is_some_and(|t| t.starts_with(&entity.name))
                        })
                        .filter_map(|r| r["text"].as_str().map(str::to_string))
                        .collect::<Vec<_>>();
                    let action_label = world.action(act_id).map(|def| def.label.clone());
                    Some(json!({
                        "id": turn.id,
                        "chapterSeq": chapter_seq_for_turn(turn_idx),
                        "inputText": turn.input_text,
                        "actionLabel": action_label,
                        "narration": turn.narration,
                        "statements": statements,
                        "moodChanges": mood_changes,
                    }))
                })
                .collect::<Vec<_>>();
            let heard_statements = world
                .statements
                .iter()
                .filter(|s| s.actor == entity.key && known.heard.contains(&s.id))
                .map(|s| json!({"id": s.id, "text": s.text}))
                .collect::<Vec<_>>();
            let talked = !chat_history.is_empty()
                || !heard_statements.is_empty()
                || events.iter().any(|ev| match ev {
                    Event::ActionPerformed { verb: Verb::Talk, target: Some(t), .. } => t == &entity.key,
                    Event::NpcRemembered { actor, .. } => actor == &entity.key,
                    _ => false,
                });
            if !present && !met && !talked {
                return None;
            }
            let mood = state.mood(&entity.key);
            let shown_talk = actions.iter().find(|a| {
                a["id"].as_str().and_then(|id| world.action(id)).is_some_and(|def| {
                    def.verb == Verb::Talk && def.target.as_deref() == Some(entity.key.as_str())
                })
            });
            let fallback_talk = world
                .actions
                .iter()
                .find(|def| def.verb == Verb::Talk && def.target.as_deref() == Some(entity.key.as_str()))
                .map(|def| def.id.clone());
            let talk_action_id = shown_talk
                .and_then(|a| a["id"].as_str().map(str::to_string))
                .or(fallback_talk);
            let can_talk_now = !finished && present && shown_talk.is_some_and(|a| a["available"] == true);
            // 严禁读取真实 loc_key 导航未在场人物：严格以玩家已知情报 known.actor_intel 为准
            let known_away_loc = intel
                .filter(|info| info.certainty != ActorCertainty::Missing)
                .map(|info| info.location.as_str());
            let (go_action_id, go_action_label) = if !present && !finished {
                known_away_loc
                    .and_then(|dest| {
                        actions
                            .iter()
                            .find(|a| {
                                a["available"] == true
                                    && a["id"].as_str().and_then(|id| world.action(id)).is_some_and(|def| {
                                        def.verb == Verb::Go && def.target.as_deref() == Some(dest)
                                    })
                            })
                            .and_then(|a| Some((a["id"].as_str()?.to_string(), a["label"].as_str()?.to_string())))
                            .or_else(|| {
                                scene_for_nav
                                    .choices
                                    .iter()
                                    .find(|c| {
                                        c.verb == Verb::Go
                                            && world.action(&c.id).and_then(|def| def.target.as_deref()) == Some(dest)
                                    })
                                    .map(|c| (c.id.clone(), c.label.clone()))
                            })
                    })
                    .map_or((None, None), |(id, label)| (Some(id), Some(label)))
            } else {
                (None, None)
            };
            let location_name = if present {
                Some(name(world, &state.location))
            } else {
                intel.map(|info| name(world, &info.location))
            };
            let withheld_hint = events
                .iter()
                .any(|ev| matches!(ev, Event::StatementsWithheld { actor } if actor == &entity.key))
                && world
                    .statements
                    .iter()
                    .any(|s| s.actor == entity.key && !known.heard.contains(&s.id));

            let mut npc_card = json!({
                "key": entity.key,
                "name": entity.name,
                "role": entity.profile.as_ref().map(|p| p.role.trim()).filter(|s| !s.is_empty()),
                "description": entity.description,
                "present": present,
                "locationName": location_name,
                "mood": npc::mood_word(&mood),
                "trust": mood.trust,
                "affinity": mood.affinity,
                "warmth": mood.warmth,
                "anger": mood.anger,
                "fear": mood.fear,
                "talked": talked,
                "talkActionId": talk_action_id,
                "canTalkNow": can_talk_now,
                "goActionId": go_action_id,
                "goActionLabel": go_action_label,
                "withheldHint": withheld_hint,
                "heardStatements": heard_statements,
                "chatHistory": chat_history,
            });
            if world.director.is_some() {
                if let Some(info) = intel {
                    npc_card["intelCertainty"] = json!(info.certainty);
                    if let Some(hint) = &info.hint {
                        npc_card["intelHint"] = json!(hint);
                    }
                    if let Some(trace) = &info.missing_trace {
                        npc_card["missingTrace"] = json!(trace);
                    }
                }
            }
            Some((!present, order_idx, npc_card))
        })
        .collect::<Vec<_>>();
    npcs.sort_by_key(|(not_present, order_idx, _)| (*not_present, *order_idx));
    let npcs = npcs.into_iter().map(|(_, _, val)| val).collect::<Vec<_>>();

    // 4. 当前场景详情（固定物件、已翻找可见的容器内物品、地面可见物品与出口）
    let fixtures = world
        .entities
        .iter()
        .filter(|e| {
            e.kind == EntityKind::Fixture
                && state.location_of(world, &e.key).as_deref() == Some(state.location.as_str())
        })
        .map(|fixture| {
            let in_fixture = Place::In(fixture.key.clone());
            let contained_items = world
                .entities
                .iter()
                .filter(|item| {
                    item.kind == EntityKind::Item
                        && known.items.get(&item.key) == Some(&in_fixture)
                        && state.items.get(&item.key) == Some(&in_fixture)
                })
                .map(|item| {
                    json!({
                        "key": item.key,
                        "name": item.name,
                        "description": item.description,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "key": fixture.key,
                "name": fixture.name,
                "description": fixture.description,
                "slots": known_visible_slots(world, &known.slots, &fixture.key),
                "containedItems": contained_items,
                "actions": entity_actions(world, &actions, &fixture.key),
            })
        })
        .collect::<Vec<_>>();

    let on_ground = Place::At(state.location.clone());
    let ground_items = world
        .entities
        .iter()
        .filter(|item| {
            item.kind == EntityKind::Item
                && known.items.get(&item.key) == Some(&on_ground)
                && state.items.get(&item.key) == Some(&on_ground)
        })
        .map(|item| {
            json!({
                "key": item.key,
                "name": item.name,
                "description": item.description,
                "slots": known_visible_slots(world, &known.slots, &item.key),
                "actions": entity_actions(world, &actions, &item.key),
            })
        })
        .collect::<Vec<_>>();

    let mut seen_exits = BTreeSet::new();
    let exits = world
        .routes
        .iter()
        .filter(|route| route.from == state.location && seen_exits.insert(route.to.clone()))
        .map(|route| {
            let dest_key = &route.to;
            let dest = world.entity(dest_key);
            let visited = known.visited.contains(dest_key);
            let locked = route.locked && !state.unlocked.contains(dest_key);
            let go_shown = actions.iter().find(|a| {
                a["id"].as_str().and_then(|id| world.action(id)).is_some_and(|def| {
                    def.verb == Verb::Go && def.target.as_deref() == Some(dest_key.as_str())
                })
            });
            json!({
                "key": dest_key,
                "name": name(world, dest_key),
                "description": dest.map(|d| d.description.as_str()).unwrap_or_default(),
                "visited": visited,
                "locked": locked,
                "actionId": go_shown.and_then(|a| a["id"].as_str()),
                "actionLabel": go_shown.and_then(|a| a["label"].as_str()),
                "available": go_shown.and_then(|a| a["available"].as_bool()).unwrap_or(false),
                "reason": go_shown.and_then(|a| a["reason"].as_str()),
            })
        })
        .collect::<Vec<_>>();

    let mut scene_detail = json!({
        "key": state.location,
        "name": here.map(|l| l.name.as_str()).unwrap_or(state.location.as_str()),
        "description": here.map(|l| l.description.as_str()).unwrap_or_default(),
        "fixtures": fixtures,
        "groundItems": ground_items,
        "exits": exits,
    });
    if let Some(traces) = state.location_traces.get(&state.location).filter(|v| !v.is_empty()) {
        scene_detail["locationTraces"] = json!(traces);
    }

    // 5. 全分支已获材料与已听人物线索归档（严格仅限 known.revealed 与 known.heard）
    let journal = json!({
        "materials": world
            .materials
            .iter()
            .filter(|m| known.revealed.contains(&m.id))
            .map(|m| json!({"id": m.id, "title": m.title, "text": m.content}))
            .collect::<Vec<_>>(),
        "statements": world
            .statements
            .iter()
            .filter(|s| known.heard.contains(&s.id))
            .map(|s| json!({
                "id": s.id,
                "speakerKey": s.actor,
                "speakerName": name(world, &s.actor),
                "text": s.text,
            }))
            .collect::<Vec<_>>(),
    });

    let managed_resources = world
        .modules
        .as_ref()
        .map(|m| m.managed_resource_keys())
        .unwrap_or_default();
    let visible_resources = if managed_resources.is_empty() {
        state.resources.clone()
    } else {
        state
            .resources
            .iter()
            .filter(|(k, _)| !managed_resources.contains(*k))
            .map(|(k, v)| (k.clone(), *v))
            .collect::<BTreeMap<_, _>>()
    };

    let mut payload = json!({
        "worldbookId": worldbook_id, "branchId": branch_id,
        "name": info["name"], "summary": info["summary"],
        "player": name(world, &world.player),
        "playerDetail": player_detail,
        "location": {"name": here.map(|l| &l.name), "description": here.map(|l| &l.description)},
        "resources": visible_resources, "held": held,
        "inventory": inventory,
        "time": state.slot(TIME_ENTITY, TIME_SLOT),
        // 在场的人和他此刻的样子（一个词，不显示数字）
        "people": world.entities.iter().filter(|entity| entity.kind == EntityKind::Actor && entity.key != world.player
            && state.location_of(world, &entity.key).as_deref() == Some(state.location.as_str()))
            .map(|entity| json!({"name": entity.name, "mood": npc::mood_word(&state.mood(&entity.key))})).collect::<Vec<_>>(),
        "npcs": npcs,
        "sceneDetail": scene_detail,
        "journal": journal,
        "chapter": progress, "actions": actions, "turns": turns, "eventCount": events.len(),
        "earlierChapters": earlier.iter().map(|chapter| json!({"title": chapter.title, "resolution": chapter.resolution})).collect::<Vec<_>>(),
    });
    if let Some(modules_view) = build_modules_view(world, state, &known) {
        payload["modules"] = modules_view;
    }
    if let Some(director_def) = &world.director {
        let clocks = director_def
            .arcs
            .iter()
            .filter_map(|arc| {
                let current = known.visible_arcs.get(&arc.id).copied()?;
                let halted = !arc.halt_when.is_empty()
                    && arc.halt_when.iter().all(|c| state.holds_condition(world, c));
                Some(json!({
                    "id": arc.id,
                    "title": arc.title,
                    "current": current,
                    "max": arc.max_segments,
                    "public": arc.visibility == Visibility::Visible,
                    "halted": halted,
                }))
            })
            .collect::<Vec<_>>();
        if !clocks.is_empty() {
            payload["directorClocks"] = json!(clocks);
        }
        if !known.learned_rumors.is_empty() {
            payload["rumors"] = json!(known.learned_rumors);
        }
    }
    Ok(payload)
}

#[tauri::command]
pub fn get_model_play_state(state: State<'_, AppState>, worldbook_id: i64) -> Result<Value, String> {
    let (connection, _) = open(&state)?;
    let loaded = load(&connection, worldbook_id)?;
    view(&connection, worldbook_id, &loaded)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelToggleFieldLockInput {
    pub worldbook_id: i64,
    pub target: LockTarget,
    pub locked: bool,
}

fn validate_lock_target(world: &WorldDef, known: &crate::services::world_model::known::Known, state: &WorldState, target: &LockTarget) -> Result<(), String> {
    match target {
        LockTarget::Attribute { key } => {
            world
                .modules
                .as_ref()
                .and_then(|m| m.attribute_def(key))
                .ok_or_else(|| format!("属性「{key}」不存在"))?;
            Ok(())
        }
        LockTarget::Slot { entity, slot } => {
            let def = world
                .entity(entity)
                .and_then(|e| e.slots.get(slot))
                .ok_or_else(|| format!("实体「{entity}」的状态「{slot}」不存在"))?;
            if def.visibility == Visibility::Hidden || !known.slots.contains_key(&(entity.clone(), slot.clone())) {
                return Err("只能锁定当前已知的公开状态".into());
            }
            Ok(())
        }
        LockTarget::SheetRow { sheet, row_id } => {
            let def = world
                .modules
                .as_ref()
                .and_then(|m| m.sheet_def(sheet))
                .ok_or_else(|| format!("扩展表「{sheet}」不存在"))?;
            if !known.visible_sheets.contains(&def.key) {
                return Err("只能锁定当前可见的扩展表".into());
            }
            if !state.sheets.get(sheet).is_some_and(|rows| rows.contains_key(row_id)) {
                return Err(format!("扩展表「{}」中不存在行「{row_id}」", def.title));
            }
            Ok(())
        }
        LockTarget::SheetCell { sheet, row_id, column } => {
            let def = world
                .modules
                .as_ref()
                .and_then(|m| m.sheet_def(sheet))
                .ok_or_else(|| format!("扩展表「{sheet}」不存在"))?;
            if !known.visible_sheets.contains(&def.key) {
                return Err("只能锁定当前可见的扩展表".into());
            }
            if !def.columns.iter().any(|c| &c.key == column) {
                return Err(format!("扩展表「{}」中不存在列「{column}」", def.title));
            }
            if !state.sheets.get(sheet).is_some_and(|rows| rows.contains_key(row_id)) {
                return Err(format!("扩展表「{}」中不存在行「{row_id}」", def.title));
            }
            Ok(())
        }
    }
}

pub(crate) fn toggle_field_lock_with_conn(connection: &mut Connection, input: &ModelToggleFieldLockInput) -> Result<Value, String> {
    let loaded = load(connection, input.worldbook_id)?;
    validate_lock_target(&loaded.world, &loaded.known, &loaded.state, &input.target)?;
    let currently_locked = loaded.state.locked_fields.contains(&input.target);
    if currently_locked != input.locked {
        let event = if input.locked {
            Event::FieldLocked { target: input.target.clone() }
        } else {
            Event::FieldUnlocked { target: input.target.clone() }
        };
        let tx = connection.transaction().map_err(|_| "开启事务失败")?;
        store::append_events(&tx, input.worldbook_id, loaded.branch_id, None, &[event])?;
        tx.commit().map_err(|_| "保存锁定状态失败")?;
    }
    let refreshed = load(connection, input.worldbook_id)?;
    view(connection, input.worldbook_id, &refreshed)
}

#[tauri::command]
pub fn model_toggle_field_lock(state: State<'_, AppState>, input: ModelToggleFieldLockInput) -> Result<Value, String> {
    let (mut connection, _) = open(&state)?;
    toggle_field_lock_with_conn(&mut connection, &input)
}

/// 玩家写的一句话怎么读（第 6 阶段，设计 4.11）：以当前步骤为准，给出要做的动作、几个可选的动作、
/// 拦下的原因，或只是描写。只给读法，由玩家确认后才执行；选中的动作此刻做不了时直接说明原因。
pub(crate) fn read_input(loaded: &Loaded, text: &str) -> Value {
    let done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
    let goal = loaded.chapter.steps.get(done).map(|step| &step.goal);
    let scene = input_scene(&loaded.world, &loaded.state, &loaded.known, goal);
    let shown = actions_here(&loaded.world, &loaded.state);
    let action = |id: &str| shown.iter().find(|action| action["id"] == id)
        .map(|action| json!({"id": id, "label": action["label"], "available": action["available"], "reason": action["reason"]}))
        // 不相邻的地点：一次走过去
        .or_else(|| scene.choices.iter().find(|choice| choice.id == id).map(|choice| json!({"id": id, "label": choice.label, "available": true, "reason": null})));
    match interpret(&scene, text) {
        Reading::Step { action: id } | Reading::Action { action: id } if action(&id).is_some_and(|found| found["available"] != true) => {
            let found = action(&id).unwrap_or_default();
            json!({"kind": "BLOCKED", "reason": format!("「{}」现在做不了：{}", found["label"].as_str().unwrap_or_default(), found["reason"].as_str().unwrap_or_default()),
                "action": found})
        }
        Reading::Step { action: id } => json!({"kind": "STEP", "action": action(&id)}),
        Reading::Action { action: id } => json!({"kind": "ACTION", "action": action(&id)}),
        Reading::Ambiguous { actions } => json!({"kind": "AMBIGUOUS", "actions": actions.iter().filter_map(|id| action(id)).collect::<Vec<_>>()}),
        Reading::Blocked { reason } => json!({"kind": "BLOCKED", "reason": reason}),
        Reading::FreeAction { ability } => {
            let ability_name = ability.as_deref().and_then(|key| {
                loaded
                    .world
                    .modules
                    .as_ref()
                    .and_then(|m| m.ability_def(key))
                    .map(|d| d.name.as_str())
            });
            json!({
                "kind": "FREE_ACTION",
                "ability": ability,
                "abilityName": ability_name,
                "usesDice": loaded.world.modules.as_ref().and_then(|m| m.dice.as_ref()).is_some(),
            })
        }
        Reading::RerouteSuggested => json!({"kind": "REROUTE_SUGGESTED"}),
        Reading::Narration => json!({"kind": "NARRATION"}),
    }
}

#[tauri::command]
pub fn interpret_player_input(state: State<'_, AppState>, worldbook_id: i64, text: String) -> Result<Value, String> {
    let (connection, _) = open(&state)?;
    let loaded = load(&connection, worldbook_id)?;
    Ok(read_input(&loaded, &text))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPlayTurnInput {
    pub worldbook_id: i64,
    /// 按钮或确认过的动作
    #[serde(default)]
    pub action_id: Option<String>,
    /// 玩家写的话（只有它时是描写回合，不改变状态）
    #[serde(default)]
    pub text: Option<String>,
    /// 提交时看到的事件数，结算前核对，防止两次点击叠在一起
    pub expected_events: usize,
}

pub(crate) struct NarrationOutcome {
    pub(crate) narration: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) calls: Vec<CallRecord>,
}

/// 一次叙述调用的审计（模型调用期间不持有数据库连接，结束后一并写入）
pub(crate) struct CallRecord {
    skill: &'static str,
    /// 模型名与提供方
    by: (String, Option<String>),
    prompt: String,
    response: Option<String>,
    tokens: (Option<i64>, Option<i64>),
    latency: i64,
    error: Option<(&'static str, String)>,
}

fn save_calls(connection: &Connection, worldbook_id: i64, branch_id: i64, calls: &[CallRecord]) -> Result<(), String> {
    for call in calls {
        connection.execute(
            "INSERT INTO LlmCallLog(worldbookId,branchId,skillKey,skillVersion,worldSkillModuleKey,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage) VALUES(?1,?2,?3,1,'WORLD_MODEL',?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![worldbook_id, branch_id, call.skill, call.by.0, call.by.1, call.prompt, call.response, call.tokens.0, call.tokens.1,
                call.latency, call.error.as_ref().map(|e| e.0), call.error.as_ref().map(|e| e.1.clone())],
        ).map_err(|_| "保存叙述调用记录失败")?;
    }
    Ok(())
}

/// 写叙述：越界就带着问题重写一次，仍越界不采用。调用期间不碰数据库。
/// `closing`：这一轮做完了本章时的收尾原文（收尾另用卡片显示，正文不能抄它）
async fn narrate(model: &ResolvedModelConfig, key: &Path, world: &WorldDef, after: &WorldState, request: Value, closing: Option<&str>) -> NarrationOutcome {
    let mut feedback: Option<Vec<String>> = None;
    let mut calls = Vec::new();
    let by = (model.name.clone(), model.provider.clone());
    for attempt in 0..2 {
        let mut user = request.clone();
        if let Some(problems) = &feedback {
            user["previousAttemptProblems"] = json!(problems);
        }
        let messages = vec![json!({"role": "system", "content": NARRATOR}), json!({"role": "user", "content": user.to_string()})];
        let prompt = serde_json::to_string(&messages).unwrap_or_default();
        // 叙述不需要推理：在核实过的 DeepSeek 白名单上关掉思考（推理吃掉额度时正文会是空的）；
        // Gemini 2.5/3 默认开启思考且共享 maxOutputTokens，需留足思考与正文空间。
        let max_tokens = crate::services::support::gemini_output_budget(model, 1024, 8192);
        let params = match worldbuilding_json_params(model, Some(json!({"max_tokens": max_tokens}))) {
            Ok(params) => crate::services::support::apply_gemini_low_thinking_default(model, params),
            Err(error) => return NarrationOutcome { narration: None, note: Some(error), calls },
        };
        let started = Instant::now();
        let called = call_openai_compatible_model_observed(model, messages, params, key).await;
        let latency = started.elapsed().as_millis() as i64;
        let result = match called {
            Ok(result) => result,
            Err(error) => {
                let message = crate::services::narrative_call_audit::safe_provider_failure_detail(&error.message)
                    .unwrap_or_else(|| "叙述模型调用失败".into());
                let (observed_response, observed_tokens) = match error.response {
                    Some(observed) => (
                        (!observed.content.is_empty()).then_some(observed.content),
                        (observed.prompt_tokens, observed.completion_tokens),
                    ),
                    None => (None, (None, None)),
                };
                calls.push(CallRecord { skill: SKILL_KEY, by: by.clone(), prompt, response: observed_response, tokens: observed_tokens, latency, error: Some(("PROVIDER_CALL_FAILED", message.clone())) });
                // 空正文、偶发断线：同样的请求再试一次
                if attempt == 0 && feedback.is_none() {
                    continue;
                }
                return NarrationOutcome { narration: None, note: Some(format!("叙述没写成（{message}），这一轮的结果照常记下了")), calls };
            }
        };
        let tokens = (result.prompt_tokens, result.completion_tokens);
        let narration = extract_json_payload(&result.content).ok()
            .and_then(|payload| payload["narration"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string));
        let Some(narration) = narration else {
            calls.push(CallRecord { skill: SKILL_KEY, by: by.clone(), prompt, response: Some(result.content), tokens, latency, error: Some(("MODEL_OUTPUT_INVALID", "叙述不是有效 JSON".into())) });
            return NarrationOutcome { narration: None, note: Some("叙述格式无效，这一轮只显示结果".into()), calls };
        };
        let mut problems = narration_violations(world, after, &narration);
        if let Some(chunk) = closing.and_then(|closing| repeats(&narration, closing)) {
            problems.push(format!("把本章收尾写进了正文（{chunk}）；收尾另行显示，正文停在这一轮发生的事"));
        }
        if problems.is_empty() {
            calls.push(CallRecord { skill: SKILL_KEY, by: by.clone(), prompt, response: Some(result.content), tokens, latency, error: None });
            return NarrationOutcome { narration: Some(narration), note: None, calls };
        }
        calls.push(CallRecord { skill: SKILL_KEY, by: by.clone(), prompt, response: Some(result.content), tokens, latency, error: Some(("NARRATION_BOUNDARY", problems.join("；"))) });
        feedback = Some(problems);
    }
    NarrationOutcome { narration: None, note: Some("叙述写出了玩家还不知道的事，没有采用；这一轮只显示结果".into()), calls }
}

async fn resolve_initial_tone(
    paths: Option<&AppPaths>,
    jev: Option<&ResolvedModelConfig>,
    has_chat_model: bool,
    addressee: Option<&(String, String)>,
    text: Option<&str>,
    calls: &mut Vec<CallRecord>,
) -> dialogue::Tone {
    match (addressee, paths, jev, text) {
        (Some((npc_name, _)), Some(paths), Some(jev), Some(text)) => {
            let classified = dialogue::classify(paths, jev, npc_name, text, calls).await;
            // Jev 仅识别固定基础词；当玩家说出「一起看」「增进感情」等亲近提议而 Jev 判为 NEUTRAL/None 时，合并进同一次人物台词调用复判
            if classified.as_ref().is_none_or(|s| s.kind() == NpcStimulusKind::Neutral)
                && has_chat_model
                && npc::has_rapport_candidate(text)
            {
                dialogue::Tone::Merged(None)
            } else {
                dialogue::Tone::Settled(classified)
            }
        }
        (Some(_), _, _, Some(_)) if has_chat_model => dialogue::Tone::Merged(None),
        (Some(_), _, _, Some(_)) => dialogue::Tone::Settled(None),
        _ => dialogue::Tone::Settled(Some(npc::neutral())),
    }
}

fn call_record_from_director(audit: DirectorLlmCallAudit) -> CallRecord {
    CallRecord {
        skill: director::LAYER2_SKILL_KEY,
        by: (audit.model_name, audit.provider_name),
        prompt: audit.prompt,
        response: audit.response,
        tokens: (audit.input_tokens, audit.output_tokens),
        latency: audit.latency_ms,
        error: audit.error,
    }
}

async fn apply_pending_layer2_director(
    model: Option<&ResolvedModelConfig>,
    key: &Path,
    prepared: &mut PreparedTurn,
    calls: &mut Vec<CallRecord>,
) {
    let Some(pending) = prepared.pending_ai_director.take() else {
        return;
    };
    let Some(model) = model else {
        return;
    };
    let known_now = known_facts(&prepared.world, &prepared.history);
    let l2 = director::run_layer2_ai_director(
        model,
        key,
        &prepared.world,
        &prepared.after,
        &known_now,
        &pending.completed_steps,
        &pending.remaining_steps,
        prepared.talked.as_deref(),
        &pending.trigger,
        pending.applied_ops,
    )
    .await;
    if let Some(call) = l2.call {
        calls.push(call_record_from_director(call));
    }
    prepared.director_audits.extend(l2.audits);
    if l2.events.is_empty() {
        return;
    }
    for ev in &l2.events {
        prepared.after.apply(ev);
    }
    prepared.events.extend(l2.events.iter().cloned());
    prepared.history.extend(l2.events);

    let before_events = &prepared.history[..pending.before_events_len];
    let before_done = steps_done(&prepared.world, before_events, pending.start_event, &prepared.chapter.steps);
    let after_done = steps_done(&prepared.world, &prepared.history, pending.start_event, &prepared.chapter.steps);
    let completed = prepared.chapter.steps[before_done..after_done]
        .iter()
        .map(|s| s.description.clone())
        .collect::<Vec<_>>();
    let finished = after_done == prepared.chapter.steps.len();
    let mut result = result_lines(&prepared.world, &prepared.events);
    if let Some(reason) = &pending.reason {
        result.push(json!({"kind": "FAILED", "text": format!("做不了：{reason}")}));
    }
    if let Some(stopped) = &pending.stopped_at {
        result.push(json!({"kind": "FAILED", "text": stopped}));
    }
    for step in &completed {
        result.push(json!({"kind": "STEP", "text": format!("完成：{step}")}));
    }
    let has_new_statement = prepared
        .events
        .iter()
        .any(|event| matches!(event, Event::StatementHeard { .. }));
    let mut this_turn = json!({
        "kind": prepared.kind,
        "playerText": prepared.text,
        "action": pending.label,
        "reason": pending.reason,
        "results": result,
        "stepsCompleted": completed,
        "chapterFinished": finished,
    });
    if prepared.talked.is_some() && !has_new_statement {
        this_turn["talkFollowup"] = json!("GENTLE_NO_REPEAT");
    }
    let mut ctx = narrator_context(&prepared.world, before_events, &prepared.history, &prepared.after);
    if let Some(recalled) = &pending.recalled_chronicle {
        ctx["recalledChronicle"] = recalled.clone();
    }
    prepared.result = result;
    prepared.finished = finished;
    prepared.closing = finished.then(|| prepared.chapter.resolution.clone());
    prepared.request = json!({
        "context": ctx,
        "thisTurn": this_turn,
        "opening": pending.opening,
        "recentNarration": pending.recent,
    });
}

#[tauri::command]
pub async fn model_play_turn(state: State<'_, AppState>, input: ModelPlayTurnInput) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let (model, jev, key, addressee) = {
        let (connection, key) = open(&state)?;
        let model = load_default_chat_model(&connection).ok().flatten();
        let loaded = load(&connection, input.worldbook_id)?;
        let addressee = dialogue::addressed(&loaded.world, &input).map(|actor| (name(&loaded.world, &actor), actor));
        (model, dialogue::decision_model(&connection), key, addressee)
    };
    let text = input.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
    let mut calls = Vec::new();
    // 玩家打字对人说话：配了 Jev 先判定这句话再结算交谈；没配时与台词合成一次调用，结算时先不改情绪
    let tone = resolve_initial_tone(Some(&paths), jev.as_ref(), model.is_some(), addressee.as_ref(), text, &mut calls).await;
    let mut prepared = {
        let (connection, _) = open(&state)?;
        let stimulus = match &tone {
            dialogue::Tone::Settled(stimulus) => stimulus.as_ref(),
            dialogue::Tone::Merged(_) => None,
        };
        prepare_turn(&connection, &input, stimulus)?
    };
    apply_pending_layer2_director(model.as_ref(), &key, &mut prepared, &mut calls).await;
    let speaking = addressee.as_ref().filter(|_| prepared.kind == "ACTION").map(|(_, actor)| actor.clone());
    let (mut outcome, tone) = match (&model, &speaking, text) {
        (Some(model), Some(actor), Some(text)) => {
            let spoken = dialogue::speak(model, &key, &prepared, actor, text, matches!(tone, dialogue::Tone::Merged(_))).await;
            let tone = match tone {
                dialogue::Tone::Merged(_) => dialogue::Tone::Merged(spoken.tone),
                settled => settled,
            };
            (spoken.outcome, tone)
        }
        (Some(model), _, _) => (narrate(model, &key, &prepared.world, &prepared.after, prepared.request.clone(), prepared.closing.as_deref()).await, tone),
        (None, _, _) if prepared.kind == "NARRATION" => return Err("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".into()),
        (None, _, _) => (NarrationOutcome { narration: None, note: Some("没有配置对话模型，这一轮只显示结果".into()), calls: Vec::new() }, tone),
    };
    // 交谈过的人记一条私有记忆（打字说话时连同他的回话）
    if let Some(actor) = prepared.talked.clone() {
        let spoken = speaking.as_ref().and(outcome.narration.clone());
        dialogue::settle(&mut prepared, &actor, text.filter(|_| speaking.is_some()), tone, spoken.as_deref());
    }
    calls.append(&mut outcome.calls);
    outcome.calls = calls;
    let (mut connection, _) = open(&state)?;
    commit_turn(&mut connection, &input, prepared, outcome)
}

/// 在既有连接上执行完整一回合结算与叙述/对白（供动态改道落库后的首步即时互动复用）
pub(crate) async fn run_turn_in_connection(
    connection: &mut Connection,
    app_paths: Option<&AppPaths>,
    model: Option<&ResolvedModelConfig>,
    key: &Path,
    input: &ModelPlayTurnInput,
) -> Result<Value, String> {
    let loaded = load(connection, input.worldbook_id)?;
    let addressee = dialogue::addressed(&loaded.world, input).map(|actor| (name(&loaded.world, &actor), actor));
    let jev = app_paths.and_then(|_| dialogue::decision_model(connection));
    let text = input.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
    let mut calls = Vec::new();
    let tone = resolve_initial_tone(app_paths, jev.as_ref(), model.is_some(), addressee.as_ref(), text, &mut calls).await;
    let stimulus = match &tone {
        dialogue::Tone::Settled(stimulus) => stimulus.as_ref(),
        dialogue::Tone::Merged(_) => None,
    };
    let mut prepared = prepare_turn(connection, input, stimulus)?;
    apply_pending_layer2_director(model, key, &mut prepared, &mut calls).await;
    let speaking = addressee.as_ref().filter(|_| prepared.kind == "ACTION").map(|(_, actor)| actor.clone());
    let (mut outcome, tone) = match (model, &speaking, text) {
        (Some(model), Some(actor), Some(text)) => {
            let spoken = dialogue::speak(model, key, &prepared, actor, text, matches!(tone, dialogue::Tone::Merged(_))).await;
            let tone = match tone {
                dialogue::Tone::Merged(_) => dialogue::Tone::Merged(spoken.tone),
                settled => settled,
            };
            (spoken.outcome, tone)
        }
        (Some(model), _, _) => (narrate(model, key, &prepared.world, &prepared.after, prepared.request.clone(), prepared.closing.as_deref()).await, tone),
        (None, _, _) if prepared.kind == "NARRATION" => return Err("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".into()),
        (None, _, _) => (NarrationOutcome { narration: None, note: Some("没有配置对话模型，这一轮只显示结果".into()), calls: Vec::new() }, tone),
    };
    if let Some(actor) = prepared.talked.clone() {
        let spoken = speaking.as_ref().and(outcome.narration.clone());
        dialogue::settle(&mut prepared, &actor, text.filter(|_| speaking.is_some()), tone, spoken.as_deref());
    }
    calls.append(&mut outcome.calls);
    outcome.calls = calls;
    commit_turn(connection, input, prepared, outcome)
}

struct PendingAiDirector {
    trigger: String,
    applied_ops: usize,
    completed_steps: Vec<Step>,
    remaining_steps: Vec<Step>,
    before_events_len: usize,
    start_event: usize,
    reason: Option<String>,
    stopped_at: Option<String>,
    label: Option<String>,
    opening: Option<String>,
    recent: Vec<String>,
    recalled_chronicle: Option<Value>,
}

/// 本地结算好的一回合，等叙述
pub(crate) struct PreparedTurn {
    branch_id: i64,
    world: WorldDef,
    chapter: Chapter,
    chapter_seq: i64,
    after: WorldState,
    kind: &'static str,
    text: Option<String>,
    events: Vec<Event>,
    /// 到这一轮为止的全部事件（含这一轮）
    history: Vec<Event>,
    /// 这一轮交谈了的人
    talked: Option<String>,
    result: Vec<Value>,
    finished: bool,
    request: Value,
    /// 做完本章时的收尾原文
    closing: Option<String>,
    /// 本回合导演沙箱审计日志（仅在 commit_turn 事务内原子落库）
    director_audits: Vec<DirectorAuditEntry>,
    /// 待在异步主回合中执行的 Layer 2 轻量 AI 导演上下文（未启用或配额已满时为 None）
    pending_ai_director: Option<PendingAiDirector>,
}

/// `stimulus`：交谈时玩家这句话的分类（点按钮按平常话）；None 表示这一轮结算时不按话语改情绪
pub(crate) fn prepare_turn(connection: &Connection, input: &ModelPlayTurnInput, stimulus: Option<&NpcStimulus>) -> Result<PreparedTurn, String> {
    let loaded = load(connection, input.worldbook_id)?;
    if loaded.events.len() != input.expected_events {
        return Err("世界状态已经变了，请看最新的画面再操作".into());
    }
    if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] == true {
        return Err("这一章已经结束，可以继续下一章".into());
    }
    let text = input.text.as_deref().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    let mut stopped_at = None;
    let (kind, events, reason, label) = match input.action_id.as_deref() {
        Some(id) => {
            let label = loaded.world.action(id).map(|action| action.label.clone()).ok_or("没有这个动作")?;
            match perform_with(&loaded.world, &loaded.state, id, stimulus) {
                Ok((events, stopped)) => {
                    stopped_at = stopped;
                    ("ACTION", events, None, Some(label))
                }
                Err(reason) => ("FAILED", Vec::new(), Some(reason), Some(label)),
            }
        }
        None if text.is_some() => ("NARRATION", Vec::new(), None, None),
        None => return Err("这一轮没有动作也没有输入".into()),
    };
    let mut after = loaded.state.clone();
    let mut working_known = loaded.known.clone();
    let mut expanded_events = Vec::with_capacity(events.len());
    for event in events {
        after.apply(&event);
        expanded_events.push(event.clone());
        if let Event::Arrived { location } = &event {
            let missing = detect_missing_actors(&loaded.world, &after, &working_known, location);
            step_known(&loaded.world, &after, &mut working_known, &event);
            for m in missing {
                after.apply(&m);
                step_known(&loaded.world, &after, &mut working_known, &m);
                expanded_events.push(m);
            }
        } else {
            step_known(&loaded.world, &after, &mut working_known, &event);
        }
    }
    let mut events = expanded_events;
    let talked = (kind == "ACTION").then(|| events.iter().find_map(|event| match event {
        Event::ActionPerformed { verb: Verb::Talk, target, .. } => target.clone(),
        _ => None,
    })).flatten();
    // 潜伏传闻检测（到达指定地点或与知情人物交谈时触发）
    if kind == "ACTION" && loaded.world.director.is_some() {
        let latent = director::collect_latent_rumors(&loaded.world, &after, &working_known, talked.as_deref());
        for ev in latent {
            after.apply(&ev);
            step_known(&loaded.world, &after, &mut working_known, &ev);
            events.push(ev);
        }
    }
    // C7：实质动作回合末尾统一结算一次临时状态标签衰减（多段 travel 单回合仅计 1 次；Verb::Rest 清除负向标签）
    if kind == "ACTION" && !after.status_tags.is_empty() {
        let clear_debuffs = input
            .action_id
            .as_deref()
            .and_then(|id| loaded.world.action(id))
            .is_some_and(|a| a.verb == Verb::Rest);
        let tick_events = crate::services::world_model::clamp::tick_status_tags(&after, &BTreeSet::new(), clear_debuffs);
        for ev in &tick_events {
            after.apply(ev);
            step_known(&loaded.world, &after, &mut working_known, ev);
        }
        events.extend(tick_events);
    }
    let interim_all = loaded.events.iter().cloned().chain(events.iter().cloned()).collect::<Vec<_>>();
    let before_done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
    let interim_done = steps_done(&loaded.world, &interim_all, loaded.start_event, &loaded.chapter.steps);
    let interim_finished = interim_done == loaded.chapter.steps.len();

    // 阶段 D/E：仅在实质动作且未完结、且世界启用了 director 时按节拍/时间触发 Layer 1 确定性幕后演进，
    // 并在 ai_enabled 且尚余配额时挂起 Layer 2 异步提案上下文
    let mut director_audits = Vec::new();
    let mut layer2_pending_meta: Option<(String, usize, Vec<Step>, Vec<Step>)> = None;
    if kind == "ACTION" && !interim_finished && loaded.world.director.is_some() {
        let time_advanced = events.iter().any(|ev| {
            matches!(ev, Event::SlotChanged { entity, slot, .. } if entity == TIME_ENTITY && slot == TIME_SLOT)
        });
        let tick_out = director::tick(
            &loaded.world,
            &after,
            &working_known,
            &loaded.chapter.steps[..interim_done],
            &loaded.chapter.steps[interim_done..],
            talked.as_deref(),
            time_advanced,
            false,
        );
        if tick_out.ticked {
            for ev in &tick_out.events {
                after.apply(ev);
                step_known(&loaded.world, &after, &mut working_known, ev);
            }
            events.extend(tick_out.events);
            director_audits = tick_out.audits;
            if let Some(dir) = &loaded.world.director {
                if dir.ai_enabled && tick_out.applied_ops < dir.max_ops_per_tick {
                    layer2_pending_meta = Some((
                        tick_out.trigger,
                        tick_out.applied_ops,
                        loaded.chapter.steps[..interim_done].to_vec(),
                        loaded.chapter.steps[interim_done..].to_vec(),
                    ));
                }
            }
        }
    }

    let all = loaded.events.iter().cloned().chain(events.iter().cloned()).collect::<Vec<_>>();
    let after_done = steps_done(&loaded.world, &all, loaded.start_event, &loaded.chapter.steps);
    let completed = loaded.chapter.steps[before_done..after_done].iter().map(|step| step.description.clone()).collect::<Vec<_>>();
    let mut result = result_lines(&loaded.world, &events);
    if let Some(reason) = &reason {
        result.push(json!({"kind": "FAILED", "text": format!("做不了：{reason}")}));
    }
    if let Some(stopped) = &stopped_at {
        result.push(json!({"kind": "FAILED", "text": stopped}));
    }
    for step in &completed {
        result.push(json!({"kind": "STEP", "text": format!("完成：{step}")}));
    }
    let finished = after_done == loaded.chapter.steps.len();
    let chapter_seq = (loaded.earlier.len() + 1) as i64;
    let recent = store::load_turns(connection, input.worldbook_id, loaded.branch_id)?.into_iter().rev().take(RECENT_TURNS)
        .filter_map(|turn| turn.narration).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>();
    let has_new_statement = events.iter().any(|event| matches!(event, Event::StatementHeard { .. }));
    let mut this_turn = json!({
        "kind": kind, "playerText": text, "action": label, "reason": reason, "results": result,
        "stepsCompleted": completed, "chapterFinished": finished,
    });
    if talked.is_some() && !has_new_statement {
        this_turn["talkFollowup"] = json!("GENTLE_NO_REPEAT");
    }
    let mut ctx = narrator_context(&loaded.world, &loaded.events, &all, &after);
    let recalled_chronicle = recall::recall_prompt_items(
        connection,
        input.worldbook_id,
        loaded.branch_id,
        &loaded.world,
        &after,
        &working_known,
        &loaded.chapter.steps[after_done..],
        chapter_seq,
        text.as_deref().unwrap_or(""),
    );
    if let Some(recalled) = &recalled_chronicle {
        ctx["recalledChronicle"] = recalled.clone();
    }
    let opening = (loaded.events.len() == loaded.start_event).then(|| loaded.chapter.opening.clone());
    let request = json!({
        "context": ctx,
        "thisTurn": this_turn,
        "opening": opening,
        "recentNarration": recent,
    });
    let closing = finished.then(|| loaded.chapter.resolution.clone());
    let pending_ai_director = layer2_pending_meta.map(|(trigger, applied_ops, completed_steps, remaining_steps)| {
        PendingAiDirector {
            trigger,
            applied_ops,
            completed_steps,
            remaining_steps,
            before_events_len: loaded.events.len(),
            start_event: loaded.start_event,
            reason,
            stopped_at,
            label,
            opening,
            recent,
            recalled_chronicle,
        }
    });
    Ok(PreparedTurn {
        branch_id: loaded.branch_id,
        world: loaded.world,
        chapter: loaded.chapter,
        chapter_seq,
        after,
        kind,
        text,
        events,
        history: all,
        talked,
        result,
        finished,
        request,
        closing,
        director_audits,
        pending_ai_director,
    })
}

pub(crate) fn commit_turn(connection: &mut Connection, input: &ModelPlayTurnInput, prepared: PreparedTurn, outcome: NarrationOutcome) -> Result<Value, String> {
    let PreparedTurn { branch_id, world, chapter, chapter_seq, kind, text, events, history, mut result, finished, after, director_audits, .. } = prepared;
    save_calls(connection, input.worldbook_id, branch_id, &outcome.calls)?;
    if kind == "NARRATION" && outcome.narration.is_none() {
        return Err(outcome.note.unwrap_or_else(|| "叙述没写成".into()));
    }
    if let Some(note) = &outcome.note {
        result.push(json!({"kind": "NOTE", "text": note}));
    }
    // 叙述期间状态不能被别的请求改动
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let current = store::load_events(&transaction, input.worldbook_id, branch_id)?.len();
    if current != input.expected_events {
        return Err("世界状态已经变了，这一轮没有保存，请看最新的画面再操作".into());
    }
    let turn_id = store::append_turn(&transaction, input.worldbook_id, branch_id, text.as_deref(), input.action_id.as_deref(),
        outcome.narration.as_deref(), &json!(result), &events)?;
    director::insert_audit_logs(&transaction, input.worldbook_id, branch_id, Some(turn_id), &director_audits)?;
    recall::record_turn_chronicle(
        &transaction,
        input.worldbook_id,
        branch_id,
        &world,
        &after,
        chapter_seq,
        input.expected_events,
        &events,
        finished.then_some(&chapter),
    )?;
    if finished {
        transaction.execute("UPDATE WorldChapter SET status='DONE' WHERE worldbookId=?1 AND branchId=?2 AND seq=(SELECT MAX(seq) FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2)",
            params![input.worldbook_id, branch_id]).map_err(|_| "更新章节状态失败")?;
    }
    if checkpoint::should_save_checkpoint(history.len(), finished) {
        let known_after = known_facts(&world, &history);
        checkpoint::save_checkpoint(&transaction, input.worldbook_id, branch_id, &world, &after, &known_after, history.len())?;
    }
    // 启用时间的世界：currentTime 由状态推出（设计 4.13），旧表里的这一栏跟着更新
    if let Some(time) = after.slot(TIME_ENTITY, TIME_SLOT) {
        transaction.execute("UPDATE SimulationState SET currentTime=?3, updatedAt=CURRENT_TIMESTAMP WHERE worldbookId=?1 AND branchId=?2",
            params![input.worldbook_id, branch_id, time]).map_err(|_| "更新时间失败")?;
    }
    transaction.commit().map_err(|_| "保存回合失败")?;
    let loaded = load(connection, input.worldbook_id)?;
    view(connection, input.worldbook_id, &loaded)
}

#[cfg(test)]
#[path = "model_play_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "model_dialogue_live_tests.rs"]
mod dialogue_live;
