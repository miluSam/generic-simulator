use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use tauri::{AppHandle, Manager};

use crate::{db, models::AppSettingsDto};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub app_data_dir: PathBuf,
    pub database_path: PathBuf,
    pub vector_dir: PathBuf,
    pub log_dir: PathBuf,
    pub settings_path: PathBuf,
    pub encryption_key_path: PathBuf,
    pub legacy_database_path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct AppState {
    paths: Arc<RwLock<AppPaths>>,
}

impl AppState {
    pub fn bootstrap(app: &AppHandle) -> Result<Self, String> {
        let app_data_dir = app
            .path()
            .app_data_dir()
            .map_err(|error| format!("获取桌面数据目录失败：{error}"))?;
        fs::create_dir_all(&app_data_dir)
            .map_err(|error| format!("创建桌面数据目录失败：{error}"))?;

        let settings_path = app_data_dir.join("settings.json");
        let encryption_key_path = app_data_dir.join("secrets").join("encryption.key");
        let legacy_database_path = find_legacy_database();
        let settings = load_or_create_settings(
            &app_data_dir,
            &settings_path,
            legacy_database_path.as_deref(),
        )?;

        let database_path = PathBuf::from(&settings.database_path);
        let vector_dir = PathBuf::from(&settings.vector_dir);
        let log_dir = PathBuf::from(&settings.log_dir);

        ensure_parent_dir(&database_path)?;
        fs::create_dir_all(&vector_dir).map_err(|error| format!("创建向量目录失败：{error}"))?;
        fs::create_dir_all(&log_dir).map_err(|error| format!("创建日志目录失败：{error}"))?;

        if !database_path.exists()
            && settings.copy_legacy_data_on_first_run
            && legacy_database_path
                .as_ref()
                .is_some_and(|path| path.exists())
        {
            fs::copy(
                legacy_database_path
                    .as_ref()
                    .expect("legacy db checked above"),
                &database_path,
            )
            .map_err(|error| format!("复制遗留数据库失败：{error}"))?;
        }

        db::bootstrap_database(&database_path)?;

        Ok(Self {
            paths: Arc::new(RwLock::new(AppPaths {
                app_data_dir,
                database_path,
                vector_dir,
                log_dir,
                settings_path,
                encryption_key_path,
                legacy_database_path,
            })),
        })
    }

    pub fn current_paths(&self) -> Result<AppPaths, String> {
        self.paths
            .read()
            .map_err(|_| "读取桌面路径状态失败".to_string())
            .map(|paths| paths.clone())
    }

    pub fn save_settings(&self, settings: AppSettingsDto) -> Result<(), String> {
        let mut guard = self
            .paths
            .write()
            .map_err(|_| "写入桌面路径状态失败".to_string())?;

        let database_path = PathBuf::from(&settings.database_path);
        let vector_dir = PathBuf::from(&settings.vector_dir);
        let log_dir = PathBuf::from(&settings.log_dir);

        ensure_parent_dir(&database_path)?;
        fs::create_dir_all(&vector_dir).map_err(|error| format!("创建向量目录失败：{error}"))?;
        fs::create_dir_all(&log_dir).map_err(|error| format!("创建日志目录失败：{error}"))?;

        let settings_json = serde_json::to_string_pretty(&settings)
            .map_err(|error| format!("序列化设置失败：{error}"))?;
        fs::write(&guard.settings_path, settings_json)
            .map_err(|error| format!("写入设置文件失败：{error}"))?;

        guard.database_path = database_path;
        guard.vector_dir = vector_dir;
        guard.log_dir = log_dir;

        db::bootstrap_database(&guard.database_path)
    }
}

fn load_or_create_settings(
    app_data_dir: &Path,
    settings_path: &Path,
    legacy_database_path: Option<&Path>,
) -> Result<AppSettingsDto, String> {
    if settings_path.exists() {
        let content = fs::read_to_string(settings_path)
            .map_err(|error| format!("读取设置文件失败：{error}"))?;
        return serde_json::from_str(&content)
            .map_err(|error| format!("解析设置文件失败：{error}"));
    }

    let settings = AppSettingsDto {
        database_path: app_data_dir
            .join("sqlite")
            .join("generic-simulator.db")
            .display()
            .to_string(),
        vector_dir: app_data_dir.join("vectors").display().to_string(),
        log_dir: app_data_dir.join("logs").display().to_string(),
        copy_legacy_data_on_first_run: legacy_database_path.is_some(),
    };

    let serialized = serde_json::to_string_pretty(&settings)
        .map_err(|error| format!("序列化默认设置失败：{error}"))?;
    fs::write(settings_path, serialized).map_err(|error| format!("写入默认设置失败：{error}"))?;

    Ok(settings)
}

fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建父目录失败：{error}"))?;
    }
    Ok(())
}

fn find_legacy_database() -> Option<PathBuf> {
    let current_dir = std::env::current_dir().ok()?;
    let candidate = current_dir.join("data").join("generic-simulator.db");
    candidate.exists().then_some(candidate)
}
