//! 事件表 SimulationEvent、世界定义 WorldModel 与章节 WorldChapter：事件与章节按分支隔离、分支派生时随图谱快照复制
//! （commands/state_machine/branch.rs）。事件用实体 key 记录，复制时不换算 id。
use rusqlite::{params, Connection};
use serde_json::Value;

use super::Event;

/// 在本分支末尾追加事件，序号接着已有的往后排。
pub(crate) fn append_events(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    node_id: Option<i64>,
    events: &[Event],
) -> Result<(), String> {
    let mut seq: i64 = connection
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM SimulationEvent WHERE worldbookId=?1 AND branchId=?2",
            params![worldbook_id, branch_id],
            |row| row.get(0),
        )
        .map_err(|_| "读取事件序号失败")?;
    for event in events {
        seq += 1;
        let payload = serde_json::to_value(event).map_err(|_| "序列化事件失败")?;
        let kind = payload["kind"].as_str().unwrap_or_default().to_string();
        connection
            .execute(
                "INSERT INTO SimulationEvent(worldbookId,branchId,nodeId,seq,kind,payload) VALUES(?1,?2,?3,?4,?5,?6)",
                params![worldbook_id, branch_id, node_id, seq, kind, payload.to_string()],
            )
            .map_err(|_| "保存事件失败")?;
    }
    Ok(())
}

/// 本分支的全部事件，按顺序。
pub(crate) fn load_events(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Vec<Event>, String> {
    let mut statement = connection
        .prepare("SELECT payload FROM SimulationEvent WHERE worldbookId=?1 AND branchId=?2 ORDER BY seq")
        .map_err(|_| "读取事件失败")?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| row.get::<_, String>(0))
        .map_err(|_| "读取事件失败")?;
    rows.map(|row| {
        let text = row.map_err(|_| "读取事件失败")?;
        serde_json::from_str(&text).map_err(|_| "事件格式无效".to_string())
    })
    .collect()
}

/// 分支快照里的事件：原样带出（含节点与序号）。
pub(crate) fn snapshot_events(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Value, String> {
    let mut statement = connection
        .prepare("SELECT nodeId, seq, payload FROM SimulationEvent WHERE worldbookId=?1 AND branchId=?2 ORDER BY seq")
        .map_err(|_| "读取事件快照失败")?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(serde_json::json!({
                "nodeId": row.get::<_, Option<i64>>(0)?,
                "seq": row.get::<_, i64>(1)?,
                "payload": row.get::<_, String>(2)?,
            }))
        })
        .map_err(|_| "读取事件快照失败")?;
    Ok(Value::Array(rows.collect::<Result<Vec<_>, _>>().map_err(|_| "读取事件快照失败")?))
}

/// 从快照恢复事件到目标分支；校验每条都能解析。
pub(crate) fn restore_events(connection: &Connection, worldbook_id: i64, branch_id: i64, events: Option<&Value>) -> Result<(), String> {
    for entry in events.and_then(Value::as_array).into_iter().flatten() {
        let text = entry["payload"].as_str().ok_or("事件快照缺少内容")?;
        let event: Event = serde_json::from_str(text).map_err(|_| "事件快照格式无效")?;
        let kind = serde_json::to_value(&event).map_err(|_| "事件快照格式无效")?["kind"].as_str().unwrap_or_default().to_string();
        connection
            .execute(
                "INSERT INTO SimulationEvent(worldbookId,branchId,nodeId,seq,kind,payload) VALUES(?1,?2,?3,?4,?5,?6)",
                params![worldbook_id, branch_id, entry["nodeId"].as_i64(), entry["seq"].as_i64().ok_or("事件快照缺少序号")?, kind, text],
            )
            .map_err(|_| "恢复事件失败")?;
    }
    Ok(())
}

/// 新模型世界的定义（建世界时写一次）；有这一行就是新模型世界。
pub(crate) fn save_definition(connection: &Connection, worldbook_id: i64, definition: &Value, review_call_id: Option<i64>) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO WorldModel(worldbookId,definition,reviewCallId) VALUES(?1,?2,?3)",
            params![worldbook_id, definition.to_string(), review_call_id],
        )
        .map_err(|_| "保存世界模型失败".to_string())?;
    Ok(())
}

pub(crate) fn load_definition(connection: &Connection, worldbook_id: i64) -> Result<Option<Value>, String> {
    use rusqlite::OptionalExtension;
    let text: Option<String> = connection
        .query_row("SELECT definition FROM WorldModel WHERE worldbookId=?1", [worldbook_id], |row| row.get(0))
        .optional()
        .map_err(|_| "读取世界模型失败")?;
    text.map(|text| serde_json::from_str(&text).map_err(|_| "世界模型格式无效".to_string())).transpose()
}

pub(crate) fn is_model_world(connection: &Connection, worldbook_id: i64) -> bool {
    connection
        .query_row("SELECT 1 FROM WorldModel WHERE worldbookId=?1", [worldbook_id], |_| Ok(()))
        .is_ok()
}

/// 在本分支末尾追加一章
pub(crate) fn append_chapter(connection: &Connection, worldbook_id: i64, branch_id: i64, chapter: &Value, status: &str, starts: (usize, usize)) -> Result<i64, String> {
    let seq: i64 = connection
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2",
            params![worldbook_id, branch_id],
            |row| row.get(0),
        )
        .map_err(|_| "读取章节序号失败")?;
    connection
        .execute(
            "INSERT INTO WorldChapter(worldbookId,branchId,seq,chapter,status,startEvent,startTurn) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![worldbook_id, branch_id, seq, chapter.to_string(), status, starts.0 as i64, starts.1 as i64],
        )
        .map_err(|_| "保存章节失败")?;
    Ok(seq)
}

/// 按玩家想法改写本分支当前正在进行的章节：保持最新 ACTIVE 章节的 seq 不变，起点推进到改道此刻的事件数与回合数。
pub(crate) fn replace_active_chapter(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    chapter: &Value,
    starts: (usize, usize),
) -> Result<i64, String> {
    let seq: i64 = connection
        .query_row(
            "SELECT seq FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2 AND status='ACTIVE' ORDER BY seq DESC LIMIT 1",
            params![worldbook_id, branch_id],
            |row| row.get(0),
        )
        .map_err(|_| "当前没有进行中的章节可改写")?;
    let updated = connection
        .execute(
            "UPDATE WorldChapter SET chapter=?3, status='ACTIVE', startEvent=?4, startTurn=?5 WHERE worldbookId=?1 AND branchId=?2 AND seq=?6",
            params![worldbook_id, branch_id, chapter.to_string(), starts.0 as i64, starts.1 as i64, seq],
        )
        .map_err(|_| "保存改写后的章节失败")?;
    if updated == 0 {
        return Err("保存改写后的章节失败".into());
    }
    Ok(seq)
}

/// 存下的一章：序号、章节、状态，以及它从第几个事件、第几个回合开始（之前的属于前面的章节）
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StoredChapter {
    pub seq: i64,
    pub chapter: Value,
    pub status: String,
    pub start_event: usize,
    pub start_turn: usize,
}

/// 本分支的全部章节，按顺序
pub(crate) fn load_chapters(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Vec<StoredChapter>, String> {
    let mut statement = connection
        .prepare("SELECT seq, chapter, status, startEvent, startTurn FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2 ORDER BY seq")
        .map_err(|_| "读取章节失败")?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?, row.get::<_, i64>(4)?)))
        .map_err(|_| "读取章节失败")?;
    rows.map(|row| {
        let (seq, text, status, start_event, start_turn) = row.map_err(|_| "读取章节失败")?;
        Ok(StoredChapter { seq, chapter: serde_json::from_str(&text).map_err(|_| "章节格式无效")?, status,
            start_event: start_event.max(0) as usize, start_turn: start_turn.max(0) as usize })
    })
    .collect()
}

pub(crate) fn snapshot_chapters(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Value, String> {
    let chapters = load_chapters(connection, worldbook_id, branch_id)?;
    Ok(Value::Array(chapters.into_iter().map(|stored| serde_json::json!({"seq": stored.seq, "chapter": stored.chapter, "status": stored.status,
        "startEvent": stored.start_event, "startTurn": stored.start_turn})).collect()))
}

pub(crate) fn restore_chapters(connection: &Connection, worldbook_id: i64, branch_id: i64, chapters: Option<&Value>) -> Result<(), String> {
    for entry in chapters.and_then(Value::as_array).into_iter().flatten() {
        let seq = entry["seq"].as_i64().ok_or("章节快照缺少序号")?;
        let status = entry["status"].as_str().ok_or("章节快照缺少状态")?;
        if !entry["chapter"].is_object() {
            return Err("章节快照格式无效".into());
        }
        // 第 4 阶段的快照没有起点：那时只有第一章，从 0 开始
        let (start_event, start_turn) = (entry["startEvent"].as_i64().unwrap_or(0), entry["startTurn"].as_i64().unwrap_or(0));
        connection
            .execute(
                "INSERT INTO WorldChapter(worldbookId,branchId,seq,chapter,status,startEvent,startTurn) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![worldbook_id, branch_id, seq, entry["chapter"].to_string(), status, start_event, start_turn],
            )
            .map_err(|_| "恢复章节失败")?;
    }
    Ok(())
}

/// 一个游玩回合（第 4 阶段）
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Turn {
    pub id: i64,
    pub seq: i64,
    pub input_text: Option<String>,
    pub action_id: Option<String>,
    pub narration: Option<String>,
    pub result: Value,
}

/// 追加一个回合及其事件（调用方在同一事务里）
pub(crate) fn append_turn(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    input_text: Option<&str>,
    action_id: Option<&str>,
    narration: Option<&str>,
    result: &Value,
    events: &[Event],
) -> Result<i64, String> {
    let seq: i64 = connection
        .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM WorldTurn WHERE worldbookId=?1 AND branchId=?2", params![worldbook_id, branch_id], |row| row.get(0))
        .map_err(|_| "读取回合序号失败")?;
    connection
        .execute(
            "INSERT INTO WorldTurn(worldbookId,branchId,seq,inputText,actionId,narration,result) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![worldbook_id, branch_id, seq, input_text, action_id, narration, result.to_string()],
        )
        .map_err(|_| "保存回合失败")?;
    let id = connection.last_insert_rowid();
    append_events(connection, worldbook_id, branch_id, Some(id), events)?;
    Ok(id)
}

pub(crate) fn load_turns(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Vec<Turn>, String> {
    let mut statement = connection
        .prepare("SELECT id, seq, inputText, actionId, narration, result FROM WorldTurn WHERE worldbookId=?1 AND branchId=?2 ORDER BY seq")
        .map_err(|_| "读取回合失败")?;
    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| Ok(Turn {
            id: row.get(0)?, seq: row.get(1)?, input_text: row.get(2)?, action_id: row.get(3)?, narration: row.get(4)?,
            result: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or(Value::Array(Vec::new())),
        }))
        .map_err(|_| "读取回合失败")?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|_| "读取回合失败".to_string())
}

pub(crate) fn snapshot_turns(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<Value, String> {
    Ok(Value::Array(load_turns(connection, worldbook_id, branch_id)?.into_iter().map(|turn| serde_json::json!({
        "id": turn.id, "seq": turn.seq, "inputText": turn.input_text, "actionId": turn.action_id, "narration": turn.narration, "result": turn.result,
    })).collect()))
}

/// 恢复回合到目标分支；事件里记的旧回合 id 换成新 id（事件先恢复，这里再改 nodeId）
pub(crate) fn restore_turns(connection: &Connection, worldbook_id: i64, branch_id: i64, turns: Option<&Value>) -> Result<(), String> {
    for entry in turns.and_then(Value::as_array).into_iter().flatten() {
        let seq = entry["seq"].as_i64().ok_or("回合快照缺少序号")?;
        connection
            .execute(
                "INSERT INTO WorldTurn(worldbookId,branchId,seq,inputText,actionId,narration,result) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![worldbook_id, branch_id, seq, entry["inputText"].as_str(), entry["actionId"].as_str(), entry["narration"].as_str(), entry["result"].to_string()],
            )
            .map_err(|_| "恢复回合失败")?;
        if let Some(old) = entry["id"].as_i64() {
            connection
                .execute("UPDATE SimulationEvent SET nodeId=?1 WHERE worldbookId=?2 AND branchId=?3 AND nodeId=?4",
                    params![connection.last_insert_rowid(), worldbook_id, branch_id, old])
                .map_err(|_| "恢复回合失败")?;
        }
    }
    Ok(())
}
