use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use tauri::State;

use crate::{
    app_state::AppState,
    models::{EvalRunSummaryDto, RunWorldbookEvalInput},
};

#[tauri::command]
pub fn list_eval_runs(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<EvalRunSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let limit = limit.unwrap_or(20).clamp(1, 100);

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        er.id,
        COALESCE(es.name, '未命名评测集') AS suiteName,
        er.targetType,
        er.targetKey,
        er.totalCases,
        er.passedCases,
        er.status,
        er.createdAt
      FROM EvalRun er
      LEFT JOIN EvalSuite es ON es.id = er.suiteId
      ORDER BY er.createdAt DESC, er.id DESC
      LIMIT ?1
      "#,
        )
        .map_err(|error| format!("准备 Eval 查询失败：{error}"))?;

    let rows = statement
        .query_map(params![limit], |row| {
            Ok(EvalRunSummaryDto {
                id: row.get(0)?,
                suite_name: row.get(1)?,
                target_type: row.get(2)?,
                target_key: row.get(3)?,
                total_cases: row.get(4)?,
                passed_cases: row.get(5)?,
                status: row.get(6)?,
                created_at: row.get(7)?,
            })
        })
        .map_err(|error| format!("执行 Eval 查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取 Eval 列表失败：{error}"))
}

#[tauri::command]
pub fn run_worldbook_eval(
    state: State<'_, AppState>,
    input: RunWorldbookEvalInput,
) -> Result<EvalRunSummaryDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let branch_id = match input.branch_id {
        Some(id) => id,
        None => connection
            .query_row(
                r#"SELECT activeBranchId FROM Worldbook WHERE id = ?1 LIMIT 1"#,
                [input.worldbook_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map_err(|error| format!("读取世界活动分支失败：{error}"))?
            .flatten()
            .ok_or_else(|| "世界活动分支不存在".to_string())?,
    };

    let worldbook_name = connection
        .query_row(
            r#"SELECT name FROM Worldbook WHERE id = ?1 LIMIT 1"#,
            [input.worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界失败：{error}"))?
        .ok_or_else(|| "世界不存在".to_string())?;

    let target_key = format!("worldbook:{}:branch:{branch_id}", input.worldbook_id);
    let suite_name = format!("桌面回归 / {} / 分支 {}", worldbook_name, branch_id);

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启 Eval 事务失败：{error}"))?;

    let suite_id = ensure_eval_suite(&transaction, suite_name.as_str(), target_key.as_str())?;
    ensure_default_cases(&transaction, suite_id)?;

    transaction
    .execute(
      r#"
      INSERT INTO EvalRun (suiteId, targetType, targetKey, totalCases, passedCases, status, createdAt)
      VALUES (?1, 'PROJECT_BRANCH', ?2, 0, 0, 'RUNNING', CURRENT_TIMESTAMP)
      "#,
      params![suite_id, target_key.as_str()],
    )
    .map_err(|error| format!("创建 Eval 运行失败：{error}"))?;
    let run_id = transaction.last_insert_rowid();

    let cases = load_suite_cases(&transaction, suite_id)?;
    let mut passed_cases = 0_i64;
    for (case_id, case_name) in &cases {
        let (passed, raw_output) = evaluate_case(
            &transaction,
            input.worldbook_id,
            branch_id,
            case_name.as_str(),
        )?;
        if passed {
            passed_cases += 1;
        }
        transaction
            .execute(
                r#"
        INSERT INTO EvalRunItem (runId, caseId, status, rawOutput, verdict, createdAt)
        VALUES (?1, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP)
        "#,
                params![
                    run_id,
                    case_id,
                    if passed { "PASSED" } else { "FAILED" },
                    raw_output,
                    if passed { "通过" } else { "未通过" },
                ],
            )
            .map_err(|error| format!("写入 Eval 运行项失败：{error}"))?;
        transaction
      .execute(
        r#"
        INSERT INTO LlmCallLog (
          worldbookId, skillKey, skillVersion, modelName, providerName, skill, response, latencyMs, branchId, createdAt
        )
        VALUES (?1, 'eval.desktop_fallback', 1, 'deterministic-fallback', 'generic-simulator-desktop', ?2, ?3, 0, ?4, CURRENT_TIMESTAMP)
        "#,
        params![
          input.worldbook_id,
          case_name.as_str(),
          raw_output.as_str(),
          branch_id,
        ],
      )
      .map_err(|error| format!("写入 Eval 日志失败：{error}"))?;
    }

    transaction
        .execute(
            r#"
      UPDATE EvalRun
      SET totalCases = ?2, passedCases = ?3, status = ?4
      WHERE id = ?1
      "#,
            params![
                run_id,
                cases.len() as i64,
                passed_cases,
                if passed_cases == cases.len() as i64 {
                    "PASSED"
                } else {
                    "FAILED"
                },
            ],
        )
        .map_err(|error| format!("更新 Eval 运行结果失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交 Eval 事务失败：{error}"))?;

    get_eval_run_summary(&connection, run_id)
}

fn ensure_eval_suite(
    connection: &Connection,
    suite_name: &str,
    target_key: &str,
) -> Result<i64, String> {
    let existing = connection
    .query_row(
      r#"SELECT id FROM EvalSuite WHERE targetType = 'PROJECT_BRANCH' AND targetKey = ?1 LIMIT 1"#,
      [target_key],
      |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_err(|error| format!("检查 Eval 评测集失败：{error}"))?;

    if let Some(id) = existing {
        return Ok(id);
    }

    connection
        .execute(
            r#"
      INSERT INTO EvalSuite (name, targetType, targetKey, description, createdAt, updatedAt)
      VALUES (?1, 'PROJECT_BRANCH', ?2, '桌面端本地回归验收', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            params![suite_name, target_key],
        )
        .map_err(|error| format!("创建 Eval 评测集失败：{error}"))?;

    Ok(connection.last_insert_rowid())
}

fn ensure_default_cases(connection: &Connection, suite_id: i64) -> Result<(), String> {
    let count = connection
        .query_row(
            r#"SELECT COUNT(*) FROM EvalCase WHERE suiteId = ?1"#,
            [suite_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("读取 Eval 用例数量失败：{error}"))?;

    if count > 0 {
        return Ok(());
    }

    let cases = [
        ("worldbook_exists", "世界观存在"),
        ("playable_actor_exists", "主控角色存在"),
        ("narrative_exists", "存在叙事节点"),
        ("active_task_exists", "活动任务存在"),
    ];

    for (case_key, label) in cases {
        connection
            .execute(
                r#"
        INSERT INTO EvalCase (suiteId, name, inputPayload, expectedRules, createdAt, updatedAt)
        VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
        "#,
                params![
                    suite_id,
                    case_key,
                    json!({ "label": label }).to_string(),
                    json!({ "rule": label }).to_string(),
                ],
            )
            .map_err(|error| format!("创建 Eval 默认用例失败：{error}"))?;
    }

    Ok(())
}

fn load_suite_cases(connection: &Connection, suite_id: i64) -> Result<Vec<(i64, String)>, String> {
    let mut statement = connection
        .prepare(r#"SELECT id, name FROM EvalCase WHERE suiteId = ?1 ORDER BY id ASC"#)
        .map_err(|error| format!("准备 Eval 用例查询失败：{error}"))?;

    let rows = statement
        .query_map([suite_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| format!("执行 Eval 用例查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取 Eval 用例失败：{error}"))
}

fn evaluate_case(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    case_name: &str,
) -> Result<(bool, String), String> {
    match case_name {
        "worldbook_exists" => {
            let count = connection
                .query_row(
                    r#"SELECT COUNT(*) FROM Worldbook WHERE worldbookId = ?1"#,
                    [worldbook_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|error| format!("检查世界观失败：{error}"))?;
            Ok((count > 0, format!("世界观数量：{count}")))
        }
        "playable_actor_exists" => {
            let count = connection
                .query_row(
                    r#"SELECT COUNT(*) FROM Actor WHERE worldbookId = ?1 AND isPlayable = 1"#,
                    [worldbook_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|error| format!("检查主控角色失败：{error}"))?;
            Ok((count > 0, format!("主控角色数量：{count}")))
        }
        "narrative_exists" => {
            let count = connection
                .query_row(
                    r#"SELECT COUNT(*) FROM NarrativeNode WHERE worldbookId = ?1 AND branchId = ?2"#,
                    params![worldbook_id, branch_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|error| format!("检查叙事节点失败：{error}"))?;
            Ok((count > 0, format!("分支叙事节点数量：{count}")))
        }
        "active_task_exists" => {
            let task = connection
                .query_row(
                    r#"
          SELECT currentTask
          FROM SimulationState
          WHERE worldbookId = ?1 AND branchId = ?2
          ORDER BY createdAt DESC, id DESC
          LIMIT 1
          "#,
                    params![worldbook_id, branch_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map_err(|error| format!("检查活动任务失败：{error}"))?
                .flatten();
            let passed = task
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty());
            Ok((
                passed,
                format!("当前任务：{}", task.unwrap_or_else(|| "空".to_string())),
            ))
        }
        _ => Ok((false, "未知 Eval 用例".to_string())),
    }
}

fn get_eval_run_summary(connection: &Connection, run_id: i64) -> Result<EvalRunSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT
        er.id,
        COALESCE(es.name, '未命名评测集') AS suiteName,
        er.targetType,
        er.targetKey,
        er.totalCases,
        er.passedCases,
        er.status,
        er.createdAt
      FROM EvalRun er
      LEFT JOIN EvalSuite es ON es.id = er.suiteId
      WHERE er.id = ?1
      "#,
            [run_id],
            |row| {
                Ok(EvalRunSummaryDto {
                    id: row.get(0)?,
                    suite_name: row.get(1)?,
                    target_type: row.get(2)?,
                    target_key: row.get(3)?,
                    total_cases: row.get(4)?,
                    passed_cases: row.get(5)?,
                    status: row.get(6)?,
                    created_at: row.get(7)?,
                })
            },
        )
        .map_err(|error| format!("读取 Eval 运行详情失败：{error}"))
}
