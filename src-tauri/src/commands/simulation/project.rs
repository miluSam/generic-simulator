use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{CreateProjectInput, ProjectSummaryDto},
    services::support::slugify,
};

#[tauri::command]
pub fn list_projects(state: State<'_, AppState>) -> Result<Vec<ProjectSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        p.id,
        p.name,
        p.slug,
        p.genre,
        p.status,
        p.defaultMode,
        p.description,
        p.updatedAt,
        (SELECT COUNT(*) FROM Worldbook wb WHERE wb.projectId = p.id) AS worldbookCount,
        (SELECT COUNT(*) FROM Actor a WHERE a.projectId = p.id) AS actorCount,
        (SELECT COUNT(*) FROM NarrativeNode n WHERE n.projectId = p.id) AS narrativeNodeCount
      FROM SimulationProject p
      ORDER BY p.updatedAt DESC, p.id DESC
      "#,
        )
        .map_err(|error| format!("准备项目查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(ProjectSummaryDto {
                id: row.get(0)?,
                name: row.get(1)?,
                slug: row.get(2)?,
                genre: row.get(3)?,
                status: row.get(4)?,
                default_mode: row.get(5)?,
                description: row.get(6)?,
                updated_at: row.get(7)?,
                worldbook_count: row.get(8)?,
                actor_count: row.get(9)?,
                narrative_node_count: row.get(10)?,
            })
        })
        .map_err(|error| format!("执行项目查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取项目列表失败：{error}"))
}

#[tauri::command]
pub fn create_project(
    state: State<'_, AppState>,
    input: CreateProjectInput,
) -> Result<ProjectSummaryDto, String> {
    let name = input.name.trim().to_string();
    let genre = input.genre.trim().to_string();
    let default_mode = input.default_mode.trim().to_uppercase();
    let description = input
        .description
        .and_then(|text| (!text.trim().is_empty()).then(|| text.trim().to_string()));

    if name.is_empty() {
        return Err("项目名称不能为空".to_string());
    }

    if genre.is_empty() {
        return Err("题材类型不能为空".to_string());
    }

    if !matches!(default_mode.as_str(), "CHOICE" | "DIALOGUE" | "MIXED") {
        return Err("默认模式无效".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let base_slug = {
        let slug = slugify(&name);
        if slug.is_empty() {
            "simulation-project".to_string()
        } else {
            slug
        }
    };

    let mut slug = base_slug.clone();
    let mut counter = 1_i64;
    while slug_exists(&connection, &slug)? {
        counter += 1;
        slug = format!("{base_slug}-{counter}");
    }

    connection
    .execute(
      r#"
      INSERT INTO SimulationProject (name, slug, genre, description, status, defaultMode, createdAt, updatedAt)
      VALUES (?1, ?2, ?3, ?4, 'DRAFT', ?5, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![name, slug, genre, description, default_mode],
    )
    .map_err(|error| format!("创建项目失败：{error}"))?;

    let id = connection.last_insert_rowid();

    connection
        .execute(
            r#"
      INSERT OR IGNORE INTO NarrativeBranch (projectId, key, name, createdAt, updatedAt)
      VALUES (?1, 'main', '主线分支', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            [id],
        )
        .map_err(|error| format!("创建项目默认分支失败：{error}"))?;

    let branch_id = connection
        .query_row(
            r#"SELECT id FROM NarrativeBranch WHERE projectId = ?1 AND key = 'main' LIMIT 1"#,
            [id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取项目默认分支失败：{error}"))?
        .ok_or_else(|| "创建项目默认分支失败".to_string())?;

    connection
    .execute(
      r#"UPDATE SimulationProject SET activeBranchId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      params![id, branch_id],
    )
    .map_err(|error| format!("更新项目活动分支失败：{error}"))?;

    get_project_summary(&connection, id)
}

#[tauri::command]
pub fn archive_project(state: State<'_, AppState>, project_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let changed = connection
    .execute(
      r#"UPDATE SimulationProject SET status = 'ARCHIVED', updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      [project_id],
    )
    .map_err(|error| format!("归档项目失败：{error}"))?;

    if changed == 0 {
        return Err("项目不存在".to_string());
    }

    Ok(())
}

fn slug_exists(connection: &Connection, slug: &str) -> Result<bool, String> {
    connection
        .query_row(
            r#"SELECT 1 FROM SimulationProject WHERE slug = ?1 LIMIT 1"#,
            [slug],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| format!("检查项目 slug 失败：{error}"))
        .map(|row| row.is_some())
}

fn get_project_summary(
    connection: &Connection,
    project_id: i64,
) -> Result<ProjectSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT
        p.id,
        p.name,
        p.slug,
        p.genre,
        p.status,
        p.defaultMode,
        p.description,
        p.updatedAt,
        (SELECT COUNT(*) FROM Worldbook wb WHERE wb.projectId = p.id) AS worldbookCount,
        (SELECT COUNT(*) FROM Actor a WHERE a.projectId = p.id) AS actorCount,
        (SELECT COUNT(*) FROM NarrativeNode n WHERE n.projectId = p.id) AS narrativeNodeCount
      FROM SimulationProject p
      WHERE p.id = ?1
      "#,
            [project_id],
            |row| {
                Ok(ProjectSummaryDto {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    slug: row.get(2)?,
                    genre: row.get(3)?,
                    status: row.get(4)?,
                    default_mode: row.get(5)?,
                    description: row.get(6)?,
                    updated_at: row.get(7)?,
                    worldbook_count: row.get(8)?,
                    actor_count: row.get(9)?,
                    narrative_node_count: row.get(10)?,
                })
            },
        )
        .map_err(|error| format!("读取项目详情失败：{error}"))
}
