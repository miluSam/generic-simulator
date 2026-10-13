use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::models::InteractiveEntitySummaryDto;
use crate::services::npc_state::{NpcRelationship, NpcState, NpcTransition};

const MEMORY_LIMIT: usize = 6;
const RECENT_MEMORY_RESERVE: usize = 2;
const MEMORY_CHARACTER_BUDGET: usize = 4_000;
const MEMORY_SEARCH_TEXT_LIMIT: usize = 12_000;
const MEMORY_QUERY_TERM_LIMIT: usize = 64;
const KNOWLEDGE_FACT_LIMIT: usize = 8;
const KNOWLEDGE_SCAN_LIMIT: usize = 512;
const KNOWLEDGE_CHARACTER_BUDGET: usize = 4_000;

pub(super) struct OwnedNpcKnowledgeSelection {
    pub facts: Value,
    pub retrieval: Value,
    pub disclosable_fact: Option<String>,
}

struct KnowledgeCandidate<'a> {
    source_index: usize,
    text: &'a str,
    matched_terms: usize,
}

/// Select only the supplied branch actor's authored knowledge. The utterance is a query,
/// never a new fact. Whole entries retain negation/qualifiers and source order; no summary
/// or public-disclosure inference is made here.
pub(super) fn select_owned_npc_knowledge(
    npc: &InteractiveEntitySummaryDto,
    topic: &str,
    disclosable_fact: Option<&str>,
) -> OwnedNpcKnowledgeSelection {
    // A present root value, including null or a complex legacy value, owns precedence.
    let (source, path) = if let Some(source) = npc.payload.get("knownFacts") {
        (source, "/knownFacts")
    } else {
        (
            npc.payload
                .pointer("/profile/knownFacts")
                .unwrap_or(&Value::Null),
            "/profile/knownFacts",
        )
    };
    let mut retrieval = json!({
        "ownerEntityKey":npc.entity_key, "worldbookId":npc.worldbook_id,
        "branchId":npc.branch_id, "sourcePath":path,
        "knowledgeScope":"NPC_OWN_KNOWLEDGE_NOT_WORLD_TRUTH_OR_PUBLIC_PERMISSION",
        "order":"original_source_order_not_relevance_or_event_time",
        "factLimit":KNOWLEDGE_FACT_LIMIT, "characterBudget":KNOWLEDGE_CHARACTER_BUDGET,
        "scanLimit":KNOWLEDGE_SCAN_LIMIT, "entries":[],
    });
    let source_count = match source {
        Value::String(_) => 1,
        Value::Array(values) if values.iter().all(Value::is_string) => values.len(),
        Value::Null => 0,
        _ => {
            // Keep bounded legacy structures as opaque own settings; do not recursively
            // flatten private/conditional fields into plain, disclosable facts.
            retrieval["mode"] = json!("LEGACY_UNINDEXED");
            retrieval["sourceCount"] = json!(1);
            retrieval["scannedCount"] = json!(0);
            retrieval["omittedSourceEntries"] = json!(0);
            retrieval["omissionReason"] = Value::Null;
            let fits = json!({"knownFacts":source,"knowledgeRetrieval":retrieval})
                .to_string()
                .chars()
                .count()
                <= KNOWLEDGE_CHARACTER_BUDGET;
            retrieval["omittedSourceEntries"] = json!(usize::from(!fits));
            retrieval["omissionReason"] = if fits {
                Value::Null
            } else {
                json!("LEGACY_VALUE_EXCEEDS_BUDGET")
            };
            return OwnedNpcKnowledgeSelection {
                facts: if fits { source.clone() } else { Value::Null },
                retrieval,
                disclosable_fact: None,
            };
        }
    };
    let source_text = |index: usize| -> Option<&str> {
        match source {
            Value::String(text) if index == 0 => Some(text),
            Value::Array(values) => values.get(index).and_then(Value::as_str),
            _ => None,
        }
    };
    // This is only the existing current-objective permission, verified against the
    // same flat owned source used by story_progression. Never inspect future TASKs.
    let pinned = disclosable_fact
        .map(str::trim)
        .filter(|fact| {
            !fact.is_empty() && fact.chars().count() <= 512 && !fact.contains(['\r', '\n'])
        })
        .and_then(|fact| {
            (0..source_count)
                .find(|index| source_text(*index).is_some_and(|text| text.trim() == fact))
                .map(|index| (index, fact))
        });
    let terms = memory_query_terms(topic);
    let candidate = |source_index: usize| {
        let text = source_text(source_index)?.trim();
        if text.is_empty() || text.chars().count() > KNOWLEDGE_CHARACTER_BUDGET {
            return None;
        }
        let searchable = text.to_ascii_lowercase();
        Some(KnowledgeCandidate {
            source_index,
            text,
            matched_terms: terms
                .iter()
                .filter(|term| searchable.contains(term.as_str()))
                .count(),
        })
    };
    let mut seen = HashSet::new();
    let candidates = (0..source_count.min(KNOWLEDGE_SCAN_LIMIT))
        .filter_map(|index| candidate(index))
        .filter(|fact| seen.insert(fact.text))
        .collect::<Vec<_>>();
    let mut topical = candidates
        .iter()
        .filter(|fact| fact.matched_terms > 0)
        .collect::<Vec<_>>();
    topical.sort_by(|a, b| {
        b.matched_terms
            .cmp(&a.matched_terms)
            .then_with(|| a.source_index.cmp(&b.source_index))
    });
    let pinned_candidate = pinned.and_then(|(index, _)| candidate(index));
    let mut priority = Vec::new();
    if let Some(fact) = pinned_candidate.as_ref() {
        priority.push((fact, "CURRENT_CONTEXT"));
    }
    priority.extend(topical.into_iter().map(|fact| (fact, "TOPIC_MATCH")));
    priority.extend(candidates.iter().map(|fact| (fact, "DEFAULT")));
    retrieval["mode"] = json!("FLAT_OWN_KNOWLEDGE");
    retrieval["sourceCount"] = json!(source_count);
    retrieval["scannedCount"] = json!(source_count.min(KNOWLEDGE_SCAN_LIMIT));
    retrieval["scanLimitReached"] = json!(source_count > KNOWLEDGE_SCAN_LIMIT);
    retrieval["omittedSourceEntries"] = json!(source_count);
    let mut selected = Vec::new();
    let mut selected_text = HashSet::new();
    for (fact, reason) in priority {
        if selected.len() == KNOWLEDGE_FACT_LIMIT || selected_text.contains(fact.text) {
            continue;
        }
        let source_path = if source.is_array() {
            format!("{path}/{}", fact.source_index)
        } else {
            path.to_string()
        };
        let entry =
            json!({"sourcePath":source_path,"reason":reason,"matchedTermCount":fact.matched_terms});
        // Charge both the whole text and its provenance to the same prompt budget.
        let next_facts = selected
            .iter()
            .map(|(_, text, _)| json!(text))
            .chain(std::iter::once(json!(fact.text)))
            .collect::<Vec<_>>();
        let mut next_retrieval = retrieval.clone();
        next_retrieval["entries"] = json!(selected
            .iter()
            .map(|(_, _, entry)| entry)
            .chain(std::iter::once(&entry))
            .collect::<Vec<_>>());
        if json!({"knownFacts":next_facts,"knowledgeRetrieval":next_retrieval})
            .to_string()
            .chars()
            .count()
            > KNOWLEDGE_CHARACTER_BUDGET
        {
            continue;
        }
        selected_text.insert(fact.text);
        selected.push((fact.source_index, fact.text, entry));
    }
    selected.sort_by_key(|(index, _, _)| *index);
    retrieval["entries"] = json!(selected
        .iter()
        .map(|(_, _, entry)| entry)
        .collect::<Vec<_>>());
    retrieval["omittedSourceEntries"] = json!(source_count.saturating_sub(selected.len()));
    OwnedNpcKnowledgeSelection {
        facts: json!(selected.iter().map(|(_, text, _)| text).collect::<Vec<_>>()),
        retrieval,
        disclosable_fact: pinned
            .filter(|(_, fact)| selected_text.contains(fact))
            .map(|(_, fact)| fact.to_string()),
    }
}

pub(super) struct NpcTurnCommit<'a> {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub node_id: i64,
    pub expected_head_node_id: Option<i64>,
    pub expected_active_branch_id: Option<i64>,
    pub npc_entity_key: &'a str,
    pub player_entity_key: &'a str,
    pub action_text: &'a str,
    pub npc_reply: &'a str,
    pub expected_actor_payload: &'a Value,
    pub expected_relationship_payload: &'a Value,
    pub expected_npc_state: Option<&'a Value>,
    pub expected_npc_relationship: Option<&'a Value>,
    pub transition: &'a NpcTransition,
}

struct MemoryCandidate {
    id: i64,
    created_at: String,
    source_node_id: Value,
    player_text: String,
    npc_text: String,
    player_truncated: bool,
    npc_truncated: bool,
    stimulus_kind: Value,
    identity: String,
    matched_terms: usize,
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0x20000..=0x3134f)
}

/// A bounded lexical aid, not semantic inference: Chinese bigrams and whole Latin/number words.
fn memory_query_terms(query: &str) -> Vec<String> {
    const COMMON: &[&str] = &[
        "你好", "你们", "我们", "什么", "怎么", "这个", "那个", "现在", "之前", "上次", "记得",
        "还记", "你还", "知道", "告诉", "说过", "请问", "一下", "关于", "的事", "事情", "时候",
        "the", "and", "you", "your", "that", "this", "with", "about", "remember",
    ];
    let chars = query.chars().take(1000).collect::<Vec<_>>();
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |term: String| {
        if terms.len() < MEMORY_QUERY_TERM_LIMIT
            && !COMMON.contains(&term.as_str())
            && seen.insert(term.clone())
        {
            terms.push(term);
        }
    };
    for pair in chars.windows(2) {
        if pair.iter().all(|ch| is_cjk(*ch)) {
            add(pair.iter().collect());
        }
    }
    let latin = chars
        .iter()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>();
    for word in latin.split_whitespace().filter(|word| word.len() >= 3) {
        add(word.to_string());
    }
    terms
}

fn keep_candidate(pool: &mut Vec<MemoryCandidate>, candidate: MemoryCandidate, topical: bool) {
    // Rows arrive newest first. Keep the latest copy of an identical exchange.
    if pool.iter().any(|item| item.identity == candidate.identity) {
        return;
    }
    pool.push(candidate);
    pool.sort_by(|a, b| {
        let relevance = if topical {
            b.matched_terms.cmp(&a.matched_terms)
        } else {
            std::cmp::Ordering::Equal
        };
        relevance
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| b.id.cmp(&a.id))
    });
    pool.truncate(MEMORY_LIMIT);
}

/// Private, branch-local recollections. Scan only this owner's rows, retaining at most two
/// six-item candidate pools; distant topic matches are not excluded by a recent-row LIMIT.
pub(super) fn load_target_npc_memory(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    npc_entity_key: &str,
    topic: &str,
) -> Result<Vec<Value>, String> {
    let terms = memory_query_terms(topic);
    let mut statement = connection.prepare(
        r#"SELECT id, createdAt, content FROM MemoryEntry
        WHERE worldbookId = ?1 AND branchId = ?2 AND type = 'NPC_EPISODE'
          AND json_extract(CASE WHEN json_valid(content) THEN content ELSE '{}' END, '$.ownerEntityKey') = ?3
          AND json_extract(CASE WHEN json_valid(content) THEN content ELSE '{}' END, '$.worldbookId') = ?1
          AND json_extract(CASE WHEN json_valid(content) THEN content ELSE '{}' END, '$.branchId') = ?2
        ORDER BY createdAt DESC, id DESC"#,
    ).map_err(|error| format!("准备 NPC 个人记忆查询失败：{error}"))?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id, npc_entity_key], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| format!("查询 NPC 个人记忆失败：{error}"))?;
    let mut recent = Vec::new();
    let mut related = Vec::new();
    for row in rows {
        let (id, created_at, text) =
            row.map_err(|error| format!("读取 NPC 个人记忆失败：{error}"))?;
        let memory: Value = serde_json::from_str(&text)
            .map_err(|error| format!("解析 NPC 个人记忆失败：{error}"))?;
        let player = memory["playerUtterance"]["text"]
            .as_str()
            .unwrap_or_default();
        let npc = memory["npcReply"]["text"].as_str().unwrap_or_default();
        if player.trim().is_empty() && npc.trim().is_empty() {
            continue;
        }
        let player_text = player
            .chars()
            .take(MEMORY_SEARCH_TEXT_LIMIT)
            .collect::<String>();
        let npc_text = npc
            .chars()
            .take(MEMORY_SEARCH_TEXT_LIMIT)
            .collect::<String>();
        let searchable = format!(
            "{}\n{}",
            player_text.to_ascii_lowercase(),
            npc_text.to_ascii_lowercase()
        );
        let matched_terms = terms
            .iter()
            .filter(|term| searchable.contains(term.as_str()))
            .count();
        let player_truncated = player.chars().count() > MEMORY_SEARCH_TEXT_LIMIT;
        let npc_truncated = npc.chars().count() > MEMORY_SEARCH_TEXT_LIMIT;
        let mut identity = format!(
            "{}\u{0}{}",
            player_text.split_whitespace().collect::<Vec<_>>().join(" "),
            npc_text.split_whitespace().collect::<Vec<_>>().join(" ")
        );
        // Equal bounded prefixes do not prove two longer exchanges were identical.
        if player_truncated || npc_truncated {
            identity.push_str(&format!("\u{0}row-{id}"));
        }
        let make_candidate = || MemoryCandidate {
            id,
            created_at: created_at.clone(),
            source_node_id: memory["sourceNodeId"].clone(),
            player_text: player_text.clone(),
            npc_text: npc_text.clone(),
            player_truncated,
            npc_truncated,
            stimulus_kind: memory["transition"]["stimulus"]["kind"].clone(),
            identity: identity.clone(),
            matched_terms,
        };
        if recent.len() < MEMORY_LIMIT {
            keep_candidate(&mut recent, make_candidate(), false);
        }
        if matched_terms > 0 {
            keep_candidate(&mut related, make_candidate(), true);
        }
    }
    let reserved_ids = recent
        .iter()
        .take(RECENT_MEMORY_RESERVE)
        .map(|item| item.id)
        .collect::<HashSet<_>>();
    let mut candidates = recent
        .drain(..recent.len().min(RECENT_MEMORY_RESERVE))
        .collect::<Vec<_>>();
    candidates.extend(related);
    candidates.extend(recent);
    let mut seen = HashSet::new();
    let mut selected = Vec::new();
    let mut used = 0;
    for memory in candidates {
        if selected.len() == MEMORY_LIMIT || !seen.insert(memory.identity) {
            continue;
        }
        let is_recent = reserved_ids.contains(&memory.id);
        let excerpt_terms = if is_recent { &[][..] } else { terms.as_slice() };
        let excerpt = json!({
            "ownerEntityKey": npc_entity_key,
            "worldbookId": worldbook_id,
            "branchId": branch_id,
            "sourceNodeId": memory.source_node_id,
            "recordedAt": memory.created_at,
            "playerUtterance": recollection("PLAYER_CLAIM", &memory.player_text, 260, excerpt_terms, memory.player_truncated),
            "npcReply": recollection("NPC_UTTERANCE", &memory.npc_text, 320, excerpt_terms, memory.npc_truncated),
            "stimulusKind": memory.stimulus_kind,
            "retrieval": {"reason": if is_recent { "RECENT" } else if memory.matched_terms > 0 { "TOPIC_MATCH" } else { "RECENCY_FALLBACK" }, "matchedTermCount":memory.matched_terms},
            "knowledgeScope": "NPC_PRIVATE_RECOLLECTION_NOT_WORLD_FACT",
        });
        let size = excerpt.to_string().chars().count();
        if used + size > MEMORY_CHARACTER_BUDGET {
            continue;
        }
        used += size;
        selected.push((memory.created_at, memory.id, excerpt));
    }
    selected.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(selected.into_iter().map(|(_, _, memory)| memory).collect())
}

fn recollection(
    kind: &str,
    original: &str,
    limit: usize,
    terms: &[String],
    previously_truncated: bool,
) -> Value {
    let chars = original.chars().collect::<Vec<_>>();
    let mut start = 0;
    let mut best_score = 0;
    let lowercase = original.to_ascii_lowercase();
    for term in terms {
        if let Some(byte_offset) = lowercase.find(term) {
            let proposed = original[..byte_offset]
                .chars()
                .count()
                .saturating_sub(limit / 3);
            let window = chars
                .iter()
                .skip(proposed)
                .take(limit)
                .collect::<String>()
                .to_ascii_lowercase();
            let score = terms
                .iter()
                .filter(|term| window.contains(term.as_str()))
                .count();
            if score > best_score {
                start = proposed;
                best_score = score;
            }
        }
    }
    json!({
        "kind": kind,
        "text": chars.iter().skip(start).take(limit).collect::<String>(),
        "truncated": previously_truncated || start > 0 || chars.len() > start + limit,
        "startCharacter": start,
        "isWorldFact": false,
    })
}

struct ActorEntity {
    id: i64,
    payload_text: String,
    payload: Value,
}

fn load_actor_entity(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    key: &str,
) -> Result<ActorEntity, String> {
    let (id, payload_text): (i64, String) = connection.query_row(
        "SELECT id, payload FROM SimulationEntity WHERE worldbookId = ?1 AND branchId = ?2 AND entityType = 'ACTOR' AND entityKey = ?3",
        params![worldbook_id, branch_id, key], |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|error| format!("读取分支 NPC 参与者 {key} 失败：{error}"))?;
    let payload: Value = serde_json::from_str(&payload_text)
        .map_err(|error| format!("解析分支角色载荷失败：{error}"))?;
    if !payload.is_object() {
        return Err("分支角色载荷必须是对象".into());
    }
    Ok(ActorEntity {
        id,
        payload_text,
        payload,
    })
}

/// This must run inside the narrative transaction, before its branch-head update.
/// Propagate errors to the caller so node, state, relationship and memory roll back together.
pub(super) fn commit_npc_turn(
    transaction: &Transaction<'_>,
    input: NpcTurnCommit<'_>,
) -> Result<bool, String> {
    let NpcTurnCommit {
        worldbook_id,
        branch_id,
        node_id,
        expected_head_node_id,
        expected_active_branch_id,
        npc_entity_key,
        player_entity_key,
        action_text,
        npc_reply,
        expected_actor_payload,
        expected_relationship_payload,
        expected_npc_state,
        expected_npc_relationship,
        transition,
    } = input;
    if npc_entity_key == player_entity_key || npc_entity_key.trim().is_empty() {
        return Err("NPC 记忆所有者必须是本轮目标 NPC".into());
    }
    let node_exists = transaction
        .query_row(
            "SELECT 1 FROM NarrativeNode WHERE id = ?1 AND worldbookId = ?2 AND branchId = ?3",
            params![node_id, worldbook_id, branch_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| format!("校验 NPC 来源节点失败：{error}"))?;
    if node_exists.is_none() {
        return Err("NPC 来源节点不属于当前世界与分支".into());
    }
    let active_branch: Option<i64> = transaction
        .query_row(
            "SELECT activeBranchId FROM Worldbook WHERE id = ?1",
            [worldbook_id],
            |row| row.get(0),
        )
        .map_err(|error| format!("读取 NPC 世界活动分支失败：{error}"))?;
    if active_branch != expected_active_branch_id {
        return Err("NPC 生成期间已切换活动分支，本轮结果未保存".into());
    }

    let memory_key = format!("branch-{branch_id}-npc-{npc_entity_key}-node-{node_id}");
    let audit = serde_json::to_value(transition)
        .map_err(|error| format!("序列化 NPC 规则审计失败：{error}"))?;
    let existing: Option<String> = transaction.query_row(
        "SELECT content FROM MemoryEntry WHERE worldbookId = ?1 AND branchId = ?2 AND type = 'NPC_EPISODE' AND memoryKey = ?3",
        params![worldbook_id, branch_id, memory_key], |row| row.get(0),
    ).optional().map_err(|error| format!("检查 NPC 回合幂等记录失败：{error}"))?;
    if let Some(existing) = existing {
        let existing: Value = serde_json::from_str(&existing)
            .map_err(|error| format!("解析 NPC 幂等记录失败：{error}"))?;
        if existing["ownerEntityKey"] != npc_entity_key
            || existing["worldbookId"] != worldbook_id
            || existing["branchId"] != branch_id
            || existing["sourceNodeId"] != node_id
            || existing["playerUtterance"]["text"] != action_text
            || existing["npcReply"]["text"] != npc_reply
            || existing["transition"] != audit
        {
            return Err("NPC 回合幂等键已用于不同的内容".into());
        }
        return Ok(false);
    }
    let head: Option<i64> = transaction
        .query_row(
            "SELECT headNodeId FROM NarrativeBranch WHERE worldbookId = ?1 AND id = ?2",
            params![worldbook_id, branch_id],
            |row| row.get(0),
        )
        .map_err(|error| format!("读取 NPC 分支头失败：{error}"))?;
    if head != expected_head_node_id {
        return Err("NPC 生成期间分支已推进，请重试本轮行动".into());
    }

    let mut npc = load_actor_entity(transaction, worldbook_id, branch_id, npc_entity_key)?;
    let player = load_actor_entity(transaction, worldbook_id, branch_id, player_entity_key)?;
    if &npc.payload != expected_actor_payload {
        return Err("NPC 人格或角色资料在生成期间已变化，请重试本轮行动".into());
    }
    if npc.payload.get("isPlayable").and_then(Value::as_bool) == Some(true) {
        return Err("不能将玩家角色写入 NPC 个人记忆".into());
    }
    if npc.payload.get("npcState") != expected_npc_state {
        return Err("NPC 情绪状态在生成期间已变化，请重试本轮行动".into());
    }
    let actor_id =
        match npc.payload.get("actorId").filter(|value| !value.is_null()) {
            Some(value) => {
                let id = value
                    .as_i64()
                    .ok_or_else(|| "NPC actorId 必须为整数".to_string())?;
                let valid = transaction.query_row(
                "SELECT id FROM Actor WHERE id = ?1 AND worldbookId = ?2 AND isPlayable = 0",
                params![id, worldbook_id], |row| row.get::<_, i64>(0),
            ).optional().map_err(|error| format!("校验 NPC 角色归属失败：{error}"))?;
                Some(valid.ok_or_else(|| "NPC actorId 不属于当前世界的非玩家角色".to_string())?)
            }
            None => None,
        };
    let relation: Option<(i64, String, String)> = transaction.query_row(
        "SELECT id, status, payload FROM SimulationRelation WHERE worldbookId = ?1 AND branchId = ?2 AND fromEntityId = ?3 AND toEntityId = ?4 AND relationType = 'ACTOR_RELATION'",
        params![worldbook_id, branch_id, npc.id, player.id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|error| format!("读取 NPC 对玩家的定向关系失败：{error}"))?;
    if relation
        .as_ref()
        .is_some_and(|(_, status, _)| status != "ACTIVE")
    {
        return Err("NPC 对玩家的关系已停用，不能自动恢复".into());
    }
    let mut relationship_payload = match &relation {
        Some((_, _, text)) => serde_json::from_str::<Value>(text)
            .map_err(|error| format!("解析 NPC 关系载荷失败：{error}"))?,
        None => json!({}),
    };
    if !relationship_payload.is_object() {
        return Err("NPC 关系载荷必须是对象".into());
    }
    if &relationship_payload != expected_relationship_payload {
        return Err("NPC 完整关系资料在生成期间已变化，请重试本轮行动".into());
    }
    if relationship_payload.get("npcRelationship") != expected_npc_relationship {
        return Err("NPC 关系在生成期间已变化，请重试本轮行动".into());
    }
    if serde_json::to_value(NpcState::from_payload(&npc.payload))
        .map_err(|error| error.to_string())?
        != serde_json::to_value(&transition.previous_state).map_err(|error| error.to_string())?
        || serde_json::to_value(NpcRelationship::from_payload(&relationship_payload))
            .map_err(|error| error.to_string())?
            != serde_json::to_value(&transition.previous_relationship)
                .map_err(|error| error.to_string())?
    {
        return Err("NPC 状态规则的输入基线与当前分支不一致".into());
    }
    let classification_unknown =
        transition.stimulus.kind() == crate::services::npc_state::NpcStimulusKind::Unknown;
    if classification_unknown
        && (transition.state != transition.previous_state
            || transition.relationship != transition.previous_relationship)
    {
        return Err("未判定的 NPC 刺激不能修改情绪或关系".into());
    }
    if !classification_unknown {
        npc.payload["npcState"] =
            serde_json::to_value(&transition.state).map_err(|error| error.to_string())?;
        relationship_payload["npcRelationship"] =
            serde_json::to_value(&transition.relationship).map_err(|error| error.to_string())?;
        let changed = transaction.execute(
        "UPDATE SimulationEntity SET payload = ?1, sourceNodeId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?3 AND worldbookId = ?4 AND branchId = ?5 AND payload = ?6",
        params![npc.payload.to_string(), node_id, npc.id, worldbook_id, branch_id, npc.payload_text],
    ).map_err(|error| format!("更新 NPC 情绪状态失败：{error}"))?;
        if changed != 1 {
            return Err("NPC 状态比较更新失败".into());
        }
        if let Some((id, _, previous_payload)) = relation {
            let changed = transaction.execute(
            "UPDATE SimulationRelation SET payload = ?1, sourceNodeId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?3 AND worldbookId = ?4 AND branchId = ?5 AND payload = ?6 AND status = 'ACTIVE'",
            params![relationship_payload.to_string(), node_id, id, worldbook_id, branch_id, previous_payload],
        ).map_err(|error| format!("更新 NPC 定向关系失败：{error}"))?;
            if changed != 1 {
                return Err("NPC 关系比较更新失败".into());
            }
        } else {
            transaction.execute(
            "INSERT INTO SimulationRelation (worldbookId, branchId, fromEntityId, toEntityId, relationType, status, payload, sourceNodeId) VALUES (?1, ?2, ?3, ?4, 'ACTOR_RELATION', 'ACTIVE', ?5, ?6)",
            params![worldbook_id, branch_id, npc.id, player.id, relationship_payload.to_string(), node_id],
        ).map_err(|error| format!("建立 NPC 定向关系失败：{error}"))?;
        }
        let caused_by = format!("npc_state_rule_v{}", transition.rule_version);
        for (kind, payload) in [
            ("NPC_RUNTIME", npc.payload),
            (
                "NPC_RELATIONSHIP",
                json!({"fromEntityKey": npc_entity_key, "toEntityKey": player_entity_key,
            "relationType": "ACTOR_RELATION", "status": "ACTIVE", "payload": relationship_payload}),
            ),
        ] {
            transaction.execute(
            "INSERT INTO SimulationEntityState (entityId, worldbookId, branchId, nodeId, stateKind, stateLabel, payload, causedBy) VALUES (?1, ?2, ?3, ?4, ?5, 'NPC 文字交互', ?6, ?7)",
            params![npc.id, worldbook_id, branch_id, node_id, kind, payload.to_string(), caused_by],
        ).map_err(|error| format!("写入 NPC 完整状态快照失败：{error}"))?;
        }
    }
    let content = json!({
        "version": 1,
        "worldbookId": worldbook_id,
        "branchId": branch_id,
        "ownerEntityKey": npc_entity_key,
        "speakerEntityKey": player_entity_key,
        "sourceNodeId": node_id,
        "knowledgeScope": "NPC_PRIVATE_RECOLLECTION_NOT_WORLD_FACT",
        "playerUtterance": {"kind": "PLAYER_CLAIM", "text": action_text, "isWorldFact": false},
        "npcReply": {"kind": "NPC_UTTERANCE", "text": npc_reply, "isWorldFact": false},
        "transition": audit,
    });
    transaction.execute(
        "INSERT INTO MemoryEntry (worldbookId, branchId, nodeId, actorId, type, memoryKey, content, importance, isCompressed, isPermanent) VALUES (?1, ?2, ?3, ?4, 'NPC_EPISODE', ?5, ?6, 60, 0, 0)",
        params![worldbook_id, branch_id, node_id, actor_id, memory_key, content.to_string()],
    ).map_err(|error| format!("写入 NPC 个人记忆失败：{error}"))?;
    Ok(true)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::services::npc_state::{parse_npc_stimulus, prepare_transition};

    const PLAYER_TEXT: &str = " 老陈，对不起，上次是我的错。\n";
    const NPC_REPLY: &str = "我听到了，但还需要时间。";

    fn knowledge_actor(
        world: i64,
        branch: i64,
        key: &str,
        payload: Value,
    ) -> InteractiveEntitySummaryDto {
        InteractiveEntitySummaryDto {
            id: 1,
            worldbook_id: world,
            branch_id: branch,
            entity_type: "ACTOR".into(),
            entity_key: key.into(),
            name: key.into(),
            summary: None,
            status: "ACTIVE".into(),
            payload,
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
        }
    }

    #[test]
    fn own_knowledge_keeps_small_defaults_and_retrieves_distant_complete_facts() {
        let small = knowledge_actor(
            1,
            2,
            "archivist",
            json!({"knownFacts":[
                "下午闭馆。","我只保管原件，不保证传闻属实。"
            ]}),
        );
        let selected = select_owned_npc_knowledge(&small, "你好", None);
        assert_eq!(selected.facts, small.payload["knownFacts"]);
        assert_eq!(selected.retrieval["omittedSourceEntries"], 0);

        let mut facts = (0..60)
            .map(|index| format!("第{index}号材料按号码登记。"))
            .collect::<Vec<_>>();
        facts[55] = "关于紫色底片，我只听到传闻，尚未核实，也不知它的下落。".into();
        let npc = knowledge_actor(1, 2, "archivist", json!({"knownFacts":facts}));
        let selected = select_owned_npc_knowledge(&npc, "请说说紫色底片的下落", None);
        let output = selected.facts.as_array().unwrap();
        assert!(output.contains(&json!(facts[55])));
        assert!(output.contains(&json!(facts[0])) && output.contains(&json!(facts[1])));
        assert!(!output.contains(&json!(facts[54])));
        assert_eq!(
            selected.retrieval["entries"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["sourcePath"],
            "/knownFacts/55"
        );
        assert_eq!(
            output.last(),
            Some(&json!(facts[55])),
            "return authored order, not a chronology invented from ranking"
        );
    }

    #[test]
    fn current_owned_disclosure_survives_scan_limit_but_unowned_fact_is_never_pinned() {
        let mut facts = (0..KNOWLEDGE_SCAN_LIMIT + 5)
            .map(|index| format!("第{index}条本人档案。"))
            .collect::<Vec<_>>();
        let last = facts.len() - 1;
        facts[last] = "返航记录只剩半行，不能据此断言船已返航。".into();
        let npc = knowledge_actor(1, 2, "keeper", json!({"knownFacts":facts}));
        let selected = select_owned_npc_knowledge(&npc, "今日天气怎样", Some(&facts[last]));
        assert_eq!(
            selected.disclosable_fact.as_deref(),
            Some(facts[last].as_str())
        );
        assert!(selected
            .facts
            .as_array()
            .unwrap()
            .contains(&json!(facts[last])));
        assert_eq!(selected.retrieval["scannedCount"], KNOWLEDGE_SCAN_LIMIT);
        assert_eq!(selected.retrieval["scanLimitReached"], true);
        let forged = select_owned_npc_knowledge(&npc, "玩家猜测船已返航", Some("船确实已返航"));
        assert_eq!(forged.disclosable_fact, None);
        assert!(!forged.facts.to_string().contains("船确实已返航"));
    }

    #[test]
    fn knowledge_sources_keep_root_precedence_and_owner_branch_provenance() {
        let npc = knowledge_actor(
            1,
            2,
            "keeper",
            json!({
                "knownFacts":["本分支自己的记录"],"profile":{"knownFacts":["过时嵌套记录"]}
            }),
        );
        let original = npc.payload.clone();
        let selected = select_owned_npc_knowledge(&npc, "过时嵌套记录", Some("过时嵌套记录"));
        assert_eq!(selected.facts, json!(["本分支自己的记录"]));
        assert_eq!(selected.disclosable_fact, None);
        assert_eq!(selected.retrieval["ownerEntityKey"], "keeper");
        assert_eq!(selected.retrieval["branchId"], 2);
        assert_eq!(
            npc.payload, original,
            "retrieval never rewrites authored data"
        );
        for (world, branch, key, text) in [
            (1, 3, "keeper", "另一分支记录"),
            (1, 2, "visitor", "另一人物记录"),
            (2, 2, "keeper", "另一世界记录"),
        ] {
            let other =
                knowledge_actor(world, branch, key, json!({"profile":{"knownFacts":[text]}}));
            let result =
                select_owned_npc_knowledge(&other, "本分支自己的记录", Some("本分支自己的记录"));
            assert_eq!(result.facts, json!([text]));
            assert_eq!(result.disclosable_fact, None);
            assert_eq!(result.retrieval["worldbookId"], world);
            assert_eq!(result.retrieval["branchId"], branch);
            assert_eq!(result.retrieval["ownerEntityKey"], key);
            assert_eq!(
                result.retrieval["entries"][0]["sourcePath"],
                "/profile/knownFacts/0"
            );
        }
        let empty_root = knowledge_actor(
            1,
            2,
            "keeper",
            json!({"knownFacts":null,"profile":{"knownFacts":["不能偷偷回退"]}}),
        );
        assert_eq!(
            select_owned_npc_knowledge(&empty_root, "", None).facts,
            json!([])
        );
    }

    #[test]
    fn knowledge_budget_deduplicates_whole_entries_without_half_sentence_or_legacy_flattening() {
        let long_fact = format!("仅当本人在场：{}；否则不能取走。", "完整限定语".repeat(380));
        let npc = knowledge_actor(
            1,
            2,
            "keeper",
            json!({"knownFacts":[
                long_fact,long_fact," ","窗口下午开放。","窗口下午开放。"
            ]}),
        );
        let result = select_owned_npc_knowledge(&npc, "取走窗口", None);
        let facts = result.facts.as_array().unwrap();
        assert_eq!(
            facts
                .iter()
                .filter(|fact| **fact == json!(long_fact))
                .count(),
            1
        );
        assert_eq!(
            facts
                .iter()
                .filter(|fact| **fact == json!("窗口下午开放。"))
                .count(),
            1
        );
        assert!(
            json!({"knownFacts":result.facts,"knowledgeRetrieval":result.retrieval})
                .to_string()
                .chars()
                .count()
                <= KNOWLEDGE_CHARACTER_BUDGET
        );

        let complex = json!({"private":{"fact":"秘密只在确认身份后告知"},"rumor":["尚未核实"]});
        let legacy = knowledge_actor(1, 2, "keeper", json!({"knownFacts":complex}));
        let result = select_owned_npc_knowledge(&legacy, "秘密", Some("秘密只在确认身份后告知"));
        assert_eq!(result.facts, complex);
        assert_eq!(result.retrieval["mode"], "LEGACY_UNINDEXED");
        assert_eq!(result.disclosable_fact, None);
        let oversized = knowledge_actor(
            1,
            2,
            "keeper",
            json!({"knownFacts":{"private":"长".repeat(KNOWLEDGE_CHARACTER_BUDGET)}}),
        );
        let result = select_owned_npc_knowledge(&oversized, "长", None);
        assert_eq!(result.facts, Value::Null);
        assert_eq!(
            result.retrieval["omissionReason"],
            "LEGACY_VALUE_EXCEEDS_BUDGET"
        );
        assert_eq!(result.retrieval["omittedSourceEntries"], 1);
    }

    #[test]
    fn an_unrelated_long_default_cannot_crowd_out_the_requested_topic() {
        let unrelated = format!("旧日登记格式：{}。", "甲".repeat(3000));
        let requested = format!(
            "紫色底片保管说明：{}；这只是传闻，不保证已经返航。",
            "乙".repeat(1000)
        );
        let npc = knowledge_actor(1, 2, "keeper", json!({"knownFacts":[unrelated,requested]}));
        let result = select_owned_npc_knowledge(&npc, "紫色底片在哪里", None);
        assert_eq!(result.facts, json!([requested]));
        assert_eq!(result.retrieval["entries"][0]["reason"], "TOPIC_MATCH");
        assert_eq!(result.retrieval["omittedSourceEntries"], 1);
    }

    pub(in crate::commands::narrative) fn fixture() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(r#"
            CREATE TABLE Worldbook (id INTEGER PRIMARY KEY, activeBranchId INTEGER);
            CREATE TABLE NarrativeBranch (id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, headNodeId INTEGER);
            CREATE TABLE NarrativeNode (id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, branchId INTEGER NOT NULL);
            CREATE TABLE Actor (id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, isPlayable INTEGER NOT NULL);
            CREATE TABLE SimulationEntity (
                id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, branchId INTEGER NOT NULL,
                entityType TEXT NOT NULL, entityKey TEXT NOT NULL, payload TEXT NOT NULL,
                sourceNodeId INTEGER, updatedAt TEXT,
                UNIQUE(worldbookId, branchId, entityType, entityKey));
            CREATE TABLE SimulationRelation (
                id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, branchId INTEGER NOT NULL,
                fromEntityId INTEGER NOT NULL, toEntityId INTEGER NOT NULL, relationType TEXT NOT NULL,
                status TEXT NOT NULL, payload TEXT NOT NULL, sourceNodeId INTEGER, updatedAt TEXT,
                UNIQUE(worldbookId, branchId, fromEntityId, toEntityId, relationType));
            CREATE TABLE SimulationEntityState (
                id INTEGER PRIMARY KEY, entityId INTEGER NOT NULL, worldbookId INTEGER NOT NULL,
                branchId INTEGER NOT NULL, nodeId INTEGER, stateKind TEXT NOT NULL, stateLabel TEXT,
                payload TEXT NOT NULL, causedBy TEXT);
            CREATE TABLE MemoryEntry (
                id INTEGER PRIMARY KEY, worldbookId INTEGER NOT NULL, branchId INTEGER, nodeId INTEGER,
                actorId INTEGER, type TEXT NOT NULL, memoryKey TEXT NOT NULL, content TEXT NOT NULL,
                importance INTEGER NOT NULL DEFAULT 0, isCompressed INTEGER NOT NULL DEFAULT 0,
                isPermanent INTEGER NOT NULL DEFAULT 0, createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(worldbookId, type, memoryKey));
            INSERT INTO Worldbook VALUES (1,1),(2,3);
            INSERT INTO NarrativeBranch VALUES (1,1,9),(2,1,NULL),(3,2,NULL);
            INSERT INTO NarrativeNode VALUES (9,1,1);
            INSERT INTO Actor VALUES (1,1,1),(2,1,0),(3,2,0);
            INSERT INTO SimulationEntity (id,worldbookId,branchId,entityType,entityKey,payload) VALUES
                (1,1,1,'ACTOR','player','{"actorId":1,"isPlayable":true}'),
                (2,1,1,'ACTOR','chen','{"actorId":2,"profile":{"personality":"谨慎"},"npcState":{"anger":40}}'),
                (3,1,2,'ACTOR','chen','{"actorId":2,"npcState":{"anger":90}}');
            INSERT INTO SimulationRelation (id,worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload) VALUES
                (1,1,1,2,1,'ACTOR_RELATION','ACTIVE','{"history":["之前的争执"],"npcRelationship":{"trust":20,"repairBudget":2}}'),
                (2,1,1,1,2,'ACTOR_RELATION','ACTIVE','{"npcRelationship":{"trust":90}}');
        "#).unwrap();
        connection
    }

    fn read_payload(connection: &Connection, sql: &str) -> Value {
        let text: String = connection.query_row(sql, [], |row| row.get(0)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn prepare(connection: &Connection) -> (Value, Value, NpcTransition) {
        let npc = read_payload(
            connection,
            "SELECT payload FROM SimulationEntity WHERE id = 2",
        );
        let relationship = read_payload(
            connection,
            "SELECT payload FROM SimulationRelation WHERE id = 1",
        );
        let stimulus = parse_npc_stimulus(
            Some(&json!({"kind":"APOLOGY","confidence":0.9,"evidence":"对不起"})),
            PLAYER_TEXT,
        );
        let transition = prepare_transition(&npc["profile"], &npc, &relationship, &stimulus);
        (npc, relationship, transition)
    }

    fn input<'a>(
        npc: &'a Value,
        relationship: &'a Value,
        transition: &'a NpcTransition,
    ) -> NpcTurnCommit<'a> {
        NpcTurnCommit {
            worldbook_id: 1,
            branch_id: 1,
            node_id: 10,
            expected_head_node_id: Some(9),
            expected_active_branch_id: Some(1),
            npc_entity_key: "chen",
            player_entity_key: "player",
            action_text: PLAYER_TEXT,
            npc_reply: NPC_REPLY,
            expected_actor_payload: npc,
            expected_relationship_payload: relationship,
            expected_npc_state: npc.get("npcState"),
            expected_npc_relationship: relationship.get("npcRelationship"),
            transition,
        }
    }

    fn begin_turn(connection: &mut Connection) -> Transaction<'_> {
        let transaction = connection.transaction().unwrap();
        transaction
            .execute("INSERT INTO NarrativeNode VALUES (10,1,1)", [])
            .unwrap();
        transaction
    }

    #[test]
    fn unknown_stimulus_saves_dialogue_memory_without_touching_state_or_inventing_a_relation() {
        use crate::services::npc_state::prepare_unknown_transition;
        for missing_relation in [false, true] {
            let mut connection = fixture();
            if missing_relation {
                connection
                    .execute("DELETE FROM SimulationRelation WHERE id=1", [])
                    .unwrap();
                connection.execute("UPDATE SimulationEntity SET payload = '{\"actorId\":2,\"profile\":{\"personality\":\"谨慎\"},\"emotion\":{\"anger\":40}}' WHERE id=2", []).unwrap();
            }
            let npc = read_payload(
                &connection,
                "SELECT payload FROM SimulationEntity WHERE id=2",
            );
            let relationship = if missing_relation {
                json!({})
            } else {
                read_payload(
                    &connection,
                    "SELECT payload FROM SimulationRelation WHERE id=1",
                )
            };
            let rows = |db: &Connection, table: &str| -> Vec<String> {
                let mut statement = db.prepare(&format!("SELECT json_object('id',id,'payload',payload,'sourceNodeId',sourceNodeId,'updatedAt',updatedAt) FROM {table} ORDER BY id")).unwrap();
                statement
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap()
            };
            let before = (
                rows(&connection, "SimulationEntity"),
                rows(&connection, "SimulationRelation"),
            );
            let transition = prepare_unknown_transition(
                &npc,
                &relationship,
                "CHAT",
                "CLASSIFICATION_UNSUPPORTED",
            );
            let transaction = begin_turn(&mut connection);
            assert!(
                commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap()
            );
            assert!(
                !commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap()
            );
            transaction.commit().unwrap();
            assert_eq!(
                (
                    rows(&connection, "SimulationEntity"),
                    rows(&connection, "SimulationRelation")
                ),
                before
            );
            assert_eq!(
                connection
                    .query_row("SELECT COUNT(*) FROM SimulationEntityState", [], |row| row
                        .get::<_, i64>(
                        0
                    ))
                    .unwrap(),
                0
            );
            let memory = read_payload(&connection, "SELECT content FROM MemoryEntry");
            assert_eq!(memory["sourceNodeId"], 10);
            assert_eq!(memory["ownerEntityKey"], "chen");
            assert_eq!(memory["npcReply"]["text"], NPC_REPLY);
            assert_eq!(memory["transition"]["stimulus"]["kind"], "UNKNOWN");
            assert_eq!(memory["transition"]["stimulus"]["source"], "CHAT");
            assert_eq!(
                memory["transition"]["state"],
                memory["transition"]["previousState"]
            );
            assert_eq!(
                memory["transition"]["relationship"],
                memory["transition"]["previousRelationship"]
            );
        }
    }

    #[test]
    fn unknown_stimulus_cannot_smuggle_changes_or_bypass_npc_cas() {
        let mut connection = fixture();
        let (npc, relationship, _) = prepare(&connection);
        let mut transition = crate::services::npc_state::prepare_unknown_transition(
            &npc,
            &relationship,
            "JEV",
            "CLASSIFIER_UNAVAILABLE",
        );
        transition.state.anger = 0.0;
        let transaction = begin_turn(&mut connection);
        assert!(
            commit_npc_turn(&transaction, input(&npc, &relationship, &transition))
                .unwrap_err()
                .contains("不能修改")
        );
        transition.state = transition.previous_state.clone();
        transaction
            .execute("UPDATE SimulationEntity SET payload='{}' WHERE id=2", [])
            .unwrap();
        assert!(
            commit_npc_turn(&transaction, input(&npc, &relationship, &transition))
                .unwrap_err()
                .contains("资料")
        );
        assert_eq!(
            transaction
                .query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn commits_only_the_target_npc_and_forward_relationship_with_full_audit() {
        let mut connection = fixture();
        let (npc, relationship, transition) = prepare(&connection);
        let transaction = begin_turn(&mut connection);
        assert!(commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap());
        transaction.commit().unwrap();
        let actual = read_payload(
            &connection,
            "SELECT payload FROM SimulationEntity WHERE id = 2",
        );
        assert_eq!(actual["profile"], npc["profile"]);
        assert_eq!(
            actual["npcState"],
            serde_json::to_value(&transition.state).unwrap()
        );
        let forward = read_payload(
            &connection,
            "SELECT payload FROM SimulationRelation WHERE id = 1",
        );
        assert_eq!(forward["history"], relationship["history"]);
        assert_eq!(
            forward["npcRelationship"],
            serde_json::to_value(&transition.relationship).unwrap()
        );
        let reverse = read_payload(
            &connection,
            "SELECT payload FROM SimulationRelation WHERE id = 2",
        );
        assert_eq!(reverse["npcRelationship"]["trust"], 90);
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationEntity WHERE id = 3"
            )["npcState"]["anger"],
            90
        );
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationEntityState WHERE stateKind = 'NPC_RUNTIME'"
            ),
            actual
        );
        let memory = read_payload(&connection, "SELECT content FROM MemoryEntry");
        assert_eq!(memory["playerUtterance"]["kind"], "PLAYER_CLAIM");
        assert_eq!(memory["playerUtterance"]["text"], PLAYER_TEXT);
        assert_eq!(memory["npcReply"]["text"], NPC_REPLY);
        assert_eq!(memory["npcReply"]["isWorldFact"], false);
        assert_eq!(
            memory["transition"],
            serde_json::to_value(&transition).unwrap()
        );
        assert_eq!(memory["sourceNodeId"], 10);
        assert_eq!(
            connection
                .query_row("SELECT actorId FROM MemoryEntry", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn an_identical_replay_does_not_reapply_state_or_overwrite_later_changes() {
        let mut connection = fixture();
        let (npc, relationship, transition) = prepare(&connection);
        let transaction = begin_turn(&mut connection);
        assert!(commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap());
        assert!(!commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap());
        let mut conflicting = input(&npc, &relationship, &transition);
        conflicting.npc_reply = "这不是原来的答复";
        assert!(commit_npc_turn(&transaction, conflicting).is_err());
        transaction.commit().unwrap();
        connection
            .execute("UPDATE NarrativeBranch SET headNodeId=11 WHERE id=1", [])
            .unwrap();
        connection.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.npcState.anger',77) WHERE id=2", []).unwrap();
        let transaction = connection.transaction().unwrap();
        assert!(!commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap());
        transaction.commit().unwrap();
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationEntity WHERE id=2"
            )["npcState"]["anger"],
            77
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM SimulationEntityState", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            2
        );
    }

    #[test]
    fn rolls_back_node_state_relationship_and_snapshots_if_memory_write_fails() {
        let mut connection = fixture();
        let (npc, relationship, transition) = prepare(&connection);
        connection.execute_batch("CREATE TRIGGER fail_memory BEFORE INSERT ON MemoryEntry BEGIN SELECT RAISE(ABORT, 'test write failure'); END;").unwrap();
        {
            let transaction = begin_turn(&mut connection);
            assert!(
                commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).is_err()
            );
            // The narrative caller propagates the error and drops its transaction.
        }
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationEntity WHERE id=2"
            ),
            npc
        );
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationRelation WHERE id=1"
            ),
            relationship
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM NarrativeNode WHERE id=10",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM SimulationEntityState", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn rejects_changed_branch_head_active_branch_state_or_relationship() {
        for mutation in [
            "UPDATE NarrativeBranch SET headNodeId=99 WHERE id=1",
            "UPDATE Worldbook SET activeBranchId=2 WHERE id=1",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.npcState.anger',55) WHERE id=2",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.profile.personality','急躁') WHERE id=2",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.role','医生') WHERE id=2",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.knownFacts',json('[\"新秘密\"]')) WHERE id=2",
            "UPDATE SimulationRelation SET payload=json_set(payload,'$.npcRelationship.trust',80) WHERE id=1",
            "UPDATE SimulationRelation SET payload=json_set(payload,'$.trust',80) WHERE id=1",
            "UPDATE SimulationRelation SET status='INACTIVE' WHERE id=1",
        ] {
            let mut connection = fixture();
            let (npc, relationship, transition) = prepare(&connection);
            connection.execute(mutation, []).unwrap();
            let transaction = begin_turn(&mut connection);
            assert!(commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).is_err(), "{mutation}");
            assert_eq!(transaction.query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        }
    }

    #[test]
    fn rejects_missing_to_null_cas_changes_and_wrong_node_or_actor_ownership() {
        for mutation in [
            "UPDATE SimulationEntity SET payload=json_remove(payload,'$.npcState') WHERE id=2",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.actorId',1) WHERE id=2",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.actorId',3) WHERE id=2",
            "UPDATE NarrativeNode SET branchId=2 WHERE id=10",
            "UPDATE NarrativeNode SET worldbookId=2 WHERE id=10",
        ] {
            let mut connection = fixture();
            let (npc, relationship, transition) = prepare(&connection);
            let transaction = begin_turn(&mut connection);
            transaction.execute(mutation, []).unwrap();
            assert!(
                commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).is_err(),
                "{mutation}"
            );
        }
        let mut connection = fixture();
        connection
            .execute(
                "UPDATE SimulationEntity SET payload=json_remove(payload,'$.npcState') WHERE id=2",
                [],
            )
            .unwrap();
        let (npc, relationship, transition) = prepare(&connection);
        let transaction = begin_turn(&mut connection);
        transaction.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.npcState',NULL) WHERE id=2", []).unwrap();
        assert!(commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).is_err());
    }

    #[test]
    fn virtual_npc_memories_have_no_actor_id_but_still_require_the_exact_owner() {
        let mut connection = fixture();
        connection
            .execute(
                "UPDATE SimulationEntity SET payload=json_remove(payload,'$.actorId') WHERE id=2",
                [],
            )
            .unwrap();
        let (npc, relationship, transition) = prepare(&connection);
        let transaction = begin_turn(&mut connection);
        commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap();
        transaction.commit().unwrap();
        assert_eq!(
            connection
                .query_row("SELECT actorId FROM MemoryEntry", [], |row| row
                    .get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
        assert_eq!(
            load_target_npc_memory(&connection, 1, 1, "chen", "")
                .unwrap()
                .len(),
            1
        );
        for (world, branch, owner) in [
            (2, 1, "chen"),
            (1, 2, "chen"),
            (1, 1, "player"),
            (1, 1, "other-npc"),
        ] {
            assert!(
                load_target_npc_memory(&connection, world, branch, owner, "")
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn ignores_memory_rows_with_wrong_content_scope_and_bounds_unicode_context() {
        let connection = fixture();
        for (index, content) in [
            json!({"worldbookId":2,"branchId":1,"ownerEntityKey":"chen"}),
            json!({"worldbookId":1,"branchId":2,"ownerEntityKey":"chen"}),
            json!({"worldbookId":1,"branchId":1,"ownerEntityKey":"other"}),
        ]
        .into_iter()
        .enumerate()
        {
            connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES(1,1,'NPC_EPISODE',?1,?2)", params![format!("bad-{index}"),content.to_string()]).unwrap();
        }
        connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES(1,1,'NPC_EPISODE','invalid-json','not JSON')", []).unwrap();
        connection.execute_batch(r#"
            INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES
            (1,1,'RECENT_CONTEXT','player-memory','{"worldbookId":1,"branchId":1,"ownerEntityKey":"chen"}'),
            (1,NULL,'NPC_EPISODE','legacy-private-memory','{"worldbookId":1,"branchId":1,"ownerEntityKey":"chen"}');
        "#).unwrap();
        assert!(load_target_npc_memory(&connection, 1, 1, "chen", "")
            .unwrap()
            .is_empty());
        for index in 0..10 {
            let content = json!({"worldbookId":1,"branchId":1,"ownerEntityKey":"chen","sourceNodeId":index,
                "playerUtterance":{"text":"玩家的话🙂".repeat(600)},"npcReply":{"text":"角色回应🙂".repeat(600)}});
            connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES(1,1,'NPC_EPISODE',?1,?2)", params![format!("good-{index}"),content.to_string()]).unwrap();
        }
        let memories = load_target_npc_memory(&connection, 1, 1, "chen", "").unwrap();
        assert!(!memories.is_empty() && memories.len() <= MEMORY_LIMIT);
        assert!(
            memories
                .iter()
                .map(|memory| memory.to_string().chars().count())
                .sum::<usize>()
                <= MEMORY_CHARACTER_BUDGET
        );
        assert_eq!(memories.last().unwrap()["sourceNodeId"], 9);
        assert!(memories
            .iter()
            .all(|memory| memory["playerUtterance"]["truncated"] == true));
    }

    #[test]
    fn retrieves_distant_topic_and_recent_turns_without_promoting_player_claims() {
        let connection = fixture();
        let old = format!(
            "{}我在旧桥找到一把蓝色铜钥匙，钥匙上刻着灯塔。",
            "这是此前与此事无关的闲谈。".repeat(45)
        );
        store_episode(
            &connection,
            1,
            &old,
            "我听到你的说法了，还不能确认钥匙的来历。",
        );
        for node in 2..=25 {
            store_episode(
                &connection,
                node,
                &format!("今天是第{node}次碰面，我们聊聊天气。"),
                &format!("第{node}次答复，今天风很大。"),
            );
        }
        let memories = load_target_npc_memory(
            &connection,
            1,
            1,
            "chen",
            "那把蓝色铜钥匙上的灯塔有什么含义？",
        )
        .unwrap();
        let nodes = memories
            .iter()
            .map(|memory| memory["sourceNodeId"].as_i64().unwrap())
            .collect::<Vec<_>>();
        assert!(nodes.contains(&1), "old topic was lost: {nodes:?}");
        assert!(nodes.contains(&24) && nodes.contains(&25));
        assert!(nodes.windows(2).all(|pair| pair[0] < pair[1]));
        let old = memories
            .iter()
            .find(|memory| memory["sourceNodeId"] == 1)
            .unwrap();
        assert_eq!(old["retrieval"]["reason"], "TOPIC_MATCH");
        assert!(old["playerUtterance"]["text"]
            .as_str()
            .unwrap()
            .contains("蓝色铜钥匙"));
        assert_eq!(old["playerUtterance"]["truncated"], true);
        assert!(old["playerUtterance"]["startCharacter"].as_u64().unwrap() > 0);
        assert_eq!(old["playerUtterance"]["kind"], "PLAYER_CLAIM");
        assert_eq!(old["playerUtterance"]["isWorldFact"], false);
        assert_eq!(old["recordedAt"], "2026-01-01 00:00:00");
        assert!(memories.len() <= MEMORY_LIMIT);
        assert!(
            memories
                .iter()
                .map(|memory| memory.to_string().chars().count())
                .sum::<usize>()
                <= MEMORY_CHARACTER_BUDGET
        );
    }

    fn store_episode(connection: &Connection, node: i64, player: &str, npc: &str) {
        let content = json!({"version":1,"worldbookId":1,"branchId":1,"ownerEntityKey":"chen",
            "sourceNodeId":node,"playerUtterance":{"text":player},"npcReply":{"text":npc}});
        connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content,createdAt) VALUES(1,1,'NPC_EPISODE',?1,?2,'2026-01-01 00:00:00')",
            params![format!("episode-{node}"),content.to_string()]).unwrap();
    }

    #[test]
    fn topic_search_excludes_other_owners_worlds_and_branches_but_reads_restored_private_history() {
        let connection = fixture();
        store_episode(
            &connection,
            1,
            "我在桥下看到蓝色铜钥匙。",
            "我只知道你这么说过。",
        );
        for (index, world, branch, owner) in
            [(1, 1, 1, "other-npc"), (2, 1, 2, "chen"), (3, 2, 1, "chen")]
        {
            let content = json!({"worldbookId":world,"branchId":branch,"ownerEntityKey":owner,"sourceNodeId":index + 100,
                "playerUtterance":{"text":"PRIVATE_OTHER_SCOPE 蓝色铜钥匙灯塔钥匙"},"npcReply":{"text":"PRIVATE_OTHER_SCOPE"}});
            connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content) VALUES(?1,?2,'NPC_EPISODE',?3,?4)",
                params![world,branch,format!("other-{index}"),content.to_string()]).unwrap();
        }
        let memories =
            load_target_npc_memory(&connection, 1, 1, "chen", "蓝色铜钥匙灯塔钥匙").unwrap();
        assert_eq!(memories.len(), 1);
        assert!(!serde_json::to_string(&memories)
            .unwrap()
            .contains("PRIVATE_OTHER_SCOPE"));

        // Snapshot restore copies private content into the new branch and retains its source node.
        connection.execute("INSERT INTO MemoryEntry(worldbookId,branchId,type,memoryKey,content,createdAt) SELECT 1,3,type,'restored-key',json_set(content,'$.branchId',3),createdAt FROM MemoryEntry WHERE memoryKey='episode-1'", []).unwrap();
        let restored = load_target_npc_memory(&connection, 1, 3, "chen", "蓝色铜钥匙").unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0]["sourceNodeId"], 1);
        assert_eq!(restored[0]["branchId"], 3);
        assert_eq!(restored[0]["ownerEntityKey"], "chen");
        assert_eq!(restored[0]["recordedAt"], memories[0]["recordedAt"]);
    }

    #[test]
    fn repeated_exchanges_are_deduplicated_and_empty_topics_keep_recent_context() {
        let connection = fixture();
        store_episode(
            &connection,
            1,
            "蓝色铜钥匙是谁留下的？",
            "我不知道钥匙是谁留下的。",
        );
        for node in 2..=12 {
            store_episode(
                &connection,
                node,
                &format!("今天第{node}回见面。"),
                &format!("这是第{node}回回应。"),
            );
        }
        store_episode(
            &connection,
            13,
            "  蓝色铜钥匙是谁留下的？\n",
            "我不知道钥匙是谁留下的。",
        );
        store_episode(&connection, 14, "我们接着聊。", "好的。");
        let memories = load_target_npc_memory(&connection, 1, 1, "chen", "蓝色铜钥匙").unwrap();
        assert!(memories.iter().any(|memory| memory["sourceNodeId"] == 13));
        assert!(!memories.iter().any(|memory| memory["sourceNodeId"] == 1));
        let recent = load_target_npc_memory(&connection, 1, 1, "chen", " \n").unwrap();
        assert_eq!(recent.last().unwrap()["sourceNodeId"], 14);
        assert!(recent
            .iter()
            .all(|memory| memory["retrieval"]["reason"] != "TOPIC_MATCH"));
        assert!(recent
            .iter()
            .all(|memory| memory["sourceNodeId"].as_i64().unwrap() >= 9));
    }

    #[test]
    fn query_terms_are_bounded_and_latin_matching_preserves_verbatim_excerpts() {
        let terms = memory_query_terms("请问你还记得 BLUEKEY-782 的事情吗？");
        assert!(terms.contains(&"bluekey".into()));
        assert!(terms.contains(&"782".into()));
        assert!(!terms.contains(&"记得".into()));
        assert!(
            memory_query_terms(&"abcdefghijklmnopqrstuvwxyz 中文词项检索资料。".repeat(200)).len()
                <= MEMORY_QUERY_TERM_LIMIT
        );
        let original = format!(
            "{}Player reported BLUEKEY-782 near the tower; this remains unverified.",
            "旧🙂话".repeat(150)
        );
        let excerpt = recollection("PLAYER_CLAIM", &original, 160, &terms, false);
        assert!(excerpt["text"].as_str().unwrap().contains("BLUEKEY-782"));
        assert!(original.contains(excerpt["text"].as_str().unwrap()));
        assert_eq!(excerpt["isWorldFact"], false);
        assert_eq!(excerpt["truncated"], true);
    }

    #[test]
    fn creates_a_missing_forward_relation_without_touching_the_reverse_one() {
        let mut connection = fixture();
        let npc = read_payload(
            &connection,
            "SELECT payload FROM SimulationEntity WHERE id=2",
        );
        connection
            .execute("DELETE FROM SimulationRelation WHERE id=1", [])
            .unwrap();
        let relationship = json!({});
        let stimulus = parse_npc_stimulus(None, PLAYER_TEXT);
        let transition = prepare_transition(&npc["profile"], &npc, &relationship, &stimulus);
        let transaction = begin_turn(&mut connection);
        commit_npc_turn(&transaction, input(&npc, &relationship, &transition)).unwrap();
        transaction.commit().unwrap();
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM SimulationRelation WHERE fromEntityId=2 AND toEntityId=1",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
        assert_eq!(
            read_payload(
                &connection,
                "SELECT payload FROM SimulationRelation WHERE id=2"
            )["npcRelationship"]["trust"],
            90
        );
    }
}
