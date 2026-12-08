//! 自由行动两跳裁定流水线（见 docs/四维演进架构设计 第 3.3 & 3.5 节）：
//! 第 1 跳：无剧透裁定提案（~140 tokens，thinkingLevel="low"）->
//! 本地 <1ms 真随机投骰 + ClampPolicy C1–C10 硬钳制 -> 实时发出 `model-free-action-dice-rolled` ->
//! 第 2 跳：复用 `narrate()` 按钳制后真实结果写 2–5 句旁白并过越界校验 -> 单事务 CAS 落库。

use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

use super::{
    load, narrate, save_calls, view, CallRecord, NarrationOutcome,
};
use crate::app_state::AppState;
use crate::llm::{call_openai_compatible_model_observed, extract_json_payload, worldbuilding_json_params, ResolvedModelConfig};
use crate::services::world_model::checkpoint;
use crate::services::world_model::clamp::{
    clamp_proposed_effects, collect_check_modifiers, deduct_ability_cost, tick_status_tags,
    AdjudicationProposal, AdjudicationVerdict,
};
use crate::services::world_model::dice::{roll_check, CheckOutcomeTier};
use crate::services::world_model::known::known_facts;
use crate::services::world_model::play::{
    chapter_progress, known_context, narrator_context, result_lines, steps_done,
};
use crate::services::world_model::{store, Event, WorldDef, WorldState, TIME_ENTITY, TIME_SLOT};
use crate::services::world_runtime::load_default_chat_model;

pub(crate) const FREE_ACTION_SKILL: &str = "world_model.free_action_adjudicate";
pub(crate) const FREE_ACTION_DICE_EVENT: &str = "model-free-action-dice-rolled";
const RECENT_TURNS: usize = 3;

const ADJUDICATOR_SYSTEM: &str = r#"你是互动叙事模拟器的轻量自由行动裁定器。玩家输入了不在现成按钮里的创意行动，请你仅根据玩家已知上下文（context）判断如何裁定，只输出一个紧凑 JSON 对象，绝不写长篇小说正文。

裁定规则：
1. verdict 四选一：
   - "CHECK"：世界启用了 dice 且该行动有成败不确定性（施展功法、撬锁试探、搜查暗格、交涉威慑等）。
   - "AUTO_SETTLE"：世界未启用 dice（如校园日常），或毫无悬念的顺手轻交互。
   - "REJECT_IMPOSSIBLE"：明显违背世界设定/物理法则（如现代校园里御剑飞行），在 reason 里温和说明一句原因。
   - "NEEDS_REROUTE"：涉及跨地点长线转向或彻底推翻本章步骤计划，在 reason 里说明并建议改写本章走向。
2. 严禁自己投骰或编造点数！difficulty 只能四选一：
   - "EASY"（顺手可为/环境有利）
   - "NORMAL"（常规阻力/有一定风险）
   - "HARD"（高风险/复杂禁制/对方警惕）
   - "EXTREME"（跨大境界/近乎不可能）
   circumstance 三选一："ADVANTAGE" | "NORMAL" | "DISADVANTAGE"。
3. attribute 只能填 context.modules.attributes 里存在的 key（不涉及则 null）；ability 只能填 context.modules.abilities 里玩家已习得的 key（未动用则 null）。
4. 候选效果列表（onSuccess / onPartial / onFailure）每条只允许以下 5 种类型，且每条数组最多 2 项：
   - {"type":"MODIFY_RESOURCE","resource":"资源key","delta":整数}
   - {"type":"ADJUST_RELATION","actor":"在场人物key","measure":"TRUST"|"AFFINITY"|"WARMTH"|"ANGER"|"FEAR","amount":整数}
   - {"type":"ADD_STATUS_TAG","entity":"实体key","key":"英文标识","label":"中文短名","polarity":"BUFF"|"DEBUFF"|"NEUTRAL","checkModifier":整数,"turns":1到3}
   - {"type":"CLEAR_STATUS_TAG","entity":"实体key","key":"已有标签key"}
   - {"type":"SET_SLOT","entity":"在场实体key","slot":"公开状态名","value":"该状态允许的取值"}
   绝不编造新材料、新陈述、开锁、移动物品或突破境界。
5. 只输出 JSON：
{"verdict":"CHECK"|"AUTO_SETTLE"|"REJECT_IMPOSSIBLE"|"NEEDS_REROUTE","actionSummary":"≤24字行动摘要","reason":null,"attribute":null,"ability":null,"difficulty":"NORMAL","circumstance":"NORMAL","onSuccess":[],"onPartial":[],"onFailure":[]}"#;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFreeActionInput {
    pub worldbook_id: i64,
    pub text: String,
    pub expected_events: usize,
    #[serde(default)]
    pub ability_hint: Option<String>,
}

/// 组装严格无剧透的裁定上下文（物理不含 answerPlan / world.secrets / 未揭示材料 / 未听陈述 / NPC agenda）。
fn adjudicator_context(
    world: &WorldDef,
    known: &crate::services::world_model::known::Known,
    state: &WorldState,
    current_step_desc: Option<&str>,
    player_text: &str,
    ability_hint: Option<&str>,
) -> Value {
    let mut ctx = known_context(world, known, state);
    // 补充在场实体的公开状态槽可选值，供 AI 合法写 SET_SLOT（不含 HIDDEN 槽）
    let present_entities = world
        .entities
        .iter()
        .filter(|e| {
            e.key == world.player
                || state.holds(world, &e.key)
                || state.location_of(world, &e.key).as_deref() == Some(state.location.as_str())
        })
        .map(|e| {
            let public_slots = e
                .slots
                .iter()
                .filter(|(_, def)| def.visibility != crate::services::world_model::Visibility::Hidden)
                .map(|(slot, def)| {
                    json!({
                        "slot": slot,
                        "current": state.slot(&e.key, slot),
                        "values": def.values,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "key": e.key,
                "name": e.name,
                "kind": e.kind,
                "slots": public_slots,
            })
        })
        .collect::<Vec<_>>();
    ctx["presentKeys"] = json!(present_entities);

    if let Some(modules) = world.modules.as_ref().filter(|m| !m.is_empty()) {
        let mut m = serde_json::Map::new();
        if let Some(attrs) = &modules.attributes {
            m.insert(
                "attributes".into(),
                json!(attrs.defs.iter().map(|d| json!({"key": d.key, "name": d.name, "effective": state.effective_attribute(world, &d.key)})).collect::<Vec<_>>()),
            );
        }
        if let Some(vitals) = &modules.vitals {
            m.insert(
                "vitals".into(),
                json!(vitals.defs.iter().map(|d| json!({"key": d.key, "label": d.label, "value": state.resources.get(&d.key).copied().unwrap_or(d.initial), "max": state.effective_vital_max(world, &d.key).unwrap_or(d.max)})).collect::<Vec<_>>()),
            );
        }
        if let Some(abilities) = &modules.abilities {
            m.insert(
                "abilities".into(),
                json!(abilities.defs.iter().filter(|d| state.ability_level(&d.key) >= 1).map(|d| json!({"key": d.key, "name": d.name, "cost": d.cost, "scalingAttribute": d.scaling_attribute, "checkBonus": d.check_bonus})).collect::<Vec<_>>()),
            );
        }
        if let Some(dice) = &modules.dice {
            m.insert("dice".into(), json!({"system": dice.system, "allowAdvantage": dice.allow_advantage}));
        }
        ctx["modules"] = Value::Object(m);
    }

    json!({
        "context": ctx,
        "currentStep": current_step_desc,
        "playerInput": player_text,
        "abilityHint": ability_hint,
    })
}

async fn request_proposal(
    model: &ResolvedModelConfig,
    key: &Path,
    request_payload: Value,
) -> (Result<AdjudicationProposal, String>, CallRecord) {
    let messages = vec![
        json!({"role": "system", "content": ADJUDICATOR_SYSTEM}),
        json!({"role": "user", "content": request_payload.to_string()}),
    ];
    let prompt = serde_json::to_string(&messages).unwrap_or_default();
    let by = (model.name.clone(), model.provider.clone());
    let max_tokens = crate::services::support::gemini_output_budget(model, 600, 4096);
    let params = match worldbuilding_json_params(model, Some(json!({"max_tokens": max_tokens}))) {
        Ok(p) => crate::services::support::apply_gemini_low_thinking_default(model, p),
        Err(err) => {
            let rec = CallRecord {
                skill: FREE_ACTION_SKILL,
                by,
                prompt,
                response: None,
                tokens: (None, None),
                latency: 0,
                error: Some(("PARAM_ERROR", err.clone())),
            };
            return (Err(err), rec);
        }
    };
    let started = Instant::now();
    let called = call_openai_compatible_model_observed(model, messages, params, key).await;
    let latency = started.elapsed().as_millis() as i64;
    match called {
        Ok(res) => {
            let tokens = (res.prompt_tokens, res.completion_tokens);
            let parsed = extract_json_payload(&res.content)
                .ok()
                .and_then(|v| serde_json::from_value::<AdjudicationProposal>(v).ok());
            match parsed {
                Some(proposal) => {
                    let rec = CallRecord {
                        skill: FREE_ACTION_SKILL,
                        by,
                        prompt,
                        response: Some(res.content),
                        tokens,
                        latency,
                        error: None,
                    };
                    (Ok(proposal), rec)
                }
                None => {
                    let rec = CallRecord {
                        skill: FREE_ACTION_SKILL,
                        by,
                        prompt,
                        response: Some(res.content),
                        tokens,
                        latency,
                        error: Some(("MODEL_OUTPUT_INVALID", "自由行动裁定不是有效 JSON".into())),
                    };
                    (Err("自由行动裁定返回格式无效，请重试或换一种说法".into()), rec)
                }
            }
        }
        Err(error) => {
            let message = crate::services::narrative_call_audit::safe_provider_failure_detail(&error.message)
                .unwrap_or_else(|| "裁定模型调用失败".into());
            let (observed_response, observed_tokens) = match error.response {
                Some(observed) => (
                    (!observed.content.is_empty()).then_some(observed.content),
                    (observed.prompt_tokens, observed.completion_tokens),
                ),
                None => (None, (None, None)),
            };
            let rec = CallRecord {
                skill: FREE_ACTION_SKILL,
                by,
                prompt,
                response: observed_response,
                tokens: observed_tokens,
                latency,
                error: Some(("PROVIDER_CALL_FAILED", message.clone())),
            };
            (Err(message), rec)
        }
    }
}

/// 可测试核心流程：不持有数据库连接跨 `.await`，支持传入自定义 `on_dice_rolled` 回调（真实命令 emit Tauri 事件，单测直接捕获）。
pub(crate) async fn adjudicate_free_action_with_emitter<F>(
    db_path: &Path,
    encryption_key_path: &Path,
    model_override: Option<ResolvedModelConfig>,
    input: &ModelFreeActionInput,
    mut on_dice_rolled: F,
) -> Result<Value, String>
where
    F: FnMut(Value) + Send,
{
    let player_text = input.text.trim().to_string();
    if player_text.is_empty() {
        return Err("请输入你想尝试的行动".into());
    }

    // 阶段 0：短持锁读取状态快照并立即释放 Connection
    let (loaded, recent, model, recalled_chronicle) = {
        let connection = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let loaded = load(&connection, input.worldbook_id)?;
        if loaded.events.len() != input.expected_events {
            return Err("世界状态已经变了，请看最新的画面再操作".into());
        }
        if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] == true {
            return Err("这一章已经结束，可以继续下一章".into());
        }
        let recent = store::load_turns(&connection, input.worldbook_id, loaded.branch_id)?
            .into_iter()
            .rev()
            .take(RECENT_TURNS)
            .filter_map(|t| t.narration)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>();
        let model = match model_override {
            Some(m) => m,
            None => load_default_chat_model(&connection)
                .ok()
                .flatten()
                .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?,
        };
        let done_now = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
        let recalled_chronicle = crate::services::world_model::recall::recall_prompt_items(
            &connection,
            input.worldbook_id,
            loaded.branch_id,
            &loaded.world,
            &loaded.state,
            &loaded.known,
            &loaded.chapter.steps[done_now..],
            (loaded.earlier.len() + 1) as i64,
            &player_text,
        );
        (loaded, recent, model, recalled_chronicle)
    };

    let done_before = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
    let remaining_steps = &loaded.chapter.steps[done_before..];
    let current_step_desc = remaining_steps.first().map(|s| s.description.as_str());
    let req_payload = adjudicator_context(
        &loaded.world,
        &loaded.known,
        &loaded.state,
        current_step_desc,
        &player_text,
        input.ability_hint.as_deref(),
    );

    // 第 1 跳：轻量裁定提案
    let (proposal_result, hop1_call) = request_proposal(&model, encryption_key_path, req_payload).await;
    let mut calls = vec![hop1_call];

    let proposal = match proposal_result {
        Ok(p) => p,
        Err(err) => {
            if let Ok(conn) = Connection::open(db_path) {
                let _ = save_calls(&conn, input.worldbook_id, loaded.branch_id, &calls);
            }
            return Err(err);
        }
    };

    let summary = {
        let s = proposal.action_summary.trim();
        if s.is_empty() {
            player_text.chars().take(24).collect::<String>()
        } else {
            s.chars().take(24).collect::<String>()
        }
    };

    if matches!(proposal.verdict, AdjudicationVerdict::RejectImpossible | AdjudicationVerdict::NeedsReroute) {
        if let Ok(conn) = Connection::open(db_path) {
            let _ = save_calls(&conn, input.worldbook_id, loaded.branch_id, &calls);
        }
        return Ok(json!({
            "settled": false,
            "verdict": proposal.verdict,
            "actionSummary": summary,
            "reason": proposal.reason.unwrap_or_else(|| match proposal.verdict {
                AdjudicationVerdict::RejectImpossible => "这个做法超出了当前世界的常理或能力范围。".into(),
                _ => "这个想法会改变本章主线走向，建议改写本章走向推进。".into(),
            }),
        }));
    }

    // 本地 <1ms 确定性投骰 + ClampPolicy C1–C10 硬钳制
    let dice_module = loaded.world.modules.as_ref().and_then(|m| m.dice.as_ref());
    let effective_verdict = match (proposal.verdict, dice_module) {
        (AdjudicationVerdict::Check, Some(_)) => AdjudicationVerdict::Check,
        _ => AdjudicationVerdict::AutoSettle,
    };

    let requested_ability = proposal
        .ability
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| input.ability_hint.as_deref().filter(|s| !s.trim().is_empty()));

    // C8 功法/非凡能力消耗前置扣减与防软锁检查
    let (cost_events, used_ability) = match deduct_ability_cost(
        &loaded.world,
        &loaded.state,
        remaining_steps,
        requested_ability,
    ) {
        Ok(res) => res,
        Err(reason) => {
            if let Ok(conn) = Connection::open(db_path) {
                let _ = save_calls(&conn, input.worldbook_id, loaded.branch_id, &calls);
            }
            return Ok(json!({
                "settled": false,
                "verdict": AdjudicationVerdict::RejectImpossible,
                "actionSummary": summary,
                "reason": reason,
            }));
        }
    };

    let mut post_cost_state = loaded.state.clone();
    for ev in &cost_events {
        post_cost_state.apply(ev);
    }

    let chapter_events = &loaded.events[loaded.start_event.min(loaded.events.len())..];
    let mut turn_events = cost_events;
    let mut outcome_tier: Option<CheckOutcomeTier> = None;

    let candidate_effects = if effective_verdict == AdjudicationVerdict::Check {
        let dmod = dice_module.expect("checked above");
        let modifiers = collect_check_modifiers(
            &loaded.world,
            &post_cost_state,
            proposal.attribute.as_deref(),
            used_ability.as_deref(),
        );
        let rolled = roll_check(dmod, proposal.difficulty, proposal.circumstance, modifiers)?;
        outcome_tier = Some(rolled.outcome);
        let dice_event = Event::DiceChecked {
            action_summary: summary.clone(),
            system: rolled.system,
            dice_expr: rolled.dice_expr.clone(),
            rng_nonce: rolled.rng_nonce.clone(),
            raw_rolls: rolled.raw_rolls.clone(),
            kept_roll: rolled.kept_roll,
            modifiers: rolled.modifiers.clone(),
            total: rolled.total,
            target: rolled.target,
            difficulty: rolled.difficulty,
            outcome: rolled.outcome,
        };
        // 立刻推送实时骰子事件给前端，在等待第 2 跳旁白期间即刻展示骰子落定卡
        on_dice_rolled(json!({
            "worldId": input.worldbook_id,
            "actionSummary": summary,
            "dice": {
                "actionSummary": summary,
                "system": rolled.system,
                "diceExpr": rolled.dice_expr,
                "rngNonce": rolled.rng_nonce,
                "rawRolls": rolled.raw_rolls,
                "keptRoll": rolled.kept_roll,
                "modifiers": rolled.modifiers,
                "total": rolled.total,
                "target": rolled.target,
                "difficulty": rolled.difficulty,
                "difficultyLabel": rolled.difficulty.label(),
                "outcome": rolled.outcome,
                "outcomeLabel": rolled.outcome.label(),
            }
        }));
        turn_events.push(dice_event);
        match rolled.outcome {
            CheckOutcomeTier::CriticalSuccess | CheckOutcomeTier::Success => &proposal.on_success,
            CheckOutcomeTier::PartialSuccess => &proposal.on_partial,
            CheckOutcomeTier::Failure | CheckOutcomeTier::CriticalFailure => &proposal.on_failure,
        }
    } else {
        &proposal.on_success
    };

    let clamped = clamp_proposed_effects(
        &loaded.world,
        &post_cost_state,
        chapter_events,
        remaining_steps,
        outcome_tier,
        candidate_effects,
        &summary,
    );
    let state_changed = !turn_events.is_empty() || !clamped.events.is_empty();
    turn_events.extend(clamped.events);
    turn_events.push(Event::FreeActionSettled {
        summary: summary.clone(),
        outcome: outcome_tier,
        location: Some(loaded.state.location.clone()),
        yielded_resource: clamped.yielded_resource,
        state_changed,
        clamp_notes: clamped.clamp_notes,
    });

    let mut after = loaded.state.clone();
    let mut working_known = loaded.known.clone();
    for ev in &turn_events {
        after.apply(ev);
        crate::services::world_model::known::step_known(&loaded.world, &after, &mut working_known, ev);
    }
    // C7：回合末统一结算一次临时状态标签衰减（跳过本回合刚挂载的新标签）
    let tick_events = tick_status_tags(&after, &clamped.newly_added_tags, false);
    for ev in &tick_events {
        after.apply(ev);
        crate::services::world_model::known::step_known(&loaded.world, &after, &mut working_known, ev);
    }
    turn_events.extend(tick_events);

    let interim_all = loaded
        .events
        .iter()
        .cloned()
        .chain(turn_events.iter().cloned())
        .collect::<Vec<_>>();
    let interim_done = steps_done(&loaded.world, &interim_all, loaded.start_event, &loaded.chapter.steps);
    let interim_finished = interim_done == loaded.chapter.steps.len();

    let mut director_audits = Vec::new();
    if !interim_finished && loaded.world.director.is_some() {
        let time_advanced = turn_events.iter().any(|ev| {
            matches!(ev, Event::SlotChanged { entity, slot, .. } if entity == TIME_ENTITY && slot == TIME_SLOT)
        });
        let tick_out = crate::services::world_model::director::tick(
            &loaded.world,
            &after,
            &working_known,
            &loaded.chapter.steps[..interim_done],
            &loaded.chapter.steps[interim_done..],
            None,
            time_advanced,
            false,
        );
        if tick_out.ticked {
            for ev in &tick_out.events {
                after.apply(ev);
                crate::services::world_model::known::step_known(&loaded.world, &after, &mut working_known, ev);
            }
            turn_events.extend(tick_out.events);
            director_audits = tick_out.audits;
            if let Some(dir) = &loaded.world.director {
                if dir.ai_enabled && tick_out.applied_ops < dir.max_ops_per_tick {
                    let l2 = crate::services::world_model::director::run_layer2_ai_director(
                        &model,
                        encryption_key_path,
                        &loaded.world,
                        &after,
                        &working_known,
                        &loaded.chapter.steps[..interim_done],
                        &loaded.chapter.steps[interim_done..],
                        None,
                        &tick_out.trigger,
                        tick_out.applied_ops,
                    )
                    .await;
                    if let Some(call) = l2.call {
                        calls.push(super::call_record_from_director(call));
                    }
                    director_audits.extend(l2.audits);
                    for ev in &l2.events {
                        after.apply(ev);
                        crate::services::world_model::known::step_known(&loaded.world, &after, &mut working_known, ev);
                    }
                    turn_events.extend(l2.events);
                }
            }
        }
    }

    let all_events = loaded
        .events
        .iter()
        .cloned()
        .chain(turn_events.iter().cloned())
        .collect::<Vec<_>>();
    let done_after = steps_done(&loaded.world, &all_events, loaded.start_event, &loaded.chapter.steps);
    let completed = loaded.chapter.steps[done_before..done_after]
        .iter()
        .map(|s| s.description.clone())
        .collect::<Vec<_>>();
    let finished = done_after == loaded.chapter.steps.len();

    let mut result = result_lines(&loaded.world, &turn_events);
    if result.is_empty() {
        result.push(json!({"kind": "FREE_ACTION", "text": format!("尝试：{summary}")}));
    }
    for step in &completed {
        result.push(json!({"kind": "STEP", "text": format!("完成：{step}")}));
    }

    let this_turn = json!({
        "kind": "FREE_ACTION",
        "playerText": player_text,
        "action": summary,
        "outcome": outcome_tier.map(|o| o.label()),
        "results": result,
        "stepsCompleted": completed,
        "chapterFinished": finished,
    });
    let mut narrate_ctx = narrator_context(&loaded.world, &loaded.events, &all_events, &after);
    if let Some(recalled) = &recalled_chronicle {
        narrate_ctx["recalledChronicle"] = recalled.clone();
    }
    let narrate_request = json!({
        "context": narrate_ctx,
        "thisTurn": this_turn,
        "opening": (loaded.events.len() == loaded.start_event).then_some(&loaded.chapter.opening),
        "recentNarration": recent,
    });
    let closing = finished.then(|| loaded.chapter.resolution.clone());

    // 第 2 跳：按钳制后的真实结果写旁白并过越界校验
    let mut narration_outcome: NarrationOutcome = narrate(
        &model,
        encryption_key_path,
        &loaded.world,
        &after,
        narrate_request,
        closing.as_deref(),
    )
    .await;
    calls.append(&mut narration_outcome.calls);

    if let Some(note) = &narration_outcome.note {
        result.push(json!({"kind": "NOTE", "text": note}));
    }

    // 原子 CAS 落库
    let mut connection = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    save_calls(&connection, input.worldbook_id, loaded.branch_id, &calls)?;
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let current = store::load_events(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    if current != input.expected_events {
        return Err("世界状态已经变了，这一轮没有保存，请看最新的画面再操作".into());
    }
    let turn_id = store::append_turn(
        &transaction,
        input.worldbook_id,
        loaded.branch_id,
        Some(player_text.as_str()),
        None,
        narration_outcome.narration.as_deref(),
        &json!(result),
        &turn_events,
    )?;
    crate::services::world_model::director::insert_audit_logs(
        &transaction,
        input.worldbook_id,
        loaded.branch_id,
        Some(turn_id),
        &director_audits,
    )?;
    crate::services::world_model::recall::record_turn_chronicle(
        &transaction,
        input.worldbook_id,
        loaded.branch_id,
        &loaded.world,
        &after,
        (loaded.earlier.len() + 1) as i64,
        input.expected_events,
        &turn_events,
        finished.then_some(&loaded.chapter),
    )?;
    if finished {
        transaction
            .execute(
                "UPDATE WorldChapter SET status='DONE' WHERE worldbookId=?1 AND branchId=?2 \
                 AND seq=(SELECT MAX(seq) FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2)",
                params![input.worldbook_id, loaded.branch_id],
            )
            .map_err(|_| "更新章节状态失败")?;
    }
    if checkpoint::should_save_checkpoint(all_events.len(), finished) {
        let known_after = known_facts(&loaded.world, &all_events);
        checkpoint::save_checkpoint(
            &transaction,
            input.worldbook_id,
            loaded.branch_id,
            &loaded.world,
            &after,
            &known_after,
            all_events.len(),
        )?;
    }
    if let Some(time) = after.slot(TIME_ENTITY, TIME_SLOT) {
        transaction
            .execute(
                "UPDATE SimulationState SET currentTime=?3, updatedAt=CURRENT_TIMESTAMP WHERE worldbookId=?1 AND branchId=?2",
                params![input.worldbook_id, loaded.branch_id, time],
            )
            .map_err(|_| "更新时间失败")?;
    }
    transaction.commit().map_err(|_| "保存自由行动回合失败")?;

    let refreshed = load(&connection, input.worldbook_id)?;
    let state_view = view(&connection, input.worldbook_id, &refreshed)?;
    Ok(json!({
        "settled": true,
        "verdict": effective_verdict,
        "actionSummary": summary,
        "outcome": outcome_tier,
        "state": state_view,
    }))
}

#[tauri::command]
pub async fn model_adjudicate_free_action(
    app: AppHandle,
    state: State<'_, AppState>,
    input: ModelFreeActionInput,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    adjudicate_free_action_with_emitter(
        &paths.database_path,
        &paths.encryption_key_path,
        None,
        &input,
        |payload| {
            let _ = app.emit(FREE_ACTION_DICE_EVENT, payload);
        },
    )
    .await
}

#[cfg(test)]
#[path = "model_free_action_tests.rs"]
mod tests;
