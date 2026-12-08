mod app_state;
mod commands;
mod db;
mod llm;
mod models;
mod services;

use app_state::AppState;
use tauri::Manager;
use std::time::Duration;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let log_level = if cfg!(debug_assertions) {
                log::LevelFilter::Debug
            } else {
                log::LevelFilter::Info
            };
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log_level)
                    .build(),
            )?;

            #[cfg(windows)]
            for window in app.webview_windows().values() {
                apply_native_window_icons(window);
            }

            let state = AppState::bootstrap(app.handle())?;
            spawn_async_task_worker(state.clone());
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::runtime::system::get_system_state,
            commands::runtime::system::get_dashboard_overview,
            commands::runtime::system::get_app_settings,
            commands::runtime::system::save_app_settings,
            commands::world_modeling::worldbook::list_worldbook_versions,
            commands::world_modeling::worldbook::create_worldbook,
            commands::world_modeling::worldbook::stream_worldbook_generation,
            commands::world_modeling::worldbook::generate_worldbuilding_dialogue_turn,
            commands::world_modeling::worldbook::retry_worldbuilding_review,
            commands::world_modeling::worldbook::get_world_model_overview,
            commands::world_modeling::model_play::get_model_play_state,
            commands::world_modeling::model_play::interpret_player_input,
            commands::world_modeling::model_play::model_play_turn,
            commands::world_modeling::model_play::model_toggle_field_lock,
            commands::world_modeling::model_play::free_action::model_adjudicate_free_action,
            commands::world_modeling::world_package::export_world_package,
            commands::world_modeling::world_package::preview_world_package,
            commands::world_modeling::world_package::import_world_package,
            commands::world_modeling::novel_import::novel_import_parse_bytes,
            commands::world_modeling::novel_import::novel_import_parse_path,
            commands::world_modeling::novel_import::novel_import_list_jobs,
            commands::world_modeling::novel_import::novel_import_get_job,
            commands::world_modeling::novel_import::novel_import_estimate_budget,
            commands::world_modeling::novel_import::novel_import_start_extraction,
            commands::world_modeling::novel_import::novel_import_raise_budget,
            commands::world_modeling::novel_import::novel_import_update_staged_knowledge,
            commands::world_modeling::novel_import::novel_import_synthesize_world,
            commands::world_modeling::novel_import::novel_import_clear_cache,
            commands::world_modeling::worldbook::model_continuation::model_continue_chapter,
            commands::world_modeling::worldbook::model_continuation::model_reroute_chapter,
            commands::world_modeling::worldbook::stream_worldbuilding_dialogue_turn,
            commands::world_modeling::worldbook::delete_worldbook,
            commands::skill::model::list_models,
            commands::skill::model::save_model,
            commands::skill::model::set_default_chat_model,
            commands::skill::model::test_model_connection,
            commands::skill::model::toggle_model,
            commands::skill::model::delete_model,
            commands::skill::platform::list_skill_templates,
            commands::skill::platform::get_skill_template_detail,
            commands::skill::platform::create_skill_template,
            commands::skill::platform::update_skill_template,
            commands::skill::platform::create_skill_version,
            commands::skill::platform::publish_skill_version,
            commands::world_modeling::world_skill::list_world_skill_modules,
            commands::world_modeling::world_skill::get_world_skill_module_detail,
            commands::world_modeling::world_skill::generate_world_skill_module,
            commands::world_modeling::world_skill::create_world_skill_version,
            commands::world_modeling::world_skill::publish_world_skill_version,
            commands::world_modeling::runtime_drafts::get_world_runtime_draft,
            commands::world_modeling::runtime_drafts::create_world_runtime_draft,
            commands::world_modeling::runtime_drafts::save_world_runtime_blueprint,
            commands::world_modeling::runtime_drafts::generate_world_runtime_blueprint,
            commands::narrative::generation::list_narrative_nodes,
            commands::narrative::generation::history::list_narrative_node_page,
            commands::narrative::journal_source::get_task_objective_source,
            commands::narrative::npc_clue_recheck::get_npc_clue_recheck,
            commands::narrative::npc_clue_recheck::recheck_npc_clue,
            commands::narrative::generation::generate_narrative_turn,
            commands::narrative::generation::stream_narrative_turn,
            commands::narrative::generation::prepare_story_continuation,
            commands::narrative::generation::prepared_story_continuation_ready,
            commands::narrative::generation::get_narrative_generation_status,
            commands::narrative::generation::continuation_revision::get_story_continuation_revision,
            commands::narrative::generation::get_playable_actor_status,
            commands::state_machine::memory::enqueue_memory_compression_task,
            commands::state_machine::memory::process_async_tasks,
            commands::state_machine::memory::create_permanent_memory,
            commands::state_machine::memory::promote_to_permanent_memory,
            commands::state_machine::memory::list_permanent_memories,
            commands::runtime::observability::list_runtime_logs,
            commands::runtime::observability::get_token_usage_summary,
            commands::runtime::observability::list_async_tasks,
            commands::runtime::eval::list_eval_runs,
            commands::runtime::eval::run_worldbook_eval,
            commands::state_machine::graph::get_simulation_state_graph,
            commands::state_machine::interaction::get_scene_interactions,
            commands::state_machine::action_match::match_current_action,
            commands::runtime::playtest::playtest_player_line,
            commands::state_machine::npc_profile::get_branch_npc_profile,
            commands::state_machine::npc_profile::save_branch_npc_profile,
            commands::state_machine::world_knowledge::get_branch_world_knowledge,
            commands::state_machine::world_knowledge::save_branch_world_knowledge,
            commands::state_machine::task_repair::get_branch_task_diagnostics,
            commands::state_machine::task_repair::preview_legacy_task_plan,
            commands::state_machine::task_repair::propose_legacy_task_plan,
            commands::state_machine::task_repair::apply_legacy_task_plan,
            commands::state_machine::branch::list_branches,
            commands::state_machine::branch::list_snapshots,
            commands::state_machine::branch::create_snapshot,
            commands::state_machine::branch::create_branch_from_snapshot,
            commands::state_machine::branch::switch_active_branch,
            commands::state_machine::schema::save_world_state_schema,
            commands::state_machine::schema::get_world_state_schema_by_version,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|error| {
            let msg = format!("运行 Tauri 桌面应用失败：{error}");
            eprintln!("{msg}");
            write_crash_log(&msg);
        });
}

fn spawn_async_task_worker(state: AppState) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(8)).await;
        loop {
            match state.current_paths() {
                Ok(paths) => {
                    match commands::state_machine::memory::process_pending_async_tasks_internal(
                        &paths, 5,
                    )
                    .await
                    {
                        Ok(processed) if processed > 0 => {
                            log::info!("后台异步任务已自动处理：{processed}");
                        }
                        Ok(_) => {}
                        Err(error) => {
                            log::error!("后台异步任务自动处理失败：{error}");
                        }
                    }
                }
                Err(error) => {
                    log::error!("后台异步任务读取路径失败：{error}");
                }
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

/// Tauri 只取 icon.ico 的第一帧作为窗口图标，任务栏和标题栏会把它拉伸显示而发虚。
/// 这里从 exe 内嵌的图标资源（tauri-build 写入的 ID 32512）按当前 DPI 取出最合适的尺寸。
#[cfg(windows)]
fn apply_native_window_icons(window: &tauri::WebviewWindow) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON,
        SM_CXSMICON, WM_SETICON,
    };

    let Ok(hwnd) = window.hwnd() else { return };
    let hwnd = hwnd.0 as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let dpi = GetDpiForWindow(hwnd).max(96);
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            // MAKEINTRESOURCEW(32512)
            let icon = LoadImageW(module, 32512 as *const u16, IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
}

pub fn write_crash_log(msg: &str) {
    let crash_path = std::env::var("APPDATA")
        .or_else(|_| std::env::var("HOME"))
        .map(|base| {
            std::path::PathBuf::from(base)
                .join("com.generic.simulator.desktop")
                .join("crash.log")
        });
    if let Ok(path) = crash_path {
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = format!("[{timestamp}] {msg}\n");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, entry.as_bytes()));
    }
}
