//! 世界时钟
//!
//! `spec/20-世界时钟与压力机制.md` 的 Rust 实现。
//!
//! 三层：回合 → 时段 → 天。
//! 参考《为了吾王 2》的"每回合 = 1/14 天"，但放慢到 12 回合一天：
//! 伊甸是阅读型游戏，时间压力过强会破坏阅读体验。

/// 时钟配置
#[derive(Clone, Debug)]
pub struct ClockConfig {
    /// 时段名，按顺序循环
    pub phases: Vec<String>,
    /// 每个时段持续几回合
    pub turns_per_phase: i64,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            phases: vec![
                "黎明".to_string(),
                "白天".to_string(),
                "黄昏".to_string(),
                "夜晚".to_string(),
            ],
            turns_per_phase: 3,
        }
    }
}

impl ClockConfig {
    /// 一天的回合数
    pub fn turns_per_day(&self) -> i64 {
        self.phases.len() as i64 * self.turns_per_phase
    }

    /// 校验配置
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.phases.len() < 2 {
            problems.push("时段至少要有两个".to_string());
        }
        if self.turns_per_phase < 1 {
            problems.push("每个时段至少一回合".to_string());
        }
        let unique: std::collections::HashSet<&String> = self.phases.iter().collect();
        if unique.len() != self.phases.len() {
            problems.push("时段名称不能重复".to_string());
        }
        problems
    }

    /// 按时段下标取名字
    pub fn phase_name(&self, index: usize) -> &str {
        self.phases
            .get(index)
            .or_else(|| self.phases.first())
            .map(String::as_str)
            .unwrap_or("")
    }
}

/// 时钟状态
#[derive(Clone, Copy, Debug, Default)]
pub struct ClockState {
    /// 总回合数，永不重置
    pub turn: i64,
    /// 第几天，从 1 开始
    pub day: i64,
    /// 当前时段下标
    pub phase_index: usize,
    /// 本时段已过的回合数
    pub turns_in_phase: i64,
}

impl ClockState {
    /// 构造初始时钟
    pub fn new() -> Self {
        Self {
            turn: 0,
            day: 1,
            phase_index: 0,
            turns_in_phase: 0,
        }
    }
}

/// 一次推进的结果
#[derive(Clone, Debug)]
pub struct ClockTick {
    pub clock: ClockState,
    pub phase: String,
    pub phase_changed: bool,
    pub day_changed: bool,
}

/// 推进一个回合
pub fn advance_clock(state: ClockState, config: &ClockConfig) -> ClockTick {
    let mut next = ClockState {
        turn: state.turn + 1,
        day: state.day,
        phase_index: state.phase_index,
        turns_in_phase: state.turns_in_phase + 1,
    };

    let mut phase_changed = false;
    let mut day_changed = false;

    if next.turns_in_phase >= config.turns_per_phase {
        next.turns_in_phase = 0;
        next.phase_index += 1;
        phase_changed = true;

        if next.phase_index >= config.phases.len() {
            next.phase_index = 0;
            next.day += 1;
            day_changed = true;
        }
    }

    ClockTick {
        clock: next,
        phase: config.phase_name(next.phase_index).to_string(),
        phase_changed,
        day_changed,
    }
}

/// 当前时段名
pub fn current_phase(state: ClockState, config: &ClockConfig) -> String {
    config.phase_name(state.phase_index).to_string()
}

/// 还有几回合进入下一个时段
pub fn next_phase_in(state: ClockState, config: &ClockConfig) -> i64 {
    config.turns_per_phase - state.turns_in_phase
}

/// 从回合数反推时钟状态
///
/// 用途：重放时如果只存了回合数，可以还原出天与时段。
pub fn clock_from_turn(turn: i64, config: &ClockConfig) -> ClockState {
    let per_day = config.turns_per_day();
    if per_day <= 0 {
        return ClockState::new();
    }

    let day = turn / per_day + 1;
    let turn_in_day = turn % per_day;
    let phase_index = (turn_in_day / config.turns_per_phase) as usize;
    let turns_in_phase = turn_in_day % config.turns_per_phase;

    ClockState {
        turn,
        day,
        phase_index,
        turns_in_phase,
    }
}

/// 人类可读描述，给 UI 用
pub fn describe(state: ClockState, config: &ClockConfig) -> String {
    format!("第 {} 天 · {}", state.day, current_phase(state, config))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ClockConfig {
        ClockConfig::default()
    }

    #[test]
    fn default_is_twelve_turns_per_day() {
        assert_eq!(config().turns_per_day(), 12);
    }

    #[test]
    fn initial_state() {
        let state = ClockState::new();
        assert_eq!(state.turn, 0);
        assert_eq!(state.day, 1);
        assert_eq!(state.phase_index, 0);
    }

    #[test]
    fn twelve_turns_crosses_four_phases() {
        let cfg = config();
        let mut state = ClockState::new();
        let mut phase_changes = 0;

        for _ in 0..12 {
            let tick = advance_clock(state, &cfg);
            state = tick.clock;
            if tick.phase_changed {
                phase_changes += 1;
            }
        }

        assert_eq!(phase_changes, 4);
        assert_eq!(state.day, 2, "第 12 回合应跨天");
    }

    #[test]
    fn phase_sequence() {
        let cfg = config();
        let mut state = ClockState::new();
        let mut phases = Vec::new();

        for _ in 0..12 {
            let tick = advance_clock(state, &cfg);
            state = tick.clock;
            phases.push(tick.phase);
        }

        assert_eq!(
            phases,
            vec![
                "黎明", "黎明", "白天", "白天", "白天", "黄昏", "黄昏", "黄昏", "夜晚", "夜晚",
                "夜晚", "黎明"
            ]
        );
    }

    #[test]
    fn clock_from_turn_roundtrip() {
        let cfg = config();
        let restored = clock_from_turn(12, &cfg);
        assert_eq!(restored.day, 2);
        assert_eq!(restored.phase_index, 0);
        assert_eq!(restored.turns_in_phase, 0);
    }

    #[test]
    fn next_phase_in_counts_down() {
        let cfg = config();
        let state = ClockState::new();
        assert_eq!(next_phase_in(state, &cfg), 3);

        let tick = advance_clock(state, &cfg);
        assert_eq!(next_phase_in(tick.clock, &cfg), 2);
    }

    #[test]
    fn validate_rejects_bad_config() {
        let bad = ClockConfig {
            phases: vec!["只有一个".to_string()],
            turns_per_phase: 3,
        };
        assert!(!bad.validate().is_empty());

        let dup = ClockConfig {
            phases: vec!["A".to_string(), "A".to_string()],
            turns_per_phase: 3,
        };
        assert!(!dup.validate().is_empty());

        assert!(ClockConfig::default().validate().is_empty());
    }

    #[test]
    fn describe_is_readable() {
        let cfg = config();
        let state = clock_from_turn(6, &cfg);
        let text = describe(state, &cfg);
        assert!(text.contains("第 1 天"));
        assert!(text.contains("黄昏"));
    }
}
