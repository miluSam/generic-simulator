//! `.yidian` 世界包（纯净世界种子包 `WORLD_SEED` 与单分支时间线存档包 `SAVE_ARCHIVE`）导出、五步沙箱预检与原子导入。
//!
//! 安全红线（见 docs/四维演进架构设计 第 6.4 与 7.3 节）：
//! 1. 查询层物理隔离：只访问 `Worldbook`、`WorldModel`、`WorldChapter`、`NarrativeBranch`（及存档模式的 `WorldTurn`、`SimulationEvent`），
//!    绝不访问 `ModelConfig`、`LlmCallLog`、`encryption.key` 或 `MemoryEntry`；
//! 2. 落盘前字节级密钥与路径熔断（`assert_no_secrets_in_package`），精准拦截凭证键名与常见密钥/本机路径，不误杀合法剧情字段 `world.secrets`；
//! 3. 导入走五步沙箱预检（体积与防 Zip Bomb/Zip Slip 护栏 -> 完整性与版本预检 -> 草案与首章可达性预演 -> 存档全量事件干跑 -> 独立事务建库与同名自动重命名）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::State;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::app_state::AppState;
use crate::services::world_model::chapter::{extended_world, Additions, Chapter};
use crate::services::world_model::checkpoint::{self, PreflightReport, SchemaMigrationPreflight};
use crate::services::world_model::draft::{check_draft, issue_lines, WorldDraft, MODEL_VERSION};
use crate::services::world_model::known::known_facts;
use crate::services::world_model::modules::EnabledModulesMask;
use crate::services::world_model::play::steps_done;
use crate::services::world_model::recall;
use crate::services::world_model::{store, EntityKind, Event, WorldDef, WorldState, TIME_ENTITY, TIME_SLOT};

pub(crate) const PACKAGE_FORMAT: &str = "yidian-world-package";
pub(crate) const CURRENT_PACKAGE_SCHEMA_VERSION: u32 = 1;
pub(crate) const MAX_JSON_PACKAGE_BYTES: usize = 10 * 1024 * 1024;
pub(crate) const MAX_ZIP_UNCOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PackageKind {
    WorldSeed,
    SaveArchive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PackageFileFormat {
    Json,
    Zip,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPackageManifest {
    pub title: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author_note: String,
    pub model_version: i64,
    #[serde(default)]
    pub required_modules: Vec<String>,
    #[serde(default)]
    pub director_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageSeed {
    pub definition: Value,
    pub initial_chapter: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedChapter {
    pub seq: i64,
    pub status: String,
    pub start_event: usize,
    pub start_turn: usize,
    pub chapter: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedTurn {
    pub seq: i64,
    pub input_text: Option<String>,
    pub action_id: Option<String>,
    pub narration: Option<String>,
    pub result: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedEvent {
    pub seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
    pub payload: Event,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageArchive {
    pub branch_name: String,
    pub chapters: Vec<ExportedChapter>,
    pub turns: Vec<ExportedTurn>,
    pub events: Vec<ExportedEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YidianWorldPackage {
    pub format: String,
    pub schema_version: u32,
    pub package_kind: PackageKind,
    pub exported_at: String,
    pub app_version: String,
    pub content_sha256: String,
    pub manifest: WorldPackageManifest,
    pub seed: PackageSeed,
    #[serde(default)]
    pub archive: Option<PackageArchive>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportWorldPackageInput {
    pub worldbook_id: i64,
    #[serde(default = "default_seed_kind")]
    pub package_kind: PackageKind,
    #[serde(default = "default_json_format")]
    pub file_format: PackageFileFormat,
    #[serde(default)]
    pub author_note: Option<String>,
}

fn default_seed_kind() -> PackageKind {
    PackageKind::WorldSeed
}

fn default_json_format() -> PackageFileFormat {
    PackageFileFormat::Json
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportWorldPackageResult {
    pub file_name: String,
    pub file_format: PackageFileFormat,
    pub package_kind: PackageKind,
    pub content_sha256: String,
    pub byte_size: usize,
    pub manifest: WorldPackageManifest,
    /// UTF-8 Base64 编码的落盘字节（兼容 `.yidian.json` 与 `.yidian.zip`）
    pub content_base64: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPackagePayloadInput {
    pub file_name: String,
    /// 文件内容的 Base64 编码
    pub content_base64: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPackagePreview {
    pub valid: bool,
    pub package_kind: Option<PackageKind>,
    pub schema_version: Option<u32>,
    pub content_sha256: Option<String>,
    pub manifest: Option<WorldPackageManifest>,
    pub chapter_count: usize,
    pub turn_count: usize,
    pub event_count: usize,
    pub resolved_title: Option<String>,
    pub preflight: PreflightReport,
    pub errors: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportWorldPackageResult {
    pub worldbook_id: i64,
    pub version_id: i64,
    pub branch_id: i64,
    pub title: String,
    pub package_kind: PackageKind,
    pub chapter_count: usize,
    pub turn_count: usize,
    pub event_count: usize,
}

struct VerifiedPackage {
    package: YidianWorldPackage,
    draft: WorldDraft,
    canonical_draft_json: Value,
    replayed_world: WorldDef,
    replayed_state: WorldState,
    replayed_known: crate::services::world_model::known::Known,
}

/// 精简无依赖标准 Base64 编码（避免额外引入 base64 crate）。
pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let cleaned = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect::<Vec<_>>();
    if cleaned.len() % 4 != 0 {
        return Err("文件内容 Base64 长度无效".into());
    }
    let val = |b: u8| -> Result<u32, String> {
        match b {
            b'A'..=b'Z' => Ok((b - b'A') as u32),
            b'a'..=b'z' => Ok((b - b'a' + 26) as u32),
            b'0'..=b'9' => Ok((b - b'0' + 52) as u32),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("文件内容包含非法 Base64 字符".into()),
        }
    };
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for chunk in cleaned.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let pad1 = chunk[2] == b'=';
        let pad2 = chunk[3] == b'=';
        if pad1 && !pad2 {
            return Err("文件内容 Base64 填充无效".into());
        }
        let c = if pad1 { 0 } else { val(chunk[2])? };
        let d = if pad2 { 0 } else { val(chunk[3])? };
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad1 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad2 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

fn strip_chapter_runtime_meta(chapter: &Value) -> Value {
    let mut clean = chapter.clone();
    if let Some(obj) = clean.as_object_mut() {
        obj.remove("reviewCallId");
    }
    clean
}

fn required_module_names(world: &WorldDef) -> Vec<String> {
    let mask = EnabledModulesMask::from_modules(world.modules.as_ref());
    let mut names = Vec::new();
    if mask.attributes { names.push("attributes".into()); }
    if mask.vitals { names.push("vitals".into()); }
    if mask.progression { names.push("progression".into()); }
    if mask.abilities { names.push("abilities".into()); }
    if mask.economy { names.push("economy".into()); }
    if mask.dice { names.push("dice".into()); }
    if mask.sheets { names.push("sheets".into()); }
    names
}

pub(crate) fn compute_package_content_sha256(pkg: &YidianWorldPackage) -> Result<String, String> {
    let canonical = json!({
        "format": pkg.format,
        "schemaVersion": pkg.schema_version,
        "packageKind": pkg.package_kind,
        "manifest": pkg.manifest,
        "seed": pkg.seed,
        "archive": pkg.archive,
    });
    let text = serde_json::to_string(&canonical).map_err(|_| "计算世界包校验和失败")?;
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    Ok(hex::encode(hasher.finalize()))
}

const FORBIDDEN_SECRET_KEYS: &[&str] = &[
    "apikey",
    "api_key",
    "secretaccesskey",
    "secret_access_key",
    "accesskeyid",
    "access_key_id",
    "encryptionkey",
    "encryption_key",
    "authorization",
    "databasepath",
    "database_path",
    "privatekey",
    "private_key",
];

fn scan_forbidden_keys(value: &Value, path: &str) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let lower = key.to_ascii_lowercase();
                if FORBIDDEN_SECRET_KEYS.contains(&lower.as_str()) {
                    return Err(format!("安全拦截：世界包中包含敏感凭证字段「{path}.{key}」"));
                }
                scan_forbidden_keys(child, &format!("{path}.{key}"))?;
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                scan_forbidden_keys(item, &format!("{path}[{idx}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn secret_regexes() -> &'static Vec<(&'static str, Regex)> {
    static PATTERNS: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        vec![
            ("Google API Key", Regex::new(r"AIza[0-9A-Za-z_\-]{30,}").unwrap()),
            ("OpenAI/Provider Secret Key", Regex::new(r"sk-[A-Za-z0-9_\-]{20,}").unwrap()),
            ("AWS Access Key", Regex::new(r"AKIA[0-9A-Z]{16}").unwrap()),
            ("GitHub Token", Regex::new(r"ghp_[A-Za-z0-9]{20,}").unwrap()),
            ("Bearer Token", Regex::new(r"Bearer\s+[A-Za-z0-9._\-]{16,}").unwrap()),
            ("Private Key PEM", Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----").unwrap()),
            ("Query Credential", Regex::new(r"(?i)[?&](?:api_?key|key|token)=[A-Za-z0-9._\-]{8,}").unwrap()),
            ("Windows User Path", Regex::new(r"(?i)[A-Z]:\\\\Users\\\\").unwrap()),
            ("Unix Home Path", Regex::new(r"(?:/Users/|/home/)[A-Za-z0-9._\-]+/").unwrap()),
        ]
    })
}

/// 导出/导入字节级密钥与本机路径熔断断言（严禁误杀合法的剧情字段 `world.secrets`）。
pub(crate) fn assert_no_secrets_in_package(value: &Value) -> Result<(), String> {
    scan_forbidden_keys(value, "$")?;
    let serialized = serde_json::to_string(value).map_err(|_| "序列化安全扫描失败")?;
    for (label, regex) in secret_regexes() {
        if regex.is_match(&serialized) {
            return Err(format!("安全拦截：世界包内容命中敏感凭证或本机路径规则（{label}），已中止操作"));
        }
    }
    Ok(())
}

fn extract_immutable_initial_chapter(
    raw_definition_text: &str,
    stored_chapters: &[store::StoredChapter],
) -> Result<Value, String> {
    if let Ok(raw) = serde_json::from_str::<Value>(raw_definition_text) {
        if let Some(ch) = raw.get("chapter").filter(|v| v.is_object()) {
            return Ok(strip_chapter_runtime_meta(ch));
        }
    }
    let first = stored_chapters
        .iter()
        .find(|ch| ch.seq == 1)
        .ok_or("该世界缺少第 1 章记录，无法导出种子包")?;
    if first.start_event != 0 {
        return Err("第 1 章已被中途改道且缺少原始冻结首章，无法安全导出纯净种子包".into());
    }
    Ok(strip_chapter_runtime_meta(&first.chapter))
}

fn sanitize_file_stem(name: &str) -> String {
    let cleaned = name
        .chars()
        .filter(|ch| !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect::<String>();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "yidian-world".into()
    } else {
        trimmed.to_string()
    }
}

fn encode_zip_package(json_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer
            .start_file("package.json", options)
            .map_err(|e| format!("创建 .yidian.zip 条目失败：{e}"))?;
        writer
            .write_all(json_bytes)
            .map_err(|e| format!("写入 .yidian.zip 内容失败：{e}"))?;
        writer
            .finish()
            .map_err(|e| format!("封包 .yidian.zip 失败：{e}"))?;
    }
    Ok(buffer.into_inner())
}

fn extract_package_json_bytes(file_name: &str, raw_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let is_zip = file_name.to_ascii_lowercase().ends_with(".zip")
        || (raw_bytes.len() >= 4 && &raw_bytes[..4] == b"PK\x03\x04");
    if !is_zip {
        if raw_bytes.len() > MAX_JSON_PACKAGE_BYTES {
            return Err(format!("JSON 世界包超过上限（最大 {} MB）", MAX_JSON_PACKAGE_BYTES / (1024 * 1024)));
        }
        return Ok(raw_bytes.to_vec());
    }

    let reader = Cursor::new(raw_bytes);
    let mut archive = ZipArchive::new(reader).map_err(|_| "压缩包格式损坏，无法解析 .yidian.zip")?;
    if archive.len() == 0 || archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!("压缩包内条目数量异常（{}）", archive.len()));
    }

    let mut total_uncompressed: u64 = 0;
    let mut package_index: Option<usize> = None;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| "读取压缩包条目失败")?;
        let Some(safe_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err("安全拦截：压缩包包含非法路径穿越条目".into());
        };
        total_uncompressed = total_uncompressed.saturating_add(entry.size());
        if total_uncompressed > MAX_ZIP_UNCOMPRESSED_BYTES as u64 {
            return Err(format!(
                "安全拦截：压缩包解压后体积超过上限（最大 {} MB）",
                MAX_ZIP_UNCOMPRESSED_BYTES / (1024 * 1024)
            ));
        }
        if safe_path.to_string_lossy() == "package.json" {
            package_index = Some(i);
        }
    }

    let index = package_index.ok_or("压缩包内缺少 package.json 主文件")?;
    let entry = archive.by_index(index).map_err(|_| "读取 package.json 失败")?;
    let mut limited = entry.take((MAX_ZIP_UNCOMPRESSED_BYTES as u64) + 1);
    let mut json_bytes = Vec::new();
    limited
        .read_to_end(&mut json_bytes)
        .map_err(|_| "解压 package.json 失败")?;
    if json_bytes.len() > MAX_ZIP_UNCOMPRESSED_BYTES {
        return Err("安全拦截：package.json 实际解压大小超出上限".into());
    }
    Ok(json_bytes)
}

/// 纯数据库查询导出函数（可供 Tauri 命令与自动化测试直接调用）。
pub(crate) fn export_world_package_with_conn(
    connection: &Connection,
    input: &ExportWorldPackageInput,
) -> Result<ExportWorldPackageResult, String> {
    let definition = store::load_definition(connection, input.worldbook_id)?
        .ok_or("只有新模型世界支持导出 .yidian 世界包")?;
    let (wb_name, wb_genre, wb_summary, raw_definition, active_branch_id): (String, String, String, String, i64) =
        connection
            .query_row(
                "SELECT name, COALESCE(genre,''), COALESCE(summary,''), COALESCE(rawDefinition,'{}'), activeBranchId \
                 FROM Worldbook WHERE id=?1",
                [input.worldbook_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .map_err(|_| "未找到要导出的世界")?;

    let base_world: WorldDef = serde_json::from_value(definition["model"].clone())
        .map_err(|_| "世界模型定义格式无效，无法导出")?;
    let stored_chapters = store::load_chapters(connection, input.worldbook_id, active_branch_id)?;
    let initial_chapter = extract_immutable_initial_chapter(&raw_definition, &stored_chapters)?;

    // 只保留纯世界模型字段（剥离任何本地数据库 id 或核验外键）
    let clean_definition = json!({
        "meta": definition.get("meta").cloned().unwrap_or_else(|| json!({"genre": wb_genre, "language": "zh-CN"})),
        "world": definition.get("world").cloned().unwrap_or_else(|| json!({"name": wb_name, "summary": wb_summary})),
        "model": definition["model"],
        "answerPlan": definition.get("answerPlan").cloned().unwrap_or_else(|| json!([])),
    });

    let archive = match input.package_kind {
        PackageKind::WorldSeed => None,
        PackageKind::SaveArchive => {
            let branch_name: String = connection
                .query_row(
                    "SELECT name FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2",
                    params![active_branch_id, input.worldbook_id],
                    |row| row.get(0),
                )
                .unwrap_or_else(|_| "主时间线".into());

            let chapters = stored_chapters
                .iter()
                .map(|ch| ExportedChapter {
                    seq: ch.seq,
                    status: ch.status.clone(),
                    start_event: ch.start_event,
                    start_turn: ch.start_turn,
                    chapter: strip_chapter_runtime_meta(&ch.chapter),
                })
                .collect::<Vec<_>>();

            let turns_raw = store::load_turns(connection, input.worldbook_id, active_branch_id)?;
            let turn_id_to_seq = turns_raw
                .iter()
                .map(|t| (t.id, t.seq))
                .collect::<BTreeMap<_, _>>();
            let turns = turns_raw
                .into_iter()
                .map(|t| ExportedTurn {
                    seq: t.seq,
                    input_text: t.input_text,
                    action_id: t.action_id,
                    narration: t.narration,
                    result: t.result,
                })
                .collect::<Vec<_>>();

            let mut stmt = connection
                .prepare("SELECT seq, nodeId, payload FROM SimulationEvent WHERE worldbookId=?1 AND branchId=?2 ORDER BY seq")
                .map_err(|_| "读取事件列表失败")?;
            let events = stmt
                .query_map(params![input.worldbook_id, active_branch_id], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?, row.get::<_, String>(2)?))
                })
                .map_err(|_| "读取事件列表失败")?
                .map(|item| {
                    let (seq, node_id, payload_str) = item.map_err(|_| "读取事件行失败")?;
                    let payload: Event = serde_json::from_str(&payload_str).map_err(|_| "事件格式无效")?;
                    let turn_seq = node_id.and_then(|id| turn_id_to_seq.get(&id).copied());
                    Ok(ExportedEvent { seq, turn_seq, payload })
                })
                .collect::<Result<Vec<_>, String>>()?;

            Some(PackageArchive {
                branch_name,
                chapters,
                turns,
                events,
            })
        }
    };

    let manifest = WorldPackageManifest {
        title: definition["world"]["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&wb_name)
            .to_string(),
        genre: definition["meta"]["genre"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&wb_genre)
            .to_string(),
        summary: definition["world"]["summary"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&wb_summary)
            .to_string(),
        author_note: input.author_note.clone().unwrap_or_default().trim().to_string(),
        model_version: MODEL_VERSION,
        required_modules: required_module_names(&base_world),
        director_enabled: base_world.director.is_some(),
    };

    let exported_at: String = connection
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |r| r.get(0))
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());

    let mut package = YidianWorldPackage {
        format: PACKAGE_FORMAT.into(),
        schema_version: CURRENT_PACKAGE_SCHEMA_VERSION,
        package_kind: input.package_kind,
        exported_at,
        app_version: env!("CARGO_PKG_VERSION").into(),
        content_sha256: String::new(),
        manifest: manifest.clone(),
        seed: PackageSeed {
            definition: clean_definition,
            initial_chapter,
        },
        archive,
    };
    package.content_sha256 = compute_package_content_sha256(&package)?;

    let package_value = serde_json::to_value(&package).map_err(|_| "序列化世界包失败")?;
    assert_no_secrets_in_package(&package_value)?;
    let pretty_json = serde_json::to_string_pretty(&package_value).map_err(|_| "格式化世界包 JSON 失败")?;

    let (bytes, ext) = match input.file_format {
        PackageFileFormat::Json => (pretty_json.into_bytes(), "yidian.json"),
        PackageFileFormat::Zip => (encode_zip_package(pretty_json.as_bytes())?, "yidian.zip"),
    };

    let kind_suffix = match input.package_kind {
        PackageKind::WorldSeed => "seed",
        PackageKind::SaveArchive => "save",
    };
    let file_name = format!("{}-{kind_suffix}.{ext}", sanitize_file_stem(&manifest.title));

    Ok(ExportWorldPackageResult {
        file_name,
        file_format: input.file_format,
        package_kind: input.package_kind,
        content_sha256: package.content_sha256,
        byte_size: bytes.len(),
        manifest,
        content_base64: encode_base64(&bytes),
    })
}

fn verify_package_bytes(file_name: &str, raw_bytes: &[u8]) -> Result<(VerifiedPackage, PreflightReport), (Vec<String>, PreflightReport, Option<YidianWorldPackage>)> {
    let mut preflight = PreflightReport::pass();
    let json_bytes = match extract_package_json_bytes(file_name, raw_bytes) {
        Ok(b) => b,
        Err(err) => {
            preflight.push("BLOCKING", "file", err.clone());
            return Err((vec![err], preflight, None));
        }
    };
    let raw_value: Value = match serde_json::from_slice(&json_bytes) {
        Ok(v) => v,
        Err(err) => {
            let msg = format!("世界包 JSON 无法解析：{err}");
            preflight.push("BLOCKING", "json", msg.clone());
            return Err((vec![msg], preflight, None));
        }
    };
    if let Err(err) = assert_no_secrets_in_package(&raw_value) {
        preflight.push("BLOCKING", "security", err.clone());
        return Err((vec![err], preflight, None));
    }
    let package: YidianWorldPackage = match serde_json::from_value(raw_value) {
        Ok(p) => p,
        Err(err) => {
            let msg = format!("世界包结构不符合 .yidian 协议：{err}");
            preflight.push("BLOCKING", "schema", msg.clone());
            return Err((vec![msg], preflight, None));
        }
    };

    let mut errors = Vec::new();
    if package.format != PACKAGE_FORMAT {
        let msg = format!("不支持的世界包格式「{}」", package.format);
        preflight.push("BLOCKING", "format", msg.clone());
        errors.push(msg);
    }

    let version_report = SchemaMigrationPreflight::check_package_version(package.schema_version, CURRENT_PACKAGE_SCHEMA_VERSION);
    for issue in version_report.issues {
        if issue.severity == "BLOCKING" {
            errors.push(issue.message.clone());
        }
        preflight.push(&issue.severity, issue.field, issue.message);
    }

    match compute_package_content_sha256(&package) {
        Ok(expected) if expected == package.content_sha256 => {}
        Ok(_) => {
            let msg = "世界包完整性校验失败（contentSha256 不匹配，文件可能已被篡改或损坏）".to_string();
            preflight.push("BLOCKING", "contentSha256", msg.clone());
            errors.push(msg);
        }
        Err(err) => {
            preflight.push("BLOCKING", "contentSha256", err.clone());
            errors.push(err);
        }
    }

    if !errors.is_empty() {
        return Err((errors, preflight, Some(package)));
    }

    // 拼装完整首章草案走既有 draft::check_draft（含首章可达性 BFS 预演）
    let canonical_draft_json = json!({
        "modelVersion": MODEL_VERSION,
        "meta": package.seed.definition.get("meta").cloned().unwrap_or_else(|| json!({})),
        "world": package.seed.definition.get("world").cloned().unwrap_or_else(|| json!({})),
        "model": package.seed.definition.get("model").cloned().unwrap_or_else(|| json!({})),
        "answerPlan": package.seed.definition.get("answerPlan").cloned().unwrap_or_else(|| json!([])),
        "chapter": strip_chapter_runtime_meta(&package.seed.initial_chapter),
    });

    let check = check_draft(&canonical_draft_json);
    if !check.issues.is_empty() || check.draft.is_none() {
        let issues = issue_lines(&check.issues);
        for line in &issues {
            preflight.push("BLOCKING", "seed", line.clone());
        }
        let errs = if issues.is_empty() {
            vec!["世界种子模型校验未通过".into()]
        } else {
            issues
        };
        return Err((errs, preflight, Some(package)));
    }
    let draft = check.draft.unwrap();

    // 干跑存档校验
    let (replayed_world, replayed_state, replayed_known) = match package.package_kind {
        PackageKind::WorldSeed => {
            let world = extended_world(&draft.model, &draft.chapter.additions);
            let state = WorldState::initial(&world);
            let known = known_facts(&world, &[]);
            (world, state, known)
        }
        PackageKind::SaveArchive => {
            let Some(archive) = &package.archive else {
                let msg = "SAVE_ARCHIVE 类型世界包缺少 archive 数据".to_string();
                preflight.push("BLOCKING", "archive", msg.clone());
                return Err((vec![msg], preflight, Some(package)));
            };
            if archive.chapters.is_empty() {
                let msg = "存档包至少需要包含 1 个章节".to_string();
                preflight.push("BLOCKING", "archive.chapters", msg.clone());
                return Err((vec![msg], preflight, Some(package)));
            }
            let mut merged_additions = Additions::default();
            let mut prev_chapter_meta: Option<(i64, usize, usize)> = None;
            let mut parsed_chapters = Vec::with_capacity(archive.chapters.len());
            for ch in &archive.chapters {
                if ch.start_event > archive.events.len() || ch.start_turn > archive.turns.len() {
                    let msg = format!("第 {} 章的起点偏移超出存档事件/回合数量", ch.seq);
                    preflight.push("BLOCKING", "archive.chapters", msg.clone());
                    return Err((vec![msg], preflight, Some(package)));
                }
                if let Some((prev_seq, prev_event, prev_turn)) = prev_chapter_meta {
                    if ch.seq <= prev_seq || ch.start_event < prev_event || ch.start_turn < prev_turn {
                        let msg = format!(
                            "存档第 {} 章序号或起点偏移不是单调递增（seq={}, startEvent={}, startTurn={}）",
                            ch.seq, ch.seq, ch.start_event, ch.start_turn
                        );
                        preflight.push("BLOCKING", "archive.chapters", msg.clone());
                        return Err((vec![msg], preflight, Some(package)));
                    }
                }
                prev_chapter_meta = Some((ch.seq, ch.start_event, ch.start_turn));
                let parsed: Chapter = match serde_json::from_value(strip_chapter_runtime_meta(&ch.chapter)) {
                    Ok(c) => c,
                    Err(e) => {
                        let msg = format!("存档第 {} 章格式无效：{e}", ch.seq);
                        preflight.push("BLOCKING", "archive.chapters", msg.clone());
                        return Err((vec![msg], preflight, Some(package)));
                    }
                };
                if parsed.steps.is_empty() {
                    let msg = format!("存档第 {} 章缺少步骤（steps 不能为空）", ch.seq);
                    preflight.push("BLOCKING", "archive.chapters", msg.clone());
                    return Err((vec![msg], preflight, Some(package)));
                }
                parsed_chapters.push((ch.seq, ch.status.clone(), ch.start_event, parsed.steps));
                merged_additions.entities.extend(parsed.additions.entities);
                merged_additions.routes.extend(parsed.additions.routes);
                merged_additions.actions.extend(parsed.additions.actions);
                merged_additions.materials.extend(parsed.additions.materials);
                merged_additions.statements.extend(parsed.additions.statements);
                merged_additions.items.extend(parsed.additions.items);
                for (k, slots) in parsed.additions.slots {
                    merged_additions.slots.entry(k).or_default().extend(slots);
                }
                for ability in parsed.additions.abilities {
                    if !merged_additions.abilities.iter().any(|a| a.key == ability.key) {
                        merged_additions.abilities.push(ability);
                    }
                }
                for sheet in parsed.additions.sheets {
                    if !merged_additions.sheets.iter().any(|s| s.key == sheet.key) {
                        merged_additions.sheets.push(sheet);
                    }
                }
                for arc in parsed.additions.director_arcs {
                    if !merged_additions.director_arcs.iter().any(|a| a.id == arc.id) {
                        merged_additions.director_arcs.push(arc);
                    }
                }
                for routine in parsed.additions.director_routines {
                    if !merged_additions.director_routines.iter().any(|r| r.id == routine.id) {
                        merged_additions.director_routines.push(routine);
                    }
                }
            }
            let world = extended_world(&draft.model, &merged_additions);
            if let Err(err) = world.validate() {
                let msg = format!("存档合并后世界模型一致性校验失败：{err}");
                preflight.push("BLOCKING", "archive.model", msg.clone());
                return Err((vec![msg], preflight, Some(package)));
            }
            let raw_events = archive.events.iter().map(|e| e.payload.clone()).collect::<Vec<_>>();
            if let Some((seq, _, start_event, steps)) = parsed_chapters.iter().rev().find(|(_, status, _, _)| status == "ACTIVE") {
                let done_at_start = steps_done(&world, &raw_events[..*start_event], *start_event, steps);
                if *start_event == raw_events.len() && done_at_start == steps.len() {
                    let msg = format!("存档当前激活的第 {seq} 章在开局（0 个本章事件）即已满足全部步骤，属于损坏章节");
                    preflight.push("BLOCKING", "archive.chapters", msg.clone());
                    return Err((vec![msg], preflight, Some(package)));
                } else if done_at_start == steps.len() {
                    preflight.push(
                        "WARNING",
                        "archive.chapters",
                        format!("存档当前激活的第 {seq} 章在起点处所有步骤条件已满足"),
                    );
                }
            }
            let state = WorldState::replay(&world, &raw_events);
            let known = known_facts(&world, &raw_events);
            (world, state, known)
        }
    };

    Ok((
        VerifiedPackage {
            package,
            draft,
            canonical_draft_json,
            replayed_world,
            replayed_state,
            replayed_known,
        },
        preflight,
    ))
}

fn resolve_unique_world_name(connection: &Connection, base: &str) -> Result<String, String> {
    let trimmed = base.trim();
    let base_name = if trimmed.is_empty() { "导入的世界" } else { trimmed };
    let mut stmt = connection
        .prepare("SELECT name FROM Worldbook")
        .map_err(|_| "查询已有世界名称失败")?;
    let existing = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| "查询已有世界名称失败")?
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(|_| "读取已有世界名称失败")?;
    if !existing.contains(base_name) {
        return Ok(base_name.to_string());
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{base_name}（导入 #{idx}）");
        if !existing.contains(&candidate) {
            return Ok(candidate);
        }
        idx += 1;
    }
}

pub(crate) fn preview_world_package_with_conn(
    connection: &Connection,
    input: &WorldPackagePayloadInput,
) -> Result<WorldPackagePreview, String> {
    let bytes = decode_base64(&input.content_base64)?;
    match verify_package_bytes(&input.file_name, &bytes) {
        Ok((verified, preflight)) => {
            let resolved_title = resolve_unique_world_name(connection, &verified.package.manifest.title)?;
            let (chapter_count, turn_count, event_count) = match &verified.package.archive {
                Some(a) => (a.chapters.len(), a.turns.len(), a.events.len()),
                None => (1, 0, 0),
            };
            Ok(WorldPackagePreview {
                valid: true,
                package_kind: Some(verified.package.package_kind),
                schema_version: Some(verified.package.schema_version),
                content_sha256: Some(verified.package.content_sha256),
                manifest: Some(verified.package.manifest),
                chapter_count,
                turn_count,
                event_count,
                resolved_title: Some(resolved_title),
                preflight,
                errors: Vec::new(),
            })
        }
        Err((errors, preflight, partial)) => Ok(WorldPackagePreview {
            valid: false,
            package_kind: partial.as_ref().map(|p| p.package_kind),
            schema_version: partial.as_ref().map(|p| p.schema_version),
            content_sha256: partial.as_ref().map(|p| p.content_sha256.clone()),
            manifest: partial.map(|p| p.manifest),
            chapter_count: 0,
            turn_count: 0,
            event_count: 0,
            resolved_title: None,
            preflight,
            errors,
        }),
    }
}

/// 专用原子建库事务（支持 `WORLD_SEED` 与 `SAVE_ARCHIVE`，保持 `sourceType='WORLD_MODEL'` 以挂载新模型工作区）。
pub(crate) fn import_world_package_with_conn(
    connection: &mut Connection,
    input: &WorldPackagePayloadInput,
) -> Result<ImportWorldPackageResult, String> {
    let bytes = decode_base64(&input.content_base64)?;
    let (verified, _preflight) = verify_package_bytes(&input.file_name, &bytes).map_err(|(errors, _, _)| {
        format!("世界包导入预检未通过：{}", errors.join("；"))
    })?;

    let title = resolve_unique_world_name(connection, &verified.package.manifest.title)?;
    let mut raw_draft = verified.canonical_draft_json.clone();
    if let Some(world_obj) = raw_draft.get_mut("world").and_then(Value::as_object_mut) {
        world_obj.insert("name".into(), json!(title));
    }
    let imported_kind_tag = match verified.package.package_kind {
        PackageKind::WorldSeed => "IMPORTED_SEED",
        PackageKind::SaveArchive => "IMPORTED_SAVE",
    };
    if let Some(meta_obj) = raw_draft.get_mut("meta").and_then(Value::as_object_mut) {
        meta_obj.insert("importedKind".into(), json!(imported_kind_tag));
    }

    let mut draft = verified.draft;
    draft.world.name = title.clone();
    let world = &draft.model;
    let name_of = |w: &WorldDef, key: &str| w.entity(key).map_or(key.to_string(), |e| e.name.clone());
    let genre = verified.package.manifest.genre.clone();
    let regions = world
        .entities
        .iter()
        .filter(|entity| entity.kind == EntityKind::Location)
        .map(|entity| json!({"name": entity.name, "description": entity.description}))
        .collect::<Vec<_>>();
    let regions_json = serde_json::to_string_pretty(&regions).map_err(|_| "序列化地点列表失败")?;
    let pretty_raw = serde_json::to_string_pretty(&raw_draft).map_err(|_| "序列化世界草案失败")?;

    let branch_name = verified
        .package
        .archive
        .as_ref()
        .map(|a| a.branch_name.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("主时间线")
        .to_string();

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启世界包导入事务失败：{error}"))?;

    // 保持 sourceType = 'WORLD_MODEL' 确保前端挂载新模型工作区，导入来源由 meta.importedKind 诚实标注
    transaction
        .execute(
            "INSERT INTO Worldbook(name,genre,sourceType,summary,rules,regions,factions,economy,rawDefinition,createdAt,updatedAt) \
             VALUES(?1,?2,'WORLD_MODEL',?3,'[]',?4,'[]','{}',?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
            params![title, genre, draft.world.summary, regions_json, pretty_raw],
        )
        .map_err(|error| format!("写入导入世界失败：{error}"))?;
    let worldbook_id = transaction.last_insert_rowid();

    transaction
        .execute(
            "INSERT INTO NarrativeBranch(worldbookId,key,name,createdAt,updatedAt) \
             VALUES(?1,'main',?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
            params![worldbook_id, branch_name],
        )
        .map_err(|error| format!("创建导入时间线分支失败：{error}"))?;
    let branch_id = transaction.last_insert_rowid();

    transaction
        .execute(
            "INSERT INTO WorldbookVersion(worldbookId,version,isPublished,name,sourceType,sourceTemplateId,summary,rules,regions,factions,economy,rawDefinition,createdAt,updatedAt) \
             VALUES(?1,1,1,?2,'WORLD_MODEL',NULL,?3,'[]',?4,'[]','{}',?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
            params![worldbook_id, title, draft.world.summary, regions_json, pretty_raw],
        )
        .map_err(|error| format!("创建导入世界版本失败：{error}"))?;
    let version_id = transaction.last_insert_rowid();

    transaction
        .execute(
            "UPDATE Worldbook SET publishedVersionId=?2, activeBranchId=?3, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![worldbook_id, version_id, branch_id],
        )
        .map_err(|error| format!("绑定导入世界发布版本失败：{error}"))?;

    let mut player_id = None;
    let mut player_line = String::new();
    for entity in world.entities.iter().filter(|e| e.kind == EntityKind::Actor) {
        let profile = entity.profile.clone().unwrap_or_default();
        let playable = entity.key == world.player;
        let profile_json = serde_json::to_string_pretty(&json!({
            "modelKey": entity.key,
            "description": entity.description,
            "agenda": profile.agenda,
            "motivation": profile.motivation,
        }))
        .map_err(|_| "序列化人物资料失败")?;
        transaction
            .execute(
                "INSERT INTO Actor(worldbookId,name,role,biography,profile,resources,isPlayable,createdAt,updatedAt) \
                 VALUES(?1,?2,?3,?4,?5,'[]',?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
                params![worldbook_id, entity.name, profile.role, profile.biography, profile_json, i64::from(playable)],
            )
            .map_err(|error| format!("写入导入人物失败：{error}"))?;
        if playable {
            player_id = Some(transaction.last_insert_rowid());
            player_line = format!("{} / {}：{}", entity.name, profile.role, profile.biography);
        }
    }
    let player_id = player_id.ok_or("世界包缺少玩家人物")?;

    let latest_chapter_title = verified
        .package
        .archive
        .as_ref()
        .and_then(|a| a.chapters.last())
        .and_then(|c| c.chapter["title"].as_str())
        .unwrap_or(&draft.chapter.title)
        .to_string();
    let current_scene = name_of(&verified.replayed_world, &verified.replayed_state.location);
    let current_time = verified
        .replayed_state
        .slot(TIME_ENTITY, TIME_SLOT)
        .unwrap_or_default()
        .to_string();

    transaction
        .execute(
            "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState,createdAt,updatedAt) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
            params![
                worldbook_id,
                version_id,
                branch_id,
                current_scene,
                latest_chapter_title,
                current_time,
                json!({"worldModel": MODEL_VERSION}).to_string(),
                json!(verified.replayed_state.resources).to_string(),
            ],
        )
        .map_err(|error| format!("创建导入模拟状态失败：{error}"))?;

    // 写入与 create_model_world 对齐的核心记忆行
    let insert_mem = |key: String, content: String, importance: i64| -> Result<(), String> {
        transaction
            .execute(
                "INSERT INTO MemoryEntry(worldbookId,branchId,actorId,type,memoryKey,content,importance,isCompressed,isPermanent,createdAt,updatedAt) \
                 VALUES(?1,?2,?3,'PERMANENT_MEMORY',?4,?5,?6,0,1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) \
                 ON CONFLICT(worldbookId, type, memoryKey) DO UPDATE SET \
                 branchId=excluded.branchId, actorId=excluded.actorId, content=excluded.content, \
                 importance=excluded.importance, isCompressed=0, isPermanent=1, updatedAt=CURRENT_TIMESTAMP",
                params![worldbook_id, branch_id, player_id, key, json!(content).to_string(), importance],
            )
            .map_err(|error| format!("写入导入基础记忆失败：{error}"))?;
        Ok(())
    };
    insert_mem(format!("world-core-{worldbook_id}"), format!("{title}：{}", draft.world.summary), 100)?;
    insert_mem(format!("playable-actor-{player_id}"), player_line, 96)?;

    // 写入 WorldModel（reviewCallId = NULL，绝不借用外来核验记录）
    let model_definition = json!({
        "meta": raw_draft["meta"],
        "world": draft.world,
        "model": draft.model,
        "answerPlan": draft.answer_plan,
    });
    store::save_definition(&transaction, worldbook_id, &model_definition, None)?;

    let (chapter_count, turn_count, event_count) = match &verified.package.archive {
        None => {
            let chapter_json = serde_json::to_value(&draft.chapter).map_err(|_| "序列化首章失败")?;
            store::append_chapter(&transaction, worldbook_id, branch_id, &chapter_json, "ACTIVE", (0, 0))?;
            (1, 0, 0)
        }
        Some(archive) => {
            for ch in &archive.chapters {
                let clean_ch = strip_chapter_runtime_meta(&ch.chapter);
                store::append_chapter(
                    &transaction,
                    worldbook_id,
                    branch_id,
                    &clean_ch,
                    &ch.status,
                    (ch.start_event, ch.start_turn),
                )?;
            }
            // 先写 WorldTurn 建立 turnSeq -> new_turn_id，再直写 SimulationEvent（零循环 UPDATE 覆写风险）
            let mut turn_seq_to_id = BTreeMap::<i64, i64>::new();
            for turn in &archive.turns {
                transaction
                    .execute(
                        "INSERT INTO WorldTurn(worldbookId,branchId,seq,inputText,actionId,narration,result) \
                         VALUES(?1,?2,?3,?4,?5,?6,?7)",
                        params![
                            worldbook_id,
                            branch_id,
                            turn.seq,
                            turn.input_text,
                            turn.action_id,
                            turn.narration,
                            turn.result.to_string(),
                        ],
                    )
                    .map_err(|error| format!("导入游玩回合失败：{error}"))?;
                turn_seq_to_id.insert(turn.seq, transaction.last_insert_rowid());
            }
            for (idx, ev) in archive.events.iter().enumerate() {
                let node_id = ev.turn_seq.and_then(|s| turn_seq_to_id.get(&s).copied());
                let payload_val = serde_json::to_value(&ev.payload).map_err(|_| "序列化导入事件失败")?;
                let kind = payload_val["kind"].as_str().unwrap_or_default().to_string();
                let seq = (idx as i64) + 1;
                transaction
                    .execute(
                        "INSERT INTO SimulationEvent(worldbookId,branchId,nodeId,seq,kind,payload) \
                         VALUES(?1,?2,?3,?4,?5,?6)",
                        params![worldbook_id, branch_id, node_id, seq, kind, payload_val.to_string()],
                    )
                    .map_err(|error| format!("导入事件日志失败：{error}"))?;
            }
            if !archive.events.is_empty() {
                checkpoint::save_checkpoint(
                    &transaction,
                    worldbook_id,
                    branch_id,
                    &verified.replayed_world,
                    &verified.replayed_state,
                    &verified.replayed_known,
                    archive.events.len(),
                )?;
                let chronicle_chapters = archive
                    .chapters
                    .iter()
                    .filter_map(|ch| {
                        serde_json::from_value::<Chapter>(strip_chapter_runtime_meta(&ch.chapter))
                            .ok()
                            .map(|parsed| (ch.seq, ch.start_event, parsed, ch.status.clone()))
                    })
                    .collect::<Vec<_>>();
                let raw_events = archive
                    .events
                    .iter()
                    .map(|ev| ev.payload.clone())
                    .collect::<Vec<_>>();
                recall::rebuild_branch_chronicle(
                    &transaction,
                    worldbook_id,
                    branch_id,
                    &verified.replayed_world,
                    &chronicle_chapters,
                    &raw_events,
                )?;
            }
            (archive.chapters.len(), archive.turns.len(), archive.events.len())
        }
    };

    transaction
        .commit()
        .map_err(|error| format!("提交世界包导入事务失败：{error}"))?;

    Ok(ImportWorldPackageResult {
        worldbook_id,
        version_id,
        branch_id,
        title,
        package_kind: verified.package.package_kind,
        chapter_count,
        turn_count,
        event_count,
    })
}

fn open(state: &State<'_, AppState>) -> Result<Connection, String> {
    let paths = state.current_paths()?;
    Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))
}

#[tauri::command]
pub fn export_world_package(
    state: State<'_, AppState>,
    input: ExportWorldPackageInput,
) -> Result<ExportWorldPackageResult, String> {
    let connection = open(&state)?;
    export_world_package_with_conn(&connection, &input)
}

#[tauri::command]
pub fn preview_world_package(
    state: State<'_, AppState>,
    input: WorldPackagePayloadInput,
) -> Result<WorldPackagePreview, String> {
    let connection = open(&state)?;
    preview_world_package_with_conn(&connection, &input)
}

#[tauri::command]
pub fn import_world_package(
    state: State<'_, AppState>,
    input: WorldPackagePayloadInput,
) -> Result<ImportWorldPackageResult, String> {
    let mut connection = open(&state)?;
    import_world_package_with_conn(&mut connection, &input)
}

#[cfg(test)]
#[path = "world_package_tests.rs"]
mod tests;
