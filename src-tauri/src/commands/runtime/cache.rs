use tauri::State;

use crate::{
    app_state::AppState,
    llm::cache::{clear_all_cache, evict_stale_cache, get_cache_stats, CacheStats},
};

#[tauri::command]
pub fn get_llm_cache_stats(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let paths = state.current_paths()?;
    get_cache_stats(&paths.database_path)
}

#[tauri::command]
pub fn clear_llm_cache(state: State<'_, AppState>) -> Result<i64, String> {
    let paths = state.current_paths()?;
    clear_all_cache(&paths.database_path)
}

#[tauri::command]
pub fn evict_stale_llm_cache(
    state: State<'_, AppState>,
    max_age_days: Option<i64>,
) -> Result<i64, String> {
    let paths = state.current_paths()?;
    let days = max_age_days.unwrap_or(30);
    evict_stale_cache(&paths.database_path, days)
}
