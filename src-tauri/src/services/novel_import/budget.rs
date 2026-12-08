//! 防爆账单四道成本门控与 12,000 字滑动重叠切片器（`budget.rs`）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 6.2 节。
//! - 门控一（选章范围）：默认选前 20 章或 6–8 万字；`<= 8万字` 绿色推荐、`8–15万字` 黄色提示、
//!   `15–50万字` 橙色二次确认、`> 50万字` **红色硬拦截**。
//! - 门控二（Token 与费用预估 + 115% 熔断）：`chunk_size = 12,000` 字、`overlap = 400` 字，
//!   强制显式 `confirmed_budget_tokens` 参数；实耗 `used_in + used_out > ceil(max_token_budget * 1.15)` 时熔断挂起至 `PAUSED_BUDGET`。

use serde::{Deserialize, Serialize};

use super::ChapterSlice;

pub(crate) const DEFAULT_MAX_CHAPTERS: usize = 20;
pub(crate) const DEFAULT_TARGET_CHARS: usize = 80_000;
pub(crate) const GREEN_MAX_CHARS: usize = 80_000;
pub(crate) const YELLOW_MAX_CHARS: usize = 150_000;
pub(crate) const HARD_MAX_CHARS: usize = 500_000;

pub(crate) const CHUNK_SIZE_CHARS: usize = 12_000;
pub(crate) const CHUNK_OVERLAP_CHARS: usize = 400;
pub(crate) const BUDGET_BREAKER_RATIO: f64 = 1.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum RangeRiskTier {
    Green,
    Yellow,
    Orange,
    RedBlocked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BudgetEstimate {
    pub selected_chapter_count: usize,
    pub selected_chars: usize,
    pub chunk_count: usize,
    pub estimated_llm_calls: usize,
    pub est_input_tokens: i64,
    pub est_output_tokens: i64,
    pub est_total_tokens: i64,
    pub recommended_budget_tokens: i64,
    pub estimated_seconds: i64,
    pub risk_tier: RangeRiskTier,
    pub risk_message: String,
    pub blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuiltChunk {
    pub chunk_index: usize,
    pub chapter_range_label: String,
    pub start_chapter_index: usize,
    pub end_chapter_index: usize,
    pub char_count: usize,
    pub text: String,
}

/// 推荐默认开篇选章范围（前 20 章或累计达到 ~8 万字处截断，绝不默认全本）。
pub(crate) fn default_selected_chapters(chapters: &[ChapterSlice]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut chars = 0usize;
    for ch in chapters {
        if selected.len() >= DEFAULT_MAX_CHAPTERS {
            break;
        }
        if !selected.is_empty() && chars + ch.char_count > DEFAULT_TARGET_CHARS {
            break;
        }
        selected.push(ch.index);
        chars += ch.char_count;
    }
    if selected.is_empty() {
        if let Some(first) = chapters.first() {
            selected.push(first.index);
        }
    }
    selected
}

/// 校验选定章节范围并生成精准的 Token 与耗时预算报告（含 50 万字硬拦截）。
pub(crate) fn estimate_budget(chapters: &[ChapterSlice], selected_indices: &[usize]) -> Result<BudgetEstimate, String> {
    let selected = pick_selected_slices(chapters, selected_indices)?;
    let selected_chars: usize = selected.iter().map(|c| c.char_count).sum();
    let chunk_count = if selected_chars == 0 {
        0
    } else {
        build_chunks(&selected).len().max(1)
    };
    let est_input_tokens = ((selected_chars as f64) * 1.45).ceil() as i64
        + (chunk_count as i64) * 1_200
        + 24_000;
    let est_output_tokens = (chunk_count as i64) * 1_800 + 12_000;
    let est_total_tokens = est_input_tokens + est_output_tokens;
    let estimated_llm_calls = chunk_count + 3;
    let estimated_seconds = (chunk_count as i64) * 8 + 25;

    let (risk_tier, risk_message, blocked) = if selected_chars > HARD_MAX_CHARS {
        (
            RangeRiskTier::RedBlocked,
            format!(
                "已选 {selected_chars} 字，超出单次建世界 50 万字硬上限；请缩小选章范围，大地图后续可在续章中按需拓展。"
            ),
            true,
        )
    } else if selected_chars > YELLOW_MAX_CHARS {
        (
            RangeRiskTier::Orange,
            format!("已选 {selected_chars} 字，预计消耗较高，请确认预算上限后再开始拆解。"),
            false,
        )
    } else if selected_chars > GREEN_MAX_CHARS {
        (
            RangeRiskTier::Yellow,
            format!("已选 {selected_chars} 字，约需 {estimated_seconds} 秒完成拆解。"),
            false,
        )
    } else {
        (
            RangeRiskTier::Green,
            format!("已选 {selected_chars} 字（推荐范围），预计约 {estimated_seconds} 秒完成。"),
            false,
        )
    };

    Ok(BudgetEstimate {
        selected_chapter_count: selected.len(),
        selected_chars,
        chunk_count,
        estimated_llm_calls,
        est_input_tokens,
        est_output_tokens,
        est_total_tokens,
        recommended_budget_tokens: est_total_tokens,
        estimated_seconds,
        risk_tier,
        risk_message,
        blocked,
    })
}

pub(crate) fn pick_selected_slices<'a>(
    chapters: &'a [ChapterSlice],
    selected_indices: &[usize],
) -> Result<Vec<&'a ChapterSlice>, String> {
    if selected_indices.is_empty() {
        return Err("请至少选择 1 个章节范围再开始拆解".into());
    }
    let mut picked = Vec::new();
    for ch in chapters {
        if selected_indices.contains(&ch.index) {
            picked.push(ch);
        }
    }
    if picked.is_empty() {
        return Err("所选章节索引无效，未匹配到任何正文".into());
    }
    Ok(picked)
}

/// 门控二校验：必须由玩家显式确认预算上限且所选字数未触发 50 万字红色拦截。
pub(crate) fn validate_confirmed_budget(
    estimate: &BudgetEstimate,
    confirmed_budget_tokens: Option<i64>,
) -> Result<i64, String> {
    if estimate.blocked {
        return Err(estimate.risk_message.clone());
    }
    let budget = confirmed_budget_tokens
        .filter(|b| *b > 0)
        .ok_or_else(|| "必须先由玩家确认 Token 预算上限（confirmedBudgetTokens > 0）才允许发起拆解".to_string())?;
    if budget < estimate.recommended_budget_tokens / 2 {
        return Err(format!(
            "确认的预算上限（{budget} tokens）过低，至少需要不低于预估的一半（{} tokens）",
            estimate.recommended_budget_tokens / 2
        ));
    }
    Ok(budget)
}

/// 115% 熔断阈值判断：实耗总 Token 超出 `ceil(max_token_budget * 1.15)` 时立即挂起 `PAUSED_BUDGET`。
pub(crate) fn exceeds_budget_breaker(used_input_tokens: i64, used_output_tokens: i64, max_token_budget: i64) -> bool {
    if max_token_budget <= 0 {
        return true;
    }
    let hard_cap = ((max_token_budget as f64) * BUDGET_BREAKER_RATIO).ceil() as i64;
    used_input_tokens.saturating_add(used_output_tokens) > hard_cap
}

/// 按 `CHUNK_SIZE_CHARS (12,000)` 与 `CHUNK_OVERLAP_CHARS (400)` 滑动重叠切分所选章节正文。
pub(crate) fn build_chunks(selected: &[&ChapterSlice]) -> Vec<BuiltChunk> {
    let mut units: Vec<(usize, String, String)> = Vec::new();
    for ch in selected {
        let header = format!("【{}】\n{}", ch.title, ch.text.trim());
        units.push((ch.index, ch.title.clone(), header));
    }

    let mut chunks = Vec::new();
    let mut buf = String::new();
    let mut buf_chars = 0usize;
    let mut start_ch: Option<usize> = None;
    let mut end_ch: usize = 0;

    let flush = |chunks: &mut Vec<BuiltChunk>,
                 buf: &mut String,
                 buf_chars: &mut usize,
                 start_ch: &mut Option<usize>,
                 end_ch: usize| {
        if *buf_chars == 0 {
            return;
        }
        let s = start_ch.unwrap_or(end_ch);
        let label = if s == end_ch {
            format!("第 {s} 章")
        } else {
            format!("第 {s}–{end_ch} 章")
        };
        let text = std::mem::take(buf);
        let overlap_tail = take_last_chars(&text, CHUNK_OVERLAP_CHARS);
        chunks.push(BuiltChunk {
            chunk_index: chunks.len(),
            chapter_range_label: label,
            start_chapter_index: s,
            end_chapter_index: end_ch,
            char_count: *buf_chars,
            text,
        });
        *buf = overlap_tail;
        *buf_chars = buf.chars().count();
        *start_ch = None;
    };

    for (ch_idx, _title, body) in units {
        // 超长单章按自然段切分
        for para in body.split('\n') {
            let p = para.trim();
            if p.is_empty() {
                continue;
            }
            let p_chars = p.chars().count();
            if start_ch.is_none() {
                start_ch = Some(ch_idx);
            }
            if buf_chars > CHUNK_OVERLAP_CHARS && buf_chars + p_chars > CHUNK_SIZE_CHARS {
                flush(&mut chunks, &mut buf, &mut buf_chars, &mut start_ch, end_ch.max(ch_idx));
                start_ch = Some(ch_idx);
            }
            if !buf.is_empty() {
                buf.push('\n');
                buf_chars += 1;
            }
            // 单个极长无换行段落硬切片
            if p_chars > CHUNK_SIZE_CHARS {
                let mut iter_chars = p.chars().peekable();
                while iter_chars.peek().is_some() {
                    let take_n = CHUNK_SIZE_CHARS.saturating_sub(buf_chars).max(1_000);
                    let piece: String = iter_chars.by_ref().take(take_n).collect();
                    let piece_len = piece.chars().count();
                    buf.push_str(&piece);
                    buf_chars += piece_len;
                    end_ch = ch_idx;
                    if buf_chars >= CHUNK_SIZE_CHARS {
                        flush(&mut chunks, &mut buf, &mut buf_chars, &mut start_ch, end_ch);
                        start_ch = Some(ch_idx);
                    }
                }
            } else {
                buf.push_str(p);
                buf_chars += p_chars;
                end_ch = ch_idx;
            }
        }
    }

    // 末尾只剩重叠尾巴时不重复生成冗余块
    if buf_chars > 0 && (chunks.is_empty() || buf_chars > CHUNK_OVERLAP_CHARS + 50) {
        let s = start_ch.unwrap_or(end_ch);
        let label = if s == end_ch {
            format!("第 {s} 章")
        } else {
            format!("第 {s}–{end_ch} 章")
        };
        chunks.push(BuiltChunk {
            chunk_index: chunks.len(),
            chapter_range_label: label,
            start_chapter_index: s,
            end_chapter_index: end_ch,
            char_count: buf_chars,
            text: buf,
        });
    }

    chunks
}

fn take_last_chars(text: &str, count: usize) -> String {
    let total = text.chars().count();
    if total <= count {
        return text.to_string();
    }
    text.chars().skip(total - count).collect()
}
