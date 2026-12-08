//! 规范化状态检查点缓存（`WorldStateCheckpoint`）与只读迁移预检（`SchemaMigrationPreflight`）。
//!
//! 设计铁律（见 docs/四维演进架构设计 第 7.1.1 节）：
//! 1. `SimulationEvent` 始终是唯一事实来源；检查点仅作为加速缓存，每逢章末或累计满 `CHECKPOINT_INTERVAL` 条事件顺带写入；
//! 2. `stateSha256` 同时覆盖合并后 `WorldDef` 指纹、`stateJson` 与 `knownJson`，确保续章新增实体/改道时旧检查点自动失效；
//! 3. 检查点损坏、哈希失配或版本不兼容时，**绝不静默伪装为空状态**——立即记警告日志、清理坏行并从事件 `#0` 确定性全量重放。

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::known::{initial_known, step_known, Known};
use super::modules::SheetDef;
use super::{Event, WorldDef, WorldState};

pub(crate) const CHECKPOINT_SCHEMA_VERSION: i64 = 1;
pub(crate) const CHECKPOINT_INTERVAL: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreflightIssue {
    pub severity: String, // "INFO" | "WARNING" | "BLOCKING"
    pub field: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreflightReport {
    pub ok: bool,
    pub issues: Vec<PreflightIssue>,
}

impl PreflightReport {
    pub(crate) fn pass() -> Self {
        Self { ok: true, issues: Vec::new() }
    }

    pub(crate) fn push(&mut self, severity: &str, field: impl Into<String>, message: impl Into<String>) {
        if severity == "BLOCKING" {
            self.ok = false;
        }
        self.issues.push(PreflightIssue {
            severity: severity.to_string(),
            field: field.into(),
            message: message.into(),
        });
    }
}

/// 只读 Schema 迁移预检：预检检查点版本、扩展表列演进及 `.yidian` 世界包协议版本。
pub(crate) struct SchemaMigrationPreflight;

impl SchemaMigrationPreflight {
    pub(crate) fn check_checkpoint_version(stored_version: i64) -> PreflightReport {
        let mut report = PreflightReport::pass();
        if stored_version != CHECKPOINT_SCHEMA_VERSION {
            report.push(
                "BLOCKING",
                "checkpoint.schemaVersion",
                format!(
                    "检查点版本 {stored_version} 与当前版本 {CHECKPOINT_SCHEMA_VERSION} 不一致，需从事件 #0 重新计算"
                ),
            );
        }
        report
    }

    pub(crate) fn check_package_version(package_version: u32, current_supported: u32) -> PreflightReport {
        let mut report = PreflightReport::pass();
        if package_version == 0 {
            report.push("BLOCKING", "package.schemaVersion", "世界包协议版本号无效（不能为 0）");
        } else if package_version > current_supported {
            report.push(
                "BLOCKING",
                "package.schemaVersion",
                format!("该世界包需要更高版本客户端（包版本 v{package_version}，当前最高支持 v{current_supported}）"),
            );
        }
        report
    }

    /// 预检自定义扩展表列结构变更：允许安全新增列（旧行补空值），拦截删除列或更改列类型。
    pub(crate) fn check_sheet_evolution(before: &SheetDef, after: &SheetDef) -> PreflightReport {
        let mut report = PreflightReport::pass();
        let before_cols = before
            .columns
            .iter()
            .map(|c| (c.key.as_str(), c))
            .collect::<BTreeMap<_, _>>();
        let after_cols = after
            .columns
            .iter()
            .map(|c| (c.key.as_str(), c))
            .collect::<BTreeMap<_, _>>();

        for (key, old_col) in &before_cols {
            match after_cols.get(key) {
                None => report.push(
                    "BLOCKING",
                    format!("sheets.{}.columns.{key}", after.key),
                    format!("禁止删除已有列「{}」（{}），避免历史行数据丢失", old_col.label, key),
                ),
                Some(new_col) if new_col.kind != old_col.kind => report.push(
                    "BLOCKING",
                    format!("sheets.{}.columns.{key}.kind", after.key),
                    format!("禁止更改列「{}」的类型（{:?} -> {:?}）", old_col.label, old_col.kind, new_col.kind),
                ),
                _ => {}
            }
        }
        for (key, new_col) in &after_cols {
            if !before_cols.contains_key(key) {
                report.push(
                    "INFO",
                    format!("sheets.{}.columns.{key}", after.key),
                    format!("新增列「{}」，历史行将自动补空默认值", new_col.label),
                );
            }
        }
        report
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CheckpointLoadStatus {
    Hit { at_event_seq: usize, tail_replayed: usize },
    MissFullReplay,
    RecoveredFromCorruption { reason: String },
}

pub(crate) fn world_fingerprint(world: &WorldDef) -> Result<String, String> {
    let serialized = serde_json::to_string(world).map_err(|_| "计算世界模型指纹失败")?;
    let mut hasher = Sha256::new();
    hasher.update(serialized.as_bytes());
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn compute_checkpoint_sha256(world_fp: &str, state_json: &str, known_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(world_fp.as_bytes());
    hasher.update(b"\x1e");
    hasher.update(state_json.as_bytes());
    hasher.update(b"\x1e");
    hasher.update(known_json.as_bytes());
    hex::encode(hasher.finalize())
}

pub(crate) fn should_save_checkpoint(event_count: usize, chapter_finished: bool) -> bool {
    event_count > 0 && (chapter_finished || event_count % CHECKPOINT_INTERVAL == 0)
}

pub(crate) fn save_checkpoint(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    at_event_seq: usize,
) -> Result<(), String> {
    let world_fp = world_fingerprint(world)?;
    let state_json = serde_json::to_string(state).map_err(|e| format!("序列化检查点状态失败：{e}"))?;
    let known_json = serde_json::to_string(known).map_err(|e| format!("序列化检查点认知失败：{e}"))?;
    let digest = compute_checkpoint_sha256(&world_fp, &state_json, &known_json);
    connection
        .execute(
            "INSERT INTO WorldStateCheckpoint(worldbookId,branchId,atEventSeq,schemaVersion,stateJson,knownJson,stateSha256,updatedAt) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,CURRENT_TIMESTAMP) \
             ON CONFLICT(worldbookId,branchId,atEventSeq) DO UPDATE SET \
             schemaVersion=excluded.schemaVersion, stateJson=excluded.stateJson, knownJson=excluded.knownJson, \
             stateSha256=excluded.stateSha256, updatedAt=CURRENT_TIMESTAMP",
            params![
                worldbook_id,
                branch_id,
                at_event_seq as i64,
                CHECKPOINT_SCHEMA_VERSION,
                state_json,
                known_json,
                digest,
            ],
        )
        .map_err(|error| format!("写入状态检查点失败：{error}"))?;
    Ok(())
}

pub(crate) fn invalidate_branch_checkpoints(connection: &Connection, worldbook_id: i64, branch_id: i64) -> Result<(), String> {
    connection
        .execute(
            "DELETE FROM WorldStateCheckpoint WHERE worldbookId=?1 AND branchId=?2",
            params![worldbook_id, branch_id],
        )
        .map_err(|error| format!("清理过期状态检查点失败：{error}"))?;
    Ok(())
}

fn full_replay(world: &WorldDef, events: &[Event]) -> (WorldState, Known) {
    let mut state = WorldState::initial(world);
    let mut known = initial_known(world, &state);
    for event in events {
        state.apply(event);
        step_known(world, &state, &mut known, event);
    }
    (state, known)
}

/// 优先命中有效检查点执行尾部增量重放；任何损坏、哈希失配或版本不兼容均记录警告、标废坏行并回退 `#0` 全量重放。
pub(crate) fn load_state_and_known(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    events: &[Event],
) -> (WorldState, Known, CheckpointLoadStatus) {
    let row: Option<(i64, i64, i64, String, String, String)> = connection
        .query_row(
            "SELECT id, atEventSeq, schemaVersion, stateJson, knownJson, stateSha256 \
             FROM WorldStateCheckpoint \
             WHERE worldbookId=?1 AND branchId=?2 \
             ORDER BY atEventSeq DESC LIMIT 1",
            params![worldbook_id, branch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()
        .unwrap_or(None);

    let Some((row_id, at_seq_raw, schema_version, state_json, known_json, stored_sha)) = row else {
        let (state, known) = full_replay(world, events);
        return (state, known, CheckpointLoadStatus::MissFullReplay);
    };

    let recover = |reason: String| {
        log::warn!(
            "WorldStateCheckpoint corrupted/stale (worldbookId={}, branchId={}, id={}): {}; falling back to #0 full replay",
            worldbook_id,
            branch_id,
            row_id,
            reason
        );
        let _ = connection.execute("DELETE FROM WorldStateCheckpoint WHERE id=?1", params![row_id]);
        let (state, known) = full_replay(world, events);
        (state, known, CheckpointLoadStatus::RecoveredFromCorruption { reason })
    };

    let preflight = SchemaMigrationPreflight::check_checkpoint_version(schema_version);
    if !preflight.ok {
        let msg = preflight
            .issues
            .first()
            .map(|i| i.message.clone())
            .unwrap_or_else(|| "检查点版本不匹配".into());
        return recover(msg);
    }

    if at_seq_raw < 0 || (at_seq_raw as usize) > events.len() {
        return recover(format!(
            "检查点序号 {at_seq_raw} 超出当前事件长度 {}",
            events.len()
        ));
    }
    let at_seq = at_seq_raw as usize;

    let Ok(world_fp) = world_fingerprint(world) else {
        return recover("无法计算世界模型指纹".into());
    };
    let expected_sha = compute_checkpoint_sha256(&world_fp, &state_json, &known_json);
    if expected_sha != stored_sha {
        return recover("检查点 SHA256 校验失败或世界章节定义已演进".into());
    }

    let Ok(mut state) = serde_json::from_str::<WorldState>(&state_json) else {
        return recover("检查点 stateJson 反序列化损坏".into());
    };
    let Ok(mut known) = serde_json::from_str::<Known>(&known_json) else {
        return recover("检查点 knownJson 反序列化损坏".into());
    };

    let tail = &events[at_seq..];
    for event in tail {
        state.apply(event);
        step_known(world, &state, &mut known, event);
    }
    (
        state,
        known,
        CheckpointLoadStatus::Hit {
            at_event_seq: at_seq,
            tail_replayed: tail.len(),
        },
    )
}
