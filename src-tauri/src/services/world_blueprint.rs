//! A world's authored play contract. Guidance is not a current fact; only the
//! separately validated action/schema fields become executable world rules.
use std::collections::HashSet;

use serde_json::Value;

use crate::models::ActionTemplate;

pub(crate) const VERSION: u64 = 1;
pub(crate) const GUIDANCE_FIELDS: [&str; 4] = [
    "narrativeGuidance",
    "npcGuidance",
    "progressionGuidance",
    "stageDirections",
];

pub(crate) fn validate(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("玩法蓝图必须是对象")?;
    let allowed = [
        "version",
        "name",
        "experience",
        "narrativeGuidance",
        "npcGuidance",
        "progressionGuidance",
        "stageDirections",
        "actionTemplates",
        "payloadSchema",
    ];
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("玩法蓝图含有未支持的字段".into());
    }
    if value["version"].as_u64() != Some(VERSION) || value.to_string().chars().count() > 30_000 {
        return Err("玩法蓝图版本无效或内容超过限制".into());
    }
    for (key, limit) in [("name", 120), ("experience", 1_200)] {
        let text = value[key].as_str().ok_or("玩法蓝图缺少名称或体验说明")?;
        if text.trim().is_empty() || text.chars().count() > limit {
            return Err("玩法蓝图名称或体验说明为空或过长".into());
        }
    }
    for key in GUIDANCE_FIELDS {
        let entries = value[key].as_array().ok_or("玩法蓝图指导必须为文字数组")?;
        if entries.len() > 8
            || entries.iter().any(|entry| {
                entry
                    .as_str()
                    .is_none_or(|text| text.trim().is_empty() || text.chars().count() > 600)
            })
        {
            return Err("玩法蓝图指导过多、过长或不是有效文字".into());
        }
    }
    let schema = value["payloadSchema"]
        .as_object()
        .ok_or("玩法蓝图缺少属性定义")?;
    if schema
        .keys()
        .any(|key| !["ACTOR", "ITEM"].contains(&key.as_str()))
    {
        return Err("玩法蓝图只支持 ACTOR 和 ITEM 属性定义".into());
    }
    for raw in schema.values() {
        super::world_properties::parse_property_schema(raw)?;
    }
    let actions = value["actionTemplates"]
        .as_array()
        .ok_or("玩法蓝图缺少动作定义")?;
    if actions.is_empty() || actions.len() > 24 {
        return Err("玩法蓝图需要1至24项动作定义".into());
    }
    let mut ids = HashSet::new();
    for raw in actions {
        let action: ActionTemplate = serde_json::from_value(raw.clone())
            .map_err(|_| "玩法蓝图动作包含未支持的条件、效果或格式".to_string())?;
        if action.id.trim().is_empty()
            || action.name.trim().is_empty()
            || action.intent.trim().is_empty()
            || action.label_template.trim().is_empty()
            || !ids.insert(action.id)
        {
            return Err("玩法蓝图动作缺少必要文字或标识重复".into());
        }
    }
    Ok(())
}

/// A new author cannot silently replace the already-designed play contract.
/// Full runtime reference, ownership and budget validation still follows.
pub(crate) fn validate_world_binding(draft: &Value) -> Result<(), String> {
    let Some(blueprint) = draft.get("worldSkillBlueprint") else {
        return Ok(());
    };
    validate(blueprint)?;
    for key in ["actionTemplates", "payloadSchema"] {
        if draft.get(key) != blueprint.get(key) {
            return Err(format!("世界的{key}与本轮玩法蓝图不一致，请在共创时修订"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn blueprint() -> Value {
        json!({"version":1,"name":"潮汐观察","experience":"辨认潮线，记录观察，不凭空改变潮汐。",
            "narrativeGuidance":["注重潮声与观察者的记录习惯。"],"npcGuidance":[],
            "progressionGuidance":["新的潮线测记逐步展开问题。"],"stageDirections":["未来可增加航线阶段。"],
            "payloadSchema":{"ACTOR":{"attributes":[{"key":"focus","name":"专注","type":"number","min":0,"max":10}]}},
            "actionTemplates":[{"id":"listen","name":"听潮","intent":"observe","kind":"SELF","labelTemplate":"听潮","isDialogueAction":false,"preconditions":[],"effects":[]}]})
    }

    #[test]
    fn world_binding_preserves_full_mechanics_and_rejects_silent_replacement() {
        let bp = blueprint();
        let mut draft = json!({"worldSkillBlueprint":bp,"payloadSchema":bp["payloadSchema"],"actionTemplates":bp["actionTemplates"]});
        validate_world_binding(&draft).unwrap();
        draft["actionTemplates"][0]["effects"] =
            json!([{"type":"CONSUME_RESOURCE","resource":"focus","amount":2}]);
        assert!(validate_world_binding(&draft).is_err());
        assert!(validate_world_binding(&json!({"legacy":true})).is_ok());
    }

    #[test]
    fn rejects_unsupported_effects_and_never_truncates_authored_guidance() {
        let mut bp = blueprint();
        bp["actionTemplates"][0]["effects"] = json!([{"type":"MAKE_ANYTHING_TRUE"}]);
        assert!(validate(&bp).is_err());
        let mut bp = blueprint();
        bp["narrativeGuidance"] = json!(["字".repeat(601)]);
        assert!(validate(&bp).is_err());
        bp["narrativeGuidance"] = json!(["保留原文的否定、条件和范围。"]);
        validate(&bp).unwrap();
        bp["currentFacts"] = json!(["任意蓝图宣称的当前状态"]);
        assert!(validate(&bp).is_err());
    }
}
