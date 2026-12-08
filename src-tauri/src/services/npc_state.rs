//! Small, deterministic NPC rules. Call only for a successful, locally validated NPC turn.
//! The model proposes a speech stimulus; it never supplies state values or deltas.

use serde::Serialize;
use serde_json::Value;

pub const NPC_RULE_VERSION: u32 = 1;
const MIN_CONFIDENCE: f64 = 0.75;
const MAX_COUNTER: u64 = 1_000_000_000;

/// Model-authored patches cannot overwrite these locally owned top-level fields, even with null.
/// The caller decides whether the target is an existing NPC or an ACTOR_RELATION.
pub fn protected_npc_fields(payload: &Value, relationship: bool) -> Vec<String> {
    let fields: &[&str] = if relationship {
        &["npcRelationship", "trust", "affinity", "fear", "respect", "apologyCount", "repairBudget"]
    } else {
        &["profile", "npcState", "emotion", "personality", "npcTraits", "knowledge", "knownFacts",
            "memories", "actorId", "isPlayable", "role", "biography"]
    };
    let Some(record) = payload.as_object() else {
        return Vec::new();
    };
    fields.iter().filter(|field| record.contains_key(**field)).map(|field| (*field).to_string()).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NpcStimulusKind {
    /// Host-only absence of a reliable decision; never accepted by the model parser.
    Unknown,
    Neutral,
    Apology,
    Comfort,
    Praise,
    Insult,
    Threat,
}

impl NpcStimulusKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "NEUTRAL" => Some(Self::Neutral),
            "APOLOGY" => Some(Self::Apology),
            "COMFORT" => Some(Self::Comfort),
            "PRAISE" => Some(Self::Praise),
            "INSULT" => Some(Self::Insult),
            "THREAT" => Some(Self::Threat),
            _ => None,
        }
    }
}

/// Constructed only by parse_npc_stimulus, so transitions cannot accept unchecked model output.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcStimulus {
    kind: NpcStimulusKind,
    confidence: f64,
    evidence: String,
    rejection_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

impl NpcStimulus {
    pub fn kind(&self) -> NpcStimulusKind {
        self.kind
    }

    #[cfg(test)]
    pub fn confidence(&self) -> f64 {
        self.confidence
    }

    pub fn evidence(&self) -> &str {
        &self.evidence
    }

    pub fn rejection_reason(&self) -> Option<&str> {
        self.rejection_reason.as_deref()
    }

    fn neutral(reason: &str) -> Self {
        Self {
            kind: NpcStimulusKind::Neutral,
            confidence: 0.0,
            evidence: String::new(),
            rejection_reason: Some(reason.to_string()),
            source: None,
        }
    }
}

/// Require a bounded confidence and a verbatim quote from this player's input.
/// HELP and DECEPTION_REVEALED are deliberately excluded: speech alone does not prove those facts.
pub fn parse_npc_stimulus(raw: Option<&Value>, player_input: &str) -> NpcStimulus {
    let Some(record) = raw.and_then(Value::as_object) else {
        return NpcStimulus::neutral("missing_or_invalid_proposal");
    };
    if record.keys().any(|key| !matches!(key.as_str(), "kind" | "confidence" | "evidence")) {
        return NpcStimulus::neutral("unexpected_fields");
    }
    let Some(kind) = record.get("kind").and_then(Value::as_str).and_then(NpcStimulusKind::parse) else {
        return NpcStimulus::neutral("unknown_kind");
    };
    let Some(confidence) = record.get("confidence").and_then(Value::as_f64) else {
        return NpcStimulus::neutral("invalid_confidence");
    };
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
        return NpcStimulus::neutral("invalid_confidence");
    }
    let Some(evidence) = record.get("evidence").and_then(Value::as_str) else {
        return NpcStimulus::neutral("invalid_evidence");
    };
    let evidence = evidence.trim();
    if kind == NpcStimulusKind::Neutral {
        return NpcStimulus {
            kind,
            confidence,
            evidence: String::new(),
            rejection_reason: None,
            source: None,
        };
    }
    if confidence < MIN_CONFIDENCE {
        return NpcStimulus::neutral("low_confidence");
    }
    if !(2..=256).contains(&evidence.chars().count()) || !player_input.contains(evidence) {
        return NpcStimulus::neutral("evidence_not_in_player_input");
    }
    // This is a conservative support check, not a complete semantic classifier.
    // Unsupported wording stays neutral rather than granting a reward from an ungrounded label.
    if !has_speech_cue(kind, evidence) {
        return NpcStimulus::neutral("unsupported_evidence");
    }
    NpcStimulus { kind, confidence, evidence: evidence.to_string(), rejection_reason: None, source: None }
}

fn has_speech_cue(kind: NpcStimulusKind, evidence: &str) -> bool {
    let cues: &[&str] = match kind {
        NpcStimulusKind::Unknown => return false,
        NpcStimulusKind::Neutral => return true,
        NpcStimulusKind::Apology => &["对不起", "抱歉", "道歉", "是我的错", "我错了", "赔不是", "sorry", "apolog"],
        NpcStimulusKind::Comfort => &["别怕", "别担心", "不要怕", "放心", "我陪着你", "我在这里", "会好起来", "没关系", "don't worry", "do not worry", "here for you", "not your fault"],
        NpcStimulusKind::Praise => &["谢谢", "感谢", "真棒", "很棒", "厉害", "做得好", "干得好", "佩服", "欣赏", "thank", "well done", "great job", "proud of you", "admire"],
        NpcStimulusKind::Insult => &["蠢货", "笨蛋", "废物", "垃圾", "白痴", "混蛋", "没用", "滚开", "idiot", "stupid", "useless", "moron", "worthless"],
        NpcStimulusKind::Threat => &["杀了你", "弄死你", "揍你", "打死你", "毁了你", "你等着", "让你付出代价", "kill you", "hurt you", "destroy you", "make you pay"],
    };
    let lower = evidence.to_lowercase();
    cues.iter().any(|cue| lower.contains(*cue))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcState {
    pub version: u32,
    pub anger: f64,
    pub fear: f64,
    pub warmth: f64,
    pub successful_interactions: u64,
    pub last_stimulus: NpcStimulusKind,
}

impl NpcState {
    pub fn from_payload(payload: &Value) -> Self {
        let namespace = payload.get("npcState");
        let value = namespace
            .or_else(|| payload.get("emotion").filter(|value| value.is_object()))
            .unwrap_or(&Value::Null);
        Self {
            version: NPC_RULE_VERSION,
            anger: bounded_number(value, "anger", 0.0, 0.0, 100.0),
            fear: bounded_number(value, "fear", 0.0, 0.0, 100.0),
            warmth: bounded_number(value, "warmth", 50.0, 0.0, 100.0),
            successful_interactions: namespace
                .map(|value| bounded_counter(value, "successfulInteractions", MAX_COUNTER)).unwrap_or(0),
            last_stimulus: namespace.and_then(|value| value.get("lastStimulus")).and_then(Value::as_str)
                .and_then(NpcStimulusKind::parse).unwrap_or(NpcStimulusKind::Neutral),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcRelationship {
    pub version: u32,
    pub trust: f64,
    pub affinity: f64,
    /// Counts apologies since the last local insult/threat; neutral turns never reset it.
    pub apology_count: u64,
    /// Total trust that apologies may restore after the latest injury (at most two points).
    pub repair_budget: f64,
}

impl NpcRelationship {
    pub fn from_payload(payload: &Value) -> Self {
        let namespace = payload.get("npcRelationship");
        // Legacy directed relations stored trust/affinity at their payload root.
        // Once the namespace exists, missing/invalid new fields do not resurrect legacy values.
        let value = namespace.unwrap_or(payload);
        Self {
            version: NPC_RULE_VERSION,
            trust: bounded_number(value, "trust", 50.0, 0.0, 100.0),
            affinity: bounded_number(value, "affinity", 50.0, 0.0, 100.0),
            apology_count: namespace
                .map(|value| bounded_counter(value, "apologyCount", MAX_COUNTER)).unwrap_or(0),
            repair_budget: namespace
                .map(|value| bounded_number(value, "repairBudget", 0.0, 0.0, 2.0)).unwrap_or(0.0),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcTransition {
    pub rule_version: u32,
    pub previous_state: NpcState,
    pub previous_relationship: NpcRelationship,
    pub state: NpcState,
    pub relationship: NpcRelationship,
    pub stimulus: NpcStimulus,
}

/// A host receipt for missing/unsupported classification. Reading defaults is only
/// for dialogue context: persistence must preserve the original payloads exactly.
pub fn prepare_unknown_transition(
    actor_payload: &Value,
    relationship_payload: &Value,
    source: &str,
    reason: &str,
) -> NpcTransition {
    let state = NpcState::from_payload(actor_payload);
    let relationship = NpcRelationship::from_payload(relationship_payload);
    NpcTransition {
        rule_version: NPC_RULE_VERSION,
        previous_state: state.clone(), previous_relationship: relationship.clone(),
        state, relationship,
        stimulus: NpcStimulus { kind: NpcStimulusKind::Unknown, confidence: 0.0,
            evidence: String::new(), rejection_reason: Some(reason.to_string()), source: Some(source.to_string()) },
    }
}

/// Read only explicit numeric traits; never infer stable personality from the latest dialogue.
/// Missing/invalid values are neutral (0.5), and profile is never modified.
pub fn prepare_transition(
    profile: &Value,
    actor_payload: &Value,
    relationship_payload: &Value,
    stimulus: &NpcStimulus,
) -> NpcTransition {
    let traits = profile.get("npcTraits").unwrap_or(&Value::Null);
    let reactivity = bounded_number(traits, "reactivity", 0.5, 0.0, 1.0);
    let forgiveness = bounded_number(traits, "forgiveness", 0.5, 0.0, 1.0);
    let reaction = 0.5 + reactivity;
    let calming = 0.5 + forgiveness;
    let previous_state = NpcState::from_payload(actor_payload);
    let previous_relationship = NpcRelationship::from_payload(relationship_payload);
    let mut state = previous_state.clone();
    let mut relationship = previous_relationship.clone();

    match stimulus.kind {
        NpcStimulusKind::Unknown => return NpcTransition {
            rule_version: NPC_RULE_VERSION, previous_state, previous_relationship,
            state, relationship, stimulus: stimulus.clone(),
        },
        NpcStimulusKind::Neutral => {
            state.anger -= 3.0 * calming;
            state.fear -= 2.0 * calming;
            // A neutral/invalid classification never earns trust or affinity.
        }
        NpcStimulusKind::Insult | NpcStimulusKind::Threat => {
            let threat = stimulus.kind == NpcStimulusKind::Threat;
            state.anger += if threat { 18.0 } else { 24.0 } * reaction;
            state.fear += if threat { 25.0 } else { 2.0 } * reaction;
            state.warmth -= if threat { 16.0 } else { 12.0 };
            relationship.trust -= if threat { 18.0 } else { 12.0 };
            relationship.affinity -= if threat { 12.0 } else { 8.0 };
            relationship.apology_count = 0;
            relationship.repair_budget = if threat { 1.0 } else { 2.0 };
        }
        NpcStimulusKind::Apology => {
            let (relief, repair) = match relationship.apology_count {
                0 => (18.0, 1.0),
                1 => (9.0, 0.5),
                _ => (3.0, 0.0),
            };
            state.anger -= relief * calming;
            state.fear -= relief * 0.4 * calming;
            let restored = (repair * calming).min(relationship.repair_budget);
            relationship.trust += restored;
            relationship.affinity += restored * 0.5;
            state.warmth += restored * 2.0;
            relationship.repair_budget -= restored;
            relationship.apology_count = relationship.apology_count.saturating_add(1).min(MAX_COUNTER);
        }
        NpcStimulusKind::Comfort => {
            state.anger -= 8.0 * calming;
            state.fear -= 12.0 * calming;
            state.warmth += 4.0;
            relationship.trust += 0.2;
            relationship.affinity += 0.5;
        }
        NpcStimulusKind::Praise => {
            state.anger -= 4.0 * calming;
            state.fear -= 2.0 * calming;
            state.warmth += 5.0;
            relationship.trust += 0.1;
            relationship.affinity += 0.5;
        }
    }
    state.anger = state.anger.clamp(0.0, 100.0);
    state.fear = state.fear.clamp(0.0, 100.0);
    state.warmth = state.warmth.clamp(0.0, 100.0);
    state.successful_interactions = state.successful_interactions.saturating_add(1).min(MAX_COUNTER);
    state.last_stimulus = stimulus.kind;
    relationship.trust = relationship.trust.clamp(0.0, 100.0);
    relationship.affinity = relationship.affinity.clamp(0.0, 100.0);
    relationship.repair_budget = relationship.repair_budget.clamp(0.0, 2.0);

    NpcTransition {
        rule_version: NPC_RULE_VERSION,
        previous_state,
        previous_relationship,
        state,
        relationship,
        stimulus: stimulus.clone(),
    }
}

fn bounded_number(value: &Value, key: &str, default: f64, min: f64, max: f64) -> f64 {
    value.get(key).and_then(Value::as_f64).filter(|number| number.is_finite())
        .unwrap_or(default).clamp(min, max)
}

fn bounded_counter(value: &Value, key: &str, max: u64) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0).min(max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stimulus(kind: &str, evidence: &str) -> NpcStimulus {
        parse_npc_stimulus(Some(&json!({"kind": kind, "confidence": 0.95, "evidence": evidence})), evidence)
    }

    fn next(previous: &NpcTransition, stimulus: &NpcStimulus) -> NpcTransition {
        prepare_transition(&Value::Null, &json!({"npcState": previous.state}),
            &json!({"npcRelationship": previous.relationship}), stimulus)
    }

    #[test]
    fn unknown_is_host_only_and_preserves_every_persistent_value() {
        let actor = json!({"npcState":{"anger":40,"fear":12,"warmth":25,
            "successfulInteractions":7,"lastStimulus":"INSULT"}});
        let relation = json!({"npcRelationship":{"trust":18,"affinity":22,"apologyCount":2,"repairBudget":0.5}});
        let unknown = prepare_unknown_transition(&actor, &relation, "JEV", "CLASSIFIER_UNAVAILABLE");
        assert_eq!(unknown.state, unknown.previous_state);
        assert_eq!(unknown.relationship, unknown.previous_relationship);
        assert_eq!(unknown.stimulus.kind(), NpcStimulusKind::Unknown);
        assert_eq!(serde_json::to_value(&unknown).unwrap()["stimulus"]["source"], "JEV");
        let untrusted = parse_npc_stimulus(Some(&json!({"kind":"UNKNOWN","confidence":1,"evidence":"对不起"})), "对不起");
        assert_eq!(untrusted.rejection_reason(), Some("unknown_kind"));
        let neutral = prepare_transition(&Value::Null, &actor, &relation, &stimulus("NEUTRAL", ""));
        assert_eq!(neutral.state.anger, 37.0);
        assert_eq!(neutral.state.successful_interactions, 8);
        assert_eq!(neutral.relationship, unknown.previous_relationship);
    }

    #[test]
    fn protected_fields_detect_null_overwrites_without_scanning_unrelated_nested_data() {
        let actor = json!({"profile": null, "npcState": null, "emotion": null, "personality": null,
            "npcTraits": null, "knowledge": null, "knownFacts": null, "memories": null,
            "actorId": null, "isPlayable": null, "role": null, "biography": null});
        assert_eq!(protected_npc_fields(&actor, false).len(), 12);
        assert!(protected_npc_fields(&actor, true).is_empty());
        let relation = json!({"npcRelationship": null, "trust": null, "affinity": null, "fear": null,
            "respect": null, "apologyCount": null, "repairBudget": null});
        assert_eq!(protected_npc_fields(&relation, true).len(), 7);
        assert!(protected_npc_fields(&relation, false).is_empty());
        assert!(protected_npc_fields(&json!({"description": "雨停了", "other": {"profile": null}}), false).is_empty());
        assert!(protected_npc_fields(&Value::Null, false).is_empty());
    }

    #[test]
    fn insult_then_apology_calms_anger_much_faster_than_it_restores_trust() {
        let insult = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &stimulus("INSULT", "你这个蠢货"));
        let apology = next(&insult, &stimulus("APOLOGY", "对不起，是我的错"));
        assert_eq!(insult.state.anger, 24.0);
        assert_eq!(insult.relationship.trust, 38.0);
        assert_eq!(apology.state.anger, 6.0);
        assert_eq!(apology.relationship.trust, 39.0);
        assert!(apology.relationship.trust < insult.previous_relationship.trust);
        assert!(insult.state.anger - apology.state.anger > 10.0 * (apology.relationship.trust - insult.relationship.trust));
    }

    #[test]
    fn repeating_apologies_has_diminishing_and_bounded_trust_repair() {
        let insult = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &stimulus("INSULT", "你这个笨蛋"));
        let apology = stimulus("APOLOGY", "我错了，对不起");
        let first = next(&insult, &apology);
        let second = next(&first, &apology);
        let mut repeated = second.clone();
        for _ in 0..100 {
            repeated = next(&repeated, &apology);
        }
        assert_eq!(first.relationship.trust - insult.relationship.trust, 1.0);
        assert_eq!(second.relationship.trust - first.relationship.trust, 0.5);
        assert_eq!(repeated.relationship.trust, second.relationship.trust);
        assert!(repeated.relationship.trust < 50.0);
        assert_eq!(repeated.state.anger, 0.0);
    }

    #[test]
    fn neutral_turns_do_not_reset_apology_limits_or_repair_trust() {
        let insult = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &stimulus("INSULT", "你这个废物"));
        let apology = stimulus("APOLOGY", "抱歉");
        let mut turn = next(&next(&insult, &apology), &apology);
        let trust = turn.relationship.trust;
        for _ in 0..100 {
            turn = next(&turn, &parse_npc_stimulus(None, "随便聊聊"));
            turn = next(&turn, &apology);
        }
        assert_eq!(turn.relationship.trust, trust);
        assert_eq!(turn.state.anger, 0.0);
    }

    #[test]
    fn apology_without_a_prior_local_injury_does_not_farm_relationship_rewards() {
        let turn = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &stimulus("APOLOGY", "对不起"));
        assert_eq!(turn.relationship.trust, 50.0);
        assert_eq!(turn.relationship.affinity, 50.0);
        assert_eq!(turn.relationship.repair_budget, 0.0);
    }

    #[test]
    fn high_forgiveness_still_caps_repair_and_positive_values_remain_bounded() {
        let profile = json!({"npcTraits": {"forgiveness": 1.0}});
        let mut actor = Value::Null;
        let mut relation = Value::Null;
        let mut turn = prepare_transition(&profile, &actor, &relation, &stimulus("INSULT", "你这个蠢货"));
        for _ in 0..20 {
            actor = json!({"npcState": turn.state});
            relation = json!({"npcRelationship": turn.relationship});
            turn = prepare_transition(&profile, &actor, &relation, &stimulus("APOLOGY", "对不起"));
        }
        assert_eq!(turn.relationship.trust, 40.0);
        assert_eq!(turn.relationship.repair_budget, 0.0);
        let praised = prepare_transition(&Value::Null, &json!({"npcState": {"warmth": 100}}),
            &json!({"npcRelationship": {"trust": 100, "affinity": 100}}), &stimulus("PRAISE", "你做得好"));
        assert_eq!(praised.state.warmth, 100.0);
        assert_eq!(praised.relationship.trust, 100.0);
        assert_eq!(praised.relationship.affinity, 100.0);
    }

    #[test]
    fn malformed_or_ungrounded_proposals_are_neutral_without_relationship_rewards() {
        let proposals = [
            json!({"kind": "PRAISE", "confidence": 0.74, "evidence": "你做得好"}),
            json!({"kind": "PRAISE", "confidence": 1.1, "evidence": "你做得好"}),
            json!({"kind": "PRAISE", "confidence": -0.1, "evidence": "你做得好"}),
            json!({"kind": "PRAISE", "confidence": "high", "evidence": "你做得好"}),
            json!({"kind": "PRAISE", "confidence": 0.95, "evidence": "伪造的感谢"}),
            json!({"kind": "PRAISE", "confidence": 0.95, "evidence": "你好"}),
            json!({"kind": "PRAISE", "confidence": 0.95, "evidence": ""}),
            json!({"kind": "PRAISE", "confidence": 0.95, "evidence": "你做得好", "trustDelta": 100}),
            json!({"kind": "HELP", "confidence": 0.95, "evidence": "你做得好"}),
            json!({"kind": "DECEPTION_REVEALED", "confidence": 0.95, "evidence": "你做得好"}),
            Value::Null,
        ];
        for proposal in proposals {
            let parsed = parse_npc_stimulus(Some(&proposal), "你好，你做得好");
            assert_eq!(parsed.kind(), NpcStimulusKind::Neutral);
            assert!(parsed.rejection_reason().is_some());
            let turn = prepare_transition(&Value::Null, &json!({"npcState": {"anger": 20}}),
                &json!({"npcRelationship": {"trust": 31, "affinity": 27}}), &parsed);
            assert_eq!(turn.relationship.trust, 31.0);
            assert_eq!(turn.relationship.affinity, 27.0);
            assert!(turn.state.anger < 20.0);
        }
    }

    #[test]
    fn confidence_and_quote_boundaries_are_checked_without_normalizing_the_quote() {
        let text = "  对不起，我会记住这件事。\n";
        let parsed = parse_npc_stimulus(Some(&json!({"kind": "APOLOGY", "confidence": 0.75, "evidence": "对不起"})), text);
        assert_eq!(parsed.kind(), NpcStimulusKind::Apology);
        assert_eq!(parsed.evidence(), "对不起");
        let oversized = format!("对不起{}", "啊".repeat(254));
        let parsed = parse_npc_stimulus(Some(&json!({"kind": "APOLOGY", "confidence": 0.95, "evidence": oversized})), &oversized);
        assert_eq!(parsed.kind(), NpcStimulusKind::Neutral);
    }

    #[test]
    fn legacy_and_malformed_payloads_get_finite_bounded_defaults() {
        let actor_payload = json!({"role": "掌柜", "npcState": {"anger": -10, "fear": 900,
            "warmth": "NaN", "successfulInteractions": u64::MAX}});
        let relationship_payload = json!({"npcRelationship": {"trust": 1000, "affinity": -100,
            "apologyCount": u64::MAX, "repairBudget": 999}});
        let turn = prepare_transition(&json!({"npcTraits": {"reactivity": 999, "forgiveness": -10}}),
            &actor_payload, &relationship_payload, &stimulus("THREAT", "我会杀了你"));
        for value in [turn.state.anger, turn.state.fear, turn.state.warmth, turn.relationship.trust, turn.relationship.affinity] {
            assert!(value.is_finite() && (0.0..=100.0).contains(&value));
        }
        assert_eq!(turn.state.successful_interactions, MAX_COUNTER);
        assert_eq!(NpcState::from_payload(&Value::Null).warmth, 50.0);
        assert_eq!(NpcRelationship::from_payload(&json!({"role": "old"})).trust, 50.0);
        assert_eq!(NpcRelationship::from_payload(&relationship_payload).repair_budget, 2.0);
        assert!(serde_json::to_value(&turn).is_ok());
    }

    #[test]
    fn legacy_relation_values_migrate_only_when_the_new_namespace_is_absent() {
        let legacy = json!({"trust": 10, "affinity": 23, "repairBudget": 999});
        let migrated = NpcRelationship::from_payload(&legacy);
        assert_eq!(migrated.trust, 10.0);
        assert_eq!(migrated.affinity, 23.0);
        assert_eq!(migrated.repair_budget, 0.0);
        let current = NpcRelationship::from_payload(&json!({"trust": 10, "affinity": 23,
            "npcRelationship": {"trust": 70}}));
        assert_eq!(current.trust, 70.0);
        assert_eq!(current.affinity, 50.0);
        assert_eq!(NpcRelationship::from_payload(&json!({"trust": 10, "npcRelationship": null})).trust, 50.0);
    }

    #[test]
    fn legacy_emotion_objects_migrate_without_inferencing_text_or_overwriting_new_state() {
        let migrated = NpcState::from_payload(&json!({"emotion": {"anger": 31, "fear": 12, "warmth": 40}}));
        assert_eq!((migrated.anger, migrated.fear, migrated.warmth), (31.0, 12.0, 40.0));
        let descriptive = NpcState::from_payload(&json!({"emotion": "非常愤怒"}));
        assert_eq!(descriptive.anger, 0.0);
        let current = NpcState::from_payload(&json!({"emotion": {"anger": 31, "fear": 12},
            "npcState": {"anger": 5}}));
        assert_eq!(current.anger, 5.0);
        assert_eq!(current.fear, 0.0);
        assert_eq!(NpcState::from_payload(&json!({"emotion": {"anger": 31}, "npcState": null})).anger, 0.0);
    }

    #[test]
    fn explicit_traits_change_reaction_without_rewriting_personality() {
        let sensitive = json!({"personality": "谨慎", "npcTraits": {"reactivity": 1.0, "forgiveness": 0.0}});
        let original = sensitive.clone();
        let calm = json!({"npcTraits": {"reactivity": 0.0, "forgiveness": 1.0}});
        let insult = stimulus("INSULT", "你这个白痴");
        let first = prepare_transition(&sensitive, &Value::Null, &Value::Null, &insult);
        let second = prepare_transition(&calm, &Value::Null, &Value::Null, &insult);
        assert!(first.state.anger > second.state.anger);
        assert_eq!(sensitive, original);
        let malformed = prepare_transition(&json!({"npcTraits": {"reactivity": "excitable", "forgiveness": null}}),
            &Value::Null, &Value::Null, &insult);
        let neutral = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &insult);
        assert_eq!(malformed.state, neutral.state);
    }

    #[test]
    fn identical_inputs_produce_identical_auditable_transitions() {
        let parsed = stimulus("COMFORT", "别担心，我陪着你");
        let first = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &parsed);
        let second = prepare_transition(&Value::Null, &Value::Null, &Value::Null, &parsed);
        assert_eq!(serde_json::to_value(first).unwrap(), serde_json::to_value(second).unwrap());
    }
}
