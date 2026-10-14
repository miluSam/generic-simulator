//! A time label is authored state, not a duration inferred from arbitrary JSON.
//! Free input and legacy unbound choices cannot independently advance it. Bound
//! actions, opening scenes and gated events keep their existing time contract.
use serde_json::{json, Value};

use crate::services::{action_effects::ActionEffectPlan, state_machine::RuntimeResolvedAction};

pub(super) struct NarrativeTimePolicy {
    preserve: bool,
    current_time: String,
    player_request: String,
    action_id: Option<String>,
    source: &'static str,
}

impl NarrativeTimePolicy {
    pub(super) fn opening_presentation(current_time: &str, player_request: &str) -> Self {
        Self {
            preserve: true,
            current_time: current_time.into(),
            player_request: player_request.into(),
            action_id: None,
            source: "OPENING_PRESENTATION_WITHOUT_ACTION",
        }
    }

    pub(super) fn prepare(
        action: Option<&RuntimeResolvedAction>,
        effects: &ActionEffectPlan,
        event_gated: bool,
        current_time: &str,
        player_request: &str,
    ) -> Self {
        // This existing commit guard is unconditional: an old model-authored
        // choice does not gain time authority from its label or an event gate.
        let legacy_choice = action.is_some_and(|action| action.kind == "NARRATIVE_CHOICE");
        let free_input_without_time_authority = action.is_some_and(|action| {
            action.availability.available
                && action.kind == "SELF"
                && action.is_dialogue_action
                && action.target_location_key.is_none()
                && action.target_location_name.is_none()
                && action.target_actor_key.is_none()
                && action.target_actor_name.is_none()
                && action.target_item_key.is_none()
                && action.target_item_name.is_none()
                && action.target_task_key.is_none()
                && action.target_task_name.is_none()
                && effects.changes.is_empty()
                && !event_gated
        });
        let source = if legacy_choice {
            "LEGACY_CHOICE_GUARD"
        } else if free_input_without_time_authority {
            "FREE_INPUT_WITHOUT_TIME_AUTHORITY"
        } else if event_gated {
            "SCENE_EVENT_RULES"
        } else if action.is_none() {
            "OPENING_NARRATIVE"
        } else {
            "SELECTED_ACTION_RULES"
        };
        Self {
            preserve: legacy_choice || free_input_without_time_authority,
            current_time: current_time.to_string(),
            player_request: player_request.to_string(),
            action_id: action.map(|action| action.id.clone()),
            source,
        }
    }

    /// Shared verbatim by the writer and its acceptance check. NARRATIVE is not
    /// a new clock permission: the selected action, player request and event
    /// rules still constrain any described passage of time.
    pub(super) fn contract(&self) -> Value {
        json!({
            "mode": if self.preserve { "PRESERVE" } else { "NARRATIVE" },
            "currentTime": self.current_time,
            "source": self.source,
            "actionId": self.action_id,
            "playerRequest": self.player_request,
        })
    }

    /// Normalize only the redundant top-level label before semantic review.
    /// The caller retains the writer's raw response; prose and summary are not
    /// rewritten and must still pass the shared time contract. roundAdvanced
    /// records a narrative turn (also true for same-time NPC/local turns), so it
    /// deliberately remains independent of elapsed time.
    pub(super) fn normalize_output(&self, output: &mut Value) -> Option<Value> {
        if !self.preserve {
            return None;
        }
        let object = output.as_object_mut()?;
        let original = object.get("currentTime").cloned();
        let effective = json!(self.current_time);
        object.insert("currentTime".into(), effective.clone());
        Some(json!({
            "source": "LOCAL_TIME_POLICY",
            "field": "currentTime",
            "originalFieldPresent": original.is_some(),
            "changed": original.as_ref() != Some(&effective),
            "originalCurrentTime": original,
            "effectiveCurrentTime": effective,
        }))
    }

    /// The generic parser substitutes a context default for an empty time.
    /// Reapply the exact state label, including unknown/empty labels, after it.
    pub(super) fn constrain_draft(&self, draft: &mut super::NarrativeDraft) {
        if self.preserve {
            draft.current_time = self.current_time.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{
        action_effects::ActionEffectChange, state_machine::RuntimeActionAvailability,
    };

    #[test]
    fn optional_opening_expansion_preserves_exact_time_without_an_action() {
        for time in ["上午", ""] {
            let policy = NarrativeTimePolicy::opening_presentation(time, "仅扩写开场");
            assert_eq!(policy.contract()["mode"], "PRESERVE");
            assert_eq!(policy.contract()["actionId"], Value::Null);
            let mut output = json!({"prose":"原文","currentTime":"次日"});
            let receipt = policy.normalize_output(&mut output).unwrap();
            assert_eq!(output["currentTime"], time);
            assert_eq!(output["prose"], "原文");
            assert_eq!(receipt["originalCurrentTime"], "次日");
        }
    }

    fn free_input() -> RuntimeResolvedAction {
        RuntimeResolvedAction {
            id: "world_custom_dialogue".into(),
            label: "说点什么".into(),
            intent: "engage".into(),
            difficulty: "中".into(),
            kind: "SELF".into(),
            target_location_key: None,
            target_location_name: None,
            target_actor_key: None,
            target_actor_name: None,
            target_item_key: None,
            target_item_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: true,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        }
    }

    #[test]
    fn free_input_time_policy_uses_capability_and_preserves_turn_progress() {
        let effects = ActionEffectPlan::default();
        for (id, intent) in [("dialogue", "engage"), ("write_anything", "dialogue")] {
            let mut action = free_input();
            action.id = id.into();
            action.intent = intent.into();
            let policy = NarrativeTimePolicy::prepare(
                Some(&action),
                &effects,
                false,
                "晚班第19分钟，补给车还有71分钟",
                "核对工具，不再操作",
            );
            assert_eq!(policy.contract()["mode"], "PRESERVE");
            assert_eq!(policy.contract()["playerRequest"], "核对工具，不再操作");
            let raw = json!({"prose":"我在原地核对工具。","summary":"核对工具。",
                "currentTime":"晚班第23分钟，补给车还有67分钟",
                "stateDelta":{"roundAdvanced":true,"taskChanged":true}});
            let mut output = raw.clone();
            let audit = policy.normalize_output(&mut output).unwrap();
            assert_eq!(output["currentTime"], policy.contract()["currentTime"]);
            assert_eq!(audit["originalCurrentTime"], raw["currentTime"]);
            assert_eq!(audit["effectiveCurrentTime"], output["currentTime"]);
            assert_eq!(audit["changed"], true);
            assert_eq!(output["prose"], raw["prose"]);
            assert_eq!(output["summary"], raw["summary"]);
            assert_eq!(output["stateDelta"], raw["stateDelta"]);
        }
    }

    #[test]
    fn bound_wait_rest_and_events_keep_their_existing_time_path() {
        for intent in ["wait", "rest", "recover", "observe"] {
            let mut action = free_input();
            // Even this familiar id cannot override the actual capability.
            action.id = "free_input".into();
            action.intent = intent.into();
            action.is_dialogue_action = false;
            let policy = NarrativeTimePolicy::prepare(
                Some(&action),
                &ActionEffectPlan::default(),
                false,
                "白天",
                "等待至傍晚",
            );
            let mut output = json!({"currentTime":"傍晚","stateDelta":{"roundAdvanced":true}});
            let original = output.clone();
            assert_eq!(policy.contract()["mode"], "NARRATIVE");
            assert!(policy.normalize_output(&mut output).is_none());
            assert_eq!(output, original);
        }
        for action in [None, Some(free_input())] {
            let policy = NarrativeTimePolicy::prepare(
                action.as_ref(),
                &ActionEffectPlan::default(),
                true,
                "白天",
                "事件推进",
            );
            assert_eq!(policy.contract()["mode"], "NARRATIVE");
            assert_eq!(policy.contract()["source"], "SCENE_EVENT_RULES");
        }
        let opening =
            NarrativeTimePolicy::prepare(None, &ActionEffectPlan::default(), false, "", "开场");
        assert_eq!(opening.contract()["source"], "OPENING_NARRATIVE");
    }

    #[test]
    fn targeted_unavailable_or_effectful_actions_are_not_free_input_time_turns() {
        let base = free_input();
        let variants = [
            RuntimeResolvedAction {
                target_actor_key: Some("npc".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_actor_name: Some("NPC".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_location_key: Some("room".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_location_name: Some("房间".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_item_key: Some("tool".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_item_name: Some("工具".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_task_key: Some("task".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                target_task_name: Some("任务".into()),
                ..base.clone()
            },
            RuntimeResolvedAction {
                kind: "INTERACT".into(),
                ..base.clone()
            },
            RuntimeResolvedAction {
                availability: RuntimeActionAvailability {
                    available: false,
                    reasons: vec![],
                },
                ..base.clone()
            },
        ];
        for action in &variants {
            let policy = NarrativeTimePolicy::prepare(
                Some(action),
                &ActionEffectPlan::default(),
                false,
                "白天",
                "行动",
            );
            assert_eq!(policy.contract()["mode"], "NARRATIVE");
        }
        let mut effects = ActionEffectPlan::default();
        effects.changes.push(ActionEffectChange {
            kind: "RESOURCE".into(),
            entity_key: "player".into(),
            label: "消耗体力".into(),
            before: json!(3),
            after: json!(2),
            source: json!({"actionId":base.id}),
        });
        let policy = NarrativeTimePolicy::prepare(Some(&base), &effects, false, "白天", "行动");
        assert_eq!(policy.contract()["mode"], "NARRATIVE");
    }

    #[test]
    fn time_normalization_records_missing_invalid_and_unchanged_labels() {
        let policy = NarrativeTimePolicy::prepare(
            Some(&free_input()),
            &ActionEffectPlan::default(),
            false,
            "",
            "聆听",
        );
        for mut output in [
            json!({}),
            json!({"currentTime":null}),
            json!({"currentTime":42}),
            json!({"currentTime":""}),
        ] {
            let original = output.clone();
            let audit = policy.normalize_output(&mut output).unwrap();
            assert_eq!(output["currentTime"], "");
            assert_eq!(
                audit["originalFieldPresent"],
                original.get("currentTime").is_some()
            );
            assert_eq!(audit["originalCurrentTime"], original["currentTime"]);
            assert_eq!(
                audit["changed"],
                original.get("currentTime") != Some(&json!(""))
            );
        }
    }

    #[test]
    fn exact_time_label_survives_draft_parsing_without_freezing_other_state() {
        let context = super::super::NarrativeContext {
            worldbook_name: "测试".into(),
            genre: String::new(),
            world_name: "测试".into(),
            world_summary: String::new(),
            world_tone: None,
            world_background: None,
            current_scene: "值班台".into(),
            current_task: "核对".into(),
            current_time: "第一幕".into(),
            playable_actor_name: "玩家".into(),
            playable_actor_role: None,
            playable_actor_biography: None,
            playable_actor_identity: json!({}),
            actor_tags: vec![],
            regions: vec![],
            factions: vec![],
        };
        for time in ["", "黄昏", "  作者记录的未知时间  "] {
            let policy = NarrativeTimePolicy::prepare(
                Some(&free_input()),
                &ActionEffectPlan::default(),
                false,
                time,
                "留在原地",
            );
            let mut output = json!({"prose":"留在原地。","summary":"观察。","currentTime":"次日",
                "stateDelta":{"roundAdvanced":true}});
            policy.normalize_output(&mut output);
            let mut draft = super::super::parse_narrative_draft(output, &context);
            policy.constrain_draft(&mut draft);
            assert_eq!(draft.current_time, time);
            assert_eq!(draft.current_task, context.current_task);
            assert!(draft.state_delta.round_advanced);
        }
    }

    #[test]
    fn legacy_choice_time_contract_matches_the_existing_commit_guard() {
        let action = RuntimeResolvedAction {
            kind: "NARRATIVE_CHOICE".into(),
            id: "old_wait_until_morning".into(),
            intent: "wait".into(),
            label: "等待至次日清晨".into(),
            is_dialogue_action: false,
            ..free_input()
        };
        let context = super::super::NarrativeContext {
            worldbook_name: "旧存档".into(),
            genre: String::new(),
            world_name: "旧存档".into(),
            world_summary: String::new(),
            world_tone: None,
            world_background: None,
            current_scene: "值班台".into(),
            current_task: "核对".into(),
            current_time: "晚班第19分钟".into(),
            playable_actor_name: "玩家".into(),
            playable_actor_role: None,
            playable_actor_biography: None,
            playable_actor_identity: json!({}),
            actor_tags: vec![],
            regions: vec![],
            factions: vec![],
        };
        // Even a gated scene cannot turn a legacy narrative label into a
        // bound action. Its review must agree with the existing commit guard.
        for event_gated in [false, true] {
            let policy = NarrativeTimePolicy::prepare(
                Some(&action),
                &ActionEffectPlan::default(),
                event_gated,
                &context.current_time,
                &action.label,
            );
            assert_eq!(policy.contract()["mode"], "PRESERVE");
            assert_eq!(policy.contract()["source"], "LEGACY_CHOICE_GUARD");
            let raw = json!({"prose":"你等待了一夜。","currentTime":"次日清晨"});
            let mut candidate = raw.clone();
            policy.normalize_output(&mut candidate);
            assert_eq!(candidate["currentTime"], policy.contract()["currentTime"]);
            // Normalization leaves the time-jumping prose for semantic review.
            assert_eq!(candidate["prose"], raw["prose"]);
            let parsed = super::super::parse_narrative_draft(candidate, &context);
            let mut guarded = super::super::enforce_draft_action_guardrails(
                parsed,
                &context,
                Some(&action),
                None,
            );
            assert_eq!(guarded.current_time, context.current_time);
            policy.constrain_draft(&mut guarded);
            assert_eq!(
                json!(guarded.current_time),
                policy.contract()["currentTime"]
            );
        }
    }
}
