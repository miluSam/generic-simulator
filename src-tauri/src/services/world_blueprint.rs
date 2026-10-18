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

/// Shared author-facing wire contract, not a default world or a repair recipe.
/// The JSON example is validated against the same models as generated output.
pub(crate) fn prompt_contract() -> &'static str {
    r#"## 玩法蓝图的完整宿主合同
只输出一个 JSON 对象，顶层恰有 version、name、experience、narrativeGuidance、npcGuidance、progressionGuidance、stageDirections、actionTemplates、payloadSchema。version 是整数 1；name/experience 是非空字符串，分别最多120/1200字；四类 Guidance/Directions 是字符串数组，各0至8条、每条最多600字。actionTemplates 是1至24项数组，完整蓝图最多30000字符。通常用6至12个可复用模板覆盖玩法；24是上限而非目标。保留用户完整体验与要求，合并同规则的目标变体为模板，不按NPC、地点或措辞逐条复制动作，不静默删掉用户要求。
本阶段只设计规则与指导。不得输出 world、playableActor、supportingActors、locations、initialQuest、initialState、initialResources、modules、runtimeRevision 或任何实体/当前状态。已有草案仅供理解题材和已有引用，不是蓝图输出结构。具体实体、人物属性初值和物品归属留给后续世界作者；阶段预览不会创建这些事实。
actionTemplates 每项仅用以下字段：id/name/intent/labelTemplate/difficulty 为字符串，id 唯一且稳定；kind 为 SELF、INTERACT、LOCATION、ITEM 之一；preconditions/effects 为对象数组（无条件/效果时用 []）；isDialogueAction 为布尔值；targetEntityType 为 ACTOR、LOCATION、ITEM、TASK 或 null，SELF 使用 null。不要改写成 key、type、targetType、interactionType、conditions、description。id/labelTemplate 使用 {targetKey}/{targetName} 展开人物或地点，ITEM 使用 {itemKey}/{itemName}。
保留各一份通用人物 TALK、地点 INSPECT、TRAVEL 模板：分别为 intent="talk"/kind="INTERACT"/targetEntityType="ACTOR"、intent="inspect_location"或"inspect"/kind="INTERACT"/targetEntityType="LOCATION"、intent="travel"/kind="LOCATION"/targetEntityType="LOCATION"。已有蓝图保留其地点调查意图，新蓝图可采用示例的 inspect_location。人物 TALK 与地点 INSPECT 必须有 SAME_LOCATION，TRAVEL 必须有 LOCATION_REACHABLE 及 LOCATION_STATUS_NOT/LOCKED；三者 isDialogueAction=false。题材特色可体现在名字、标签与指导，不改宿主字段或意图。
preconditions 每项使用 type 和该条件需要的字段，可另加 desc 字符串；没有的字段省略。仅支持：PLAYER_FREE、SAME_LOCATION、TARGET_VISIBLE、LOCATION_REACHABLE（无需其他字段）；PLAYER_STATUS_IS/PLAYER_STATUS_NOT、TARGET_STATUS_IS/TARGET_STATUS_NOT、LOCATION_STATUS_IS/LOCATION_STATUS_NOT（status 字符串）；TARGET_HAS_TAG/LOCATION_HAS_TAG（tag 非空字符串）；PLAYER_HAS_ITEM/TARGET_ITEM_IS（itemKey 非空字符串，TARGET_ITEM_IS 仅用于 ITEM 动作）；PLAYER_RESOURCE_GTE（resource 为已声明 ACTOR number 属性 key，value 非负数）；PLAYER_ATTRIBUTE_IS（attribute 为已声明人物属性 key，number 等值用 value 数值，text/enum 用 status 字符串，boolean 用 status="true" 或 "false"）。不要发明距离、好感、任务进度等条件类型。
effects 仅支持 {"type":"CONSUME_RESOURCE","resource":"已声明人物数值属性key","amount":1}、{"type":"RESTORE_RESOURCE","resource":"已声明人物数值属性key","amount":1}、{"type":"CONSUME_ITEM","amount":1}；amount 必须是正整数。前两者只结算玩家属性，CONSUME_ITEM 只用于 ITEM 动作且不带 resource，只消耗所选拥有物品。消费物品并恢复资源时，须用 TARGET_ITEM_IS 或非空 TARGET_HAS_TAG 限定所选目标；PLAYER_HAS_ITEM 仅表示背包持有，不能代替目标限制。随身 ITEM 不用 SAME_LOCATION。不要输出 SET_FLAG、ADD_RELATION、任务解锁、实体创建等未支持效果；叙事愿景写指导，不伪造可执行效果。
payloadSchema 是仅含 ACTOR/ITEM 的对象，均可省略；每个 schema 仅用 attributes 数组、tags 字符串数组、inventoryEnabled 布尔值和可选 inventorySlots 正整数。attributes 每项仅用 key/name/type 与可选 default/min/max/values；key 唯一稳定，name 非空中文，type 为 number/text/enum/boolean；min/max 仅 number 使用，enum 用非空且不重复的字符串数组 values，其他类型省略 values。default 若有必须符合类型/范围，仅是创建缺省，不是当前资源。ITEM 是所有物品共用的 schema，只有适用于每件物品的属性才设 default；某类物品的特性不设全局 default。initialResources、stats、attributes 的当前值、物品对象均不属于 schema。数值资源用 ACTOR 属性；同一份可消耗资源只有一个拥有者，不在工具属性中镜像不会随玩家结算更新的余量。quantity 是物品内置库存，不声明为属性。动作中的资源和物品引用使用稳定 key，不混用显示名称；具体物品的创建和归属由后续作者满足，阶段修订只能引用已有物品。
下面是一份完整可解析的格式示例，仅说明字段和关联。请按用户题材重新设计体验、属性与特色动作，不继承示例题材、数值、物品或规则成本；无对应玩法时无需使用示例特色动作。它不包含任何当前世界事实：
```json
{
  "version": 1,
  "name": "探索与休息的结构示例",
  "experience": "用题材适合的感官探索环境，并以休息恢复活动余力。",
  "narrativeGuidance": ["描写主角能够感知的细节，不代替玩家决定选择。"],
  "npcGuidance": ["让交流方式符合主角与对方的身份。"],
  "progressionGuidance": ["从玩家选择的活动展开后续目标。"],
  "stageDirections": [],
  "actionTemplates": [
    {"id":"talk_{targetKey}","name":"交流","intent":"talk","kind":"INTERACT","targetEntityType":"ACTOR","preconditions":[{"type":"PLAYER_FREE"},{"type":"SAME_LOCATION"},{"type":"TARGET_VISIBLE"}],"labelTemplate":"与{targetName}交流","difficulty":"低","effects":[],"isDialogueAction":false},
    {"id":"inspect_location_{targetKey}","name":"观察地点","intent":"inspect_location","kind":"INTERACT","targetEntityType":"LOCATION","preconditions":[{"type":"PLAYER_FREE"},{"type":"SAME_LOCATION"}],"labelTemplate":"观察{targetName}","difficulty":"低","effects":[],"isDialogueAction":false},
    {"id":"travel_{targetKey}","name":"前往地点","intent":"travel","kind":"LOCATION","targetEntityType":"LOCATION","preconditions":[{"type":"PLAYER_FREE"},{"type":"LOCATION_REACHABLE"},{"type":"LOCATION_STATUS_NOT","status":"LOCKED"}],"labelTemplate":"前往{targetName}","difficulty":"低","effects":[],"isDialogueAction":false},
    {"id":"sense_surroundings","name":"感知周围","intent":"observe","kind":"SELF","targetEntityType":null,"preconditions":[{"type":"PLAYER_RESOURCE_GTE","resource":"energy","value":1}],"labelTemplate":"感知周围","difficulty":"低","effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":1}],"isDialogueAction":false},
    {"id":"rest","name":"休息","intent":"rest","kind":"SELF","targetEntityType":null,"preconditions":[{"type":"PLAYER_FREE"}],"labelTemplate":"休息片刻","difficulty":"低","effects":[{"type":"RESTORE_RESOURCE","resource":"energy","amount":2}],"isDialogueAction":false},
    {"id":"use_supply_{itemKey}","name":"使用补给","intent":"use_item","kind":"ITEM","targetEntityType":"ITEM","preconditions":[{"type":"TARGET_HAS_TAG","tag":"restorative"}],"labelTemplate":"使用{itemName}","difficulty":"低","effects":[{"type":"CONSUME_ITEM","amount":1},{"type":"RESTORE_RESOURCE","resource":"energy","amount":2}],"isDialogueAction":false}
  ],
  "payloadSchema": {
    "ACTOR":{"attributes":[{"key":"energy","name":"活动余力","type":"number","min":0,"max":10}],"tags":[],"inventoryEnabled":true,"inventorySlots":8},
    "ITEM":{"attributes":[{"key":"material","name":"材质","type":"text"}],"tags":[],"inventoryEnabled":false}
  }
}
```
输出前按上述字段逐项核对类型、动作数与资源引用；只返回完成后的 JSON，不输出核对说明或 Markdown 代码围栏。"#
}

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
        // 与建世界时的规则一致：CONSUME_ITEM 只消耗所选的随身物品。原先蓝图检查放过、建世界才报错，
        // 「按问题修正」又沿用这份蓝图，作者改不了规则（灯塔：light_the_lamp 连报五轮）
        if action.effects.iter().any(|effect| effect.effect_type == crate::models::ActionEffectType::ConsumeItem
            && (action.kind != crate::models::ActionTemplateKind::Item || effect.resource.is_some()
                || effect.amount.is_none_or(|amount| amount <= 0)))
        {
            return Err(format!("玩法蓝图动作 {} 的 CONSUME_ITEM 只能用于 ITEM 动作，amount 须为正整数且不能带 resource", action.id));
        }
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

/// 玩法蓝图没有接收自由输入的 SELF 动作时补一个「自由交谈」：没对上具体动作、身边也没人时，
/// 玩家写的话仍能交给叙事，而不是被挡下。它没有效果，不能完成任何目标（TALK 仍须针对人物）。
/// 在蓝图通过结构检查后、交给作者与核验前补上，世界与蓝图逐值一致；旧世界不迁移。
pub(crate) fn ensure_free_input_action(blueprint: &mut Value) {
    let Some(templates) = blueprint.get_mut("actionTemplates").and_then(Value::as_array_mut) else {
        return;
    };
    let has_free_input = templates.iter().any(|template| {
        template["kind"] == "SELF" && template["isDialogueAction"].as_bool() == Some(true)
    });
    if has_free_input {
        return;
    }
    let id = ["dialogue", "free_dialogue", "host_free_dialogue"]
        .into_iter()
        .find(|id| templates.iter().all(|template| template["id"] != *id))
        .unwrap_or("host_free_dialogue");
    templates.push(serde_json::json!({
        "id": id, "name": "自由交谈", "intent": "dialogue", "kind": "SELF",
        "labelTemplate": "自由交谈", "difficulty": "低", "isDialogueAction": true,
        "preconditions": [], "effects": []
    }));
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

    #[test]
    fn blueprints_without_a_free_input_action_get_one() {
        // 草原世界27：蓝图没给 SELF 自由输入，离开人物后自由输入无处可去
        let mut raw = json!({"actionTemplates": [
            {"id":"dialogue","kind":"INTERACT","isDialogueAction":false},
            {"id":"inspect","kind":"INTERACT","isDialogueAction":false}
        ]});
        ensure_free_input_action(&mut raw);
        let added = &raw["actionTemplates"][2];
        assert_eq!(added["id"], "free_dialogue");
        assert_eq!(added["kind"], "SELF");
        assert_eq!(added["isDialogueAction"], true);
        assert_eq!(added["effects"], json!([]));
        let template: crate::models::ActionTemplate = serde_json::from_value(added.clone()).unwrap();
        assert_eq!(template.label_template, "自由交谈");

        // 已有就不再补
        ensure_free_input_action(&mut raw);
        assert_eq!(raw["actionTemplates"].as_array().unwrap().len(), 3);
        let mut without_templates = json!({});
        ensure_free_input_action(&mut without_templates);
        assert_eq!(without_templates, json!({}));
    }
}

#[cfg(test)]
mod consume_item_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn consume_item_outside_item_actions_is_rejected_at_the_blueprint_stage() {
        // 灯塔：SELF 动作「点灯」写了 CONSUME_ITEM，蓝图检查放过、建世界时才报错，修正轮又沿用
        let blueprint = |kind: &str| json!({"version":1,"name":"灯塔","experience":"点灯擦镜。",
            "narrativeGuidance":[],"npcGuidance":[],"progressionGuidance":[],"stageDirections":[],"payloadSchema":{},
            "actionTemplates":[{"id":"light_the_lamp","name":"点灯","intent":"use_item","kind":kind,"labelTemplate":"点灯",
                "isDialogueAction":false,"preconditions":[],"effects":[{"type":"CONSUME_ITEM","amount":1}]}]});
        let error = validate(&blueprint("SELF")).unwrap_err();
        assert!(error.contains("light_the_lamp") && error.contains("只能用于 ITEM 动作"), "{error}");
        validate(&blueprint("ITEM")).unwrap();
    }
}
