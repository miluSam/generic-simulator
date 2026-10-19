//! 事件表 SimulationEvent：与叙事节点同事务写入、按分支隔离；分支派生时随图谱快照复制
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
