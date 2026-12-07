//! 地点系统
//!
//! `spec/16-地点系统.md` 的 Rust 实现。
//!
//! 核心：地点不只是"名字 + 描述"，它有区域归属、危险度、容量、感官素材。
//! 感官素材（声音/气味/温度）是解决"文字干"最便宜的办法。

/// 区域
#[derive(Clone, Debug)]
pub struct Region {
    pub region_key: String,
    pub name: String,
    /// 危险度 0-100
    pub danger: i32,
    pub wealth: i32,
    /// 给旁白的感官素材
    pub ambient_audio: Option<String>,
    pub ambient_smell: Option<String>,
}

impl Region {
    pub fn new(region_key: &str, name: &str) -> Self {
        Self {
            region_key: region_key.to_string(),
            name: name.to_string(),
            danger: 30,
            wealth: 50,
            ambient_audio: None,
            ambient_smell: None,
        }
    }
}

/// 地点尺寸
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Cramped,
    Medium,
    Spacious,
    Open,
}

impl Size {
    /// 中文名，与作者配置对齐
    pub fn parse_label(value: &str) -> Self {
        match value {
            "狭小" => Size::Cramped,
            "宽敞" => Size::Spacious,
            "开阔" => Size::Open,
            _ => Size::Medium,
        }
    }

    /// 视觉短语
    pub fn visual(self) -> &'static str {
        match self {
            Size::Cramped => "cramped interior, tight space",
            Size::Medium => "medium room",
            Size::Spacious => "spacious interior",
            Size::Open => "open outdoor space, wide vista",
        }
    }
}

/// 光照
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lit {
    Natural,
    Dim,
    Dark,
    Steady,
}

impl Lit {
    pub fn parse_label(value: &str) -> Self {
        match value {
            "昏暗" => Lit::Dim,
            "漆黑" => Lit::Dark,
            "常明" => Lit::Steady,
            _ => Lit::Natural,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Lit::Natural => "自然光",
            Lit::Dim => "昏暗",
            Lit::Dark => "漆黑",
            Lit::Steady => "常明",
        }
    }
}

/// 地点扩展
#[derive(Clone, Debug)]
pub struct LocationDetail {
    pub location_key: String,
    pub region_key: Option<String>,
    pub indoor: bool,
    pub lit: Lit,
    pub size: Size,
    pub ambient_audio: Option<String>,
    pub ambient_smell: Option<String>,
    pub ambient_temp: Option<String>,
    /// 最多容纳几人
    pub capacity: i32,
    /// 最多容纳几件物品
    pub item_capacity: i32,
    /// 地点级额外危险，叠加区域
    pub danger: i32,
    /// 安全区不触发危险事件
    pub safe_zone: bool,
}

impl LocationDetail {
    pub fn new(location_key: &str) -> Self {
        Self {
            location_key: location_key.to_string(),
            region_key: None,
            indoor: false,
            lit: Lit::Natural,
            size: Size::Medium,
            ambient_audio: None,
            ambient_smell: None,
            ambient_temp: None,
            capacity: 10,
            item_capacity: 20,
            danger: 0,
            safe_zone: false,
        }
    }
}

/// 进入条件
#[derive(Clone, Debug)]
pub struct LocationAccess {
    pub location_key: String,
    pub condition: crate::worlddef::Condition,
    /// 不满足时给玩家看的话，必须是具体的
    pub deny_message: String,
    pub ordinal: i32,
}

/// 容量状态
#[derive(Clone, Copy, Debug)]
pub struct CapacityStatus {
    pub actors_full: bool,
    pub items_full: bool,
    pub actor_count: i32,
    pub item_count: i32,
    pub actor_capacity: i32,
    pub item_capacity: i32,
}

/// 感官素材
#[derive(Clone, Debug)]
pub struct Ambient {
    pub audio: Option<String>,
    pub smell: Option<String>,
    pub temperature: Option<String>,
    pub light: String,
    pub size: &'static str,
    pub indoor: bool,
}

/// 危险度分级
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DangerLevel {
    Safe,
    Low,
    Moderate,
    High,
    Deadly,
}

/// 危险度分级
pub fn danger_level(danger: i32) -> DangerLevel {
    if danger <= 0 {
        DangerLevel::Safe
    } else if danger <= 20 {
        DangerLevel::Low
    } else if danger <= 40 {
        DangerLevel::Moderate
    } else if danger <= 60 {
        DangerLevel::High
    } else {
        DangerLevel::Deadly
    }
}

/// 危险度的可读名
pub fn describe_danger(danger: i32) -> &'static str {
    match danger_level(danger) {
        DangerLevel::Safe => "绝对安全",
        DangerLevel::Low => "基本安全",
        DangerLevel::Moderate => "需留意",
        DangerLevel::High => "危险",
        DangerLevel::Deadly => "致命",
    }
}

/// 计算有效危险度：区域 + 地点，安全区归零，上限 100
pub fn effective_danger(region: Option<&Region>, detail: &LocationDetail) -> i32 {
    if detail.safe_zone {
        return 0;
    }
    let base = region.map(|item| item.danger).unwrap_or(0);
    (base + detail.danger).clamp(0, 100)
}

/// 危险度对事件权重的调整系数
///
/// 高山（60）比村子（10）危险约 1.8 倍。
pub fn danger_weight_factor(danger: i32) -> f64 {
    (50 + danger) as f64 / 100.0
}

/// 检查能否进入
///
/// 返回 `Err` 附带给玩家看的原因。
pub fn can_enter<F>(access_list: &[LocationAccess], holds: F) -> Result<(), String>
where
    F: Fn(&crate::worlddef::Condition) -> bool,
{
    let mut sorted: Vec<&LocationAccess> = access_list.iter().collect();
    sorted.sort_by_key(|access| access.ordinal);

    for access in sorted {
        if !holds(&access.condition) {
            return Err(access.deny_message.clone());
        }
    }

    Ok(())
}

/// 容量检查
pub fn check_capacity(
    detail: &LocationDetail,
    actor_count: i32,
    item_count: i32,
) -> CapacityStatus {
    CapacityStatus {
        actors_full: actor_count >= detail.capacity,
        items_full: item_count >= detail.item_capacity,
        actor_count,
        item_count,
        actor_capacity: detail.capacity,
        item_capacity: detail.item_capacity,
    }
}

/// 拼装感官素材：地点优先，回退到区域
pub fn build_ambient(
    region: Option<&Region>,
    detail: &LocationDetail,
    current_light: Option<&str>,
) -> Ambient {
    Ambient {
        audio: detail
            .ambient_audio
            .clone()
            .or_else(|| region.and_then(|item| item.ambient_audio.clone())),
        smell: detail
            .ambient_smell
            .clone()
            .or_else(|| region.and_then(|item| item.ambient_smell.clone())),
        temperature: detail.ambient_temp.clone(),
        light: current_light
            .map(|text| text.to_string())
            .unwrap_or_else(|| detail.lit.as_str().to_string()),
        size: detail.size.visual(),
        indoor: detail.indoor,
    }
}

/// 校验地点配置
pub fn validate_location(detail: &LocationDetail, region: Option<&Region>) -> Vec<String> {
    let mut problems = Vec::new();

    if detail.capacity <= 0 {
        problems.push("地点容量必须为正数".to_string());
    }
    if detail.item_capacity <= 0 {
        problems.push("物品容量必须为正数".to_string());
    }
    if !(0..=100).contains(&detail.danger) {
        problems.push(format!("地点危险度 {} 超出 0..100", detail.danger));
    }
    if let Some(region) = region {
        if !(0..=100).contains(&region.danger) {
            problems.push(format!("区域危险度 {} 超出 0..100", region.danger));
        }
        if !(0..=100).contains(&region.wealth) {
            problems.push(format!("区域富裕度 {} 超出 0..100", region.wealth));
        }
    }

    // 感官素材应该写具体名词，不写抽象形容词
    const ABSTRACT: [&str; 5] = ["安静", "自然", "舒适", "普通", "正常"];
    for (field, value) in [
        ("ambient_audio", &detail.ambient_audio),
        ("ambient_smell", &detail.ambient_smell),
    ] {
        if let Some(text) = value {
            if ABSTRACT.iter().any(|word| text.contains(word)) {
                problems.push(format!("{}「{}」偏抽象，建议写具体的名词", field, text));
            }
        }
    }

    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_detail() {
        let detail = LocationDetail::new("millroom");
        assert_eq!(detail.capacity, 10);
        assert_eq!(detail.item_capacity, 20);
        assert!(!detail.safe_zone);
        assert_eq!(detail.lit, Lit::Natural);
    }

    #[test]
    fn danger_stacks() {
        let region = Region {
            danger: 30,
            ..Region::new("valley", "河谷")
        };
        let detail = LocationDetail::new("l");
        assert_eq!(effective_danger(Some(&region), &detail), 30);

        let mut dangerous = LocationDetail::new("l");
        dangerous.danger = 20;
        assert_eq!(effective_danger(Some(&region), &dangerous), 50);
    }

    #[test]
    fn safe_zone_zeroes_danger() {
        let region = Region {
            danger: 100,
            ..Region::new("valley", "河谷")
        };
        let mut detail = LocationDetail::new("l");
        detail.danger = 50;
        detail.safe_zone = true;
        assert_eq!(effective_danger(Some(&region), &detail), 0);
    }

    #[test]
    fn danger_capped_at_100() {
        let region = Region {
            danger: 100,
            ..Region::new("valley", "河谷")
        };
        let mut detail = LocationDetail::new("l");
        detail.danger = 50;
        assert_eq!(effective_danger(Some(&region), &detail), 100);
    }

    #[test]
    fn danger_levels() {
        assert_eq!(danger_level(0), DangerLevel::Safe);
        assert_eq!(danger_level(1), DangerLevel::Low);
        assert_eq!(danger_level(20), DangerLevel::Low);
        assert_eq!(danger_level(21), DangerLevel::Moderate);
        assert_eq!(danger_level(41), DangerLevel::High);
        assert_eq!(danger_level(61), DangerLevel::Deadly);
    }

    #[test]
    fn danger_readable() {
        assert_eq!(describe_danger(0), "绝对安全");
        assert_eq!(describe_danger(80), "致命");
    }

    #[test]
    fn weight_factor_grows() {
        assert!((danger_weight_factor(0) - 0.5).abs() < 1e-9);
        assert!((danger_weight_factor(50) - 1.0).abs() < 1e-9);
        assert!((danger_weight_factor(100) - 1.5).abs() < 1e-9);
        assert!(danger_weight_factor(60) > danger_weight_factor(10) * 1.5);
    }

    #[test]
    fn can_enter_without_conditions() {
        assert!(can_enter(&[], |_| false).is_ok());
    }

    #[test]
    fn can_enter_blocks_with_message() {
        let access = vec![LocationAccess {
            location_key: "sluice".to_string(),
            condition: crate::worlddef::Condition::Resource {
                resource: "oil".to_string(),
                at_least: 1,
            },
            deny_message: "闸口的水太急，得先找根灯油。".to_string(),
            ordinal: 0,
        }];

        let denied = can_enter(&access, |_| false);
        assert!(denied.is_err());
        assert_eq!(denied.unwrap_err(), "闸口的水太急，得先找根灯油。");

        assert!(can_enter(&access, |_| true).is_ok());
    }

    #[test]
    fn capacity_checks() {
        let mut detail = LocationDetail::new("millroom");
        detail.capacity = 4;
        detail.item_capacity = 10;

        assert!(!check_capacity(&detail, 3, 0).actors_full);
        assert!(check_capacity(&detail, 4, 0).actors_full);
        assert!(check_capacity(&detail, 5, 0).actors_full);
        assert!(check_capacity(&detail, 0, 10).items_full);
    }

    #[test]
    fn ambient_falls_back_to_region() {
        let region = Region {
            ambient_audio: Some("水声、鸟叫".to_string()),
            ambient_smell: Some("湿泥、青草".to_string()),
            ..Region::new("valley", "河谷")
        };

        let mut detail = LocationDetail::new("millroom");
        detail.indoor = true;
        detail.ambient_audio = Some("水轮吱呀".to_string());
        detail.ambient_temp = Some("凉".to_string());

        let ambient = build_ambient(Some(&region), &detail, None);
        assert_eq!(ambient.audio.as_deref(), Some("水轮吱呀"), "地点优先");
        assert_eq!(ambient.smell.as_deref(), Some("湿泥、青草"), "回退到区域");
        assert_eq!(ambient.temperature.as_deref(), Some("凉"));
        assert!(ambient.indoor);
    }

    #[test]
    fn ambient_light_can_be_overridden() {
        let detail = LocationDetail::new("l");
        let ambient = build_ambient(None, &detail, Some("漆黑"));
        assert_eq!(ambient.light, "漆黑");
    }

    #[test]
    fn validate_catches_bad_values() {
        let mut detail = LocationDetail::new("l");
        assert!(validate_location(&detail, None).is_empty());

        detail.capacity = 0;
        assert!(!validate_location(&detail, None).is_empty());

        let mut bad = LocationDetail::new("l");
        bad.danger = 150;
        assert!(!validate_location(&bad, None).is_empty());
    }

    #[test]
    fn validate_flags_abstract_sensory() {
        let mut detail = LocationDetail::new("l");
        detail.ambient_audio = Some("安静".to_string());
        let problems = validate_location(&detail, None);
        assert!(problems.iter().any(|problem| problem.contains("抽象")));
    }

    #[test]
    fn size_parsing() {
        assert_eq!(Size::parse_label("狭小"), Size::Cramped);
        assert_eq!(Size::parse_label("宽敞"), Size::Spacious);
        assert_eq!(Size::parse_label("未知"), Size::Medium);
    }

    #[test]
    fn lit_roundtrip() {
        assert_eq!(Lit::parse_label("昏暗").as_str(), "昏暗");
        assert_eq!(Lit::parse_label("常明"), Lit::Steady);
    }
}
