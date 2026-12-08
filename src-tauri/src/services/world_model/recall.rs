//! 长局结构化纪事（`WorldChronicle`）与三路本地混合算法上下文召回（`recall.rs`）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 7.1.1 节。
//! - **严格零剧透写入**：仅从玩家已亲历/已听闻的事件与章末总结生成纪事条目，绝不记录 `Offscreen*` 私有原因、
//!   未揭示材料、未听陈述或 `HIDDEN` 局势钟。
//! - **三路本地混合打分（< 15ms，0 额外 LLM 调用）**：
//!   1. 路 ① 硬锚点必召回（当前地点、在场人物、当前章未完成步骤关联实体）；
//!   2. 路 ② 实体与标签关键词共现打分 + 随章节缓慢衰减的 `weight`；
//!   3. 路 ③ 本地 `f32` 向量余弦相似度（当向量未就绪或 `embeddingBlob` 为空时静默降级为路 ① + 路 ②）。
//! - **召回侧双重零剧透闸门**：每条候选纪事入上下文前核对 `Known` 并经过 `play::narration_violations` 复验。
//! - **确定性自动归并**：当单分支旧章未归并纪事超过 `CONSOLIDATION_TRIGGER (40)` 条时，将最早 `20` 条按章归并
//!   为 `2–3` 条卷级摘要行（旧行标 `consolidated = 1`，产物标 `consolidated = 2`），不删除原始 `SimulationEvent`。

use std::collections::BTreeSet;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::chapter::{protected_anchors, Chapter, Step};
use super::director::KnowledgeKind;
use super::known::Known;
use super::play::narration_violations;
use super::{EntityKind, Event, WorldDef, WorldState};

pub(crate) const CONSOLIDATION_TRIGGER: usize = 40;
pub(crate) const CONSOLIDATION_BATCH: usize = 20;
const DEFAULT_RECALL_LIMIT: usize = 6;
const MIN_RECALL_SCORE: f64 = 0.15;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChronicleEntry {
    pub id: i64,
    pub chapter_seq: i64,
    pub from_event_seq: i64,
    pub to_event_seq: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_key: Option<String>,
    pub entity_keys: Vec<String>,
    pub tags: Vec<String>,
    pub summary_text: String,
    pub weight: i64,
    pub consolidated: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RecalledChronicle {
    pub entry: ChronicleEntry,
    pub score: f64,
    pub matched_by: Vec<&'static str>,
}

/// 将 `f32` 向量编码为小端字节序列（供 `WorldChronicle.embeddingBlob` 持久化）。
pub(crate) fn encode_embedding(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// 解码小端 `f32` 字节序列；长度非法或含 NaN/Inf 时返回 `None`。
pub(crate) fn decode_embedding(blob: &[u8]) -> Option<Vec<f32>> {
    if blob.is_empty() || blob.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(blob.len() / 4);
    for chunk in blob.chunks_exact(4) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if !v.is_finite() {
            return None;
        }
        out.push(v);
    }
    Some(out)
}

/// 计算两个等长向量的余弦相似度，归一化裁剪到 `[0.0, 1.0]`。
pub(crate) fn cosine_similarity(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    let (mut dot, mut na, mut nb) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in a.iter().zip(b.iter()) {
        let (xf, yf) = (f64::from(x), f64::from(y));
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= f64::EPSILON {
        return None;
    }
    Some((dot / denom).clamp(0.0, 1.0))
}

#[derive(Clone, Debug)]
struct PendingChronicleRow {
    chapter_seq: i64,
    from_event_seq: i64,
    to_event_seq: i64,
    location_key: Option<String>,
    entity_keys: Vec<String>,
    tags: Vec<String>,
    summary_text: String,
    weight: i64,
}

fn entity_name(world: &WorldDef, key: &str) -> String {
    world
        .entity(key)
        .map_or_else(|| key.to_string(), |e| e.name.clone())
}

/// 从单回合产生的玩家可见事件中提取值得沉淀到 `WorldChronicle` 的里程碑纪事。
/// 严格屏蔽 `Offscreen*` 与未公开信息。
fn extract_turn_chronicle_rows(
    world: &WorldDef,
    after: &WorldState,
    chapter_seq: i64,
    from_event_seq: usize,
    turn_events: &[Event],
    finished_chapter: Option<&Chapter>,
) -> Vec<PendingChronicleRow> {
    let mut rows = Vec::new();
    let to_event_seq = from_event_seq + turn_events.len();
    let loc = Some(after.location.clone());

    for (offset, ev) in turn_events.iter().enumerate() {
        let seq = (from_event_seq + offset + 1) as i64;
        match ev {
            Event::MaterialRevealed { material } => {
                if let Some(m) = world.materials.iter().find(|item| &item.id == material) {
                    let snippet = truncate_chars(&m.content, 60);
                    rows.push(PendingChronicleRow {
                        chapter_seq,
                        from_event_seq: seq,
                        to_event_seq: seq,
                        location_key: loc.clone(),
                        entity_keys: dedup_keys([after.location.as_str(), m.holder.as_str()]),
                        tags: vec!["线索".into(), format!("material:{material}")],
                        summary_text: format!("在{}取得材料「{}」：{snippet}", entity_name(world, &after.location), m.title),
                        weight: 78,
                    });
                }
            }
            Event::Unlocked { location } => {
                rows.push(PendingChronicleRow {
                    chapter_seq,
                    from_event_seq: seq,
                    to_event_seq: seq,
                    location_key: loc.clone(),
                    entity_keys: dedup_keys([after.location.as_str(), location.as_str()]),
                    tags: vec!["解锁".into()],
                    summary_text: format!("打开了通往{}的通道。", entity_name(world, location)),
                    weight: 65,
                });
            }
            Event::ProgressionChanged { from, to } => {
                let to_name = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.tier_def(to))
                    .map_or(to.as_str(), |t| t.name.as_str());
                let from_name = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.tier_def(from))
                    .map_or(from.as_str(), |t| t.name.as_str());
                rows.push(PendingChronicleRow {
                    chapter_seq,
                    from_event_seq: seq,
                    to_event_seq: seq,
                    location_key: loc.clone(),
                    entity_keys: dedup_keys([world.player.as_str(), after.location.as_str()]),
                    tags: vec!["突破".into(), "里程碑".into()],
                    summary_text: format!("境界/序列自「{from_name}」晋升至「{to_name}」。"),
                    weight: 95,
                });
            }
            Event::AbilityChanged { ability, level } => {
                let name = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.ability_def(ability))
                    .map_or(ability.as_str(), |a| a.name.as_str());
                rows.push(PendingChronicleRow {
                    chapter_seq,
                    from_event_seq: seq,
                    to_event_seq: seq,
                    location_key: loc.clone(),
                    entity_keys: dedup_keys([world.player.as_str()]),
                    tags: vec!["功法".into(), "里程碑".into()],
                    summary_text: format!("习得/提升「{name}」至 {level} 级。"),
                    weight: 85,
                });
            }
            Event::KnowledgeUpdated { update } => match update {
                KnowledgeKind::RumorLearned { arc, at_segment, text, source } => {
                    rows.push(PendingChronicleRow {
                        chapter_seq,
                        from_event_seq: seq,
                        to_event_seq: seq,
                        location_key: loc.clone(),
                        entity_keys: dedup_keys([after.location.as_str()]),
                        tags: vec!["传闻".into(), format!("arc:{arc}:{at_segment}")],
                        summary_text: format!("从{source}听闻风声：{}", truncate_chars(text, 80)),
                        weight: 72,
                    });
                }
                KnowledgeKind::ActorMissingFrom { actor, expected_location, trace } => {
                    let tail = trace
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(|t| format!("，现场留有痕迹：{}", truncate_chars(t, 50)))
                        .unwrap_or_default();
                    rows.push(PendingChronicleRow {
                        chapter_seq,
                        from_event_seq: seq,
                        to_event_seq: seq,
                        location_key: Some(expected_location.clone()),
                        entity_keys: dedup_keys([actor.as_str(), expected_location.as_str()]),
                        tags: vec!["行踪".into()],
                        summary_text: format!(
                            "前往{}寻访{}时扑空{tail}。",
                            entity_name(world, expected_location),
                            entity_name(world, actor)
                        ),
                        weight: 68,
                    });
                }
                _ => {}
            },
            _ => {}
        }
    }

    if let Some(chapter) = finished_chapter {
        let mut keys = BTreeSet::new();
        keys.insert(after.location.clone());
        let anchors = protected_anchors(world, after, &chapter.steps);
        keys.extend(anchors.referenced_actors);
        keys.extend(anchors.referenced_items);
        rows.push(PendingChronicleRow {
            chapter_seq,
            from_event_seq: (from_event_seq + 1) as i64,
            to_event_seq: to_event_seq.max(from_event_seq + 1) as i64,
            location_key: loc,
            entity_keys: keys.into_iter().collect(),
            tags: vec!["章末总结".into(), "里程碑".into()],
            summary_text: format!(
                "第 {chapter_seq} 章「{}」完结：{}",
                chapter.title,
                truncate_chars(&chapter.resolution, 120)
            ),
            weight: 92,
        });
    }

    rows
}

fn dedup_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut set = BTreeSet::new();
    for k in keys {
        if !k.trim().is_empty() {
            set.insert(k.to_string());
        }
    }
    set.into_iter().collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let head = trimmed.chars().take(max_chars).collect::<String>();
    format!("{head}…")
}

/// 在主回合 CAS 事务内写入本回合派生的玩家可见纪事，并在旧章纪事超过阈值时自动归并。
pub(crate) fn record_turn_chronicle(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    after: &WorldState,
    chapter_seq: i64,
    from_event_seq: usize,
    turn_events: &[Event],
    finished_chapter: Option<&Chapter>,
) -> Result<usize, String> {
    let rows = extract_turn_chronicle_rows(
        world,
        after,
        chapter_seq,
        from_event_seq,
        turn_events,
        finished_chapter,
    );
    for row in &rows {
        insert_chronicle_row(connection, worldbook_id, branch_id, row, 0, None)?;
    }
    if !rows.is_empty() {
        let _ = consolidate_old_chronicles(connection, worldbook_id, branch_id, chapter_seq)?;
    }
    Ok(rows.len())
}

fn insert_chronicle_row(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    row: &PendingChronicleRow,
    consolidated: i64,
    embedding: Option<&[u8]>,
) -> Result<i64, String> {
    connection
        .execute(
            r#"INSERT INTO WorldChronicle
               (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey,
                entityKeysJson, tagsJson, summaryText, weight, consolidated, embeddingBlob)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"#,
            params![
                worldbook_id,
                branch_id,
                row.chapter_seq,
                row.from_event_seq,
                row.to_event_seq,
                row.location_key,
                json!(row.entity_keys).to_string(),
                json!(row.tags).to_string(),
                row.summary_text,
                row.weight,
                consolidated,
                embedding,
            ],
        )
        .map_err(|error| format!("写入 WorldChronicle 失败：{error}"))?;
    Ok(connection.last_insert_rowid())
}

/// 当本分支旧章（`chapterSeq < current_chapter_seq`）未归并纪事超过 `CONSOLIDATION_TRIGGER (40)` 条时，
/// 确定性将最早 `CONSOLIDATION_BATCH (20)` 条按章节组合成 `2–3` 条卷级摘要行（`consolidated = 2`），
/// 源行标为 `consolidated = 1`（绝不删除 `SimulationEvent`）。
pub(crate) fn consolidate_old_chronicles(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    current_chapter_seq: i64,
) -> Result<usize, String> {
    let unconsolidated: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM WorldChronicle WHERE worldbookId=?1 AND branchId=?2 AND chapterSeq < ?3 AND consolidated = 0",
            params![worldbook_id, branch_id, current_chapter_seq],
            |r| r.get(0),
        )
        .map_err(|e| format!("统计 WorldChronicle 失败：{e}"))?;
    if (unconsolidated as usize) <= CONSOLIDATION_TRIGGER {
        return Ok(0);
    }

    let mut stmt = connection
        .prepare(
            r#"SELECT id, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight
               FROM WorldChronicle
               WHERE worldbookId=?1 AND branchId=?2 AND chapterSeq < ?3 AND consolidated = 0
               ORDER BY chapterSeq ASC, id ASC
               LIMIT ?4"#,
        )
        .map_err(|e| format!("读取待归并 WorldChronicle 失败：{e}"))?;
    let batch = stmt
        .query_map(
            params![worldbook_id, branch_id, current_chapter_seq, CONSOLIDATION_BATCH as i64],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, i64>(8)?,
                ))
            },
        )
        .map_err(|e| format!("遍历待归并 WorldChronicle 失败：{e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析待归并 WorldChronicle 失败：{e}"))?;
    if batch.is_empty() {
        return Ok(0);
    }

    // 均分为最多 3 组（每组保留起止章号、实体并集、标签并集与紧凑摘要）
    let group_count = if batch.len() >= 15 { 3 } else { 2 };
    let chunk_size = (batch.len() + group_count - 1) / group_count;
    let mut created = 0usize;
    for chunk in batch.chunks(chunk_size) {
        let first_ch = chunk.first().map(|r| r.1).unwrap_or(1);
        let last_ch = chunk.last().map(|r| r.1).unwrap_or(first_ch);
        let from_ev = chunk.iter().map(|r| r.2).min().unwrap_or(0);
        let to_ev = chunk.iter().map(|r| r.3).max().unwrap_or(from_ev);
        let mut entities = BTreeSet::new();
        let mut tags = BTreeSet::new();
        tags.insert("卷级摘要".to_string());
        let mut max_weight = 50_i64;
        let mut pieces = Vec::new();
        for row in chunk {
            if let Ok(list) = serde_json::from_str::<Vec<String>>(&row.5) {
                entities.extend(list);
            }
            if let Ok(list) = serde_json::from_str::<Vec<String>>(&row.6) {
                tags.extend(list);
            }
            max_weight = max_weight.max(row.8);
            pieces.push(truncate_chars(&row.7, 45));
        }
        let header = if first_ch == last_ch {
            format!("第 {first_ch} 章纪要")
        } else {
            format!("第 {first_ch}–{last_ch} 章纪要")
        };
        let summary_text = format!("{header}：{}", pieces.join("；"));
        let pending = PendingChronicleRow {
            chapter_seq: last_ch,
            from_event_seq: from_ev,
            to_event_seq: to_ev,
            location_key: chunk.last().and_then(|r| r.4.clone()),
            entity_keys: entities.into_iter().collect(),
            tags: tags.into_iter().collect(),
            summary_text: truncate_chars(&summary_text, 320),
            weight: max_weight,
        };
        insert_chronicle_row(connection, worldbook_id, branch_id, &pending, 2, None)?;
        created += 1;
    }

    for row in &batch {
        connection
            .execute("UPDATE WorldChronicle SET consolidated = 1 WHERE id = ?1", [row.0])
            .map_err(|e| format!("标记已归并 WorldChronicle 失败：{e}"))?;
    }
    Ok(created)
}

/// 针对从分支快照或 `SAVE_ARCHIVE` 恢复后 `WorldChronicle` 为空的分支，基于 `SimulationEvent` 确定性无损重建。
pub(crate) fn rebuild_branch_chronicle(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    chapters: &[(i64, usize, Chapter, String)],
    events: &[Event],
) -> Result<usize, String> {
    connection
        .execute(
            "DELETE FROM WorldChronicle WHERE worldbookId=?1 AND branchId=?2",
            params![worldbook_id, branch_id],
        )
        .map_err(|e| format!("清空重建 WorldChronicle 失败：{e}"))?;

    let mut state = WorldState::initial(world);
    let mut inserted = 0usize;
    let mut cursor = 0usize;
    for (idx, (chapter_seq, _start_ev, chapter, status)) in chapters.iter().enumerate() {
        let next_start = chapters
            .get(idx + 1)
            .map(|c| c.1)
            .unwrap_or(events.len())
            .min(events.len());
        let slice = if cursor <= next_start {
            &events[cursor..next_start]
        } else {
            &[]
        };
        for ev in slice {
            state.apply(ev);
        }
        let finished_ref = (status == "DONE").then_some(chapter);
        inserted += record_turn_chronicle(
            connection,
            worldbook_id,
            branch_id,
            world,
            &state,
            *chapter_seq,
            cursor,
            slice,
            finished_ref,
        )?;
        cursor = next_start;
    }
    Ok(inserted)
}

/// 双重零剧透闸门：确保每一条召回出的纪事都完全落在玩家 `Known` 之内且不触发旁白越界检查。
fn passes_zero_spoiler_gate(
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    entry: &ChronicleEntry,
) -> bool {
    for tag in &entry.tags {
        if let Some(mat_id) = tag.strip_prefix("material:") {
            if !known.revealed.contains(mat_id) {
                return false;
            }
        }
        if let Some(rest) = tag.strip_prefix("arc:") {
            if let Some((arc_id, seg_str)) = rest.rsplit_once(':') {
                let seg = seg_str.parse::<i64>().unwrap_or(1);
                if known.visible_arcs.get(arc_id).copied().unwrap_or(0) < seg {
                    return false;
                }
            }
        }
        if let Some(sheet_key) = tag.strip_prefix("sheet:") {
            if !known.visible_sheets.contains(sheet_key) {
                return false;
            }
        }
    }
    narration_violations(world, state, &entry.summary_text).is_empty()
}

/// 本地三路混合召回：硬锚点（路 ①）+ 实体/关键词/权重衰减共现（路 ②）+ 可选向量余弦相似度（路 ③）。
/// 全程纯本地 `< 15ms`、0 LLM 调用；当分支暂无纪事行时直接返回空数组，保持零提示词膨胀。
#[allow(clippy::too_many_arguments)]
pub(crate) fn recall_chronicle(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    remaining_steps: &[Step],
    current_chapter_seq: i64,
    query_text: &str,
    query_embedding: Option<&[f32]>,
    limit: usize,
) -> Vec<RecalledChronicle> {
    let Ok(mut stmt) = connection.prepare(
        r#"SELECT id, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson,
                  summaryText, weight, consolidated, embeddingBlob
           FROM WorldChronicle
           WHERE worldbookId=?1 AND branchId=?2 AND consolidated IN (0, 2)
           ORDER BY chapterSeq DESC, id DESC
           LIMIT 200"#,
    ) else {
        return Vec::new();
    };
    let rows = stmt
        .query_map(params![worldbook_id, branch_id], |r| {
            let entity_json: String = r.get(5)?;
            let tags_json: String = r.get(6)?;
            let blob: Option<Vec<u8>> = r.get(10)?;
            Ok((
                ChronicleEntry {
                    id: r.get(0)?,
                    chapter_seq: r.get(1)?,
                    from_event_seq: r.get(2)?,
                    to_event_seq: r.get(3)?,
                    location_key: r.get(4)?,
                    entity_keys: serde_json::from_str(&entity_json).unwrap_or_default(),
                    tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                    summary_text: r.get(7)?,
                    weight: r.get(8)?,
                    consolidated: r.get(9)?,
                },
                blob,
            ))
        })
        .ok()
        .map(|iter| iter.filter_map(Result::ok).collect::<Vec<_>>())
        .unwrap_or_default();

    if rows.is_empty() {
        return Vec::new();
    }

    // 路 ① 硬锚点集合：当前地点 + 在场 NPC + 剩余步骤关联实体
    let mut hard_anchors = BTreeSet::new();
    hard_anchors.insert(state.location.clone());
    for entity in &world.entities {
        if entity.kind == EntityKind::Actor
            && entity.key != world.player
            && state.location_of(world, &entity.key).as_deref() == Some(state.location.as_str())
        {
            hard_anchors.insert(entity.key.clone());
        }
    }
    let step_anchors = protected_anchors(world, state, remaining_steps);
    hard_anchors.extend(step_anchors.referenced_actors);
    hard_anchors.extend(step_anchors.referenced_items);

    // 路 ② 玩家输入与实体名/别名匹配出的实体集合
    let query_lower = query_text.trim().to_lowercase();
    let mut query_entities = BTreeSet::new();
    if !query_lower.is_empty() {
        for entity in &world.entities {
            let matches_name = std::iter::once(&entity.name)
                .chain(&entity.aliases)
                .any(|alias| !alias.is_empty() && query_lower.contains(&alias.to_lowercase()));
            if matches_name {
                query_entities.insert(entity.key.clone());
            }
        }
    }

    let mut scored = Vec::new();
    for (entry, blob) in rows {
        if !passes_zero_spoiler_gate(world, state, known, &entry) {
            continue;
        }
        let mut score = 0.0_f64;
        let mut matched_by = Vec::new();

        // 路 ①：硬锚点命中
        let loc_hit = entry.location_key.as_deref() == Some(state.location.as_str());
        let anchor_hits = entry
            .entity_keys
            .iter()
            .filter(|k| hard_anchors.contains(*k))
            .count();
        if loc_hit || anchor_hits > 0 {
            score += if loc_hit { 0.45 } else { 0.0 } + (anchor_hits as f64 * 0.25).min(0.65);
            matched_by.push("ANCHOR");
        }

        // 路 ②：关键词/实体共现 + 重要度与章节衰减（里程碑标签不衰减）
        let is_milestone = entry.tags.iter().any(|t| t == "里程碑");
        let chapter_gap = (current_chapter_seq - entry.chapter_seq).max(0) as f64;
        let decay = if is_milestone {
            1.0
        } else {
            (1.0 / (1.0 + chapter_gap * 0.18)).max(0.35)
        };
        let weight_factor = (entry.weight.clamp(0, 100) as f64 / 100.0) * decay;
        let query_entity_hits = entry
            .entity_keys
            .iter()
            .filter(|k| query_entities.contains(*k))
            .count();
        let text_overlap = if !query_lower.is_empty() {
            keyword_overlap_score(&query_lower, &entry.summary_text)
        } else {
            0.0
        };
        if query_entity_hits > 0 || text_overlap > 0.0 {
            score += (query_entity_hits as f64 * 0.35).min(0.7) + text_overlap * 0.4;
            matched_by.push("KEYWORD");
        }
        score += weight_factor * 0.35;

        // 路 ③：本地向量余弦相似度（当 query_embedding 与 embeddingBlob 同时就绪时叠加）
        if let (Some(qvec), Some(raw_blob)) = (query_embedding, blob.as_deref()) {
            if let Some(dvec) = decode_embedding(raw_blob) {
                if let Some(sim) = cosine_similarity(qvec, &dvec) {
                    if sim > 0.25 {
                        score += sim * 0.85;
                        matched_by.push("VECTOR");
                    }
                }
            }
        }

        if score >= MIN_RECALL_SCORE {
            scored.push(RecalledChronicle {
                entry,
                score,
                matched_by,
            });
        }
    }

    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.entry.chapter_seq.cmp(&a.entry.chapter_seq))
            .then_with(|| b.entry.id.cmp(&a.entry.id))
    });
    scored.truncate(limit.max(1));
    scored
}

/// 面向旁白与续章的紧凑召回 JSON 数组；无命中时返回 `None`（保证零提示词膨胀）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn recall_prompt_items(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    remaining_steps: &[Step],
    current_chapter_seq: i64,
    query_text: &str,
) -> Option<Value> {
    let recalled = recall_chronicle(
        connection,
        worldbook_id,
        branch_id,
        world,
        state,
        known,
        remaining_steps,
        current_chapter_seq,
        query_text,
        None,
        DEFAULT_RECALL_LIMIT,
    );
    if recalled.is_empty() {
        return None;
    }
    let items = recalled
        .into_iter()
        .map(|item| {
            json!({
                "chapter": item.entry.chapter_seq,
                "summary": item.entry.summary_text,
                "tags": item.entry.tags,
            })
        })
        .collect::<Vec<_>>();
    Some(Value::Array(items))
}

fn keyword_overlap_score(query_lower: &str, summary: &str) -> f64 {
    let summary_lower = summary.to_lowercase();
    let q_chars = query_lower
        .chars()
        .filter(|c| !c.is_whitespace() && !"，。、；：！？「」“”（）,.;:!?()".contains(*c))
        .collect::<Vec<_>>();
    if q_chars.len() < 2 {
        return 0.0;
    }
    let mut bigrams = BTreeSet::new();
    for win in q_chars.windows(2) {
        bigrams.insert(win.iter().collect::<String>());
    }
    if bigrams.is_empty() {
        return 0.0;
    }
    let hits = bigrams
        .iter()
        .filter(|bg| summary_lower.contains(bg.as_str()))
        .count();
    (hits as f64 / bigrams.len() as f64).min(1.0)
}

#[cfg(test)]
#[path = "recall_tests.rs"]
mod tests;
