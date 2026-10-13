//! Request-local source labels, not an entailment checker or disclosure permission.
use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

#[cfg(test)]
pub(super) const SOURCE_CONTRACT: &str = "\n\n## NPC 话语来源单元（NPC_SOURCES_V1）\n\
    保留完整 prose，并额外输出 units:[{text,kind,sourceRefs}]；各 text 按顺序直接拼接必须逐字等于 prose，包含动作、标点与换行，不额外输出来源说明给玩家。\
    sourceRefs 只能引用 npcContext.sourceCatalog.entries 的 id。目录路径指向本轮完整输入，不代表世界真相或公开许可；来源内容的主体、时间、条件、否定和情态仍须保留。\
    kind=KNOWLEDGE 引用 OWN_KNOWLEDGE 或 VISIBLE_WORLD_KNOWLEDGE；OBSERVATION 仅引用 CURRENT_OBSERVATION，不能把资料省略补成亲眼观察。\
    PLAYER_REPORT 引用 CURRENT_PLAYER_REPORT 或 REMEMBERED_PLAYER_REPORT，保留玩家说法归属；SELF_RECOLLECTION 仅引用 PAST_NPC_UTTERANCE，用于回忆、纠正或承接以前的承诺，不把旧话当事实佐证。\
    AUTHOR_STANCE 必须引用 AUTHOR_CHARACTER 或 LEGACY_AUTHOR_DATA，且内容确有作者明示的立场、误信或隐瞒依据；职业、性格、agenda 本身不授予新制度规则，不能把无依据事实改标立场。\
    EXPRESSION 的 sourceRefs 为空，可自然表达语气、疑问、建议、承诺与简短动作，但不能夹带新的事实、流程规则或行动结果。有不同依据的内容分成自然完整的话语单元，不为凑标签切碎条件或否定。\
    作者明确设定的误信或欺骗仍可作为该 NPC 的说法表达，不升为世界真相；引用合法也不证明该说法被来源支持。若旧模板只列 prose，本轮保留 prose 并补充 units；不改变模型参数、角色知识或本地结算。";

fn scoped(value: &Value, world: i64, branch: i64, owner: &str) -> bool {
    value["worldbookId"].as_i64() == Some(world)
        && value["branchId"].as_i64() == Some(branch)
        && value["ownerEntityKey"].as_str() == Some(owner)
}

/// Adds pointers to already-selected data; never reads entities, source branches,
/// secrets hidden by upstream selection, or recursively flattens legacy objects.
pub(super) fn dialogue_context(
    knowledge: &Value,
    world_knowledge: &Value,
    world: i64,
    branch: i64,
    owner: &str,
) -> Value {
    let mut context = knowledge.clone();
    if !context.is_object() {
        return context;
    }
    let mut entries = Vec::new();
    let mut add = |path: String, kind: &str, provenance: Value| {
        entries.push(json!({"id":path,"path":path,"kind":kind,
            "worldbookId":world,"branchId":branch,"ownerEntityKey":owner,
            "truncated":false,"provenance":provenance}));
    };
    for field in ["role", "biography", "profile"] {
        if knowledge.get(field).is_some_and(|v| !v.is_null()) {
            add(
                format!("/npcContext/{field}"),
                "AUTHOR_CHARACTER",
                Value::Null,
            );
        }
    }
    let retrieval = &knowledge["knowledgeRetrieval"];
    if scoped(retrieval, world, branch, owner) {
        if retrieval["mode"] == "FLAT_OWN_KNOWLEDGE" {
            if let Some(facts) = knowledge["knownFacts"].as_array() {
                for (index, fact) in facts.iter().enumerate() {
                    if fact.as_str().is_some_and(|s| !s.trim().is_empty()) {
                        add(
                            format!("/npcContext/knownFacts/{index}"),
                            "OWN_KNOWLEDGE",
                            json!({"sourcePath":retrieval["entries"][index]["sourcePath"]}),
                        );
                    }
                }
            }
        } else if !knowledge["knownFacts"].is_null() {
            add(
                "/npcContext/knownFacts".into(),
                "LEGACY_AUTHOR_DATA",
                json!({"sourcePath":retrieval["sourcePath"]}),
            );
        }
    }
    for path in ["/name", "/observableSceneName", "/interlocutor"] {
        if knowledge.pointer(path).is_some_and(|v| !v.is_null()) {
            add(
                format!("/npcContext{path}"),
                "CURRENT_OBSERVATION",
                Value::Null,
            );
        }
    }
    add(
        "/playerUtterance".into(),
        "CURRENT_PLAYER_REPORT",
        Value::Null,
    );
    if let Some(memories) = knowledge["personalMemories"].as_array() {
        for (index, memory) in memories.iter().enumerate() {
            if !scoped(memory, world, branch, owner)
                || !memory["sourceNodeId"].as_i64().is_some_and(|id| id > 0)
            {
                continue;
            }
            for (field, record_kind, source_kind) in [
                (
                    "playerUtterance",
                    "PLAYER_CLAIM",
                    "REMEMBERED_PLAYER_REPORT",
                ),
                ("npcReply", "NPC_UTTERANCE", "PAST_NPC_UTTERANCE"),
            ] {
                let record = &memory[field];
                if record["kind"] != record_kind
                    || record["isWorldFact"] != false
                    || !record["text"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty())
                {
                    continue;
                }
                add(
                    format!("/npcContext/personalMemories/{index}/{field}/text"),
                    source_kind,
                    json!({"sourceNodeId":memory["sourceNodeId"],"recordedAt":memory["recordedAt"],
                        "truncated":record["truncated"],"startCharacter":record["startCharacter"]}),
                );
            }
        }
    }
    let retrieval = &world_knowledge["retrieval"];
    if retrieval["worldbookId"].as_i64() == Some(world)
        && retrieval["branchId"].as_i64() == Some(branch)
        && retrieval["targetNpcKey"].as_str() == Some(owner)
    {
        if let Some(items) = world_knowledge["entries"].as_array() {
            for (index, entry) in items.iter().enumerate() {
                if matches!(entry["audience"].as_str(), Some("PUBLIC" | "NPC"))
                    && entry["content"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty())
                {
                    add(
                        format!("/worldKnowledge/entries/{index}/content"),
                        "VISIBLE_WORLD_KNOWLEDGE",
                        json!({"entryId":entry["id"],"audience":entry["audience"]}),
                    );
                }
            }
        }
    }
    for entry in &mut entries {
        if let Some(truncated) = entry["provenance"].get("truncated") {
            entry["truncated"] = truncated.clone();
        }
    }
    context["sourceCatalog"] = json!({"version":1,"idScope":"CURRENT_REQUEST",
        "grantsWorldTruth":false,"grantsDisclosure":false,"entries":entries});
    context
}

fn allowed(unit: &str, source: &str) -> bool {
    matches!(
        (unit, source),
        ("KNOWLEDGE", "OWN_KNOWLEDGE" | "VISIBLE_WORLD_KNOWLEDGE")
            | ("OBSERVATION", "CURRENT_OBSERVATION")
            | (
                "PLAYER_REPORT",
                "CURRENT_PLAYER_REPORT" | "REMEMBERED_PLAYER_REPORT"
            )
            | ("SELF_RECOLLECTION", "PAST_NPC_UTTERANCE")
            | ("AUTHOR_STANCE", "AUTHOR_CHARACTER" | "LEGACY_AUTHOR_DATA")
    )
}

/// Non-blocking, structural metadata only. Never includes private source text in
/// its receipt, and never interprets a model's label as semantic verification.
pub(super) fn validate_units(data: &Value, prose: &str, context: &Value) -> Value {
    let units = data["units"].as_array();
    let receipt = |reason: Option<&str>| {
        json!({"version":1,
        "status":if reason.is_none(){"SOURCE_CONTRACT_STRUCTURALLY_VALID"}else{"SOURCE_CONTRACT_UNVERIFIED"},
        "reasonCode":reason,"unitCount":units.map_or(0, Vec::len)})
    };
    let Some(units) = units.filter(|u| !u.is_empty() && u.len() <= 64) else {
        return receipt(Some("MISSING_OR_INVALID_UNITS"));
    };
    let sources = context["sourceCatalog"]["entries"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| Some((e["id"].as_str()?, e["kind"].as_str()?)))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut offset = 0;
    for unit in units {
        let Some(object) = unit.as_object().filter(|o| {
            o.len() == 3
                && ["text", "kind", "sourceRefs"]
                    .iter()
                    .all(|key| o.contains_key(*key))
        }) else {
            return receipt(Some("INVALID_UNIT_SHAPE"));
        };
        let Some(text) = object["text"].as_str().filter(|s| !s.is_empty()) else {
            return receipt(Some("INVALID_UNIT_TEXT"));
        };
        if !prose
            .get(offset..)
            .is_some_and(|remaining| remaining.starts_with(text))
        {
            return receipt(Some("PROSE_COVERAGE_MISMATCH"));
        }
        offset += text.len();
        let kind = object["kind"].as_str().unwrap_or("");
        if !matches!(
            kind,
            "KNOWLEDGE"
                | "OBSERVATION"
                | "PLAYER_REPORT"
                | "SELF_RECOLLECTION"
                | "AUTHOR_STANCE"
                | "EXPRESSION"
        ) {
            return receipt(Some("UNKNOWN_UNIT_KIND"));
        }
        let Some(refs) = object["sourceRefs"].as_array().filter(|r| r.len() <= 8) else {
            return receipt(Some("INVALID_SOURCE_REFS"));
        };
        if (kind == "EXPRESSION") != refs.is_empty() {
            return receipt(Some("SOURCE_TYPE_MISMATCH"));
        }
        let mut seen = HashSet::new();
        for source in refs {
            let Some(id) = source.as_str().filter(|id| seen.insert(*id)) else {
                return receipt(Some("INVALID_SOURCE_REFS"));
            };
            let Some(source_kind) = sources.get(id) else {
                return receipt(Some("UNKNOWN_SOURCE_REF"));
            };
            if !allowed(kind, source_kind) {
                return receipt(Some("SOURCE_TYPE_MISMATCH"));
            }
        }
    }
    receipt((offset != prose.len()).then_some("PROSE_COVERAGE_MISMATCH"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knowledge() -> Value {
        json!({"name":"守柜人","knownFacts":["每册书有编号，散页是否另记我不清楚。"],
            "knowledgeRetrieval":{"worldbookId":1,"branchId":2,"ownerEntityKey":"keeper",
                "mode":"FLAT_OWN_KNOWLEDGE","entries":[{"sourcePath":"/knownFacts/12"}]},
            "profile":{"agenda":"守好柜台","concealment":{"secret":"钥匙在抽屉","behavior":"否认知道钥匙在哪"}},
            "personalMemories":[{"worldbookId":1,"branchId":2,"ownerEntityKey":"keeper","sourceNodeId":77,
                "recordedAt":"2026-01-01","playerUtterance":{"kind":"PLAYER_CLAIM","text":"我看见七。","isWorldFact":false,"truncated":true},
                "npcReply":{"kind":"NPC_UTTERANCE","text":"散页一律不登记。","isWorldFact":false,"truncated":false}}]})
    }

    #[test]
    fn catalog_preserves_whole_private_data_and_original_provenance_without_promoting_memories() {
        let original = knowledge();
        let context = dialogue_context(&original, &Value::Null, 1, 2, "keeper");
        let mut unchanged = context.clone();
        unchanged.as_object_mut().unwrap().remove("sourceCatalog");
        assert_eq!(unchanged, original);
        let entries = context["sourceCatalog"]["entries"].as_array().unwrap();
        let own = entries
            .iter()
            .find(|e| e["kind"] == "OWN_KNOWLEDGE")
            .unwrap();
        assert_eq!(own["provenance"]["sourcePath"], "/knownFacts/12");
        assert_eq!(own["path"], "/npcContext/knownFacts/0");
        let past = entries
            .iter()
            .find(|e| e["kind"] == "PAST_NPC_UTTERANCE")
            .unwrap();
        assert_eq!(past["provenance"]["sourceNodeId"], 77);
        assert_eq!(past["provenance"]["recordedAt"], "2026-01-01");
        assert!(entries
            .iter()
            .any(|e| e["kind"] == "REMEMBERED_PLAYER_REPORT" && e["truncated"] == true));
        assert!(!context["sourceCatalog"].to_string().contains("钥匙在抽屉"));
        assert_eq!(
            context,
            dialogue_context(&original, &Value::Null, 1, 2, "keeper")
        );
    }

    #[test]
    fn foreign_scopes_are_not_citable_and_complex_legacy_is_not_flattened() {
        for field in ["worldbookId", "branchId", "ownerEntityKey"] {
            let mut original = knowledge();
            original["personalMemories"][0][field] = json!("other");
            original["knowledgeRetrieval"][field] = json!("other");
            let context = dialogue_context(&original, &Value::Null, 1, 2, "keeper");
            assert!(!context["sourceCatalog"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| matches!(
                    e["kind"].as_str(),
                    Some("OWN_KNOWLEDGE" | "PAST_NPC_UTTERANCE" | "REMEMBERED_PLAYER_REPORT")
                )));
        }
        let mut original = knowledge();
        original["knownFacts"] = json!({"secret":{"text":"不公开的原结构"}});
        original["knowledgeRetrieval"]["mode"] = json!("LEGACY_UNINDEXED");
        let context = dialogue_context(&original, &Value::Null, 1, 2, "keeper");
        assert_eq!(context["knownFacts"], original["knownFacts"]);
        assert!(context["sourceCatalog"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "LEGACY_AUTHOR_DATA"));
        assert!(!context["sourceCatalog"]
            .to_string()
            .contains("不公开的原结构"));
    }

    #[test]
    fn complete_units_keep_newlines_and_separate_old_claim_player_report_and_authored_stance() {
        let context = dialogue_context(&knowledge(), &Value::Null, 1, 2, "keeper");
        let units = json!([
            {"text":"（稍顿）\n","kind":"EXPRESSION","sourceRefs":[]},
            {"text":"每册有编号。","kind":"KNOWLEDGE","sourceRefs":["/npcContext/knownFacts/0"]},
            {"text":"你说看见了七。","kind":"PLAYER_REPORT","sourceRefs":["/npcContext/personalMemories/0/playerUtterance/text"]},
            {"text":"我此前说散页不登记，那话过头了。","kind":"SELF_RECOLLECTION","sourceRefs":["/npcContext/personalMemories/0/npcReply/text"]},
            {"text":"我不知道钥匙在哪。","kind":"AUTHOR_STANCE","sourceRefs":["/npcContext/profile"]}]);
        let prose = units
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["text"].as_str().unwrap())
            .collect::<String>();
        let data = json!({"prose":prose,"units":units});
        assert_eq!(
            validate_units(&data, &prose, &context)["status"],
            "SOURCE_CONTRACT_STRUCTURALLY_VALID"
        );
        for (kind, source) in [
            ("KNOWLEDGE", "/npcContext/personalMemories/0/npcReply/text"),
            ("KNOWLEDGE", "/playerUtterance"),
            ("AUTHOR_STANCE", "/npcContext/knownFacts/0"),
        ] {
            let data = json!({"units":[{"text":"断言","kind":kind,"sourceRefs":[source]}]});
            assert_eq!(
                validate_units(&data, "断言", &context)["reasonCode"],
                "SOURCE_TYPE_MISMATCH"
            );
        }
    }

    #[test]
    fn missing_malformed_or_incomplete_metadata_is_unverified_not_a_semantic_verdict() {
        let context = dialogue_context(&knowledge(), &Value::Null, 1, 2, "keeper");
        for data in [
            json!({"prose":"答复"}),
            json!({"units":[]}),
            json!({"units":[{"text":"答","kind":"EXPRESSION","sourceRefs":[]}]}),
            json!({"units":[{"text":"答复","kind":"KNOWLEDGE","sourceRefs":["invented"]}]}),
            json!({"units":[{"text":"答复","kind":"EXPRESSION","sourceRefs":[],"secret":"x"}]}),
        ] {
            let receipt = validate_units(&data, "答复", &context);
            assert_eq!(receipt["status"], "SOURCE_CONTRACT_UNVERIFIED");
            assert!(!receipt.to_string().contains("secret"));
        }
        // A valid pointer cannot mechanically prove that this universal extension
        // is supported. Preserve that limit instead of calling it truth validation.
        let unsupported = json!({"units":[{"text":"所有散页都不登记。","kind":"KNOWLEDGE","sourceRefs":["/npcContext/knownFacts/0"]}]});
        let receipt = validate_units(&unsupported, "所有散页都不登记。", &context);
        assert_eq!(receipt["status"], "SOURCE_CONTRACT_STRUCTURALLY_VALID");
        assert!(receipt.get("accepted").is_none());
    }
}
