//! 压力池
//!
//! `spec/20-世界时钟与压力机制.md` 与 `spec/21-压力模式与玩家权限.md` 的 Rust 实现。
//!
//! 参考《为了吾王 2》的混沌计量，但改掉了 roguelike 成分：
//! **压力满不结束游戏**（除非玩家显式开启沉浸模式）。

/// 玩家权限档位
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerMode {
    /// 沉浸：压力可导致坏结局
    Immersive,
    /// 标准：有压力，不会结束
    Balanced,
    /// 上帝：压力只是提示
    Sandbox,
}

/// 压力满时的处理策略
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverflowPolicy {
    /// 触发坏结局（仅沉浸模式 + 显式开关）
    EndGame,
    /// 恶化但不结束
    Escalate,
    /// 只提示
    HintOnly,
}

/// 压力满时的处理策略判定
///
/// 默认返回 `Escalate`——**压力满不等于失败**。
pub fn overflow_policy(
    mode: PlayerMode,
    pressure_affects_narrative: bool,
    pressure_can_end_game: bool,
) -> OverflowPolicy {
    if !pressure_affects_narrative {
        return OverflowPolicy::HintOnly;
    }

    match mode {
        PlayerMode::Immersive if pressure_can_end_game => OverflowPolicy::EndGame,
        PlayerMode::Sandbox => OverflowPolicy::HintOnly,
        _ => OverflowPolicy::Escalate,
    }
}

/// 压力阈值
#[derive(Clone, Debug)]
pub struct PressureThreshold {
    pub at_value: i32,
    pub event_key: Option<String>,
    /// 给玩家看的话。注意不要暴露机制名。
    pub message: Option<String>,
}

/// 一次压力变化
#[derive(Clone, Copy, Debug)]
pub struct PressureChange {
    pub from_value: i32,
    pub to_value: i32,
    pub max_value: i32,
    pub reached_max: bool,
}

/// 压力轨道
#[derive(Clone, Debug)]
pub struct PressureTrack {
    pub track_key: String,
    pub current_value: i32,
    pub max_value: i32,
    pub rate_per_turn: i32,
    pub rate_per_phase: i32,
    pub visible: bool,
    pub thresholds: Vec<PressureThreshold>,
}

impl PressureTrack {
    pub fn new(track_key: &str, max_value: i32) -> Self {
        Self {
            track_key: track_key.to_string(),
            current_value: 0,
            max_value,
            rate_per_turn: 0,
            rate_per_phase: 0,
            visible: true,
            thresholds: Vec::new(),
        }
    }

    pub fn severity(&self) -> &'static str {
        if self.max_value <= 0 {
            return "INFO";
        }
        let ratio = self.current_value as f64 / self.max_value as f64;
        if ratio >= 1.0 {
            "CRITICAL"
        } else if ratio >= 0.7 {
            "DANGER"
        } else if ratio >= 0.4 {
            "WARN"
        } else {
            "INFO"
        }
    }

    pub fn is_full(&self) -> bool {
        self.current_value >= self.max_value
    }
}

/// 推进一个回合
///
/// `phase_just_changed` 为真时额外叠加 `rate_per_phase`。
pub fn tick(track: &PressureTrack, phase_just_changed: bool) -> Option<PressureChange> {
    let mut delta = track.rate_per_turn;
    if phase_just_changed {
        delta += track.rate_per_phase;
    }
    if delta == 0 {
        return None;
    }

    let next = (track.current_value + delta).clamp(0, track.max_value);
    if next == track.current_value {
        return None;
    }

    Some(PressureChange {
        from_value: track.current_value,
        to_value: next,
        max_value: track.max_value,
        reached_max: next >= track.max_value && track.current_value < track.max_value,
    })
}

/// 找出本次变化**跨过**的阈值
///
/// 判定：`from < at_value && to >= at_value`
///
/// 这是本模块最容易写错的地方。
/// 用 `to >= at_value` 会导致玩家压制后回升时**重复触发同一段剧情**。
pub fn crossed_thresholds<'a>(
    track: &'a PressureTrack,
    change: &PressureChange,
) -> Vec<&'a PressureThreshold> {
    if change.to_value <= change.from_value {
        return Vec::new();
    }

    let mut crossed: Vec<&PressureThreshold> = track
        .thresholds
        .iter()
        .filter(|threshold| {
            change.from_value < threshold.at_value && change.to_value >= threshold.at_value
        })
        .collect();

    crossed.sort_by_key(|threshold| threshold.at_value);
    crossed
}

/// 时间轴预告条目
#[derive(Clone, Debug)]
pub struct ForecastEntry {
    pub due_turn: i64,
    pub track_key: String,
    pub title: String,
    /// 还有几回合
    pub turns_until: i64,
}

/// 生成时间轴预告
///
/// 按当前增速推算"还有几回合到达下一个阈值"，落在 horizon 内就输出。
pub fn forecast(
    track: &PressureTrack,
    current_turn: i64,
    horizon: i64,
) -> Vec<ForecastEntry> {
    if track.rate_per_turn <= 0 || !track.visible {
        return Vec::new();
    }

    let mut entries = Vec::new();

    for threshold in &track.thresholds {
        if threshold.at_value <= track.current_value {
            continue;
        }

        let remaining = threshold.at_value - track.current_value;
        let turns_needed = (remaining as f64 / track.rate_per_turn as f64).ceil() as i64;
        let due_turn = current_turn + turns_needed;

        if due_turn > current_turn + horizon {
            continue;
        }

        entries.push(ForecastEntry {
            due_turn,
            track_key: track.track_key.clone(),
            title: threshold
                .message
                .clone()
                .unwrap_or_else(|| format!("{} 将发生变化", track.track_key)),
            turns_until: turns_needed,
        });
    }

    entries.sort_by_key(|entry| entry.due_turn);
    entries
}

/// 风险溢价档位
///
/// 压力越高，事件掉落池越高级。这是把"压力"从惩罚变成策略的关键：
/// 玩家会主动想"要不要再撑两回合，去拿那个东西"。
pub fn reward_tier(current_value: i32, max_value: i32) -> u8 {
    if max_value <= 0 {
        return 1;
    }
    let ratio = current_value as f64 / max_value as f64;
    if ratio >= 1.0 {
        4
    } else if ratio >= 0.7 {
        3
    } else if ratio >= 0.4 {
        2
    } else {
        1
    }
}

/// 应用一次压制
///
/// `delta` 必须是负数——"压制"不能变成"加压"。
pub fn apply_relief(track: &PressureTrack, delta: i32) -> Option<PressureChange> {
    if delta >= 0 {
        return None;
    }

    let next = (track.current_value + delta).clamp(0, track.max_value);
    if next == track.current_value {
        return None;
    }

    Some(PressureChange {
        from_value: track.current_value,
        to_value: next,
        max_value: track.max_value,
        reached_max: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track_with_thresholds() -> PressureTrack {
        let mut track = PressureTrack::new("chaos", 10);
        track.rate_per_turn = 1;
        track.thresholds = vec![
            PressureThreshold {
                at_value: 3,
                event_key: Some("roads-become-dangerous".into()),
                message: Some("路上开始有流民了".into()),
            },
            PressureThreshold {
                at_value: 6,
                event_key: Some("village-guards-double".into()),
                message: Some("镇上加了岗哨".into()),
            },
        ];
        track
    }

    #[test]
    fn thresholds_use_crossing_not_current_value() {
        let track = track_with_thresholds();

        // 2 → 4：跨过 3
        let change = PressureChange {
            from_value: 2,
            to_value: 4,
            max_value: 10,
            reached_max: false,
        };
        assert_eq!(crossed_thresholds(&track, &change).len(), 1);

        // 6 → 7：不再跨过 6（关键）
        let no_cross = PressureChange {
            from_value: 6,
            to_value: 7,
            max_value: 10,
            reached_max: false,
        };
        assert_eq!(
            crossed_thresholds(&track, &no_cross).len(),
            0,
            "当前值 >= 阈值不等于跨过阈值"
        );

        // 7 → 2：下降不触发
        let down = PressureChange {
            from_value: 7,
            to_value: 2,
            max_value: 10,
            reached_max: false,
        };
        assert_eq!(crossed_thresholds(&track, &down).len(), 0);
    }

    #[test]
    fn jump_crosses_multiple() {
        let track = track_with_thresholds();
        let change = PressureChange {
            from_value: 1,
            to_value: 7,
            max_value: 10,
            reached_max: false,
        };
        assert_eq!(crossed_thresholds(&track, &change).len(), 2);
    }

    #[test]
    fn tick_clamps_at_max() {
        let mut track = track_with_thresholds();
        track.current_value = 9;
        let change = tick(&track, false).expect("应产生变化");
        assert_eq!(change.to_value, 10);
        assert!(change.reached_max);
    }

    #[test]
    fn tick_at_max_returns_none() {
        let mut track = track_with_thresholds();
        track.current_value = 10;
        assert!(tick(&track, false).is_none());
    }

    #[test]
    fn phase_change_adds_rate() {
        let mut track = PressureTrack::new("chaos", 10);
        track.rate_per_turn = 1;
        track.rate_per_phase = 2;

        let no_phase = tick(&track, false).unwrap();
        assert_eq!(no_phase.to_value, 1);

        let with_phase = tick(&track, true).unwrap();
        assert_eq!(with_phase.to_value, 3);
    }

    #[test]
    fn overflow_policy_defaults_to_escalate() {
        assert_eq!(
            overflow_policy(PlayerMode::Balanced, true, false),
            OverflowPolicy::Escalate
        );
    }

    #[test]
    fn overflow_only_ends_in_immersive() {
        assert_eq!(
            overflow_policy(PlayerMode::Immersive, true, true),
            OverflowPolicy::EndGame
        );
        // 显式开关没开就不结束
        assert_eq!(
            overflow_policy(PlayerMode::Immersive, true, false),
            OverflowPolicy::Escalate
        );
    }

    #[test]
    fn sandbox_never_punishes() {
        assert_eq!(
            overflow_policy(PlayerMode::Sandbox, true, false),
            OverflowPolicy::HintOnly
        );
    }

    #[test]
    fn reward_tiers() {
        assert_eq!(reward_tier(0, 10), 1);
        assert_eq!(reward_tier(4, 10), 2);
        assert_eq!(reward_tier(7, 10), 3);
        assert_eq!(reward_tier(10, 10), 4);
    }

    #[test]
    fn relief_requires_negative_delta() {
        let mut track = track_with_thresholds();
        track.current_value = 5;
        assert!(apply_relief(&track, 3).is_none(), "正数不是压制");
        assert!(apply_relief(&track, -2).is_some());
    }

    #[test]
    fn relief_clamps_at_zero() {
        let mut track = track_with_thresholds();
        track.current_value = 1;
        let change = apply_relief(&track, -5).unwrap();
        assert_eq!(change.to_value, 0);
    }

    #[test]
    fn forecast_only_within_horizon() {
        let track = track_with_thresholds();
        let entries = forecast(&track, 0, 4);
        assert!(entries.iter().all(|entry| entry.due_turn <= 4));
        assert_eq!(entries.len(), 1, "只有阈值 3 在 4 回合内");
    }

    #[test]
    fn forecast_sorted_by_due_turn() {
        let mut track = track_with_thresholds();
        track.rate_per_turn = 1;
        let entries = forecast(&track, 0, 10);
        let mut sorted = entries.clone();
        sorted.sort_by_key(|entry| entry.due_turn);
        assert_eq!(
            entries.iter().map(|e| e.due_turn).collect::<Vec<_>>(),
            sorted.iter().map(|e| e.due_turn).collect::<Vec<_>>()
        );
    }

    #[test]
    fn invisible_track_not_forecast() {
        let mut track = track_with_thresholds();
        track.visible = false;
        assert!(forecast(&track, 0, 10).is_empty());
    }
}
