//! 确定性随机数
//!
//! xorshift64*（Marsaglia）。不用 `rand` crate 的原因：
//! 本模块要求"给定种子完全可复现"，而 `rand` 的默认实现会随版本变化。

/// 确定性随机数发生器
///
/// 状态是单个 u64，`Clone` 可用于"分支推演"——
/// 想试两条路就克隆两份，互不影响。
#[derive(Clone, Debug)]
pub struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    /// 用种子创建。种子为 0 时替换成一个非零常量，
    /// 否则 xorshift 会永远输出 0。
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                seed
            },
        }
    }

    /// 下一个 64 位无符号整数
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// `[0, max_exclusive)` 的整数
    ///
    /// 取高位不用低位：xorshift 的低位质量较差。
    pub fn next_int(&mut self, max_exclusive: u32) -> u32 {
        if max_exclusive == 0 {
            return 0;
        }
        let value = self.next_u64() >> 33;
        (value as u32) % max_exclusive
    }

    /// 闭区间 `[min, max]`
    pub fn between(&mut self, min: i32, max: i32) -> i32 {
        if max <= min {
            return min;
        }
        let span = (max - min + 1) as u32;
        min + self.next_int(span) as i32
    }

    /// 掷一颗骰子：`1..=sides`
    pub fn roll(&mut self, sides: u32) -> u32 {
        if sides == 0 {
            return 0;
        }
        self.next_int(sides) + 1
    }

    /// 掷多颗骰子
    pub fn roll_many(&mut self, count: usize, sides: u32) -> Vec<u32> {
        (0..count).map(|_| self.roll(sides)).collect()
    }

    /// 概率判定，`probability` 取 0.0..=1.0
    pub fn chance(&mut self, probability: f64) -> bool {
        if probability <= 0.0 {
            return false;
        }
        if probability >= 1.0 {
            return true;
        }
        let threshold = (probability * 10_000.0).round() as u32;
        self.next_int(10_000) < threshold
    }

    /// 百分位：`1..=100`
    pub fn roll_percent(&mut self) -> u32 {
        self.next_int(100) + 1
    }
}

/// 按权重抽一个索引
///
/// 返回 `None` 表示没有正权重项。调用方应把它当成"这次什么都不发生"，
/// 而不是错误——"平静"是合法结果。
pub fn pick_weighted(rng: &mut DeterministicRng, weights: &[u32]) -> Option<usize> {
    let total: u32 = weights.iter().sum();
    if total == 0 {
        return None;
    }

    let mut target = rng.next_int(total);
    for (index, weight) in weights.iter().enumerate() {
        if *weight == 0 {
            continue;
        }
        if target < *weight {
            return Some(index);
        }
        target -= *weight;
    }

    // 理论上不会到这里；兜底返回最后一个正权重项
    weights.iter().rposition(|weight| *weight > 0)
}

/// 从数组中均匀取一项
///
/// 返回值只借用 `items`，不借用 `rng`，所以生命周期只标在 `items` 上。
pub fn pick_uniform<'a, T>(rng: &mut DeterministicRng, items: &'a [T]) -> Option<&'a T> {
    if items.is_empty() {
        return None;
    }
    let index = rng.next_int(items.len() as u32) as usize;
    items.get(index)
}

/// 原地洗牌（Fisher-Yates），返回新 `Vec`
pub fn shuffled<T: Clone>(rng: &mut DeterministicRng, items: &[T]) -> Vec<T> {
    let mut result = items.to_vec();
    if result.len() < 2 {
        return result;
    }
    for index in (1..result.len()).rev() {
        let swap = rng.next_int((index + 1) as u32) as usize;
        result.swap(index, swap);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_sequence() {
        let mut a = DeterministicRng::new(12345);
        let mut b = DeterministicRng::new(12345);
        let seq_a: Vec<u32> = (0..20).map(|_| a.roll(20)).collect();
        let seq_b: Vec<u32> = (0..20).map(|_| b.roll(20)).collect();
        assert_eq!(seq_a, seq_b);
    }

    #[test]
    fn zero_seed_does_not_degenerate() {
        let mut rng = DeterministicRng::new(0);
        let values: Vec<u64> = (0..10).map(|_| rng.next_u64()).collect();
        assert!(values.iter().any(|value| *value != 0));
    }

    #[test]
    fn roll_in_range() {
        let mut rng = DeterministicRng::new(999);
        for _ in 0..1000 {
            let value = rng.roll(20);
            assert!((1..=20).contains(&value), "出界: {}", value);
        }
    }

    #[test]
    fn d6_distribution_is_uniform() {
        let mut rng = DeterministicRng::new(4242);
        let mut buckets = [0u32; 6];
        for _ in 0..6000 {
            let value = rng.roll(6);
            buckets[(value - 1) as usize] += 1;
        }
        // 期望每面 1000，允许 ±15%
        for (index, count) in buckets.iter().enumerate() {
            assert!(
                *count > 850 && *count < 1150,
                "第 {} 面 {} 次，偏差过大",
                index + 1,
                count
            );
        }
    }

    #[test]
    fn weighted_pick_respects_weights() {
        let mut rng = DeterministicRng::new(42);
        let weights = [200u32, 80, 30];
        let mut counts = [0u32; 3];
        for _ in 0..5000 {
            if let Some(index) = pick_weighted(&mut rng, &weights) {
                counts[index] += 1;
            }
        }
        // 期望比例 200:80:30 → 约 64.5% : 25.8% : 9.7%
        let ratio_a = counts[0] as f64 / 5000.0;
        assert!((ratio_a - 0.645).abs() < 0.05, "实测 {}", ratio_a);
    }

    #[test]
    fn weighted_pick_empty_returns_none() {
        let mut rng = DeterministicRng::new(1);
        assert_eq!(pick_weighted(&mut rng, &[]), None);
        assert_eq!(pick_weighted(&mut rng, &[0, 0, 0]), None);
    }

    #[test]
    fn shuffled_preserves_elements() {
        let mut rng = DeterministicRng::new(7);
        let original = vec![1, 2, 3, 4, 5];
        let result = shuffled(&mut rng, &original);
        let mut sorted = result.clone();
        sorted.sort();
        assert_eq!(sorted, original);
        assert_eq!(original, vec![1, 2, 3, 4, 5], "原数组不该被修改");
    }

    #[test]
    fn chance_bounds() {
        let mut rng = DeterministicRng::new(1);
        assert!(!rng.chance(0.0));
        assert!(rng.chance(1.0));
    }
}
