use std::{
    fs::{self, OpenOptions},
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection};
use serde_json::json;

use crate::app_state::AppPaths;

/// 记录桌面命令级错误。这里不向上抛错，避免“记录日志失败”覆盖真实业务错误。
pub fn record_command_error(
    paths: &AppPaths,
    command: &str,
    worldbook_id: Option<i64>,
    branch_id: Option<i64>,
    message: &str,
) {
    log::error!(
        target: "generic_simulator::desktop_command",
        "command={} worldbook_id={:?} branch_id={:?} error={}",
        command,
        worldbook_id,
        branch_id,
        message
    );

    if let Err(error) = append_error_file(paths, command, worldbook_id, branch_id, message) {
        log::error!(
            target: "generic_simulator::desktop_command",
            "写入桌面错误日志文件失败：{}",
            error
        );
    }

    if let Err(error) = insert_runtime_error_log(paths, command, worldbook_id, branch_id, message) {
        log::error!(
            target: "generic_simulator::desktop_command",
            "写入桌面错误数据库日志失败：{}",
            error
        );
    }
}

fn append_error_file(
    paths: &AppPaths,
    command: &str,
    worldbook_id: Option<i64>,
    branch_id: Option<i64>,
    message: &str,
) -> Result<(), String> {
    fs::create_dir_all(&paths.log_dir).map_err(|error| format!("创建日志目录失败：{error}"))?;
    let log_path = paths.log_dir.join("generic-simulator-error.log");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("生成日志时间失败：{error}"))?
        .as_secs();
    let payload = json!({
        "timestamp": timestamp,
        "level": "ERROR",
        "command": command,
        "worldbookId": worldbook_id,
        "branchId": branch_id,
        "message": message,
    });

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|error| format!("打开错误日志文件失败：{error}"))?;
    writeln!(file, "{payload}").map_err(|error| format!("写入错误日志文件失败：{error}"))
}

fn insert_runtime_error_log(
    paths: &AppPaths,
    command: &str,
    worldbook_id: Option<i64>,
    branch_id: Option<i64>,
    message: &str,
) -> Result<(), String> {
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    connection
        .execute(
            r#"
      INSERT INTO LlmCallLog (
        worldbookId, modelName, providerName, skillKey, skillVersion, skill, response,
        errorType, errorMessage, branchId, createdAt
      )
      VALUES (?1, 'desktop-command', 'local', ?2, 1, ?2, NULL, 'COMMAND_ERROR', ?3, ?4, CURRENT_TIMESTAMP)
      "#,
            params![worldbook_id, command, message, branch_id],
        )
        .map_err(|error| format!("写入运行错误日志失败：{error}"))?;
    Ok(())
}
