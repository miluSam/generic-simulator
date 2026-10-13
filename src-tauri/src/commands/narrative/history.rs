use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{
        NarrativeChoiceDto, NarrativeNodePageDto, NarrativeNodeSummaryDto, NarrativeTurnOutcome,
    },
};

/// Only the host's committed planning receipt marks a no-op. Model output,
/// error hints and a bare outcome string never establish action execution.
fn saved_turn_outcome(planning: Option<&str>) -> NarrativeTurnOutcome {
    let planning = planning
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .unwrap_or_default();
    let fallback = &planning["mechanicalFallback"];
    let review = &planning["mechanicalReview"];
    if fallback["source"] == "LOCAL_MECHANICAL_REVIEW_FALLBACK"
        && fallback["actionCompleted"] == false
        && fallback["objectiveEvidence"] == false
        && review["accepted"] == false
        && review["fallback"] == true
    {
        NarrativeTurnOutcome::NotExecuted
    } else {
        NarrativeTurnOutcome::Completed
    }
}

#[tauri::command]
pub fn list_narrative_node_page(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: Option<i64>,
    before_node_id: Option<i64>,
    limit: Option<i64>,
) -> Result<NarrativeNodePageDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let branch_id = super::resolve_branch_id(&connection, worldbook_id, branch_id)?;
    load_narrative_node_page(
        &connection,
        worldbook_id,
        branch_id,
        before_node_id,
        limit.unwrap_or(50),
    )
}

pub(super) fn load_narrative_node_page(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    before_node_id: Option<i64>,
    limit: i64,
) -> Result<NarrativeNodePageDto, String> {
    let valid_scope: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM NarrativeBranch b JOIN Worldbook w ON w.id = b.worldbookId WHERE b.id = ?1 AND b.worldbookId = ?2)",
        params![branch_id, worldbook_id], |row| row.get(0),
    ).map_err(|error| format!("读取剧情历史范围失败：{error}"))?;
    if !valid_scope {
        return Err("剧情时间线不存在或不属于当前世界".into());
    }
    let before_created_at = if let Some(id) = before_node_id {
        Some(connection.query_row(
            "SELECT createdAt FROM NarrativeNode WHERE id = ?1 AND worldbookId = ?2 AND branchId = ?3",
            params![id, worldbook_id, branch_id], |row| row.get::<_, String>(0),
        ).optional().map_err(|error| format!("读取剧情历史游标失败：{error}"))?
            .ok_or_else(|| "历史游标不属于当前时间线，请重新加载剧情".to_string())?)
    } else {
        None
    };
    let limit = limit.clamp(1, 100);
    let mut statement = connection.prepare(r#"
        SELECT nn.id, nn.worldbookId, nn.branchId, nn.nodeType, nn.mode,
            json_extract(ns.structured, '$.currentScene'), json_extract(ns.structured, '$.currentTask'),
            COALESCE(ns.prose, nn.inputText, ''), nn.selectedChoice, nn.inputText, nn.choiceSet,
            nn.createdAt, json_extract(nn.planningData, '$.progress'), nn.planningData
        FROM NarrativeNode nn LEFT JOIN NarrativeSegment ns ON ns.nodeId = nn.id
        WHERE nn.worldbookId = ?1 AND nn.branchId = ?2
            AND (?3 IS NULL OR nn.createdAt < ?4 OR (nn.createdAt = ?4 AND nn.id < ?3))
        ORDER BY nn.createdAt DESC, nn.id DESC LIMIT ?5
    "#).map_err(|error| format!("准备叙事历史查询失败：{error}"))?;
    let mut nodes = statement
        .query_map(
            params![
                worldbook_id,
                branch_id,
                before_node_id,
                before_created_at,
                limit + 1
            ],
            |row| {
                Ok(NarrativeNodeSummaryDto {
                    id: row.get(0)?,
                    outcome: saved_turn_outcome(row.get::<_, Option<String>>(13)?.as_deref()),
                    worldbook_id: row.get(1)?,
                    branch_id: row.get(2)?,
                    node_type: row.get(3)?,
                    mode: row.get(4)?,
                    current_scene: row.get(5)?,
                    current_task: row.get(6)?,
                    prose_preview: row.get(7)?,
                    selected_choice: row.get(8)?,
                    input_text: row.get(9)?,
                    choice_set: row
                        .get::<_, Option<String>>(10)?
                        .and_then(|raw| serde_json::from_str::<Vec<NarrativeChoiceDto>>(&raw).ok())
                        .unwrap_or_default(),
                    created_at: row.get(11)?,
                    progress: row
                        .get::<_, Option<String>>(12)?
                        .and_then(|raw| serde_json::from_str(&raw).ok()),
                })
            },
        )
        .map_err(|error| format!("执行叙事历史查询失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取叙事历史失败：{error}"))?;
    let has_more = nodes.len() > limit as usize;
    nodes.truncate(limit as usize);
    let next_before_node_id = if has_more {
        nodes.last().map(|node| node.id)
    } else {
        None
    };
    Ok(NarrativeNodePageDto {
        worldbook_id,
        branch_id,
        nodes,
        next_before_node_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database() -> Connection {
        let connection = crate::db::open_ephemeral_database().unwrap();
        connection.execute_batch(r#"
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'甲','TEMPLATE_JSON','{}'),(2,'乙','TEMPLATE_JSON','{}');
            INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(10,1,'main','主线'),(11,1,'other','另线'),(20,2,'main','异世界'),(12,1,'empty','空线');
        "#).unwrap();
        connection
    }
    fn insert(connection: &Connection, id: i64, world: i64, branch: i64, timestamp: &str) {
        connection.execute("INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,inputText,choiceSet,createdAt) VALUES(?1,?2,?3,'TURN','DIALOGUE','原始输入','[]',?4)",
            params![id, world, branch, timestamp]).unwrap();
        connection
            .execute(
                "INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(?1,?2,'{}')",
                params![id, format!("第{id}轮完整正文{}", "长段落。".repeat(400))],
            )
            .unwrap();
    }
    #[test]
    fn pages_more_than_one_hundred_nodes_with_equal_timestamps_and_full_prose() {
        let connection = database();
        for id in 1..=237 {
            insert(&connection, id, 1, 10, "2026-10-11 12:00:00");
        }
        assert_eq!(
            load_narrative_node_page(&connection, 1, 10, None, 1000)
                .unwrap()
                .nodes
                .len(),
            100
        );
        let mut ids = Vec::new();
        let mut cursor = None;
        loop {
            let page = load_narrative_node_page(&connection, 1, 10, cursor, 100).unwrap();
            assert!(page.nodes.len() <= 100);
            assert!(page
                .nodes
                .iter()
                .all(|node| node.prose_preview.chars().count() > 1500));
            ids.extend(page.nodes.iter().map(|node| node.id));
            cursor = page.next_before_node_id;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(ids, (1..=237).rev().collect::<Vec<_>>());
    }
    #[test]
    fn orders_by_timestamp_then_id_without_skipping_after_concurrent_append() {
        let connection = database();
        insert(&connection, 8, 1, 10, "2026-10-10 12:00:00");
        insert(&connection, 3, 1, 10, "2026-10-11 12:00:00");
        insert(&connection, 4, 1, 10, "2026-10-11 12:00:00");
        let first = load_narrative_node_page(&connection, 1, 10, None, 1).unwrap();
        assert_eq!(first.nodes[0].id, 4);
        insert(&connection, 9, 1, 10, "2026-10-12 12:00:00");
        insert(&connection, 10, 1, 10, "2026-10-11 12:00:00");
        let rest =
            load_narrative_node_page(&connection, 1, 10, first.next_before_node_id, 100).unwrap();
        assert_eq!(
            rest.nodes.iter().map(|node| node.id).collect::<Vec<_>>(),
            vec![3, 8]
        );
        assert!(rest.next_before_node_id.is_none());
        assert_eq!(
            load_narrative_node_page(&connection, 1, 10, None, 1)
                .unwrap()
                .nodes[0]
                .id,
            9
        );
    }
    #[test]
    fn rejects_cross_branch_world_and_missing_cursors_and_returns_empty_pages() {
        let connection = database();
        insert(&connection, 1, 1, 10, "2026-10-11 12:00:00");
        insert(&connection, 2, 1, 11, "2026-10-11 12:00:00");
        insert(&connection, 3, 2, 20, "2026-10-11 12:00:00");
        for cursor in [2, 3, 999, -1] {
            assert!(load_narrative_node_page(&connection, 1, 10, Some(cursor), 50).is_err());
        }
        assert!(load_narrative_node_page(&connection, 2, 10, None, 50).is_err());
        for (branch, cursor) in [(10, Some(1)), (12, None)] {
            let page = load_narrative_node_page(&connection, 1, branch, cursor, 50).unwrap();
            assert!(page.nodes.is_empty());
            assert!(page.next_before_node_id.is_none());
        }
    }

    #[test]
    fn history_outcome_uses_only_the_committed_host_fallback_receipt() {
        use serde_json::json;

        let connection = database();
        let fallback = json!({"source":"LOCAL_MECHANICAL_REVIEW_FALLBACK",
            "actionCompleted":false,"objectiveEvidence":false});
        let review = json!({"accepted":false,"fallback":true});
        let cases = [
            // Old ordinary nodes, unchanged observations, and completed NPC
            // interaction with a classification fallback remain completed.
            (None, NarrativeTurnOutcome::Completed),
            (
                Some(json!({"outcome":"COMPLETED","progress":{"changes":[]}})),
                NarrativeTurnOutcome::Completed,
            ),
            (
                Some(
                    json!({"errorType":"NPC_STIMULUS_FALLBACK","errorMessage":"classification unavailable"}),
                ),
                NarrativeTurnOutcome::Completed,
            ),
            // Both old and new host records derive the same persisted result.
            (
                Some(json!({"mechanicalFallback":fallback,"mechanicalReview":review})),
                NarrativeTurnOutcome::NotExecuted,
            ),
            (
                Some(
                    json!({"outcome":"NOT_EXECUTED","mechanicalFallback":fallback,"mechanicalReview":review}),
                ),
                NarrativeTurnOutcome::NotExecuted,
            ),
            // A conflicting redundant string cannot override local evidence.
            (
                Some(
                    json!({"outcome":"COMPLETED","mechanicalFallback":fallback,"mechanicalReview":review}),
                ),
                NarrativeTurnOutcome::NotExecuted,
            ),
            // Arbitrary writer fields or a partial/lookalike receipt are not
            // evidence that the host selected its mechanical no-op path.
            (
                Some(json!({"outcome":"NOT_EXECUTED","modelName":"local-mechanical-fallback"})),
                NarrativeTurnOutcome::Completed,
            ),
            (
                Some(
                    json!({"modelOutput":{"mechanicalFallback":fallback,"mechanicalReview":review}}),
                ),
                NarrativeTurnOutcome::Completed,
            ),
            (
                Some(json!({"mechanicalFallback":fallback})),
                NarrativeTurnOutcome::Completed,
            ),
            (
                Some(
                    json!({"mechanicalFallback":fallback,"mechanicalReview":{"accepted":true,"fallback":false}}),
                ),
                NarrativeTurnOutcome::Completed,
            ),
            (
                Some(
                    json!({"mechanicalFallback":{"source":"LOCAL_MECHANICAL_REVIEW_FALLBACK","actionCompleted":"false","objectiveEvidence":false},"mechanicalReview":review}),
                ),
                NarrativeTurnOutcome::Completed,
            ),
        ];
        for (index, (planning, _)) in cases.iter().enumerate() {
            let id = index as i64 + 1;
            insert(&connection, id, 1, 10, "2026-10-13 12:00:00");
            connection
                .execute(
                    "UPDATE NarrativeNode SET planningData=?1 WHERE id=?2",
                    params![planning.as_ref().map(|value| value.to_string()), id],
                )
                .unwrap();
            // Even a full model-authored marker in the segment is ignored.
            connection.execute("UPDATE NarrativeSegment SET structured=?1 WHERE nodeId=?2",
                params![json!({"outcome":"NOT_EXECUTED","mechanicalFallback":fallback,"mechanicalReview":review}).to_string(),id]).unwrap();
        }
        let page = load_narrative_node_page(&connection, 1, 10, None, 50).unwrap();
        for node in page.nodes {
            assert_eq!(
                node.outcome,
                cases[node.id as usize - 1].1,
                "node {}",
                node.id
            );
            let value = serde_json::to_value(&node).unwrap();
            assert_eq!(
                value["outcome"],
                serde_json::to_value(node.outcome).unwrap()
            );
        }
        assert_eq!(
            saved_turn_outcome(Some("not-json")),
            NarrativeTurnOutcome::Completed
        );
    }
}
