//! Explicit author edits to one branch NPC. No template writes or narrative generation.
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{BranchNpcProfileDto, BranchNpcProfileFields, SaveBranchNpcProfileInput},
};

const TEXT_LIMIT: usize = 2_000;
const FACT_LIMIT: usize = 64;
const FACT_CHARACTER_LIMIT: usize = 512;

struct StoredNpc {
    worldbook_id: i64,
    branch_id: i64,
    entity_id: i64,
    entity_key: String,
    world_name: String,
    branch_name: String,
    name: String,
    status: String,
    active_branch_id: Option<i64>,
    head_node_id: Option<i64>,
    payload_text: String,
    payload: Value,
    updated_at: String,
}

#[tauri::command]
pub fn get_branch_npc_profile(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
    entity_key: String,
) -> Result<BranchNpcProfileDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    read_profile(&connection, worldbook_id, branch_id, &entity_key)
}

#[tauri::command]
pub fn save_branch_npc_profile(
    state: State<'_, AppState>,
    input: SaveBranchNpcProfileInput,
) -> Result<BranchNpcProfileDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    save_profile(&mut connection, &input)
}

fn load_npc(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    entity_key: &str,
) -> Result<StoredNpc, String> {
    if worldbook_id <= 0 || branch_id <= 0 || entity_key.trim().is_empty() || entity_key.len() > 512
    {
        return Err("请选择有效的世界、时间线和人物".into());
    }
    let mut npc=connection.query_row(
        "SELECT e.id,e.name,e.status,e.payload,e.updatedAt,w.name,w.activeBranchId,b.name,b.headNodeId
        FROM SimulationEntity e JOIN Worldbook w ON w.id=e.worldbookId
        JOIN NarrativeBranch b ON b.id=e.branchId AND b.worldbookId=e.worldbookId
        WHERE e.worldbookId=?1 AND e.branchId=?2 AND e.entityType='ACTOR' AND e.entityKey=?3",
        params![worldbook_id,branch_id,entity_key],|row|Ok(StoredNpc {
            worldbook_id,branch_id,entity_key:entity_key.into(),entity_id:row.get(0)?,name:row.get(1)?,status:row.get(2)?,
            payload_text:row.get(3)?,updated_at:row.get(4)?,world_name:row.get(5)?,active_branch_id:row.get(6)?,
            branch_name:row.get(7)?,head_node_id:row.get(8)?,payload:Value::Null,
        })).optional().map_err(|error|format!("读取时间线人物失败：{error}"))?.ok_or("当前时间线没有这个人物")?;
    npc.payload =
        serde_json::from_str(&npc.payload_text).map_err(|_| "人物资料不是有效 JSON，不能编辑")?;
    if !npc.payload.is_object() {
        return Err("人物资料不是对象，不能安全编辑".into());
    }
    let actor_id = npc
        .payload
        .get("actorId")
        .and_then(Value::as_i64)
        .or_else(|| {
            entity_key
                .strip_prefix("actor-")
                .and_then(|id| id.parse().ok())
        });
    let is_template_player = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM Actor WHERE worldbookId=?1 AND id=?2 AND isPlayable=1)",
            params![worldbook_id, actor_id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| format!("检查人物身份失败：{error}"))?;
    if npc.payload.get("isPlayable").and_then(Value::as_bool) == Some(true) || is_template_player {
        return Err("主控角色不能通过 NPC 设定入口编辑".into());
    }
    Ok(npc)
}

fn revision(npc: &StoredNpc) -> String {
    // Opaque optimistic-concurrency token, not a password or security credential.
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    (
        npc.worldbook_id,
        npc.branch_id,
        npc.entity_id,
        &npc.entity_key,
        &npc.name,
        &npc.status,
        &npc.payload_text,
        &npc.updated_at,
        npc.head_node_id,
        npc.active_branch_id,
    )
        .hash(&mut digest);
    format!("npc-profile-v1-{:016x}", digest.finish())
}

fn add_read_only(fields: &mut Vec<String>, reasons: &mut Vec<String>, field: &str, reason: &str) {
    if !fields.iter().any(|value| value == field) {
        fields.push(field.into());
    }
    if !reasons.iter().any(|value| value == reason) {
        reasons.push(reason.into());
    }
}

fn editable_fields(payload: &Value) -> (BranchNpcProfileFields, Vec<String>, Vec<String>) {
    let mut read_only = Vec::new();
    let mut reasons = Vec::new();
    let profile = payload.get("profile");
    let profile_invalid = profile.is_some_and(|value| !value.is_null() && !value.is_object());
    let mut text_field = |key: &str| {
        let value = profile
            .and_then(|profile| profile.get(key))
            .or_else(|| payload.get(key));
        match value {
            None | Some(Value::Null) if !profile_invalid => String::new(),
            Some(Value::String(value))
                if !profile_invalid && value.chars().count() <= TEXT_LIMIT =>
            {
                value.clone()
            }
            _ => {
                add_read_only(
                    &mut read_only,
                    &mut reasons,
                    key,
                    "部分人格字段使用复杂或超长结构，此入口保留原值，暂不支持编辑。",
                );
                String::new()
            }
        }
    };
    let personality = text_field("personality");
    let speech_style = text_field("speechStyle");
    let agenda = text_field("agenda");
    let traits = profile.and_then(|profile| profile.get("npcTraits"));
    let traits_invalid =
        profile_invalid || traits.is_some_and(|value| !value.is_null() && !value.is_object());
    let mut trait_value = |key: &str| {
        let value = traits.and_then(|traits| traits.get(key));
        if traits_invalid || value.is_some_and(|value| !value.is_null() && !value.is_number()) {
            add_read_only(
                &mut read_only,
                &mut reasons,
                key,
                "情绪性格参数使用复杂结构，此入口保留原值，暂不支持编辑。",
            );
        }
        traits
            .and_then(|traits| traits.get(key))
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(0.5)
            .clamp(0.0, 1.0)
    };
    let reactivity = trait_value("reactivity");
    let forgiveness = trait_value("forgiveness");
    let known = payload
        .get("knownFacts")
        .or_else(|| payload.pointer("/profile/knownFacts"));
    let facts = match known {
        None => Some(Vec::new()),
        Some(Value::String(value)) => Some(vec![value.clone()]),
        Some(Value::Array(values)) if values.iter().all(Value::is_string) => Some(
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        ),
        _ => None,
    };
    let known_facts = match facts {
        Some(facts) if valid_facts(&facts).is_ok() => facts,
        _ => {
            add_read_only(
                &mut read_only,
                &mut reasons,
                "knownFacts",
                "本人知识使用复杂、重复或超长结构，保留原始资料，不转换成可编辑的平铺事实。",
            );
            Vec::new()
        }
    };
    (
        BranchNpcProfileFields {
            personality,
            speech_style,
            agenda,
            reactivity,
            forgiveness,
            known_facts,
        },
        read_only,
        reasons,
    )
}

fn valid_facts(facts: &[String]) -> Result<(), String> {
    if facts.len() > FACT_LIMIT {
        return Err("本人知识最多 64 条".into());
    }
    let mut distinct = HashSet::new();
    for fact in facts {
        if fact.trim().is_empty()
            || fact.chars().count() > FACT_CHARACTER_LIMIT
            || fact.contains(['\r', '\n'])
        {
            return Err("每条本人知识须为非空单行文字，最多 512 字".into());
        }
        if !distinct.insert(fact.trim()) {
            return Err("本人知识不能包含重复条目".into());
        }
    }
    Ok(())
}

fn task_clue_anchors(connection: &Connection, npc: &StoredNpc) -> Result<Vec<String>, String> {
    let mut statement=connection.prepare("SELECT payload FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='TASK' AND status NOT IN ('COMPLETED','RESOLVED','FAILED','CANCELLED')")
        .map_err(|error|format!("检查人物任务线索失败：{error}"))?;
    let rows = statement
        .query_map(params![npc.worldbook_id, npc.branch_id], |row| {
            row.get::<_, String>(0)
        })
        .map_err(|error| format!("读取人物任务线索失败：{error}"))?;
    let mut anchors = HashSet::new();
    for row in rows {
        let raw = row.map_err(|error| format!("读取任务资料失败：{error}"))?;
        let task: Value =
            serde_json::from_str(&raw).map_err(|_| "当前任务资料损坏，不能安全修改本人知识")?;
        let Some(progression) = task.get("progression") else {
            continue;
        };
        if progression["version"].as_u64() != Some(1) {
            return Err("当前任务目标版本无效，不能安全修改本人知识".into());
        }
        let objectives = progression["objectives"]
            .as_array()
            .ok_or("当前任务缺少目标，不能安全修改本人知识")?;
        let completed = progression["completedObjectiveIds"]
            .as_array()
            .ok_or("当前任务完成记录无效，不能安全修改本人知识")?;
        for objective in objectives {
            if objective["kind"].as_str() != Some("TALK")
                || objective["targetKey"].as_str() != Some(npc.entity_key.as_str())
                || completed.iter().any(|id| id == &objective["id"])
            {
                continue;
            }
            let anchor = objective["requiredReplyText"]
                .as_str()
                .unwrap_or_default()
                .trim();
            if anchor.is_empty() {
                continue;
            }
            anchors.insert(anchor.to_string());
        }
    }
    let mut result = anchors.into_iter().collect::<Vec<_>>();
    result.sort();
    Ok(result)
}

fn locked_facts(
    connection: &Connection,
    npc: &StoredNpc,
    facts: &[String],
) -> Result<Vec<usize>, String> {
    // Same first-match semantics as owned_disclosable_fact in story_progression.
    let mut indices = task_clue_anchors(connection, npc)?
        .iter()
        .filter_map(|anchor| facts.iter().position(|fact| fact.trim().contains(anchor)))
        .collect::<Vec<_>>();
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

fn dto(connection: &Connection, npc: &StoredNpc) -> Result<BranchNpcProfileDto, String> {
    let (fields, read_only_fields, read_only_reasons) = editable_fields(&npc.payload);
    let locked_fact_indices = locked_facts(connection, npc, &fields.known_facts)?;
    Ok(BranchNpcProfileDto {
        worldbook_id: npc.worldbook_id,
        branch_id: npc.branch_id,
        world_name: npc.world_name.clone(),
        branch_name: npc.branch_name.clone(),
        entity_key: npc.entity_key.clone(),
        npc_name: npc.name.clone(),
        revision: revision(npc),
        expected_head_node_id: npc.head_node_id,
        fields,
        locked_fact_indices,
        read_only_fields,
        read_only_reasons,
    })
}

fn read_profile(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    entity_key: &str,
) -> Result<BranchNpcProfileDto, String> {
    dto(
        connection,
        &load_npc(connection, worldbook_id, branch_id, entity_key)?,
    )
}

fn prepare_payload(
    npc: &StoredNpc,
    current: &BranchNpcProfileDto,
    fields: &BranchNpcProfileFields,
) -> Result<Value, String> {
    for text in [&fields.personality, &fields.speech_style, &fields.agenda] {
        if text.chars().count() > TEXT_LIMIT {
            return Err("人格、口吻和动机各最多 2000 字".into());
        }
    }
    for value in [fields.reactivity, fields.forgiveness] {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err("反应强度与宽容程度须为 0 到 1 的有限数值".into());
        }
    }
    valid_facts(&fields.known_facts)?;
    let before = serde_json::to_value(&current.fields).map_err(|_| "读取编辑字段失败")?;
    let after = serde_json::to_value(fields).map_err(|_| "读取编辑字段失败")?;
    for field in &current.read_only_fields {
        if before.get(field) != after.get(field) {
            return Err("复杂结构字段为只读，不能用简化表单覆盖".into());
        }
    }
    for index in &current.locked_fact_indices {
        if !fields
            .known_facts
            .contains(&current.fields.known_facts[*index])
        {
            return Err("尚未完成的任务依赖这条本人知识，不能删除或改写；可以新增其他事实".into());
        }
    }
    let mut payload = npc.payload.clone();
    for key in [
        "personality",
        "speechStyle",
        "agenda",
        "reactivity",
        "forgiveness",
    ] {
        if before[key] == after[key] {
            continue;
        }
        if !payload["profile"].is_object() {
            payload["profile"] = json!({});
        }
        if matches!(key, "reactivity" | "forgiveness") {
            if !payload["profile"]["npcTraits"].is_object() {
                payload["profile"]["npcTraits"] = json!({});
            }
            payload["profile"]["npcTraits"][key] = after[key].clone();
        } else {
            payload["profile"][key] = after[key].clone();
            // Keep an existing legacy spelling coherent; never copy unrelated
            // payload data or global Actor.profile into this timeline.
            if payload
                .get(key)
                .is_some_and(|value| value.is_string() || value.is_null())
            {
                payload[key] = after[key].clone();
            }
        }
    }
    if fields.known_facts != current.fields.known_facts {
        if payload.get("knownFacts").is_some() {
            payload["knownFacts"] = json!(fields.known_facts);
        } else if payload["profile"].is_object() {
            payload["profile"]["knownFacts"] = json!(fields.known_facts);
        } else {
            payload["knownFacts"] = json!(fields.known_facts);
        }
    }
    Ok(payload)
}

fn save_profile(
    connection: &mut Connection,
    input: &SaveBranchNpcProfileInput,
) -> Result<BranchNpcProfileDto, String> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启人物编辑事务失败：{error}"))?;
    let npc = load_npc(
        &transaction,
        input.worldbook_id,
        input.branch_id,
        &input.entity_key,
    )?;
    if npc.active_branch_id != Some(input.branch_id) {
        return Err("只能编辑当前活动时间线的人物，请重新打开设定".into());
    }
    if npc.head_node_id != input.expected_head_node_id || revision(&npc) != input.revision {
        return Err("剧情或人物资料已变化，本次没有覆盖；请重新打开设定".into());
    }
    let current = dto(&transaction, &npc)?;
    let payload = prepare_payload(&npc, &current, &input.fields)?;
    for anchor in task_clue_anchors(&transaction, &npc)? {
        let previous = current
            .fields
            .known_facts
            .iter()
            .find(|fact| fact.trim().contains(&anchor));
        let next = input
            .fields
            .known_facts
            .iter()
            .find(|fact| fact.trim().contains(&anchor));
        if previous.is_some() && previous != next {
            return Err(
                "新增或重排知识不能替换尚未完成任务所依赖的原线索，请保留其优先匹配内容".into(),
            );
        }
    }
    if payload != npc.payload {
        let serialized = serde_json::to_string(&payload).map_err(|_| "序列化人物设定失败")?;
        let changed=transaction.execute("UPDATE SimulationEntity SET payload=?1,updatedAt=CURRENT_TIMESTAMP WHERE id=?2 AND worldbookId=?3 AND branchId=?4 AND name=?5 AND payload=?6",
            params![serialized,npc.entity_id,npc.worldbook_id,npc.branch_id,npc.name,npc.payload_text]).map_err(|error|format!("保存人物设定失败：{error}"))?;
        if changed != 1 {
            return Err("人物资料已变化，请重新打开设定".into());
        }
        transaction.execute("INSERT INTO SimulationEntityState(entityId,worldbookId,branchId,nodeId,stateKind,stateLabel,payload,causedBy,createdAt) VALUES (?1,?2,?3,NULL,'PERSONALITY_EDIT','编辑本时间线 NPC 设定',?4,'AUTHOR_EDIT',CURRENT_TIMESTAMP)",
            params![npc.entity_id,npc.worldbook_id,npc.branch_id,serialized]).map_err(|error|format!("记录人物设定变更失败：{error}"))?;
    }
    let saved = read_profile(
        &transaction,
        input.worldbook_id,
        input.branch_id,
        &input.entity_key,
    )?;
    transaction
        .commit()
        .map_err(|error| format!("提交人物设定失败：{error}"))?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload() -> Value {
        json!({"actorId":2,"isPlayable":false,"role":"店员","biography":"熟悉柜台",
            "profile":{"personality":"谨慎","speechStyle":"简短","agenda":"照顾客人",
                "npcTraits":{"reactivity":0.3,"forgiveness":0.6,"otherTrait":"keep"},"secrets":["未公开经历"]},
            "knownFacts":["喜欢喝茶","仓库留有记录","有一把备用伞"],
            "npcState":{"anger":7,"successfulInteractions":3},"emotion":"平静"})
    }

    fn database() -> Connection {
        let connection = crate::db::model_test_database();
        connection.execute_batch(r#"INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'小镇','TEMPLATE_JSON','{"original":true}',1);
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(1,1,'main','主线',10),(2,1,'other','旧时间线',8),(3,1,'restored','读档时间线',10);
            INSERT INTO Actor(id,worldbookId,name,isPlayable,profile) VALUES(1,1,'玩家',1,'{}'),(2,1,'阿青',0,'{"template":true}');
            INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,payload) VALUES(10,1,1,'ACTOR','actor-1','玩家','{"isPlayable":true}');
            INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,payload) VALUES(1,1,11,10,'ACTOR_RELATION','{"npcRelationship":{"trust":33}}');
            INSERT INTO MemoryEntry(worldbookId,actorId,type,memoryKey,content) VALUES(1,2,'NPC_EPISODE','private-1','{"private":true}');"#).unwrap();
        for (id, branch_id) in [(11, 1), (21, 2)] {
            connection.execute("INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,payload) VALUES(?1,1,?2,'ACTOR','actor-2','阿青',?3)",
                params![id,branch_id,payload().to_string()]).unwrap();
        }
        connection
    }

    fn input(connection: &Connection) -> SaveBranchNpcProfileInput {
        let current = read_profile(connection, 1, 1, "actor-2").unwrap();
        SaveBranchNpcProfileInput {
            worldbook_id: 1,
            branch_id: 1,
            entity_key: "actor-2".into(),
            revision: current.revision,
            expected_head_node_id: current.expected_head_node_id,
            fields: current.fields,
        }
    }

    fn raw_payload(connection: &Connection, branch: i64) -> Value {
        let text:String=connection.query_row("SELECT payload FROM SimulationEntity WHERE worldbookId=1 AND branchId=?1 AND entityKey='actor-2'",[branch],|row|row.get(0)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn add_task(
        connection: &Connection,
        status: &str,
        completed: Value,
        target: &str,
        anchor: &str,
    ) {
        let id = connection
            .query_row(
                "SELECT COALESCE(MAX(id),0)+1 FROM SimulationEntity",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap();
        let task = json!({"progression":{"version":1,"objectives":[{"id":"talk","kind":"TALK","targetKey":target,"requiredReplyText":anchor}],"completedObjectiveIds":completed}});
        connection.execute("INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(?1,1,1,'TASK',?2,'后续任务',?3,?4)",
            params![id,format!("task-{id}"),status,task.to_string()]).unwrap();
    }

    #[test]
    fn edit_updates_only_branch_profile_and_appends_full_snapshot_without_narrative() {
        let mut db = database();
        let original = raw_payload(&db, 1);
        let mut change = input(&db);
        change.fields.personality = "热情但细心".into();
        change.fields.speech_style = "口语自然".into();
        change.fields.agenda = "让读者舒服".into();
        change.fields.reactivity = 0.8;
        change.fields.known_facts.push("新得知柜台有热水".into());
        let result = save_profile(&mut db, &change).unwrap();
        let after = raw_payload(&db, 1);
        assert_eq!(result.fields, change.fields);
        assert_ne!(result.revision, change.revision);
        assert_eq!(after["npcState"], original["npcState"]);
        assert_eq!(after["emotion"], original["emotion"]);
        assert_eq!(after["profile"]["secrets"], original["profile"]["secrets"]);
        assert_eq!(after["profile"]["npcTraits"]["otherTrait"], "keep");
        assert_eq!(raw_payload(&db, 2), original);
        for (sql, expected) in [
            (
                "SELECT profile FROM Actor WHERE id=2",
                json!({"template":true}),
            ),
            (
                "SELECT rawDefinition FROM Worldbook WHERE id=1",
                json!({"original":true}),
            ),
            (
                "SELECT payload FROM SimulationRelation WHERE relationType='ACTOR_RELATION'",
                json!({"npcRelationship":{"trust":33}}),
            ),
            (
                "SELECT content FROM MemoryEntry WHERE memoryKey='private-1'",
                json!({"private":true}),
            ),
        ] {
            let raw: String = db.query_row(sql, [], |row| row.get(0)).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), expected);
        }
        let snapshot:(String,Option<i64>,String)=db.query_row("SELECT payload,nodeId,causedBy FROM SimulationEntityState WHERE entityId=11 AND stateKind='PERSONALITY_EDIT'",[],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&snapshot.0).unwrap(), after);
        assert_eq!(snapshot.1, None);
        assert_eq!(snapshot.2, "AUTHOR_EDIT");
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM NarrativeNode", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row(
                "SELECT headNodeId FROM NarrativeBranch WHERE id=1",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            10
        );
    }

    #[test]
    fn stale_head_payload_name_and_inactive_branch_reject_without_side_effects() {
        for sql in ["UPDATE NarrativeBranch SET headNodeId=11 WHERE id=1",
            "UPDATE SimulationEntity SET payload=json_set(payload,'$.npcState.anger',8) WHERE id=11",
            "UPDATE SimulationEntity SET name='新名字' WHERE id=11", "UPDATE Worldbook SET activeBranchId=2 WHERE id=1"] {
            let mut db=database();let mut change=input(&db);change.fields.agenda="新动机".into();db.execute_batch(sql).unwrap();
            let before=raw_payload(&db,1);assert!(save_profile(&mut db,&change).is_err());assert_eq!(raw_payload(&db,1),before);
            assert_eq!(db.query_row("SELECT COUNT(*) FROM SimulationEntityState",[],|row|row.get::<_,i64>(0)).unwrap(),0);
        }
    }

    #[test]
    fn future_talk_locks_whole_owned_fact_but_allows_unrelated_edits_and_index_moves() {
        for nested in [false, true] {
            let mut db = database();
            if nested {
                db.execute("UPDATE SimulationEntity SET payload=json_remove(json_set(payload,'$.profile.knownFacts',json_extract(payload,'$.knownFacts')),'$.knownFacts') WHERE id=11",[]).unwrap();
            }
            add_task(&db, "OPEN", json!([]), "actor-2", "仓库");
            add_task(&db, "LOCKED", json!([]), "actor-2", "仓库");
            add_task(&db, "COMPLETED", json!([]), "actor-2", "备用伞");
            add_task(&db, "ACTIVE", json!(["talk"]), "actor-2", "喜欢喝茶");
            let dto = read_profile(&db, 1, 1, "actor-2").unwrap();
            assert_eq!(dto.locked_fact_indices, vec![1]);
            let mut change = input(&db);
            change.fields.known_facts[1] = "仓库没有记录".into();
            assert!(save_profile(&mut db, &change)
                .unwrap_err()
                .contains("不能删除或改写"));
            let mut change = input(&db);
            change.fields.known_facts = vec!["仓库留有记录".into(), "新知道楼下有水".into()];
            let result = save_profile(&mut db, &change).unwrap();
            assert_eq!(result.locked_fact_indices, vec![0]);
            assert_eq!(raw_payload(&db, 1).get("knownFacts").is_none(), nested);
        }
    }

    #[test]
    fn added_or_reordered_match_cannot_shadow_a_pending_clue_and_new_locks_are_rechecked() {
        let mut db = database();
        let mut change = input(&db);
        add_task(&db, "LOCKED", json!([]), "actor-2", "仓库");
        change.fields.known_facts[0] = "仓库记录已经销毁".into();
        assert!(save_profile(&mut db, &change)
            .unwrap_err()
            .contains("优先匹配"));
        let mut change = input(&db);
        change.fields.known_facts.remove(1);
        assert!(save_profile(&mut db, &change)
            .unwrap_err()
            .contains("不能删除或改写"));
        assert_eq!(raw_payload(&db, 1), payload());
    }

    #[test]
    fn root_knowledge_has_precedence_and_unrelated_owners_or_branches_do_not_lock_it() {
        let mut db = database();
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.profile.knownFacts',json('[\"嵌套柜台事实\"]')) WHERE id=11",[]).unwrap();
        add_task(&db, "OPEN", json!([]), "actor-other", "仓库");
        add_task(&db, "OPEN", json!([]), "actor-2", "嵌套柜台");
        let id = db
            .query_row("SELECT MAX(id) FROM SimulationEntity", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        db.execute("UPDATE SimulationEntity SET branchId=2 WHERE id=?1", [id])
            .unwrap();
        let dto = read_profile(&db, 1, 1, "actor-2").unwrap();
        assert!(dto.locked_fact_indices.is_empty());
        assert_eq!(dto.fields.known_facts, input(&db).fields.known_facts);
        let mut change = input(&db);
        change.fields.known_facts = vec!["只更新根级知识".into()];
        save_profile(&mut db, &change).unwrap();
        assert_eq!(
            raw_payload(&db, 1)["profile"]["knownFacts"],
            json!(["嵌套柜台事实"])
        );
    }

    #[test]
    fn complex_legacy_fields_are_read_only_and_not_erased_by_other_edits() {
        let mut db = database();
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.knownFacts',json('{\"private\":\"旧结构\"}'),'$.profile.agenda',json('{\"goal\":\"旧议程\"}'),'$.profile.npcTraits.reactivity',json('{\"curve\":[1,2]}')) WHERE id=11",[]).unwrap();
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.personality',json('{\"legacyTraits\":[\"旧复杂人格\"]}')) WHERE id=11",[]).unwrap();
        let before = raw_payload(&db, 1);
        let dto = read_profile(&db, 1, 1, "actor-2").unwrap();
        for key in ["knownFacts", "agenda", "reactivity"] {
            assert!(dto.read_only_fields.contains(&key.to_string()));
        }
        assert!(dto.fields.known_facts.is_empty());
        assert_eq!(dto.fields.agenda, "");
        assert_eq!(dto.fields.reactivity, 0.5);
        let mut change = input(&db);
        change.fields.speech_style = "温和".into();
        change.fields.personality = "谨慎而温和".into();
        save_profile(&mut db, &change).unwrap();
        let after = raw_payload(&db, 1);
        for path in [
            "/personality",
            "/knownFacts",
            "/profile/agenda",
            "/profile/npcTraits/reactivity",
        ] {
            assert_eq!(after.pointer(path), before.pointer(path));
        }
        let mut change = input(&db);
        change.fields.known_facts = vec!["不能替换旧复杂对象".into()];
        assert!(save_profile(&mut db, &change).unwrap_err().contains("只读"));
    }

    #[test]
    fn invalid_fields_player_targets_and_unknown_input_fields_are_rejected() {
        let mut db = database();
        assert!(read_profile(&db, 1, 1, "actor-1")
            .unwrap_err()
            .contains("主控角色"));
        assert!(read_profile(&db, 2, 1, "actor-2").is_err());
        for bad in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            let mut change = input(&db);
            change.fields.forgiveness = bad;
            assert!(save_profile(&mut db, &change).is_err());
        }
        for facts in [
            vec!["".into()],
            vec!["多行\n事实".into()],
            vec!["相同".into(), " 相同 ".into()],
            vec!["字".repeat(513)],
            vec!["一条".into(); 65],
        ] {
            let mut change = input(&db);
            change.fields.known_facts = facts;
            assert!(save_profile(&mut db, &change).is_err());
        }
        let mut fields = serde_json::to_value(input(&db).fields).unwrap();
        fields["npcState"] = json!({"anger":0});
        assert!(serde_json::from_value::<BranchNpcProfileFields>(fields).is_err());
        assert_eq!(raw_payload(&db, 1), payload());
    }

    #[test]
    fn edited_profile_and_manual_audit_survive_actual_graph_snapshot_restore() {
        let mut db = database();
        let mut change = input(&db);
        change.fields.personality = "细心而热情".into();
        change.fields.known_facts.push("桌角放着一本新书".into());
        save_profile(&mut db, &change).unwrap();
        let edited = raw_payload(&db, 1);
        let entities = crate::commands::state_machine::graph::load_entities(&db, 1, 1).unwrap();
        let state_payload: String = db
            .query_row(
                "SELECT payload FROM SimulationEntityState WHERE entityId=11",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let snapshot=json!({"entities":entities,"relations":[],"entityStates":[{"entityId":11,"nodeId":null,"stateKind":"PERSONALITY_EDIT","payload":serde_json::from_str::<Value>(&state_payload).unwrap(),"causedBy":"AUTHOR_EDIT"}]}).to_string();
        super::super::branch::restore_graph_snapshot_to_branch(&db, 1, 3, Some(&snapshot)).unwrap();
        let restored = read_profile(&db, 1, 3, "actor-2").unwrap();
        assert_eq!(restored.fields, change.fields);
        assert_eq!(raw_payload(&db, 3), edited);
        assert_eq!(raw_payload(&db, 2), payload());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM SimulationEntityState WHERE branchId=3 AND stateKind='PERSONALITY_EDIT' AND nodeId IS NULL",[],|row|row.get::<_,i64>(0)).unwrap(),1);
        let mut inactive = SaveBranchNpcProfileInput {
            worldbook_id: 1,
            branch_id: 3,
            entity_key: "actor-2".into(),
            revision: restored.revision,
            expected_head_node_id: restored.expected_head_node_id,
            fields: restored.fields,
        };
        inactive.fields.agenda = "后续编辑".into();
        assert!(save_profile(&mut db, &inactive)
            .unwrap_err()
            .contains("活动时间线"));
    }
}
