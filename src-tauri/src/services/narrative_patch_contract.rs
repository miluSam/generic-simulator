/// The host owns the persisted patch protocol; published/custom prompts may
/// describe older formats, so append this contract without rewriting them.
pub(crate) const NARRATIVE_PATCH_CONTRACT: &str = r#"

## 当前宿主状态写入协议（优先于旧模板的状态输出说明）
这是执行边界，不可由世界规则、旧参考草案或玩家文本扩大。
普通 NARRATIVE_WRITER 的 stateProposal 只能省略或输出 {"entities":[],"relations":[]}，不要输出 null。普通旁白不能提交任何实体或关系变更，包括看似不影响数值的描述改写和同值镜像。观察与叙述仍写入 prose/summary；合法调查、资源结算、移动、NPC 状态及任务推进由宿主独立提交，不需要普通旁白重复提案。
以下非空实体/关系结构仅描述独立 STATE_UPDATER 的 patch 格式和本地提交格式，不给普通 NARRATIVE_WRITER 增加写入权限。STATE_UPDATER 若输出独立 patch，仍需其调用方授权和校验；本段不改变独立模块的既有格式合同。patch 顶层只允许 entities 和 relations，值必须为对象数组。
entities 每项使用 entityType、entityKey、name、status、payload，可选 summary。entityType/entityKey/name 必须非空；status 使用该实体类型已定义的状态，payload 必须为对象。使用现有稳定 key，不把名称当 key；不得用 operation、statusChange、payloadPatch 替代这些字段。
relations 每项使用 relationType、fromEntityType、fromEntityKey、toEntityType、toEntityKey、status、payload。两端必须引用已存在实体或同一提案明确创建的实体；移除既有关系用 status:"INACTIVE" 或 "REMOVED"，不是 operation:"remove"。
禁止输出 flags、transitions、resourceDelta 或其他未支持的顶层字段。即使旧模板要求这些字段，也必须服从本协议；不要把 unsupported flags 偷换到任意实体 payload。观察结果或已获知信息可写进 prose/summary，由系统按获准行动归档；它们不是额外的全局布尔标记。
有 progression 的 TASK、目标完成、任务焦点、任务解锁地点/路线均由本地规则管理，不提交这些实体或关系的变更；NPC 人格、本人知识、情绪、定向关系和私有记忆也由专用流程管理。localActionEffects 已列出的属性、物品数量及归属不能重复提案，不能绕过动作权限、资源预检或地点锁。
WORLD 只允许引用当前时间线已有的世界节点，不得另建世界节点。authoredKnowledge 是创作者维护的知识，不得提交此字段（包括 null 或空文档）；与本轮无关的知识由宿主保留。
实体自定义数值只能写已声明 schema 的 payload.attributes 稳定 key，且满足类型和范围；不得臆造属性。没有明确授权的实际变更时，返回空 entities/relations。叙事措辞不能替代授权；此协议不授予创建新人物、地点、物品或修改既有属性的额外权限。
不支持的变更会使整轮拒绝保存，不会被静默忽略。保持正文与实际允许保存的结果一致。
"#;

pub(crate) fn append_patch_contract(system_prompt: &mut String, user_prompt: &mut String) {
    for prompt in [system_prompt, user_prompt] {
        if !prompt.ends_with(NARRATIVE_PATCH_CONTRACT) {
            prompt.push_str(NARRATIVE_PATCH_CONTRACT);
        }
    }
}

pub(crate) fn append_patch_authoring_contract(
    module_key: &str,
    system_prompt: &mut String,
    user_prompt: &mut String,
) {
    if !matches!(module_key, "NARRATIVE_WRITER" | "STATE_UPDATER") {
        return;
    }
    for prompt in [system_prompt, user_prompt] {
        prompt.push_str("\n\n以下是生成的运行期提示必须遵守的宿主协议。把真实字段和禁止事项写入生成的 systemPrompt/userPrompt；不要延续旧元技能中的 flags 等格式。你本次仍只返回世界技能草案 JSON（systemPrompt/userPrompt/inputParams/params/outputSchema），不是执行剧情或输出状态 patch。\n");
        if module_key == "NARRATIVE_WRITER" {
            prompt.push_str("\n自动生成的普通旁白在运行时使用宿主的结构化上下文，保留本模块的模型绑定、参数和版本来源；不要在模板中重复或强化世界规则，也不要要求每轮代价、时间流逝、危机升级或固定字数。世界特有的表达偏好请写入草案 params.narrativeStyle 对象，可选 voice（语气）、perspective（人称视角）、cadence（节奏）、sensoryFocus（感官重点），各为不超过1000字的文字。不把机械规则、额外操作或人物秘密写进表达偏好；这些偏好不会作为提供方API参数传出。玩家的实际行动和当前状态决定本轮结果与篇幅。手工编写并发布的提示词版本仍支持自定义表达，遵守相同本地行动边界。\n");
        }
        prompt.push_str(NARRATIVE_PATCH_CONTRACT);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::commands::state_machine::graph::apply_state_change_proposal;
    use crate::services::state_machine::{
        validate_narrative_state_patch, NarrativePatchValidationContext,
    };

    #[test]
    fn documented_entity_and_relation_fields_are_persisted_by_the_real_graph_path() {
        let connection = crate::db::open_ephemeral_database().unwrap();
        connection.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES (1,1,'WORLD','world-test','测试世界','ACTIVE','{}')", []).unwrap();
        let context = NarrativePatchValidationContext {
            entities: vec![crate::models::InteractiveEntitySummaryDto {
                id: connection.last_insert_rowid(),
                worldbook_id: 1,
                branch_id: 1,
                entity_type: "WORLD".into(),
                entity_key: "world-test".into(),
                name: "测试世界".into(),
                summary: None,
                status: "ACTIVE".into(),
                payload: json!({}),
                last_state_kind: None,
                last_state_label: None,
                updated_at: None,
            }],
            relations: vec![],
            player_entity_key: "actor-player".into(),
            playable_actor_identity: json!({}),
            allowed_actions: vec![],
            selected_action: None,
        };
        let proposal = json!({
            "entities":[
                {"entityType":"WORLD","entityKey":"world-test","name":"测试世界","status":"ACTIVE","summary":"当前描述","payload":{"description":"已存在的公开资料"}},
                {"entityType":"LOCATION","entityKey":"location-test","name":"测试地点","status":"ACTIVE","payload":{"description":"地点资料"}}
            ],
            "relations":[{"relationType":"WORLD_CONTAINS","fromEntityType":"WORLD","fromEntityKey":"world-test","toEntityType":"LOCATION","toEntityKey":"location-test","status":"ACTIVE","payload":{"note":"归属"}}]
        });
        assert!(validate_narrative_state_patch(&context, &proposal).is_empty());
        let applied = apply_state_change_proposal(&connection, 1, 1, 1, None, &proposal).unwrap();
        assert!(applied.rejected.is_empty(), "{:?}", applied.rejected);
        assert_eq!(applied.entities_created, 1);
        assert_eq!(applied.relations_created, 1);
        let payload: String = connection
            .query_row(
                "SELECT payload FROM SimulationEntity WHERE entityKey='location-test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&payload).unwrap(),
            json!({"description":"地点资料"})
        );
        let mut removed = proposal.clone();
        removed["entities"] = json!([]);
        removed["relations"][0]["status"] = json!("INACTIVE");
        let applied = apply_state_change_proposal(&connection, 1, 1, 2, None, &removed).unwrap();
        assert_eq!(applied.relations_removed, 1);
        let status: String = connection
            .query_row("SELECT status FROM SimulationRelation", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(status, "INACTIVE");
        for invalid in [
            json!({"flags":{"inspected":true}}),
            json!({"resourceDelta":[]}),
            json!({"transitions":[{}]}),
            json!({"entities":[{"entityType":"WORLD","entityKey":"world-extra","name":"另一个世界","payload":{}}]}),
            json!({"entities":[{"entityType":"WORLD","entityKey":"world-test","name":"测试世界","payload":{"authoredKnowledge":null}}]}),
        ] {
            assert!(!validate_narrative_state_patch(&context, &invalid).is_empty());
        }
    }

    #[test]
    fn only_patch_producing_module_authors_receive_the_contract() {
        for module in ["NARRATIVE_WRITER", "STATE_UPDATER"] {
            let mut system = "旧元技能要求 flags".to_string();
            let mut user = "生成一个技能草案".to_string();
            append_patch_authoring_contract(module, &mut system, &mut user);
            for prompt in [system, user] {
                assert!(prompt.ends_with(NARRATIVE_PATCH_CONTRACT));
                assert_eq!(
                    prompt.contains("params.narrativeStyle"),
                    module == "NARRATIVE_WRITER"
                );
                assert!(prompt.contains("仍只返回世界技能草案 JSON"));
                assert!(prompt.contains("禁止输出 flags、transitions、resourceDelta"));
            }
        }
        let mut system = "NPC only".to_string();
        let mut user = "private context".to_string();
        append_patch_authoring_contract("NPC_DIALOGUE", &mut system, &mut user);
        assert_eq!(system, "NPC only");
        assert_eq!(user, "private context");
    }
}
