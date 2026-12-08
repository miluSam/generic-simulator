//! 世界变异：种子、混沌、以及它影响的四层
//!
//! `spec/22-随机性与变异性.md` 的 Rust 实现。
//!
//! # 这个模块解决什么问题
//!
//! 同一个世界定义，第二次开档和第一次一模一样：
//! NPC 同样那句开场白，磨坊同样那么暗，线索同样摆在那个抽屉，
//! 能接的支线任务同样那三条。
//!
//! 玩家玩第二遍就没有"这次会不会不一样"的期待了。
//!
//! # 与检定的分工（重要）
//!
//! 项目里有两类随机，**机制完全不同，不要混**：
//!
//! | | 检定（骰子） | 世界变异（本模块） |
//! |---|---|---|
//! | 随机源 | OS 真随机 `getrandom` | 确定性哈希派生 |
//! | 时机 | 每次行动 | 建世界的**那一次** |
//! | 为什么 | 防作弊：玩家不能算出下一骰 | 可重放：`replay` 必须稳定 |
//! | 落库 | `Event::DiceChecked` 存 nonce | `RunSeed` 存一行 |
//!
//! 如果变异也用 OS 真随机，`WorldState::replay` 每次重放都会得到不同的
//! 初始情绪、不同的地点槽位，事件回溯直接失效。
//!
//! 如果检定也用确定性派生，玩家读代码就能算出下一骰是不是 20，
//! "掷骰"这个机制就退化成伪装。
//!
//! **两者各管一段，不要统一。**
//!
//! # 为什么"确定性"也算随机
//!
//! 玩家不知道 `RunSeed`。对他来说，第二次开档接到另一个线索就是"随机的"。
//!
//! 系统知道种子。所以同一个存档永远同一个世界，调试和复现都不受影响。
//!
//! 这就是本模块的核心：**感知上的随机来自不可预测，不是不可复现。**

use std::collections::BTreeMap;

use super::{Condition, EntityKind, Mood, SlotDef, Step, WorldDef};

// ════════════════════════════════════════════════════════════
// 一、种子
// ════════════════════════════════════════════════════════════

/// FNV-1a 64 位
///
/// 为什么不用 `DefaultHasher`：它的算法不保证跨 Rust 版本稳定。
/// 升级工具链会让所有旧存档的世界变异全部漂移。
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// 一个存档的世界种子
///
/// **建世界时生成一次，之后永不改变。**
///
/// 存在 `WorldModel` 或新的 `WorldSeed` 列里。
/// 派生分支时可以选"继承父种子"（同世界不同走向）
/// 或"重掷"（想要一个全新的世界）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunSeed {
    value: u64,
}

impl RunSeed {
    /// 从操作系统熵源生成
    ///
    /// **这是本模块唯一一次用真随机。**
    /// 只在建世界时调用；之后所有派生都是确定性的。
    ///
    /// 用 `getrandom` 而不是时间戳：同一秒建两个世界不该撞种子。
    pub(crate) fn from_entropy() -> Result<Self, String> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).map_err(|error| format!("读取系统随机数失败：{}", error))?;
        let value = u64::from_le_bytes(bytes);
        // 0 会让 xorshift 退化，替换成固定的非零值
        Ok(Self {
            value: if value == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                value
            },
        })
    }

    /// 从已存的值恢复（读档）
    pub(crate) fn from_u64(value: u64) -> Self {
        Self {
            value: if value == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                value
            },
        }
    }

    /// 取原始值（写库用）
    pub(crate) fn value(self) -> u64 {
        self.value
    }

    /// 派生一个维度的子种子
    ///
    /// 四个要素缺一不可：
    ///
    /// - `dimension` —— 哪个维度。**必须分开**：
    ///   如果所有维度共用一个流，将来加一个新维度会让所有旧存档的表现全变。
    /// - `key` —— 维度的具体对象（哪个 NPC、哪个地点）。
    ///   **必须分开**：否则给磨坊加一条线索会让上坡的线索跟着换。
    /// - `revision` —— 使用时刻。0 表示"建世界那一刻"。
    /// - `salt` —— 额外区分，用于同一维度同一 key 的多个独立抽取。
    ///
    /// 用 `\u{1}` 分隔，防止 `("a","bc")` 与 `("ab","c")` 撞车。
    pub(crate) fn derive(self, dimension: &str, key: &str) -> u64 {
        self.derive_salted(dimension, key, 0, "")
    }

    /// 带 revision 的派生
    ///
    /// `revision = 0` 表示建世界时刻的抽取。
    ///
    /// **同一 revision 永远同一结果**，这是 `replay` 能工作的前提。
    pub(crate) fn derive_at(self, dimension: &str, key: &str, revision: i64) -> u64 {
        self.derive_salted(dimension, key, revision, "")
    }

    /// 带盐的派生
    ///
    /// 同一个对象需要多个独立随机值时用（例如"磨坊的 3 条线索"）。
    pub(crate) fn derive_salted(
        self,
        dimension: &str,
        key: &str,
        revision: i64,
        salt: &str,
    ) -> u64 {
        let text = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
            self.value, dimension, key, revision, salt, 1
        );
        fnv1a64(text.as_bytes())
    }
}

// ════════════════════════════════════════════════════════════
// 二、维度
// ════════════════════════════════════════════════════════════

/// 维度名。**改这些字符串会让所有旧存档的结果漂移。**
pub(crate) mod dimension {
    /// NPC 初始情绪
    pub const NPC_MOOD: &str = "npc.mood";
    /// 地点的初始状态槽
    pub const LOCATION_SLOT: &str = "loc.slot";
    /// 地点有哪些线索
    pub const LOCATION_CLUE: &str = "loc.clue";
    /// 任务池抽样
    pub const QUEST_POOL: &str = "quest.pool";
    /// 事件权重抖动
    pub const EVENT_WEIGHT: &str = "event.weight";
    /// 地点氛围词
    pub const AMBIENT: &str = "ambient";
    /// 传闻起始版本
    pub const RUMOR: &str = "rumor";
}

// ════════════════════════════════════════════════════════════
// 三、确定性随机数
// ════════════════════════════════════════════════════════════

/// xorshift64*
///
/// 不引入 `rand`：默认算法随版本变，存档会漂移。
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9e37_79b9_7f4a_7c15
            } else {
                seed
            },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// `[0, max_exclusive)`
    ///
    /// 取高 31 位：xorshift 的低位质量差。
    pub(crate) fn next_int(&mut self, max_exclusive: u32) -> u32 {
        if max_exclusive == 0 {
            return 0;
        }
        ((self.next_u64() >> 33) as u32) % max_exclusive
    }

    /// `[low, high]` 闭区间
    pub(crate) fn range(&mut self, low: i32, high: i32) -> i32 {
        if high <= low {
            return low;
        }
        let span = (high - low) as u32 + 1;
        low + self.next_int(span) as i32
    }

    /// 按权重抽一个下标
    ///
    /// 权重全为 0 时返回 `None`——宁可没有，也不要返回 0 假装抽中。
    pub(crate) fn weighted(&mut self, weights: &[u32]) -> Option<usize> {
        let total: u64 = weights.iter().map(|w| *w as u64).sum();
        if total == 0 {
            return None;
        }

        let mut point = (self.next_u64() >> 33) % total;
        for (index, weight) in weights.iter().enumerate() {
            let weight = *weight as u64;
            if point < weight {
                return Some(index);
            }
            point -= weight;
        }
        Some(weights.len() - 1)
    }

    /// 不重复抽 `count` 个下标（Fisher-Yates 部分洗牌）
    ///
    /// 返回的下标已排序，保证结果稳定。
    pub(crate) fn sample(&mut self, len: usize, count: usize) -> Vec<usize> {
        if count == 0 || len == 0 {
            return Vec::new();
        }
        let count = count.min(len);

        let mut pool: Vec<usize> = (0..len).collect();
        for index in 0..count {
            let swap = index + self.next_int((len - index) as u32) as usize;
            pool.swap(index, swap);
        }

        let mut picked = pool[..count].to_vec();
        picked.sort_unstable();
        picked
    }
}

// ════════════════════════════════════════════════════════════
// 四、变异强度
// ════════════════════════════════════════════════════════════

/// 作者选的整体强度
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strength {
    /// 完全关闭，第二次开档和第一次一样
    Off,
    /// 轻微：只在很小的范围内浮动
    Subtle,
    /// 标准：默认
    Standard,
    /// 强烈：变化明显，但**不动真相**
    Wild,
}

impl Strength {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Strength::Off => "OFF",
            Strength::Subtle => "SUBTLE",
            Strength::Standard => "STANDARD",
            Strength::Wild => "WILD",
        }
    }

    /// NPC 初始情绪抖动幅度（±）
    ///
    /// 上限 25：情绪基线抖动超过这个数，
    /// "周伯一开始就不太信你"这种设定会被抹掉。
    pub(crate) fn mood_spread(self) -> i32 {
        match self {
            Strength::Off => 0,
            Strength::Subtle => 5,
            Strength::Standard => 12,
            Strength::Wild => 25,
        }
    }

    /// 地点状态槽取候选值的概率
    ///
    /// `Off` 时永远取第一个（作者的默认值）。
    pub(crate) fn slot_variance(self) -> u32 {
        match self {
            Strength::Off => 0,
            Strength::Subtle => 30,
            Strength::Standard => 55,
            Strength::Wild => 85,
        }
    }

    /// 任务池抽样比例（百分比）
    pub(crate) fn quest_fraction(self) -> u32 {
        match self {
            Strength::Off => 100,
            Strength::Subtle => 85,
            Strength::Standard => 70,
            Strength::Wild => 55,
        }
    }
}

// ════════════════════════════════════════════════════════════
// 五、作者配置
// ════════════════════════════════════════════════════════════

/// 一个可浮动的状态槽
///
/// 作者写："磨坊的光线在 昏暗 / 自然光 / 常明 之间按 5:3:2 抽"
#[derive(Clone, Debug)]
pub(crate) struct SlotPool {
    pub entity: String,
    pub slot: String,
    /// `(候选值, 权重)`。第一项是默认值，`Strength::Off` 时用它。
    pub values: Vec<(String, u32)>,
}

/// 变异配置
///
/// 放进 `WorldDef.variation`，和 `director` 一样是可选的。
/// 没配的世界行为完全不变。
#[derive(Clone, Debug)]
pub(crate) struct VariationDef {
    pub strength: Strength,
    /// 可浮动的状态槽
    pub slot_pools: Vec<SlotPool>,
    /// 每个地点最多出现几条线索
    pub max_clues_per_location: usize,
    /// 任务池最多激活几个
    pub max_quests: usize,
}

impl Default for VariationDef {
    fn default() -> Self {
        Self {
            strength: Strength::Standard,
            slot_pools: Vec::new(),
            max_clues_per_location: 3,
            max_quests: 6,
        }
    }
}

impl VariationDef {
    pub(crate) fn validate(&self, world: &WorldDef) -> Vec<String> {
        let mut problems = Vec::new();

        if self.max_clues_per_location > 8 {
            problems.push("每地点线索超过 8 条，玩家会失去焦点".to_string());
        }
        if self.max_quests > 12 {
            problems.push("同时激活任务超过 12 个，任务日志会失去焦点".to_string());
        }

        let mut seen = std::collections::BTreeSet::new();
        for pool in &self.slot_pools {
            let key = format!("{}|{}", pool.entity, pool.slot);
            if !seen.insert(key.clone()) {
                problems.push(format!("状态槽「{}」重复配置浮动", key));
            }

            let Some(entity) = world.entity(&pool.entity) else {
                problems.push(format!("浮动槽位引用了不存在的实体「{}」", pool.entity));
                continue;
            };
            if !entity.slots.contains_key(&pool.slot) {
                problems.push(format!(
                    "实体「{}」没有状态槽「{}」",
                    pool.entity, pool.slot
                ));
            }
            if pool.values.is_empty() {
                problems.push(format!("「{}」的候选值为空", key));
            }
            if pool.values.iter().all(|(_, weight)| *weight == 0) {
                problems.push(format!("「{}」的权重全为 0", key));
            }
        }

        problems
    }
}

// ════════════════════════════════════════════════════════════
// 六、四层应用
// ════════════════════════════════════════════════════════════

/// ① NPC 初始情绪
///
/// 只抖 **warmth / trust / affinity**（正面的三个维度）。
///
/// **不抖 anger / fear**：这两个是"事件的结果"，不是"人的底色"。
/// 开档就带着 20 点愤怒的周伯，会让作者写的第一句台词对不上。
pub(crate) fn variant_mood(seed: RunSeed, actor: &str, base: Mood, spread: i32) -> Mood {
    if spread <= 0 {
        return base;
    }

    let mut rng = Rng::new(seed.derive(dimension::NPC_MOOD, actor));
    let jitter =
        |rng: &mut Rng, value: i32| -> i32 { (value + rng.range(-spread, spread)).clamp(0, 100) };

    Mood {
        anger: base.anger,
        fear: base.fear,
        warmth: jitter(&mut rng, base.warmth),
        trust: jitter(&mut rng, base.trust),
        affinity: jitter(&mut rng, base.affinity),
    }
}

/// ② 地点的初始状态槽
///
/// 按 `SlotPool` 的权重抽一个候选值。
///
/// `Strength::Off` 时返回第一个（作者的默认值）。
pub(crate) fn variant_slot(seed: RunSeed, pool: &SlotPool, strength: Strength) -> Option<String> {
    let first = pool.values.first()?.0.clone();

    if strength == Strength::Off {
        return Some(first);
    }

    // 先掷一次"要不要浮动"
    let mut gate = Rng::new(seed.derive_salted(
        dimension::LOCATION_SLOT,
        &format!("{}|{}", pool.entity, pool.slot),
        0,
        "gate",
    ));

    let roll = gate.next_int(100);
    if roll >= strength.slot_variance() {
        return Some(first);
    }

    let weights: Vec<u32> = pool.values.iter().map(|(_, weight)| *weight).collect();
    let mut rng = Rng::new(seed.derive_salted(
        dimension::LOCATION_SLOT,
        &format!("{}|{}", pool.entity, pool.slot),
        0,
        "pick",
    ));

    rng.weighted(&weights)
        .and_then(|index| pool.values.get(index))
        .map(|(value, _)| value.clone())
        .or(Some(first))
}

/// 一条候选线索
#[derive(Clone, Debug)]
pub(crate) struct ClueCandidate {
    pub key: String,
    pub description: String,
    /// 权重越高越容易出现在这个世界里
    pub weight: u32,
    /// 必定出现（主线线索）
    pub required: bool,
}

/// ③ 地点线索抽样
///
/// 规则：
/// - `required` 的**必定出现**（真相不能被抽掉）
/// - 其余按权重抽，最多 `max_count` 条
/// - 结果按 key 排序，保证稳定
pub(crate) fn select_clues(
    seed: RunSeed,
    location: &str,
    candidates: &[ClueCandidate],
    max_count: usize,
) -> Vec<ClueCandidate> {
    let mut chosen: Vec<ClueCandidate> = candidates
        .iter()
        .filter(|clue| clue.required)
        .cloned()
        .collect();

    let optional: Vec<&ClueCandidate> = candidates.iter().filter(|clue| !clue.required).collect();

    let room = max_count.saturating_sub(chosen.len());
    if room == 0 || optional.is_empty() {
        chosen.sort_by(|left, right| left.key.cmp(&right.key));
        return chosen;
    }

    // 多轮加权抽取（抽中后权重置 0，避免重复）
    let mut weights: Vec<u32> = optional.iter().map(|clue| clue.weight).collect();
    let mut rng = Rng::new(seed.derive(dimension::LOCATION_CLUE, location));

    for _ in 0..room.min(optional.len()) {
        let Some(index) = rng.weighted(&weights) else {
            break;
        };
        if weights[index] == 0 {
            break;
        }
        if let Some(clue) = optional.get(index) {
            chosen.push((*clue).clone());
        }
        weights[index] = 0;
    }

    chosen.sort_by(|left, right| left.key.cmp(&right.key));
    chosen
}

/// 一条候选任务
#[derive(Clone, Debug)]
pub(crate) struct QuestCandidate {
    pub key: String,
    pub title: String,
    pub weight: u32,
    /// 主线任务：**必给**，不参与抽样
    pub main: bool,
}

/// ④ 任务池抽样
///
/// 规则：
/// - `main = true` 的**全部保留**
/// - 其余按 `strength.quest_fraction()` 的比例抽
/// - 至少保留 1 个支线（除非一个都没有）
pub(crate) fn select_quests(
    seed: RunSeed,
    chapter_seq: i64,
    candidates: &[QuestCandidate],
    strength: Strength,
    max_count: usize,
) -> Vec<QuestCandidate> {
    let mut chosen: Vec<QuestCandidate> = candidates
        .iter()
        .filter(|quest| quest.main)
        .cloned()
        .collect();

    let optional: Vec<&QuestCandidate> = candidates.iter().filter(|quest| !quest.main).collect();

    if optional.is_empty() {
        chosen.sort_by(|left, right| left.key.cmp(&right.key));
        return chosen;
    }

    let room = max_count.saturating_sub(chosen.len());
    if room == 0 {
        chosen.sort_by(|left, right| left.key.cmp(&right.key));
        return chosen;
    }

    // 目标数量 = 比例 × 可选数，至少 1
    let fraction = strength.quest_fraction() as usize;
    let target = ((optional.len() * fraction) / 100).max(1).min(room);

    let mut weights: Vec<u32> = optional.iter().map(|quest| quest.weight.max(1)).collect();
    let mut rng = Rng::new(seed.derive_at(
        dimension::QUEST_POOL,
        &format!("chapter:{}", chapter_seq),
        0,
    ));

    for _ in 0..target {
        let Some(index) = rng.weighted(&weights) else {
            break;
        };
        if weights[index] == 0 {
            break;
        }
        if let Some(quest) = optional.get(index) {
            chosen.push((*quest).clone());
        }
        weights[index] = 0;
    }

    chosen.sort_by(|left, right| left.key.cmp(&right.key));
    chosen
}

/// ⑤ 事件权重抖动
///
/// 给同一批事件在不同存档里不同的出现概率。
///
/// 返回 `[(原始下标, 抖动后权重)]`，调用方据此抽取。
pub(crate) fn jitter_weights(
    seed: RunSeed,
    event_key: &str,
    revision: i64,
    weights: &[u32],
    spread_percent: u32,
) -> Vec<(usize, u32)> {
    if spread_percent == 0 {
        return weights.iter().copied().enumerate().collect();
    }

    weights
        .iter()
        .enumerate()
        .map(|(index, weight)| {
            let salt = format!("slot:{}", index);
            let mut rng =
                Rng::new(seed.derive_salted(dimension::EVENT_WEIGHT, event_key, revision, &salt));

            let spread = (*weight as u64 * spread_percent as u64 / 100) as u32;
            if spread == 0 {
                return (index, *weight);
            }

            let delta = rng.range(-(spread as i32), spread as i32);
            let adjusted = (*weight as i64 + delta as i64).max(1) as u32;
            (index, adjusted)
        })
        .collect()
}

// ════════════════════════════════════════════════════════════
// 七、安全网：不许随机化真相
// ════════════════════════════════════════════════════════════

/// 一处危险的浮动配置
#[derive(Clone, Debug)]
pub(crate) struct UnsafeVariation {
    pub entity: String,
    pub slot: String,
    pub step_description: String,
    pub reason: String,
}

/// 找出"会把章节搞坏的浮动配置"
///
/// **这是本模块最重要的一道防线。**
///
/// 如果某章第 2 步的目标是 `gate.channel == "通了"`，
/// 而作者又把 `gate.channel` 配成了浮动槽，
/// 那么某些存档会一开始就不是"堵着"，第 1 步可能直接满足、
/// 或者第 2 步永远等不到——两种情况都是玩家卡死。
///
/// 返回的每一处都必须在建世界时拒绝。
pub(crate) fn detect_unsafe_variation(
    world: &WorldDef,
    variation: &VariationDef,
    chapters: &[&[Step]],
) -> Vec<UnsafeVariation> {
    let mut found = Vec::new();

    if variation.strength == Strength::Off {
        return found;
    }

    for pool in &variation.slot_pools {
        for steps in chapters {
            for step in steps.iter() {
                let (entity, slot) = match &step.goal {
                    Condition::Slot { entity, slot, .. } => (entity.clone(), slot.clone()),
                    _ => continue,
                };

                if entity != pool.entity || slot != pool.slot {
                    continue;
                }

                found.push(UnsafeVariation {
                    entity: entity.clone(),
                    slot: slot.clone(),
                    step_description: step.description.clone(),
                    reason: format!(
                        "章节步骤「{}」依赖 {}.{} 的确定取值，浮动会让这一步有时永远不成立",
                        step.description, entity, slot
                    ),
                });
            }
        }
    }

    // 去重（同一步骤可能被多个章节引用）
    found.sort_by(|left, right| {
        (&left.entity, &left.slot, &left.step_description).cmp(&(
            &right.entity,
            &right.slot,
            &right.step_description,
        ))
    });
    found.dedup_by(|left, right| {
        left.entity == right.entity
            && left.slot == right.slot
            && left.step_description == right.step_description
    });

    // 初始化状态被 `initial` 直接指定、又配了浮动的，同样危险
    for pool in &variation.slot_pools {
        if let Some(entity) = world.entity(&pool.entity) {
            if entity.kind == EntityKind::Location {
                if let Some(def) = entity.slots.get(&pool.slot) {
                    if !pool.values.iter().any(|(value, _)| *value == def.initial) {
                        found.push(UnsafeVariation {
                            entity: pool.entity.clone(),
                            slot: pool.slot.clone(),
                            step_description: String::new(),
                            reason: format!(
                                "浮动候选里没有作者写的初始值「{}」，OFF 档会取第一个候选而偏离设定",
                                def.initial
                            ),
                        });
                    }
                }
            }
        }
    }

    found
}

/// 检查浮动槽位是否被局势钟的 `halt_when` 依赖
///
/// `director.rs` 的 `DirectorArcDef.halt_when` 是"局势钟被玩家阻止"的条件。
/// 如果它依赖一个浮动槽位，某些存档的局势钟**永远停不下来**，
/// 会一直推进到 `max_segments` 触发结局。
///
/// `arms` 每项是 `(局势钟 id, halt_when 条件列表)`——调用方从
/// `world.director.arcs` 摊平传进来。
pub(crate) fn detect_unsafe_halt_variation(
    variation: &VariationDef,
    arms: &[(&str, &[Condition])],
) -> Vec<UnsafeVariation> {
    let mut found = Vec::new();

    if variation.strength == Strength::Off {
        return found;
    }

    for pool in &variation.slot_pools {
        for (arc_id, conditions) in arms {
            for condition in *conditions {
                let (entity, slot) = match condition {
                    Condition::Slot { entity, slot, .. } => (entity, slot),
                    _ => continue,
                };
                if entity != &pool.entity || slot != &pool.slot {
                    continue;
                }

                found.push(UnsafeVariation {
                    entity: entity.clone(),
                    slot: slot.clone(),
                    step_description: format!("局势钟 {}", arc_id),
                    reason: format!(
                        "局势钟「{}」的 halt_when 依赖 {}.{}，浮动会让它在某些存档里永远停不下来",
                        arc_id, entity, slot
                    ),
                });
            }
        }
    }

    found
}

/// 建世界时的一次性变异
///
/// 把 `VariationDef` 应用到 `WorldDef`，产出一份"这一档专属"的定义。
///
/// **调用一次，结果存库。之后所有回合都用这份结果，不再变异。**
pub(crate) struct VariantResult {
    /// 每个 NPC 的初始情绪
    pub moods: BTreeMap<String, Mood>,
    /// 每个 (实体, 槽位) 的初始值
    pub slots: BTreeMap<(String, String), String>,
    pub log: Vec<String>,
}

/// 对一个世界做一次变异
pub(crate) fn apply_variation(
    world: &WorldDef,
    variation: &VariationDef,
    seed: RunSeed,
) -> VariantResult {
    let strength = variation.strength;
    let spread = strength.mood_spread();

    let mut moods = BTreeMap::new();
    for entity in &world.entities {
        if entity.kind != EntityKind::Actor || entity.key == world.player {
            continue;
        }
        let mood = variant_mood(seed, &entity.key, Mood::default(), spread);
        if mood != Mood::default() {
            moods.insert(entity.key.clone(), mood);
        }
    }

    let mut slots = BTreeMap::new();
    let mut log = Vec::new();
    for pool in &variation.slot_pools {
        let Some(value) = variant_slot(seed, pool, strength) else {
            continue;
        };
        slots.insert((pool.entity.clone(), pool.slot.clone()), value.clone());
        log.push(format!("{}.{} = {}", pool.entity, pool.slot, value));
    }

    VariantResult { moods, slots, log }
}

/// 提供一个槽位的候选值（作者配置时可从 `SlotDef` 自动生成）
pub(crate) fn pool_from_slot(entity: &str, slot: &str, def: &SlotDef, weights: &[u32]) -> SlotPool {
    let values = def
        .values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let weight = weights.get(index).copied().unwrap_or(10);
            (value.clone(), weight)
        })
        .collect();

    SlotPool {
        entity: entity.to_string(),
        slot: slot.to_string(),
        values,
    }
}

// ════════════════════════════════════════════════════════════
// 八、七个禁止事项
// ════════════════════════════════════════════════════════════

// ❌ 1. 用 OS 真随机做世界变异
//    let seed = getrandom::u64()?;  // 每回合都取新种子
//    → replay 每次得到不同初始状态，事件回溯全废
//
// ❌ 2. 用确定性派生做检定
//    let roll = Rng::new(derive(seed, "check"))  // 玩家能算出来
//    → 掷骰退化成伪装，防作弊失效
//
// ❌ 3. 所有维度共用一个随机流
//    let mut rng = Rng::new(seed.value());  // 全局唯一
//    → 加一个新维度，所有旧存档的表现全变
//
// ❌ 4. 随机化章节步骤依赖的槽位
//    见 `detect_unsafe_variation`。会让玩家卡死。
//
// ❌ 5. 随机化 anger / fear
//    开档就 20 点愤怒的 NPC，和作者写的第一句台词对不上。
//    这两个是"事件的结果"，不是"人的底色"。
//
// ❌ 6. 把 required 线索也抽掉
//    主线线索必给。抽掉真相 = 玩家永远走不完。
//
// ❌ 7. 每回合重掷变异
//    for turn { moods = apply_variation(..) }
//    → NPC 情绪每回合跳变，玩家看到的是精神病不是人。
//    变异只在建世界时做一次。

// ════════════════════════════════════════════════════════════
// 九、测试
// ════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(value: u64) -> RunSeed {
        RunSeed::from_u64(value)
    }

    // ── 种子派生 ──────────────────────────────────────────

    #[test]
    fn same_seed_same_derivation() {
        let a = seed(12345).derive(dimension::NPC_MOOD, "zhoubo");
        let b = seed(12345).derive(dimension::NPC_MOOD, "zhoubo");
        assert_eq!(a, b);
    }

    #[test]
    fn different_seeds_differ() {
        assert_ne!(
            seed(1).derive(dimension::NPC_MOOD, "zhoubo"),
            seed(2).derive(dimension::NPC_MOOD, "zhoubo")
        );
    }

    #[test]
    fn different_dimensions_differ() {
        let base = seed(999);
        assert_ne!(
            base.derive(dimension::NPC_MOOD, "x"),
            base.derive(dimension::LOCATION_CLUE, "x")
        );
    }

    #[test]
    fn different_keys_differ() {
        let base = seed(999);
        assert_ne!(
            base.derive(dimension::NPC_MOOD, "zhoubo"),
            base.derive(dimension::NPC_MOOD, "liu")
        );
    }

    #[test]
    fn revision_changes_result() {
        let base = seed(999);
        assert_ne!(
            base.derive_at(dimension::EVENT_WEIGHT, "x", 0),
            base.derive_at(dimension::EVENT_WEIGHT, "x", 1)
        );
    }

    #[test]
    fn no_concatenation_ambiguity() {
        // 分隔符防止 ("a","bc") 与 ("ab","c") 撞车
        let base = seed(1);
        assert_ne!(
            base.derive_salted("d", "ab", 0, "c"),
            base.derive_salted("d", "a", 0, "bc")
        );
    }

    #[test]
    fn zero_seed_is_replaced() {
        // 0 会让 xorshift 退化
        assert_ne!(RunSeed::from_u64(0).value(), 0);
    }

    // ── RNG ───────────────────────────────────────────────

    #[test]
    fn rng_is_reproducible() {
        let mut a = Rng::new(777);
        let mut b = Rng::new(777);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn range_covers_bounds() {
        let mut rng = Rng::new(4242);
        let mut saw_low = false;
        let mut saw_high = false;
        for _ in 0..2000 {
            let value = rng.range(-5, 5);
            assert!((-5..=5).contains(&value));
            if value == -5 {
                saw_low = true;
            }
            if value == 5 {
                saw_high = true;
            }
        }
        assert!(saw_low && saw_high, "两端都应出现");
    }

    #[test]
    fn weighted_all_zero_returns_none() {
        let mut rng = Rng::new(1);
        assert_eq!(rng.weighted(&[0, 0, 0]), None);
    }

    #[test]
    fn weighted_respects_distribution() {
        let mut rng = Rng::new(2024);
        let mut counts = [0u32; 3];
        for _ in 0..9000 {
            if let Some(index) = rng.weighted(&[10, 30, 60]) {
                counts[index] += 1;
            }
        }
        // 粗检：60 权重的应明显多于 10 权重的
        assert!(counts[2] > counts[0] * 3, "分布异常: {:?}", counts);
        assert!(counts[1] > counts[0]);
    }

    #[test]
    fn sample_is_unique_and_sorted() {
        let mut rng = Rng::new(99);
        for _ in 0..50 {
            let picked = rng.sample(10, 4);
            assert_eq!(picked.len(), 4);
            let mut unique = picked.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), 4, "不能重复");
            assert_eq!(picked, unique, "应已排序");
        }
    }

    #[test]
    fn sample_clamps_to_len() {
        let mut rng = Rng::new(1);
        assert_eq!(rng.sample(3, 10).len(), 3);
        assert!(rng.sample(0, 5).is_empty());
        assert!(rng.sample(5, 0).is_empty());
    }

    // ── NPC 情绪变异 ──────────────────────────────────────

    #[test]
    fn mood_zero_spread_is_unchanged() {
        let base = Mood {
            anger: 10,
            fear: 20,
            warmth: 55,
            trust: 60,
            affinity: 45,
        };
        assert_eq!(variant_mood(seed(1), "zhoubo", base, 0), base);
    }

    #[test]
    fn mood_never_touches_anger_or_fear() {
        let base = Mood {
            anger: 33,
            fear: 44,
            warmth: 50,
            trust: 50,
            affinity: 50,
        };
        for value in 0..200 {
            let varied = variant_mood(seed(value), "zhoubo", base, 25);
            assert_eq!(varied.anger, 33, "anger 不该被动");
            assert_eq!(varied.fear, 44, "fear 不该被动");
        }
    }

    #[test]
    fn mood_stays_in_range() {
        let base = Mood {
            anger: 0,
            fear: 0,
            warmth: 95,
            trust: 5,
            affinity: 50,
        };
        for value in 0..200 {
            let varied = variant_mood(seed(value), "x", base, 25);
            assert!((0..=100).contains(&varied.warmth));
            assert!((0..=100).contains(&varied.trust));
            assert!((0..=100).contains(&varied.affinity));
        }
    }

    #[test]
    fn mood_is_deterministic() {
        let base = Mood::default();
        let first = variant_mood(seed(42), "zhoubo", base, 12);
        let second = variant_mood(seed(42), "zhoubo", base, 12);
        assert_eq!(first, second);
    }

    #[test]
    fn different_actors_get_different_moods() {
        let base = Mood::default();
        let a = variant_mood(seed(42), "zhoubo", base, 20);
        let b = variant_mood(seed(42), "liu", base, 20);
        assert_ne!(a, b, "不同 NPC 不该同步抖动");
    }

    // ── 地点槽位变异 ──────────────────────────────────────

    fn light_pool() -> SlotPool {
        SlotPool {
            entity: "millroom".to_string(),
            slot: "light".to_string(),
            values: vec![
                ("自然光".to_string(), 5),
                ("昏暗".to_string(), 3),
                ("常明".to_string(), 2),
            ],
        }
    }

    #[test]
    fn slot_off_returns_default() {
        let pool = light_pool();
        for value in 0..50 {
            assert_eq!(
                variant_slot(seed(value), &pool, Strength::Off).as_deref(),
                Some("自然光"),
                "OFF 档必须永远给第一个候选"
            );
        }
    }

    #[test]
    fn slot_varies_in_standard() {
        let pool = light_pool();
        let mut distinct = std::collections::BTreeSet::new();
        for value in 0..200 {
            if let Some(picked) = variant_slot(seed(value), &pool, Strength::Standard) {
                distinct.insert(picked);
            }
        }
        assert!(
            distinct.len() >= 2,
            "标准档应能抽出不同值，实际只有 {:?}",
            distinct
        );
    }

    #[test]
    fn slot_is_deterministic() {
        let pool = light_pool();
        let first = variant_slot(seed(7), &pool, Strength::Wild);
        let second = variant_slot(seed(7), &pool, Strength::Wild);
        assert_eq!(first, second);
    }

    #[test]
    fn slot_empty_pool_returns_none() {
        let pool = SlotPool {
            entity: "x".to_string(),
            slot: "y".to_string(),
            values: vec![],
        };
        assert_eq!(variant_slot(seed(1), &pool, Strength::Standard), None);
    }

    // ── 线索抽样 ──────────────────────────────────────────

    fn clue(key: &str, required: bool, weight: u32) -> ClueCandidate {
        ClueCandidate {
            key: key.to_string(),
            description: format!("线索 {}", key),
            weight,
            required,
        }
    }

    #[test]
    fn required_clues_always_present() {
        let pool = vec![
            clue("main", true, 1),
            clue("a", false, 10),
            clue("b", false, 10),
            clue("c", false, 10),
        ];
        for value in 0..100 {
            let picked = select_clues(seed(value), "millroom", &pool, 2);
            assert!(
                picked.iter().any(|item| item.key == "main"),
                "主线线索不能被抽掉"
            );
        }
    }

    #[test]
    fn clue_count_respects_max() {
        let pool: Vec<ClueCandidate> = (0..10)
            .map(|i| clue(&format!("c{}", i), false, 5))
            .collect();
        for value in 0..50 {
            let picked = select_clues(seed(value), "millroom", &pool, 3);
            assert!(picked.len() <= 3, "超了上限: {}", picked.len());
        }
    }

    #[test]
    fn clue_selection_is_deterministic() {
        let pool = vec![
            clue("a", false, 5),
            clue("b", false, 5),
            clue("c", false, 5),
        ];
        let first = select_clues(seed(11), "millroom", &pool, 2);
        let second = select_clues(seed(11), "millroom", &pool, 2);
        assert_eq!(first.len(), second.len());
        for (left, right) in first.iter().zip(second.iter()) {
            assert_eq!(left.key, right.key);
        }
    }

    #[test]
    fn different_locations_get_different_clues() {
        let pool: Vec<ClueCandidate> = (0..8).map(|i| clue(&format!("c{}", i), false, 5)).collect();
        let a = select_clues(seed(5), "millroom", &pool, 3);
        let b = select_clues(seed(5), "sluice", &pool, 3);
        let a_keys: Vec<&str> = a.iter().map(|item| item.key.as_str()).collect();
        let b_keys: Vec<&str> = b.iter().map(|item| item.key.as_str()).collect();
        assert_ne!(a_keys, b_keys, "不同地点不该拿到同一批线索");
    }

    #[test]
    fn clue_result_sorted() {
        let pool: Vec<ClueCandidate> = (0..6).map(|i| clue(&format!("c{}", i), false, 5)).collect();
        let picked = select_clues(seed(3), "millroom", &pool, 4);
        let keys: Vec<&String> = picked.iter().map(|item| &item.key).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
    }

    // ── 任务抽样 ──────────────────────────────────────────

    fn quest(key: &str, main: bool) -> QuestCandidate {
        QuestCandidate {
            key: key.to_string(),
            title: key.to_string(),
            weight: 10,
            main,
        }
    }

    #[test]
    fn main_quests_always_kept() {
        let pool = vec![
            quest("main1", true),
            quest("main2", true),
            quest("side1", false),
            quest("side2", false),
        ];
        for value in 0..50 {
            let picked = select_quests(seed(value), 1, &pool, Strength::Wild, 10);
            assert!(picked.iter().any(|item| item.key == "main1"));
            assert!(picked.iter().any(|item| item.key == "main2"));
        }
    }

    #[test]
    fn quest_off_keeps_all() {
        let pool = vec![quest("m", true), quest("a", false), quest("b", false)];
        let picked = select_quests(seed(1), 1, &pool, Strength::Off, 10);
        assert_eq!(picked.len(), 3, "OFF 档应保留全部");
    }

    #[test]
    fn quest_wild_takes_fewer() {
        let pool: Vec<QuestCandidate> = (0..10).map(|i| quest(&format!("s{}", i), false)).collect();
        let picked = select_quests(seed(1), 1, &pool, Strength::Wild, 20);
        assert!(picked.len() < 10, "强烈档应少于全部，实际 {}", picked.len());
        assert!(!picked.is_empty(), "至少留 1 个支线");
    }

    #[test]
    fn quest_selection_is_deterministic() {
        let pool: Vec<QuestCandidate> = (0..6).map(|i| quest(&format!("s{}", i), false)).collect();
        let a = select_quests(seed(77), 2, &pool, Strength::Standard, 10);
        let b = select_quests(seed(77), 2, &pool, Strength::Standard, 10);
        assert_eq!(
            a.iter().map(|x| &x.key).collect::<Vec<_>>(),
            b.iter().map(|x| &x.key).collect::<Vec<_>>()
        );
    }

    #[test]
    fn different_chapters_get_different_quests() {
        let pool: Vec<QuestCandidate> = (0..10).map(|i| quest(&format!("s{}", i), false)).collect();
        let a = select_quests(seed(5), 1, &pool, Strength::Wild, 20);
        let b = select_quests(seed(5), 2, &pool, Strength::Wild, 20);
        assert_ne!(
            a.iter().map(|x| &x.key).collect::<Vec<_>>(),
            b.iter().map(|x| &x.key).collect::<Vec<_>>(),
            "不同章节的任务池该不同"
        );
    }

    // ── 事件权重抖动 ──────────────────────────────────────

    #[test]
    fn zero_spread_keeps_weights() {
        let result = jitter_weights(seed(1), "e", 0, &[10, 20, 30], 0);
        assert_eq!(result, vec![(0, 10), (1, 20), (2, 30)]);
    }

    #[test]
    fn jitter_never_below_one() {
        for value in 0..200 {
            let result = jitter_weights(seed(value), "e", 0, &[1, 1, 1], 90);
            for (_, weight) in result {
                assert!(weight >= 1, "权重不能归零");
            }
        }
    }

    #[test]
    fn jitter_is_deterministic() {
        let first = jitter_weights(seed(9), "e", 3, &[10, 20], 50);
        let second = jitter_weights(seed(9), "e", 3, &[10, 20], 50);
        assert_eq!(first, second);
    }

    // ── 安全网 ────────────────────────────────────────────

    fn gate_step() -> Step {
        Step {
            key: "open".to_string(),
            description: "把闸门打开".to_string(),
            goal: Condition::Slot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "通了".to_string(),
            },
        }
    }

    #[test]
    fn detects_slot_used_by_chapter() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Standard,
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                values: vec![("堵着".to_string(), 7), ("通了".to_string(), 3)],
            }],
            ..Default::default()
        };

        let steps = vec![gate_step()];
        let found = detect_unsafe_variation(&world, &variation, &[&steps]);

        assert!(!found.is_empty(), "章节依赖的槽位被浮动，必须报错");
        assert!(found.iter().any(|item| item.slot == "channel"));
    }

    #[test]
    fn detects_halt_when_dependency() {
        let variation = VariationDef {
            strength: Strength::Standard,
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                values: vec![("堵着".to_string(), 5), ("通了".to_string(), 5)],
            }],
            ..Default::default()
        };

        let halt = vec![Condition::Slot {
            entity: "gate".to_string(),
            slot: "channel".to_string(),
            value: "通了".to_string(),
        }];
        let arms: Vec<(&str, &[Condition])> = vec![("arc-1", halt.as_slice())];

        let found = detect_unsafe_halt_variation(&variation, &arms);
        assert!(!found.is_empty(), "halt_when 依赖浮动槽位必须报错");
        assert!(found[0].reason.contains("停不下来"));
    }

    #[test]
    fn halt_off_strength_never_reports() {
        let variation = VariationDef {
            strength: Strength::Off,
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                values: vec![("堵着".to_string(), 1)],
            }],
            ..Default::default()
        };
        let halt = vec![Condition::Slot {
            entity: "gate".to_string(),
            slot: "channel".to_string(),
            value: "通了".to_string(),
        }];
        let arms: Vec<(&str, &[Condition])> = vec![("arc-1", halt.as_slice())];
        assert!(detect_unsafe_halt_variation(&variation, &arms).is_empty());
    }

    #[test]
    fn off_strength_never_reports() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Off,
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                values: vec![("堵着".to_string(), 1)],
            }],
            ..Default::default()
        };
        let steps = vec![gate_step()];
        assert!(detect_unsafe_variation(&world, &variation, &[&steps]).is_empty());
    }

    #[test]
    fn safe_slot_is_not_reported() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Standard,
            slot_pools: vec![SlotPool {
                entity: "wheel".to_string(),
                slot: "status".to_string(),
                values: vec![("停着".to_string(), 5), ("转着".to_string(), 5)],
            }],
            ..Default::default()
        };
        // 章节只依赖 gate.channel
        let steps = vec![gate_step()];
        assert!(
            detect_unsafe_variation(&world, &variation, &[&steps]).is_empty(),
            "章节没依赖 wheel.status，不该报错"
        );
    }

    // ── 整体应用 ──────────────────────────────────────────

    #[test]
    fn apply_variation_is_deterministic() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Standard,
            slot_pools: vec![light_pool()],
            ..Default::default()
        };

        let a = apply_variation(&world, &variation, seed(123));
        let b = apply_variation(&world, &variation, seed(123));

        assert_eq!(a.moods, b.moods);
        assert_eq!(a.slots, b.slots);
    }

    #[test]
    fn apply_variation_differs_between_seeds() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Wild,
            ..Default::default()
        };

        let a = apply_variation(&world, &variation, seed(1));
        let b = apply_variation(&world, &variation, seed(2));

        assert_ne!(a.moods, b.moods, "不同存档的 NPC 情绪基线该不同");
    }

    #[test]
    fn off_strength_produces_no_moods() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Off,
            ..Default::default()
        };

        let result = apply_variation(&world, &variation, seed(1));
        assert!(result.moods.is_empty(), "OFF 档不该有情绪变异");
    }

    #[test]
    fn player_never_gets_variant_mood() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            strength: Strength::Wild,
            ..Default::default()
        };

        let result = apply_variation(&world, &variation, seed(1));
        assert!(
            !result.moods.contains_key(&world.player),
            "玩家不该被当成 NPC 抖动"
        );
    }

    // ── 配置校验 ──────────────────────────────────────────

    #[test]
    fn validate_catches_dangling_entity() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            slot_pools: vec![SlotPool {
                entity: "nowhere".to_string(),
                slot: "x".to_string(),
                values: vec![("a".to_string(), 1)],
            }],
            ..Default::default()
        };
        assert!(!variation.validate(&world).is_empty());
    }

    #[test]
    fn validate_catches_missing_slot() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "no-such-slot".to_string(),
                values: vec![("a".to_string(), 1)],
            }],
            ..Default::default()
        };
        assert!(!variation.validate(&world).is_empty());
    }

    #[test]
    fn validate_catches_all_zero_weights() {
        let world = crate::fixture::mill();
        let variation = VariationDef {
            slot_pools: vec![SlotPool {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                values: vec![("堵着".to_string(), 0)],
            }],
            ..Default::default()
        };
        assert!(!variation.validate(&world).is_empty());
    }

    #[test]
    fn validate_catches_duplicate_pool() {
        let world = crate::fixture::mill();
        let pool = SlotPool {
            entity: "gate".to_string(),
            slot: "channel".to_string(),
            values: vec![("堵着".to_string(), 1)],
        };
        let variation = VariationDef {
            slot_pools: vec![pool.clone(), pool],
            ..Default::default()
        };
        assert!(!variation.validate(&world).is_empty());
    }

    #[test]
    fn default_definition_is_valid() {
        let world = crate::fixture::mill();
        assert!(VariationDef::default().validate(&world).is_empty());
    }
}
