//! Read-only compatibility projection for ordinary narrative memory. Restored
//! keys may contain historic branch prefixes; database scope always wins.
use std::collections::HashSet;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::commands::state_machine::memory::keys::{
    key_belongs_to_branch, parse_memory_key, positive_id,
};

use super::NarrativeMemoryContext;

struct Entry {
    memory_type: String,
    key: String,
    content: Value,
    compressed: bool,
    permanent: bool,
    branch_id: Option<i64>,
    actor_id: Option<i64>,
    node_id: Option<i64>,
}

fn optional_scope_matches(content: &Value, key: &str, expected: Option<i64>) -> bool {
    content
        .get(key)
        .filter(|value| !value.is_null())
        .is_none_or(|value| {
            value
                .as_i64()
                .is_some_and(|actual| Some(actual) == expected)
        })
}

fn has_text(content: &Value, fields: &[&str]) -> bool {
    fields.iter().any(|field| {
        content
            .get(*field)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty())
    })
}

pub(super) fn load(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: i64,
    include_legacy: bool,
) -> Result<NarrativeMemoryContext, String> {
    let mut statement = connection
        .prepare(
            "SELECT type,memoryKey,content,isCompressed,isPermanent,branchId,actorId,nodeId
         FROM MemoryEntry WHERE worldbookId=?1 AND type!='NPC_EPISODE'
           AND (actorId=?2 OR actorId IS NULL)
           AND (branchId=?3 OR (?4=1 AND branchId IS NULL))
           AND (isPermanent=1 OR type IN ('SUMMARY_MEMORY','STORY_STATE','RECENT_CONTEXT'))
         ORDER BY isPermanent DESC,
           CASE WHEN type='STORY_STATE' THEN 0 ELSE 1 END,
           CASE WHEN type='STORY_STATE' THEN updatedAt END DESC,
           CASE WHEN type='STORY_STATE' THEN id END DESC,
           importance DESC,updatedAt DESC,id DESC",
        )
        .map_err(|error| format!("准备叙事记忆查询失败：{error}"))?;
    let rows = statement
        .query_map(
            params![worldbook_id, actor_id, branch_id, i64::from(include_legacy)],
            |row| {
                let text: String = row.get(2)?;
                Ok(Entry {
                    memory_type: row.get(0)?,
                    key: row.get(1)?,
                    content: serde_json::from_str(&text).unwrap_or(Value::String(text)),
                    compressed: row.get::<_, i64>(3)? != 0,
                    permanent: row.get::<_, i64>(4)? != 0,
                    branch_id: row.get(5)?,
                    actor_id: row.get(6)?,
                    node_id: row.get(7)?,
                })
            },
        )
        .map_err(|error| format!("执行叙事记忆查询失败：{error}"))?;

    let mut result = NarrativeMemoryContext {
        permanent_memories: vec![],
        summary_memories: vec![],
        active_story_state: None,
        recent_context: vec![],
    };
    let mut seen = HashSet::new();
    let mut ordinary_count = 0;
    for row in rows {
        let row = row.map_err(|error| format!("读取叙事记忆失败：{error}"))?;
        let Some(key) = parse_memory_key(&row.key) else {
            continue;
        };
        if !key_belongs_to_branch(&key, row.branch_id)
            || !optional_scope_matches(&row.content, "worldbookId", Some(worldbook_id))
            || !optional_scope_matches(&row.content, "branchId", row.branch_id)
            || !optional_scope_matches(&row.content, "actorId", row.actor_id)
            || !optional_scope_matches(&row.content, "sourceNodeId", row.node_id)
        {
            continue;
        }

        // Old automatic promotion left the first scene/task snapshot permanent.
        // Preserve those rows in storage, but never present them as timeless facts.
        if row.permanent && (row.memory_type == "STORY_STATE" || key.source == "active-story-state")
        {
            continue;
        }
        let supported = if row.permanent {
            true
        } else {
            match row.memory_type.as_str() {
                "RECENT_CONTEXT" => {
                    !row.compressed
                        && key
                            .source
                            .strip_prefix("node-")
                            .and_then(positive_id)
                            .is_some_and(|node| row.node_id == Some(node))
                        && row.content.is_object()
                        && has_text(&row.content, &["summary", "text", "prose"])
                }
                "STORY_STATE" => {
                    key.source == "active-story-state"
                        && row.node_id.is_some_and(|id| id > 0)
                        && row.content.is_object()
                        && has_text(&row.content, &["currentScene", "currentTask"])
                }
                "SUMMARY_MEMORY" => {
                    key.source
                        .strip_prefix("summary-")
                        .and_then(positive_id)
                        .is_some()
                        && row.content.is_object()
                        && has_text(&row.content, &["summary"])
                }
                _ => false,
            }
        };
        if !supported
            || !seen.insert((
                row.memory_type.clone(),
                row.actor_id,
                key.source.to_string(),
            ))
        {
            continue;
        }
        if row.permanent {
            result.permanent_memories.push(row.content);
            continue;
        }
        let capacity = 200_usize
            .saturating_sub(result.permanent_memories.len())
            .max(20);
        if ordinary_count >= capacity {
            continue;
        }
        match row.memory_type.as_str() {
            "STORY_STATE" if result.active_story_state.is_none() => {
                result.active_story_state = Some(row.content)
            }
            "SUMMARY_MEMORY" => result.summary_memories.push(row.content),
            "RECENT_CONTEXT" => result.recent_context.push(row.content),
            _ => continue,
        }
        ordinary_count += 1;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn database() -> Connection {
        crate::db::open_ephemeral_database().unwrap()
    }

    fn insert(
        db: &Connection,
        world: i64,
        branch: Option<i64>,
        actor: Option<i64>,
        node: i64,
        kind: &str,
        key: &str,
        content: Value,
        permanent: bool,
    ) {
        db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,actorId,nodeId,type,memoryKey,content,importance,isPermanent) VALUES(?1,?2,?3,?4,?5,?6,?7,95,?8)",
            params![world,branch,actor,node,kind,key,content.to_string(),i64::from(permanent)]).unwrap();
    }

    #[test]
    fn restored_narrator_memories_survive_a_second_real_snapshot_restore() {
        let db = database();
        insert(
            &db,
            1,
            Some(1),
            Some(7),
            10,
            "RECENT_CONTEXT",
            "branch-1-node-10",
            json!({"summary":"已查过旧管段","sourceNodeId":10}),
            false,
        );
        insert(
            &db,
            1,
            Some(1),
            Some(7),
            10,
            "STORY_STATE",
            "branch-1-active-story-state",
            json!({"currentScene":"管廊","sourceNodeId":10}),
            false,
        );
        for (source, target) in [(1, 2), (2, 3)] {
            let snapshot =
                crate::commands::state_machine::branch::build_memory_snapshot(&db, 1, source)
                    .unwrap();
            crate::commands::state_machine::branch::restore_memory_snapshot_to_branch(
                &db,
                1,
                source,
                target,
                Some(&snapshot.to_string()),
            )
            .unwrap();
            let loaded = load(&db, 1, target, 7, false).unwrap();
            assert_eq!(loaded.recent_context.len(), 1);
            assert_eq!(loaded.recent_context[0]["summary"], "已查过旧管段");
            assert_eq!(loaded.active_story_state.unwrap()["currentScene"], "管廊");
            let key: String = db
                .query_row(
                    "SELECT memoryKey FROM MemoryEntry WHERE branchId=?1 AND type='RECENT_CONTEXT'",
                    [target],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(key, format!("branch-{target}-node-10"));
        }
        assert_eq!(
            load(&db, 1, 1, 7, false).unwrap().recent_context[0]["summary"],
            "已查过旧管段"
        );
    }

    #[test]
    fn inherited_key_aliases_are_deduplicated_without_crossing_scope_or_node_identity() {
        let db = database();
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            10,
            "RECENT_CONTEXT",
            "branch-3-branch-2-branch-1-node-10",
            json!({"summary":"旧副本","branchId":3}),
            false,
        );
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            10,
            "RECENT_CONTEXT",
            "branch-3-node-10",
            json!({"summary":"同一来源较新记录","branchId":3}),
            false,
        );
        for (world, branch, actor, key, node, content) in [
            (
                2,
                Some(3),
                Some(7),
                "branch-3-node-20",
                20,
                json!({"summary":"异世界"}),
            ),
            (
                1,
                Some(4),
                Some(7),
                "branch-4-node-21",
                21,
                json!({"summary":"异分支"}),
            ),
            (
                1,
                Some(3),
                Some(8),
                "branch-3-node-22",
                22,
                json!({"summary":"其他角色"}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-4-node-23",
                23,
                json!({"summary":"错误外前缀"}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-branch-bad-node-24",
                24,
                json!({"summary":"坏前缀"}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-node-25",
                26,
                json!({"summary":"错节点"}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-node-27",
                27,
                json!({"summary":"错内容分支","branchId":2}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-node-28",
                28,
                json!({"summary":"错内容世界","worldbookId":2}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-node-29",
                29,
                json!({"summary":"错内容人物","actorId":8}),
            ),
            (
                1,
                Some(3),
                Some(7),
                "branch-3-node-30",
                30,
                json!({"summary":"错内容节点","sourceNodeId":31}),
            ),
            (
                1,
                None,
                Some(7),
                "node-32",
                32,
                json!({"summary":"主线遗留"}),
            ),
        ] {
            insert(
                &db,
                world,
                branch,
                actor,
                node,
                "RECENT_CONTEXT",
                key,
                content,
                false,
            );
        }
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            33,
            "NPC_EPISODE",
            "branch-3-node-33",
            json!({"summary":"NPC私忆"}),
            false,
        );
        let loaded = load(&db, 1, 3, 7, false).unwrap();
        assert_eq!(loaded.recent_context.len(), 1);
        assert_eq!(loaded.recent_context[0]["summary"], "同一来源较新记录");
        assert_eq!(load(&db, 1, 3, 7, true).unwrap().recent_context.len(), 2);
    }

    #[test]
    fn formerly_promoted_story_state_stays_in_storage_but_not_permanent_context() {
        let db = database();
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            10,
            "PERMANENT_MEMORY",
            "branch-3-branch-2-active-story-state",
            json!({"currentScene":"旧大厅","sourceNodeId":10}),
            true,
        );
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            11,
            "STORY_STATE",
            "branch-3-active-story-state",
            json!({"currentScene":"管廊","sourceNodeId":11}),
            false,
        );
        insert(
            &db,
            1,
            Some(3),
            None,
            10,
            "PERMANENT_MEMORY",
            "branch-3-permanent-1",
            json!({"content":"作者主动保存的设定"}),
            true,
        );
        let before: i64 = db
            .query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row.get(0))
            .unwrap();
        let loaded = load(&db, 1, 3, 7, false).unwrap();
        assert_eq!(
            loaded.permanent_memories,
            vec![json!({"content":"作者主动保存的设定"})]
        );
        assert_eq!(loaded.active_story_state.unwrap()["currentScene"], "管廊");
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM MemoryEntry", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            before
        );
        crate::commands::state_machine::memory::auto_promote_important_memories(&db, 1, 3).unwrap();
        let kind: String = db
            .query_row(
                "SELECT type FROM MemoryEntry WHERE memoryKey='branch-3-active-story-state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kind, "STORY_STATE");
    }

    #[test]
    fn latest_active_story_state_wins_over_an_important_inherited_alias() {
        let db = database();
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            10,
            "STORY_STATE",
            "branch-3-branch-2-active-story-state",
            json!({"currentScene":"旧大厅","sourceNodeId":10}),
            false,
        );
        insert(
            &db,
            1,
            Some(3),
            Some(7),
            11,
            "STORY_STATE",
            "branch-3-active-story-state",
            json!({"currentScene":"新管廊","sourceNodeId":11}),
            false,
        );
        db.execute_batch(
            "UPDATE MemoryEntry SET importance=100,updatedAt='2026-01-01 00:00:00' WHERE nodeId=10;
            UPDATE MemoryEntry SET importance=20,updatedAt='2026-01-02 00:00:00' WHERE nodeId=11;",
        )
        .unwrap();
        assert_eq!(
            load(&db, 1, 3, 7, false)
                .unwrap()
                .active_story_state
                .unwrap()["currentScene"],
            "新管廊"
        );
    }
}
