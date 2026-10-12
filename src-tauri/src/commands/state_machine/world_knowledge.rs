//! Explicit knowledge authoring for one timeline. Models cannot write this namespace.
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
};

use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{BranchWorldKnowledgeDto, KnowledgeNpcOption, SaveBranchWorldKnowledgeInput},
    services::world_knowledge::{read_knowledge, validate_entries},
};

struct StoredKnowledge {
    worldbook_id: i64,
    branch_id: i64,
    entity_id: i64,
    entity_key: String,
    entity_name: String,
    status: String,
    world_name: String,
    branch_name: String,
    active_branch_id: Option<i64>,
    head_node_id: Option<i64>,
    payload_text: String,
    payload: Value,
    updated_at: String,
    npc_options: Vec<KnowledgeNpcOption>,
}

#[tauri::command]
pub fn get_branch_world_knowledge(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<BranchWorldKnowledgeDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    read_document(&connection, worldbook_id, branch_id)
}

#[tauri::command]
pub fn save_branch_world_knowledge(
    state: State<'_, AppState>,
    input: SaveBranchWorldKnowledgeInput,
) -> Result<BranchWorldKnowledgeDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    save_document(&mut connection, &input)
}

fn npc_options(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Vec<KnowledgeNpcOption>, String> {
    let mut playable = connection
        .prepare("SELECT id FROM Actor WHERE worldbookId=?1 AND isPlayable=1")
        .map_err(|error| format!("读取主控角色失败：{error}"))?;
    let player_ids = playable
        .query_map([worldbook_id], |row| row.get::<_, i64>(0))
        .map_err(|error| format!("读取主控角色失败：{error}"))?
        .collect::<Result<HashSet<_>, _>>()
        .map_err(|error| format!("读取主控角色失败：{error}"))?;
    let mut statement = connection.prepare("SELECT entityKey,name,payload FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='ACTOR' ORDER BY entityKey,id")
        .map_err(|error| format!("读取知识对象失败：{error}"))?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| format!("读取知识对象失败：{error}"))?;
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let (key, name, text) = row.map_err(|error| format!("读取知识对象失败：{error}"))?;
        if !seen.insert(key.clone()) {
            return Err("当前时间线人物标识重复，不能安全编辑知识".into());
        }
        let payload: Value =
            serde_json::from_str(&text).map_err(|_| "人物资料格式异常，无法确定知识对象")?;
        if !payload.is_object() {
            return Err("人物资料格式异常，无法确定知识对象".into());
        }
        let actor_id = payload.get("actorId").and_then(Value::as_i64).or_else(|| {
            key.strip_prefix("actor-")
                .and_then(|value| value.parse().ok())
        });
        if payload.get("isPlayable").and_then(Value::as_bool) == Some(true)
            || actor_id.is_some_and(|id| player_ids.contains(&id))
        {
            continue;
        }
        result.push(KnowledgeNpcOption {
            entity_key: key,
            name,
        });
    }
    Ok(result)
}

fn load_document(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<StoredKnowledge, String> {
    if worldbook_id <= 0 || branch_id <= 0 {
        return Err("请选择有效的世界与时间线".into());
    }
    let mut statement = connection.prepare("SELECT e.id,e.entityKey,e.name,e.status,e.payload,e.updatedAt,w.name,w.activeBranchId,b.name,b.headNodeId FROM SimulationEntity e JOIN Worldbook w ON w.id=e.worldbookId JOIN NarrativeBranch b ON b.id=e.branchId AND b.worldbookId=e.worldbookId WHERE e.worldbookId=?1 AND e.branchId=?2 AND e.entityType='WORLD'")
        .map_err(|error| format!("读取世界知识失败：{error}"))?;
    let mut worlds = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(StoredKnowledge {
                worldbook_id,
                branch_id,
                entity_id: row.get(0)?,
                entity_key: row.get(1)?,
                entity_name: row.get(2)?,
                status: row.get(3)?,
                payload_text: row.get(4)?,
                updated_at: row.get(5)?,
                world_name: row.get(6)?,
                active_branch_id: row.get(7)?,
                branch_name: row.get(8)?,
                head_node_id: row.get(9)?,
                payload: Value::Null,
                npc_options: Vec::new(),
            })
        })
        .map_err(|error| format!("读取世界知识失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取世界知识失败：{error}"))?;
    if worlds.len() != 1 {
        return Err("当前时间线必须有唯一的世界状态，请先加载世界或检查图谱".into());
    }
    let mut world = worlds.remove(0);
    world.payload = serde_json::from_str(&world.payload_text)
        .map_err(|_| "世界状态不是有效 JSON，不能编辑知识")?;
    if !world.payload.is_object() {
        return Err("世界状态不是对象，不能安全编辑知识".into());
    }
    world.npc_options = npc_options(connection, worldbook_id, branch_id)?;
    Ok(world)
}

fn revision(world: &StoredKnowledge) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (
        world.worldbook_id,
        world.branch_id,
        world.entity_id,
        &world.entity_key,
        &world.entity_name,
        &world.status,
        &world.payload_text,
        &world.updated_at,
        world.active_branch_id,
        world.head_node_id,
        &world.npc_options,
    )
        .hash(&mut hash);
    format!("world-knowledge-v1-{:016x}", hash.finish())
}

fn document_dto(world: &StoredKnowledge) -> BranchWorldKnowledgeDto {
    let keys = world
        .npc_options
        .iter()
        .map(|npc| npc.entity_key.clone())
        .collect::<HashSet<_>>();
    let parsed = read_knowledge(&world.payload).and_then(|entries| {
        validate_entries(&entries, &keys)?;
        Ok(entries)
    });
    let (entries, reason) = match parsed {
        Ok(entries) => (entries, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    BranchWorldKnowledgeDto {
        worldbook_id: world.worldbook_id,
        branch_id: world.branch_id,
        world_name: world.world_name.clone(),
        branch_name: world.branch_name.clone(),
        revision: revision(world),
        expected_head_node_id: world.head_node_id,
        entries,
        npc_options: world.npc_options.clone(),
        read_only: reason.is_some(),
        read_only_reason: reason,
    }
}

fn read_document(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<BranchWorldKnowledgeDto, String> {
    Ok(document_dto(&load_document(
        connection,
        worldbook_id,
        branch_id,
    )?))
}

fn save_document(
    connection: &mut Connection,
    input: &SaveBranchWorldKnowledgeInput,
) -> Result<BranchWorldKnowledgeDto, String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启知识编辑事务失败：{error}"))?;
    let world = load_document(&tx, input.worldbook_id, input.branch_id)?;
    if world.active_branch_id != Some(input.branch_id) {
        return Err("只能编辑当前活动时间线的知识，请重新打开设定".into());
    }
    if world.head_node_id != input.expected_head_node_id || revision(&world) != input.revision {
        return Err("剧情或世界知识已变化，本次没有覆盖；请重新载入设定".into());
    }
    let current = document_dto(&world);
    if current.read_only {
        return Err(format!(
            "当前知识为只读，保留原始资料：{}",
            current.read_only_reason.unwrap_or_default()
        ));
    }
    let keys = world
        .npc_options
        .iter()
        .map(|npc| npc.entity_key.clone())
        .collect::<HashSet<_>>();
    validate_entries(&input.entries, &keys)?;
    if current.entries != input.entries {
        let mut payload = world.payload.clone();
        payload["authoredKnowledge"] = json!({"version":1,"entries":input.entries});
        let serialized = serde_json::to_string(&payload).map_err(|_| "序列化世界知识失败")?;
        let count=tx.execute("UPDATE SimulationEntity SET payload=?1,updatedAt=CURRENT_TIMESTAMP WHERE id=?2 AND worldbookId=?3 AND branchId=?4 AND payload=?5",
            params![serialized,world.entity_id,world.worldbook_id,world.branch_id,world.payload_text]).map_err(|error| format!("保存世界知识失败：{error}"))?;
        if count != 1 {
            return Err("世界知识已变化，请重新载入".into());
        }
        tx.execute("INSERT INTO SimulationEntityState(entityId,worldbookId,branchId,nodeId,stateKind,stateLabel,payload,causedBy,createdAt) VALUES (?1,?2,?3,NULL,'WORLD_KNOWLEDGE_EDIT','编辑本时间线世界知识',?4,'AUTHOR_EDIT',CURRENT_TIMESTAMP)",
            params![world.entity_id,world.worldbook_id,world.branch_id,serialized]).map_err(|error| format!("记录知识编辑失败：{error}"))?;
    }
    let result = read_document(&tx, input.worldbook_id, input.branch_id)?;
    tx.commit()
        .map_err(|error| format!("提交知识编辑失败：{error}"))?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::KnowledgeEntry;

    fn database() -> Connection {
        let db = crate::db::model_test_database();
        db.execute_batch(r#"
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES
              (1,'火星温室','TEMPLATE_JSON','{"source":"unchanged"}',1),
              (2,'茶馆','TEMPLATE_JSON','{}',4);
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES
              (1,1,'main','主线',10),(2,1,'other','另线',8),(3,1,'restore','恢复线',10),(4,2,'main','异世界',20);
            INSERT INTO Actor(id,worldbookId,name,isPlayable,profile) VALUES
              (1,1,'玩家',1,'{}'),(2,1,'安朵',0,'{}'),(3,1,'唐岑',0,'{}'),(4,2,'小茶',0,'{}');
            INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES
              (1,1,1,'WORLD','world-1','温室','ACTIVE','{"summary":"供水异常","initialGraphVersion":1}'),
              (2,1,2,'WORLD','world-1','温室','ACTIVE','{"summary":"另线原值"}'),
              (4,2,4,'WORLD','world-2','茶馆','ACTIVE','{"summary":"茶馆原值"}'),
              (10,1,1,'ACTOR','actor-1','玩家','ACTIVE','{"actorId":1,"isPlayable":true,"attributes":{"oxygen":70}}'),
              (11,1,1,'ACTOR','actor-2','安朵','ACTIVE','{"actorId":2,"profile":{"knownFacts":["凌晨两点自启"]},"npcState":{"anger":3}}'),
              (12,1,1,'ACTOR','actor-3','唐岑','ACTIVE','{"actorId":3,"knownFacts":["备用阀芯在柜子里"]}'),
              (20,1,2,'ACTOR','actor-other','仅另线人物','ACTIVE','{}'),
              (40,2,4,'ACTOR','actor-4','小茶','ACTIVE','{}');
        "#).unwrap();
        db
    }

    fn entry(id: &str, audience: &str, targets: Value) -> KnowledgeEntry {
        serde_json::from_value(json!({"id":id,"title":"值班记录","content":"夜班记录用蓝笔。","keywords":["值班"],"enabled":true,
            "activation":"KEYWORD","audience":audience,"npcEntityKeys":targets,"priority":50})).unwrap()
    }

    fn input(db: &Connection) -> SaveBranchWorldKnowledgeInput {
        let dto = read_document(db, 1, 1).unwrap();
        SaveBranchWorldKnowledgeInput {
            worldbook_id: 1,
            branch_id: 1,
            revision: dto.revision,
            expected_head_node_id: dto.expected_head_node_id,
            entries: dto.entries,
        }
    }

    fn raw(db: &Connection, id: i64) -> Value {
        let text: String = db
            .query_row(
                "SELECT payload FROM SimulationEntity WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn knowledge_edit_is_branch_scoped_preserves_graph_and_records_audit_without_generation() {
        let mut db = database();
        let untouched = [2, 4, 10, 11, 12].map(|id| (id, raw(&db, id)));
        let mut change = input(&db);
        change.entries = vec![
            entry("public", "PUBLIC", json!([])),
            entry("personal", "NPC", json!(["actor-2"])),
        ];
        let saved = save_document(&mut db, &change).unwrap();
        assert_eq!(saved.entries, change.entries);
        assert_ne!(saved.revision, change.revision);
        assert_eq!(raw(&db, 1)["summary"], "供水异常");
        assert_eq!(raw(&db, 1)["initialGraphVersion"], 1);
        assert_eq!(read_knowledge(&raw(&db, 1)).unwrap(), change.entries);
        assert_eq!(
            saved
                .npc_options
                .iter()
                .map(|npc| npc.entity_key.as_str())
                .collect::<Vec<_>>(),
            ["actor-2", "actor-3"]
        );
        for (id, payload) in untouched {
            assert_eq!(raw(&db, id), payload);
        }
        let audit:(String,String,Option<i64>)=db.query_row("SELECT causedBy,payload,nodeId FROM SimulationEntityState WHERE stateKind='WORLD_KNOWLEDGE_EDIT'",[],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
        assert_eq!(audit.0, "AUTHOR_EDIT");
        assert_eq!(
            serde_json::from_str::<Value>(&audit.1).unwrap(),
            raw(&db, 1)
        );
        assert_eq!(audit.2, None);
        for table in ["NarrativeNode", "LlmCallLog"] {
            assert_eq!(
                db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            db.query_row(
                "SELECT headNodeId FROM NarrativeBranch WHERE id=1",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            10
        );
        // Saving an unchanged document neither fabricates another revision nor an audit.
        let unchanged = input(&db);
        let again = save_document(&mut db, &unchanged).unwrap();
        assert_eq!(again.revision, saved.revision);
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM SimulationEntityState", [], |row| row
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            1
        );
    }

    #[test]
    fn world_knowledge_stale_context_and_inactive_branches_reject_without_overwrite() {
        for sql in [
            "UPDATE NarrativeBranch SET headNodeId=11 WHERE id=1",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.summary','变化') WHERE id=1",
            "UPDATE SimulationEntity SET name='重命名' WHERE id=1",
            "UPDATE SimulationEntity SET name='人物改名' WHERE id=11",
            "UPDATE Worldbook SET activeBranchId=2 WHERE id=1",
        ] {
            let mut db = database();
            let mut change = input(&db);
            change.entries.push(entry("new", "PUBLIC", json!([])));
            db.execute_batch(sql).unwrap();
            let before = raw(&db, 1);
            assert!(save_document(&mut db, &change).is_err(), "{sql}");
            assert_eq!(raw(&db, 1), before);
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM SimulationEntityState", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
                0
            );
        }
    }

    #[test]
    fn unknown_existing_documents_are_read_only_and_cannot_be_erased() {
        for document in [
            Value::Null,
            json!({"version":2,"entries":[]}),
            json!({"version":1,"entries":"legacy"}),
            json!({"version":1,"entries":[],"secretExtension":"keep"}),
        ] {
            let mut db = database();
            db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.authoredKnowledge',json(?1)) WHERE id=1",[document.to_string()]).unwrap();
            let dto = read_document(&db, 1, 1).unwrap();
            assert!(dto.read_only);
            assert!(dto.read_only_reason.is_some());
            let before = raw(&db, 1);
            let change = input(&db);
            assert!(save_document(&mut db, &change)
                .unwrap_err()
                .contains("只读"));
            assert_eq!(raw(&db, 1), before);
        }
    }

    #[test]
    fn knowledge_recipients_must_be_current_branch_npcs_and_rechecked_on_save() {
        for targets in [
            json!(["actor-1"]),
            json!(["actor-other"]),
            json!(["actor-4"]),
            json!(["missing"]),
        ] {
            let mut db = database();
            let mut change = input(&db);
            change.entries.push(entry("private", "NPC", targets));
            assert!(save_document(&mut db, &change).is_err());
            assert!(raw(&db, 1).get("authoredKnowledge").is_none());
        }
        let mut db = database();
        let mut change = input(&db);
        change
            .entries
            .push(entry("private", "NPC", json!(["actor-2"])));
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.isPlayable',json('true')) WHERE id=11",[]).unwrap();
        assert!(save_document(&mut db, &change).is_err());
    }

    #[test]
    fn world_knowledge_never_creates_missing_or_ambiguous_world_nodes() {
        let db = database();
        assert!(read_document(&db, 1, 4).is_err());
        assert!(read_document(&db, 2, 1).is_err());
        assert!(read_document(&db, 1, 3).is_err());
        db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,payload) VALUES (1,1,'WORLD','duplicate','重复','{}')",[]).unwrap();
        assert!(read_document(&db, 1, 1).is_err());
    }

    #[test]
    fn knowledge_document_survives_real_branch_clone_and_source_edits_are_isolated() {
        let mut db = database();
        let mut change = input(&db);
        change
            .entries
            .push(entry("kept", "NPC", json!(["actor-2"])));
        save_document(&mut db, &change).unwrap();
        crate::commands::state_machine::graph::clone_state_graph_to_branch(&db, 1, 1, 3).unwrap();
        let restored = read_document(&db, 1, 3).unwrap();
        assert_eq!(restored.entries, change.entries);
        let mut change = input(&db);
        change.entries.clear();
        save_document(&mut db, &change).unwrap();
        assert_eq!(read_document(&db, 1, 3).unwrap().entries, restored.entries);
        assert!(read_document(&db, 1, 1).unwrap().entries.is_empty());
    }

    #[test]
    fn model_patch_cannot_write_knowledge_and_unrelated_world_patch_preserves_it() {
        let mut db = database();
        let mut change = input(&db);
        change
            .entries
            .push(entry("kept", "NPC", json!(["actor-2"])));
        save_document(&mut db, &change).unwrap();
        let original = raw(&db, 1)["authoredKnowledge"].clone();
        for patch in [
            json!({"authoredKnowledge":null}),
            json!({"authoredKnowledge":{"version":1,"entries":[]}}),
            Value::Null,
            json!("replace"),
        ] {
            let proposal = json!({"entities":[{"entityType":"WORLD","entityKey":"world-1","name":"温室","payload":patch}]});
            let outcome = crate::commands::state_machine::graph::apply_state_change_proposal(
                &db, 1, 1, 99, None, &proposal,
            )
            .unwrap();
            assert!(!outcome.rejected.is_empty());
            assert_eq!(raw(&db, 1)["authoredKnowledge"], original);
        }
        let allowed = json!({"entities":[{"entityType":"WORLD","entityKey":"world-1","name":"温室","payload":{"summary":"夜幕降临"}}]});
        let outcome = crate::commands::state_machine::graph::apply_state_change_proposal(
            &db, 1, 1, 99, None, &allowed,
        )
        .unwrap();
        assert!(outcome.rejected.is_empty(), "{:?}", outcome.rejected);
        assert_eq!(raw(&db, 1)["authoredKnowledge"], original);
        assert_eq!(raw(&db, 1)["summary"], "夜幕降临");
        let duplicate = json!({"entities":[{"entityType":"WORLD","entityKey":"world-extra","name":"额外世界","payload":{}}]});
        let outcome = crate::commands::state_machine::graph::apply_state_change_proposal(
            &db, 1, 1, 99, None, &duplicate,
        )
        .unwrap();
        assert!(!outcome.rejected.is_empty());
    }
}
