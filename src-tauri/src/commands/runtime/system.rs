use rusqlite::Connection;
use tauri::State;

use crate::{
    app_state::{AppState, bundled_vector_model_ready},
    models::{AppSettingsDto, DashboardOverviewDto, SystemStateDto},
};

#[tauri::command]
pub fn get_system_state(state: State<'_, AppState>) -> Result<SystemStateDto, String> {
    let paths = state.current_paths()?;
    let settings = state.get_settings()?;

    Ok(SystemStateDto {
        product_name: "通用模拟器".to_string(),
        app_data_dir: paths.app_data_dir.display().to_string(),
        database_path: paths.database_path.display().to_string(),
        vector_dir: paths.vector_dir.display().to_string(),
        vector_model_key: settings.vector_model_key,
        vector_model_dimension: settings.vector_model_dimension,
        vector_model_dir: paths.vector_model_dir.display().to_string(),
        vector_model_ready: bundled_vector_model_ready(&paths.vector_model_dir),
        log_dir: paths.log_dir.display().to_string(),
        settings_path: paths.settings_path.display().to_string(),
        clean_uninstall_script_path: paths.clean_uninstall_script_path.display().to_string(),
        database_exists: paths.database_path.exists(),
        vector_dir_exists: paths.vector_dir.exists(),
        legacy_database_path: paths
            .legacy_database_path
            .as_ref()
            .map(|path| path.display().to_string()),
        needs_onboarding: !settings.has_completed_onboarding,
    })
}

#[tauri::command]
pub fn get_dashboard_overview(state: State<'_, AppState>) -> Result<DashboardOverviewDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    Ok(DashboardOverviewDto {
        project_count: count_rows(&connection, "SimulationProject")?,
        model_count: count_rows(&connection, "ModelConfig")?,
        skill_count: count_rows(&connection, "SkillTemplate")?,
        published_skill_version_count: count_rows_where(
            &connection,
            "SkillVersion",
            "isPublished = 1",
        )?,
        world_skill_pack_count: count_rows(&connection, "WorldSkillPack")?,
        world_skill_module_count: count_rows(&connection, "WorldSkillModule")?,
        runtime_log_count: count_rows(&connection, "LlmCallLog")?,
        active_task_count: count_rows_where(
            &connection,
            "AsyncTask",
            "status IN ('PENDING', 'RUNNING', 'RETRY')",
        )?,
    })
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettingsDto, String> {
    state.get_settings()
}

#[tauri::command]
pub fn save_app_settings(
    state: State<'_, AppState>,
    settings: AppSettingsDto,
) -> Result<(), String> {
    state.save_settings(settings)
}

fn count_rows(connection: &Connection, table: &str) -> Result<i64, String> {
    connection
        .query_row(&format!(r#"SELECT COUNT(*) FROM "{table}""#), [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|error| format!("统计 {table} 失败：{error}"))
}

fn count_rows_where(connection: &Connection, table: &str, predicate: &str) -> Result<i64, String> {
    connection
        .query_row(
            &format!(r#"SELECT COUNT(*) FROM "{table}" WHERE {predicate}"#),
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("统计 {table} 条件数据失败：{error}"))
}
