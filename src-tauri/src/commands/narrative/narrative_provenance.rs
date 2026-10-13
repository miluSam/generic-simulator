//! Resolve copied narrative identity from a branch's frozen snapshot lineage.
//! Never follow current ancestor prose, branch heads, or content-supplied IDs.
use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const MAX_SNAPSHOT_HOPS: usize = 32;
const MAX_FROZEN_BYTES: i64 = 1_048_576;

pub(in crate::commands::narrative) struct ScopedNarrativeProvenance {
    worldbook_id: i64,
    branch_id: i64,
    copied_nodes: HashMap<i64, i64>,
}

struct RootMetadata {
    id: i64,
    parent_id: Option<i64>,
    idempotency_key: Option<String>,
}

fn root_metadata(db: &Connection, world: i64, branch: i64) -> Result<Option<RootMetadata>, String> {
    db.query_row(
        "SELECT id,parentId,idempotencyKey FROM NarrativeNode WHERE worldbookId=?1 AND branchId=?2 ORDER BY id LIMIT 1",
        params![world,branch],
        |row| Ok(RootMetadata {id:row.get(0)?,parent_id:row.get(1)?,idempotency_key:row.get(2)?}),
    ).optional().map_err(|_| "读取叙事来源节点失败".into())
}

fn is_restored_root(root: &RootMetadata, world: i64, branch: i64) -> bool {
    root.parent_id.is_none()
        && root
            .idempotency_key
            .as_deref()
            .and_then(|key| {
                key.strip_prefix(&format!("snapshot-restore:{world}:{branch}:"))
                    .and_then(|suffix| suffix.parse::<u64>().ok())
            })
            .is_some_and(|timestamp| timestamp > 0)
}

fn parse_json(raw: Option<String>) -> Value {
    raw.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// Only the currently requested branch's copy is read live. Later hops use the
/// frozen node and segment from the immediately preceding snapshot instead.
fn current_copy(db: &Connection, world: i64, branch: i64, node: i64) -> Result<Value, String> {
    db.query_row(
        "SELECT n.id,n.worldbookId,n.worldbookVersionId,n.actorId,n.nodeType,n.mode,n.status,n.inputText,n.selectedChoice,n.choiceSet,n.planningData,n.stateDelta,s.prose
         FROM NarrativeNode n LEFT JOIN NarrativeSegment s ON s.nodeId=n.id
         WHERE n.id=?1 AND n.worldbookId=?2 AND n.branchId=?3 LIMIT 1",
        params![node,world,branch], |row| Ok(json!({"node":{
            "id":row.get::<_,i64>(0)?,"worldbookId":row.get::<_,i64>(1)?,
            "worldbookVersionId":row.get::<_,Option<i64>>(2)?,"actorId":row.get::<_,Option<i64>>(3)?,
            "nodeType":row.get::<_,String>(4)?,"mode":row.get::<_,String>(5)?,"status":row.get::<_,String>(6)?,
            "inputText":row.get::<_,Option<String>>(7)?,"selectedChoice":row.get::<_,Option<String>>(8)?,
            "choiceSet":parse_json(row.get(9)?),"planningData":parse_json(row.get(10)?),"stateDelta":parse_json(row.get(11)?),
        },"segment":{"prose":row.get::<_,Option<String>>(12)?}})),
    ).map_err(|_| "读取本分支叙事副本失败".into())
}

fn same_frozen_copy(copy: &Value, frozen: &Value) -> bool {
    let Some(prose) = frozen["segment"]["prose"].as_str() else {
        return false;
    };
    !prose.trim().is_empty()
        && copy["segment"]["prose"].as_str() == Some(prose)
        && [
            "worldbookVersionId",
            "actorId",
            "nodeType",
            "mode",
            "status",
            "inputText",
            "selectedChoice",
            "choiceSet",
            "planningData",
            "stateDelta",
        ]
        .iter()
        .all(|field| copy["node"].get(*field) == frozen["node"].get(*field))
}

impl ScopedNarrativeProvenance {
    pub(in crate::commands::narrative) fn load(db: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Self, String> {
        let mut result = Self {
            worldbook_id,
            branch_id,
            copied_nodes: HashMap::new(),
        };
        let Some(root) = root_metadata(db, worldbook_id, branch_id)? else {
            return Ok(result);
        };
        if !is_restored_root(&root, worldbook_id, branch_id) {
            return Ok(result);
        }
        let mut copy = current_copy(db, worldbook_id, branch_id, root.id)?;
        let mut branch = branch_id;
        let mut node_id = root.id;
        let mut visited_snapshots = HashSet::new();
        for _ in 0..MAX_SNAPSHOT_HOPS {
            let Some(root) = root_metadata(db, worldbook_id, branch)? else {
                break;
            };
            if root.id != node_id || !is_restored_root(&root, worldbook_id, branch) {
                break;
            }
            let snapshot = db.query_row(
                "SELECT s.id,s.branchId,s.sourceNodeId,s.narrativeSnapshot
                 FROM NarrativeBranch b JOIN WorldbookSnapshot s ON s.id=b.sourceSnapshotId AND s.worldbookId=b.worldbookId
                 WHERE b.id=?1 AND b.worldbookId=?2 AND length(s.narrativeSnapshot)<=?3",
                params![branch,worldbook_id,MAX_FROZEN_BYTES],
                |row| Ok((row.get::<_,i64>(0)?,row.get::<_,i64>(1)?,row.get::<_,Option<i64>>(2)?,row.get::<_,Option<String>>(3)?)),
            ).optional().map_err(|_| "读取冻结叙事来源失败".to_string())?;
            let Some((snapshot_id, source_branch, Some(source_node), text)) = snapshot else {
                break;
            };
            if source_branch <= 0
                || source_branch == branch
                || source_node <= 0
                || source_node >= node_id
                || !visited_snapshots.insert(snapshot_id)
            {
                break;
            }
            let frozen = parse_json(text);
            if frozen["node"]["id"].as_i64() != Some(source_node)
                || frozen["node"]["worldbookId"].as_i64() != Some(worldbook_id)
                || !same_frozen_copy(&copy, &frozen)
            {
                break;
            }
            // Relational scope is independent of any JSON provenance supplied
            // by a model. Only metadata of this exact captured source is read.
            let belongs: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM NarrativeNode WHERE id=?1 AND worldbookId=?2 AND branchId=?3)",
                params![source_node,worldbook_id,source_branch], |row| row.get(0),
            ).map_err(|_| "核对冻结来源归属失败".to_string())?;
            if !belongs {
                break;
            }
            result.copied_nodes.insert(node_id, source_node);
            copy = frozen;
            branch = source_branch;
            node_id = source_node;
        }
        // An overlong lineage is not guessed from its partially visited tail.
        // Keep original record identities and let the ordinary history budget
        // handle the duplicates instead of failing normal generation.
        if result.copied_nodes.len() == MAX_SNAPSHOT_HOPS {
            result.copied_nodes.clear();
        }
        Ok(result)
    }

    pub(in crate::commands::narrative) fn canonical_node_id(&self, node_id: Option<i64>) -> Option<i64> {
        let mut node = node_id.filter(|id| *id > 0)?;
        for _ in 0..MAX_SNAPSHOT_HOPS {
            match self.copied_nodes.get(&node) {
                Some(source) => node = *source,
                None => break,
            }
        }
        Some(node)
    }

    pub(super) fn previous_prose(&self, prose: &str, node_id: Option<i64>) -> String {
        let original = super::narrator_context::previous_prose_with_provenance(
            prose,
            node_id,
            self.worldbook_id,
            self.branch_id,
        );
        let Some((notice, data)) = original.split_once('\n') else {
            return original;
        };
        let Ok(mut projected) = serde_json::from_str::<Value>(data) else {
            return original;
        };
        projected["provenance"]["canonicalSourceNodeId"] = json!(self.canonical_node_id(node_id));
        format!("{notice}\n{projected}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        crate::db::open_ephemeral_database().unwrap()
    }

    fn branch(db: &Connection, id: i64, world: i64, snapshot: Option<i64>) {
        db.execute("INSERT INTO NarrativeBranch(id,worldbookId,key,name,sourceSnapshotId) VALUES(?1,?2,?3,'测试',?4)",
            params![id,world,format!("b-{id}"),snapshot]).unwrap();
    }

    fn node(
        db: &Connection,
        id: i64,
        branch: i64,
        parent: Option<i64>,
        restored: bool,
        prose: &str,
    ) {
        let key = if restored {
            format!("snapshot-restore:1:{branch}:{id}")
        } else {
            format!("turn-{id}")
        };
        db.execute("INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,parentId,actorId,nodeType,mode,status,inputText,choiceSet,planningData,stateDelta,idempotencyKey) VALUES(?1,1,1,?2,?3,7,'DIALOGUE','DIALOGUE','COMPLETED','观察','[]','{}','{}',?4)",
            params![id,branch,parent,key]).unwrap();
        db.execute(
            "INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(?1,?2,'{}')",
            params![id, prose],
        )
        .unwrap();
    }

    fn freeze(db: &Connection, id: i64, branch: i64, node: i64) {
        // Same serialized fields as build_narrative_snapshot; provenance is not
        // part of this envelope and never substitutes for relational ownership.
        let mut frozen = current_copy(db, 1, branch, node).unwrap();
        frozen["node"]["parentId"] = db
            .query_row(
                "SELECT parentId FROM NarrativeNode WHERE id=?1",
                [node],
                |r| r.get::<_, Option<i64>>(0),
            )
            .unwrap()
            .into();
        db.execute("INSERT INTO WorldbookSnapshot(id,worldbookId,branchId,sourceNodeId,title,narrativeSnapshot) VALUES(?1,1,?2,?3,'冻结',?4)",
            params![id,branch,node,frozen.to_string()]).unwrap();
    }

    fn one_copy() -> Connection {
        let db = database();
        branch(&db, 1, 1, None);
        node(&db, 10, 1, None, false, "没有测量，也没有扣电。");
        freeze(&db, 1, 1, 10);
        branch(&db, 2, 1, Some(1));
        node(&db, 20, 2, None, true, "没有测量，也没有扣电。");
        db
    }

    #[test]
    fn frozen_restore_has_canonical_identity_but_identical_new_events_do_not() {
        let db = one_copy();
        node(&db, 21, 2, Some(20), false, "没有测量，也没有扣电。");
        let before: String = db
            .query_row(
                "SELECT narrativeSnapshot FROM WorldbookSnapshot WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let sources = ScopedNarrativeProvenance::load(&db, 1, 2).unwrap();
        assert_eq!(sources.canonical_node_id(Some(20)), Some(10));
        assert_eq!(sources.canonical_node_id(Some(21)), Some(21));
        let projected = sources.previous_prose("没有测量，也没有扣电。", Some(20));
        let value: Value = serde_json::from_str(projected.split_once('\n').unwrap().1).unwrap();
        assert_eq!(value["provenance"]["sourceNodeId"], 20);
        assert_eq!(value["provenance"]["canonicalSourceNodeId"], 10);
        assert_eq!(value["provenance"]["branchId"], 2);
        assert_eq!(value["text"], "没有测量，也没有扣电。");
        let after: String = db
            .query_row(
                "SELECT narrativeSnapshot FROM WorldbookSnapshot WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn chained_restore_uses_frozen_content_not_changed_ancestor_heads_or_prose() {
        let db = one_copy();
        freeze(&db, 2, 2, 20);
        branch(&db, 3, 1, Some(2));
        node(&db, 30, 3, None, true, "没有测量，也没有扣电。");
        db.execute(
            "UPDATE NarrativeSegment SET prose='ANCESTOR_LATER_SECRET' WHERE nodeId IN (10,20)",
            [],
        )
        .unwrap();
        node(&db, 40, 2, Some(20), false, "LATER_BRANCH_EVENT");
        db.execute("UPDATE NarrativeBranch SET headNodeId=40 WHERE id=2", [])
            .unwrap();
        let sources = ScopedNarrativeProvenance::load(&db, 1, 3).unwrap();
        assert_eq!(sources.canonical_node_id(Some(30)), Some(10));
        assert_eq!(sources.canonical_node_id(Some(20)), Some(10));
        assert_eq!(sources.canonical_node_id(Some(40)), Some(40));
        let projected = sources.previous_prose("没有测量，也没有扣电。", Some(30));
        assert!(!projected.contains("SECRET"));
        assert!(!projected.contains("LATER_BRANCH_EVENT"));
    }

    #[test]
    fn malformed_scope_marker_or_frozen_source_cannot_create_copy_identity() {
        for sql in [
            "UPDATE WorldbookSnapshot SET worldbookId=2 WHERE id=1",
            "UPDATE WorldbookSnapshot SET branchId=999 WHERE id=1",
            "UPDATE WorldbookSnapshot SET sourceNodeId=11 WHERE id=1",
            "UPDATE WorldbookSnapshot SET narrativeSnapshot=json_set(narrativeSnapshot,'$.node.worldbookId',2) WHERE id=1",
            "UPDATE NarrativeNode SET parentId=10 WHERE id=20",
            "UPDATE NarrativeNode SET idempotencyKey='snapshot-restore:1:999:20' WHERE id=20",
            "UPDATE NarrativeNode SET idempotencyKey='snapshot-restore:1:2:invalid' WHERE id=20",
            "UPDATE NarrativeNode SET idempotencyKey='ordinary-turn-with-same-text' WHERE id=20",
        ] {
            let db=one_copy(); db.execute(sql,[]).unwrap();
            assert_eq!(ScopedNarrativeProvenance::load(&db,1,2).unwrap().canonical_node_id(Some(20)),Some(20),"{sql}");
        }
        let db = one_copy();
        assert_eq!(
            ScopedNarrativeProvenance::load(&db, 2, 2)
                .unwrap()
                .canonical_node_id(Some(20)),
            Some(20)
        );
    }

    #[test]
    fn edited_local_copy_and_legacy_unfrozen_snapshot_keep_their_own_identity() {
        for sql in [
            "UPDATE NarrativeSegment SET prose='这里是修订后的新事件' WHERE nodeId=20",
            "UPDATE NarrativeNode SET inputText='再次测量' WHERE id=20",
            "UPDATE WorldbookSnapshot SET narrativeSnapshot=NULL WHERE id=1",
            "UPDATE WorldbookSnapshot SET narrativeSnapshot='not-json' WHERE id=1",
            "UPDATE WorldbookSnapshot SET narrativeSnapshot=json_set(narrativeSnapshot,'$.node.id',20),sourceNodeId=20,branchId=2 WHERE id=1",
        ] {
            let db=one_copy(); db.execute(sql,[]).unwrap();
            assert_eq!(ScopedNarrativeProvenance::load(&db,1,2).unwrap().canonical_node_id(Some(20)),Some(20),"{sql}");
        }
    }

    #[test]
    fn excessive_snapshot_chain_is_bounded_and_conservatively_not_merged() {
        let db = one_copy();
        for b in 3..=34 {
            freeze(&db, b - 1, b - 1, (b - 1) * 10);
            branch(&db, b, 1, Some(b - 1));
            node(&db, b * 10, b, None, true, "没有测量，也没有扣电。");
        }
        let sources = ScopedNarrativeProvenance::load(&db, 1, 34).unwrap();
        assert_eq!(sources.canonical_node_id(Some(340)), Some(340));
        assert_eq!(sources.canonical_node_id(None), None);
    }

    #[test]
    fn restored_memory_projection_overwrites_forged_content_canonical_provenance() {
        let db = one_copy();
        for (node_id, canonical) in [(10, 999), (20, 999)] {
            let content = json!({"summary":"旧事件，否定句保留。","canonicalSourceNodeId":canonical,
                "provenance":{"canonicalSourceNodeId":canonical,"worldbookId":9,"branchId":9}});
            db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,actorId,nodeId,type,memoryKey,content) VALUES(1,2,7,?1,'RECENT_CONTEXT',?2,?3)",
                params![node_id,format!("branch-2-node-{node_id}"),content.to_string()]).unwrap();
        }
        let memories =
            super::super::narrative_memory::load_for_prompt(&db, 1, 2, 7, false).unwrap();
        assert_eq!(memories.recent_context.len(), 2);
        for record in memories.recent_context {
            assert_eq!(record["canonicalSourceNodeId"], 10);
            assert_eq!(record["provenance"]["canonicalSourceNodeId"], 10);
            assert_eq!(record["provenance"]["branchId"], 2);
            assert_eq!(record["summary"], "旧事件，否定句保留。");
        }
    }
}
