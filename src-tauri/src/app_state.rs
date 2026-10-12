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
    pub vector_model_dir: PathBuf,
    pub log_dir: PathBuf,
    pub settings_path: PathBuf,
    pub clean_uninstall_script_path: PathBuf,
    pub encryption_key_path: PathBuf,
    pub legacy_database_path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct AppState {
    app: AppHandle,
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
        let clean_uninstall_script_path =
            resolve_resource_file(app, &["uninstall", "windows-clean-uninstall.ps1"]);
        let encryption_key_path = app_data_dir.join("secrets").join("encryption.key");
        let legacy_database_path = find_legacy_database();
        let settings = load_or_create_settings(
            &app_data_dir,
            &settings_path,
            legacy_database_path.as_deref(),
        )?;

        let database_path = PathBuf::from(&settings.database_path);
        let vector_dir = PathBuf::from(&settings.vector_dir);
        let vector_model_dir = PathBuf::from(&settings.vector_dir)
            .join("embedding-models")
            .join(&settings.vector_model_key);
        let log_dir = PathBuf::from(&settings.log_dir);

        ensure_parent_dir(&database_path)?;
        fs::create_dir_all(&vector_dir).map_err(|error| format!("创建向量目录失败：{error}"))?;
        fs::create_dir_all(&vector_model_dir)
            .map_err(|error| format!("创建向量模型目录失败：{error}"))?;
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

        ensure_bundled_vector_model(app, &settings.vector_model_key, &vector_model_dir).map_err(
            |e| {
                crate::write_crash_log(&format!("向量模型初始化失败：{e}"));
                e
            },
        )?;
        db::bootstrap_database(&database_path).map_err(|e| {
            crate::write_crash_log(&format!("数据库初始化失败：{e}"));
            e
        })?;

        Ok(Self {
            app: app.clone(),
            paths: Arc::new(RwLock::new(AppPaths {
                app_data_dir,
                database_path,
                vector_dir,
                vector_model_dir,
                log_dir,
                settings_path,
                clean_uninstall_script_path,
                encryption_key_path,
                legacy_database_path,
            })),
        })
    }

    pub fn current_paths(&self) -> Result<AppPaths, String> {
        self.paths
            .read()
            .map_err(|error| format!("读取桌面路径状态失败：{error}"))
            .map(|paths| paths.clone())
    }

    /// Keep an in-flight request on the database and support paths it acquired.
    /// Later settings edits affect new requests, not this independent path view.
    pub(crate) fn freeze_paths_for_request(&self) -> Result<Self, String> {
        let mut paths = self.current_paths()?;
        paths.database_path = fs::canonicalize(&paths.database_path)
            .map_err(|error| format!("固定剧情数据库路径失败：{error}"))?;
        Ok(Self {
            app: self.app.clone(),
            paths: Arc::new(RwLock::new(paths)),
        })
    }

    pub fn get_settings(&self) -> Result<AppSettingsDto, String> {
        let paths = self.current_paths()?;
        let content = fs::read_to_string(&paths.settings_path)
            .map_err(|error| format!("读取设置失败：{error}"))?;
        serde_json::from_str(&content).map_err(|error| format!("解析设置失败：{error}"))
    }

    pub fn save_settings(&self, settings: AppSettingsDto) -> Result<(), String> {
        let mut guard = self
            .paths
            .write()
            .map_err(|error| format!("写入桌面路径状态失败：{error}"))?;

        let normalized_settings = normalize_settings(settings)?;
        let database_path = PathBuf::from(&normalized_settings.database_path);
        let vector_dir = PathBuf::from(&normalized_settings.vector_dir);
        let vector_model_dir = PathBuf::from(&normalized_settings.vector_dir)
            .join("embedding-models")
            .join(&normalized_settings.vector_model_key);
        let log_dir = PathBuf::from(&normalized_settings.log_dir);

        ensure_parent_dir(&database_path)?;
        fs::create_dir_all(&vector_dir).map_err(|error| format!("创建向量目录失败：{error}"))?;
        fs::create_dir_all(&vector_model_dir)
            .map_err(|error| format!("创建向量模型目录失败：{error}"))?;
        fs::create_dir_all(&log_dir).map_err(|error| format!("创建日志目录失败：{error}"))?;
        ensure_bundled_vector_model(
            &self.app,
            &normalized_settings.vector_model_key,
            &vector_model_dir,
        )?;

        let settings_json = serde_json::to_string_pretty(&normalized_settings)
            .map_err(|error| format!("序列化设置失败：{error}"))?;
        fs::write(&guard.settings_path, settings_json)
            .map_err(|error| format!("写入设置文件失败：{error}"))?;

        guard.database_path = database_path;
        guard.vector_dir = vector_dir;
        guard.vector_model_dir = vector_model_dir;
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
        let raw: serde_json::Value =
            serde_json::from_str(&content).map_err(|error| format!("解析设置文件失败：{error}"))?;
        let mut settings = normalize_settings(
            serde_json::from_value(raw.clone())
                .map_err(|error| format!("解析设置文件失败：{error}"))?,
        )?;

        if raw.get("hasCompletedOnboarding").is_none() {
            settings.has_completed_onboarding = true;
            let serialized = serde_json::to_string_pretty(&settings)
                .map_err(|error| format!("序列化升级设置失败：{error}"))?;
            fs::write(settings_path, serialized)
                .map_err(|error| format!("写入升级设置失败：{error}"))?;
        }

        return Ok(settings);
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
        vector_model_key: "bge-small-zh-v1.5".to_string(),
        vector_model_dimension: 512,
        has_completed_onboarding: false,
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

fn ensure_bundled_vector_model(
    app: &AppHandle,
    vector_model_key: &str,
    target_dir: &Path,
) -> Result<(), String> {
    if vector_model_key.trim() != "bge-small-zh-v1.5" {
        return Ok(());
    }

    if bundled_vector_model_ready(target_dir) {
        return Ok(());
    }

    let source_dir =
        resolve_bundled_vector_model_source(app, vector_model_key)?.ok_or_else(|| {
            "未找到内置向量模型资源，请确认安装包已包含 embedding-models 目录".to_string()
        })?;

    copy_dir_recursive(source_dir.as_path(), target_dir)?;
    Ok(())
}

fn resolve_bundled_vector_model_source(
    app: &AppHandle,
    vector_model_key: &str,
) -> Result<Option<PathBuf>, String> {
    let mut candidates = Vec::new();

    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join("embedding-models").join(vector_model_key));
        candidates.push(
            resource_dir
                .join("resources")
                .join("embedding-models")
                .join(vector_model_key),
        );
    }

    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("embedding-models")
            .join(vector_model_key),
    );

    Ok(candidates
        .into_iter()
        .find(|candidate| bundled_vector_model_ready(candidate.as_path())))
}

fn resolve_resource_file(app: &AppHandle, relative_segments: &[&str]) -> PathBuf {
    if let Ok(resource_dir) = app.path().resource_dir() {
        let direct = relative_segments
            .iter()
            .fold(resource_dir.clone(), |path, segment| path.join(segment));
        if direct.exists() {
            return direct;
        }

        let nested = relative_segments
            .iter()
            .fold(resource_dir.join("resources"), |path, segment| {
                path.join(segment)
            });
        if nested.exists() {
            return nested;
        }
    }

    relative_segments.iter().fold(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"),
        |path, segment| path.join(segment),
    )
}

pub(crate) fn bundled_vector_model_ready(path: &Path) -> bool {
    const REQUIRED_FILES: &[&str] = &[
        "config.json",
        "config_sentence_transformers.json",
        "model.safetensors",
        "modules.json",
        "sentence_bert_config.json",
        "special_tokens_map.json",
        "tokenizer.json",
        "tokenizer_config.json",
        "vocab.txt",
        "1_Pooling/config.json",
    ];

    REQUIRED_FILES
        .iter()
        .all(|relative| path.join(relative).exists())
}

fn copy_dir_recursive(source: &Path, target: &Path) -> Result<(), String> {
    if !source.exists() {
        return Err(format!("资源目录不存在：{}", source.display()));
    }

    fs::create_dir_all(target).map_err(|error| format!("创建目标资源目录失败：{error}"))?;

    for entry in fs::read_dir(source).map_err(|error| format!("读取资源目录失败：{error}"))?
    {
        let entry = entry.map_err(|error| format!("遍历资源目录失败：{error}"))?;
        let source_path = entry.path();
        let target_path = target.join(entry.file_name());
        let metadata = entry
            .metadata()
            .map_err(|error| format!("读取资源元数据失败：{error}"))?;
        if metadata.is_dir() {
            copy_dir_recursive(source_path.as_path(), target_path.as_path())?;
        } else {
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("创建资源父目录失败：{error}"))?;
            }
            fs::copy(source_path.as_path(), target_path.as_path())
                .map_err(|error| format!("复制资源文件失败：{error}"))?;
        }
    }

    Ok(())
}

fn normalize_settings(mut settings: AppSettingsDto) -> Result<AppSettingsDto, String> {
    settings.database_path = settings.database_path.trim().to_string();
    settings.vector_dir = settings.vector_dir.trim().to_string();
    settings.log_dir = settings.log_dir.trim().to_string();

    if settings.database_path.is_empty() {
        return Err("数据库路径不能为空".to_string());
    }
    if settings.vector_dir.is_empty() {
        return Err("向量目录不能为空".to_string());
    }
    if settings.log_dir.is_empty() {
        return Err("日志目录不能为空".to_string());
    }
    if settings.vector_model_key.trim().is_empty() {
        settings.vector_model_key = "bge-small-zh-v1.5".to_string();
    } else {
        settings.vector_model_key = settings.vector_model_key.trim().to_string();
    }
    if settings.vector_model_dimension <= 0 {
        settings.vector_model_dimension = 512;
    }

    Ok(settings)
}

fn find_legacy_database() -> Option<PathBuf> {
    let current_dir = std::env::current_dir().ok()?;
    let candidate = current_dir.join("data").join("generic-simulator.db");
    candidate.exists().then_some(candidate)
}
