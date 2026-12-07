//! 生图
//!
//! `spec/10`（视觉投影设计）与 `spec/19`（服务接入）的 Rust 实现。
//!
//! 三条硬约束：
//!   1. 生图不改任何世界状态
//!   2. 媒体失败不影响文字回合
//!   3. 负面词 ≤ 150 项（堆太多会稀释权重）
//!
//! **不做真实网络调用**：请求体构造到"可发出"为止，
//! HTTP 客户端由上层决定（Tauri 侧用 reqwest 或前端 fetch）。

use std::collections::HashSet;

use crate::npc::Mood;

/// 视觉提示词
#[derive(Clone, Debug, Default)]
pub struct VisualPrompt {
    pub subject: String,
    pub appearance: String,
    pub clothing: String,
    pub expression: String,
    pub pose: String,
    pub setting: String,
    pub lighting: String,
    pub style: String,
    pub composition: String,
    /// 固定种子，按变体算，不按回合算
    pub seed: Option<i64>,
}

/// 镜头类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotKind {
    Portrait,
    Dialogue,
    Scene,
    Emotion,
}

impl ShotKind {
    /// 构图规则：先定"谁在画面、多大、什么角度"
    pub fn composition(self) -> &'static str {
        match self {
            ShotKind::Portrait => {
                "medium close-up, eye level, subject centered, shallow depth of field"
            }
            ShotKind::Dialogue => {
                "two-shot, slightly wider than portrait, subjects facing each other"
            }
            ShotKind::Scene => "wide shot, establishing, no dominant figure",
            ShotKind::Emotion => "close-up on face, subject fills frame",
        }
    }
}

/// 情绪 → 表情短语
///
/// 按主导情绪判定，而不是把五维都塞进提示词——
/// 模型会因此画出"又生气又高兴"的怪脸。
pub fn expression_from_mood(mood: &Mood) -> &'static str {
    let scores = [
        ("anger", mood.anger),
        ("fear", mood.fear),
        (
            "warmth",
            if mood.warmth >= 65.0 {
                mood.warmth - 50.0
            } else {
                0.0
            },
        ),
        (
            "trust",
            if mood.trust >= 65.0 {
                mood.trust - 50.0
            } else {
                0.0
            },
        ),
        (
            "affinity",
            if mood.affinity >= 65.0 {
                mood.affinity - 50.0
            } else {
                0.0
            },
        ),
    ];

    let (dimension, value) = scores.iter().fold(("anger", 0.0_f64), |best, current| {
        if current.1 > best.1 {
            *current
        } else {
            best
        }
    });

    if value < 15.0 {
        return EXPRESSION_NEUTRAL;
    }

    match dimension {
        "anger" => {
            if mood.anger >= 40.0 {
                EXPRESSION_ANGRY
            } else {
                EXPRESSION_IRRITATED
            }
        }
        "fear" => {
            if mood.fear >= 40.0 {
                EXPRESSION_AFRAID
            } else {
                EXPRESSION_UNEASY
            }
        }
        "warmth" => EXPRESSION_WARM,
        "trust" => EXPRESSION_TRUSTING,
        "affinity" => EXPRESSION_FOND,
        _ => EXPRESSION_NEUTRAL,
    }
}

pub const EXPRESSION_NEUTRAL: &str = "calm neutral expression";
pub const EXPRESSION_IRRITATED: &str = "slightly irritated, tight mouth";
pub const EXPRESSION_ANGRY: &str = "angry, furrowed brow, glaring";
pub const EXPRESSION_UNEASY: &str = "uneasy, guarded look";
pub const EXPRESSION_AFRAID: &str = "fearful, wide eyes, tense";
pub const EXPRESSION_WARM: &str = "warm gentle smile";
pub const EXPRESSION_TRUSTING: &str = "relaxed trusting expression";
pub const EXPRESSION_FOND: &str = "fond look, soft eyes";

/// 情绪 → 姿态微调
pub fn pose_from_mood(mood: &Mood) -> &'static str {
    if mood.anger >= 50.0 {
        "standing rigid, fists slightly clenched"
    } else if mood.fear >= 50.0 {
        "shoulders raised, leaning away"
    } else if mood.warmth >= 65.0 {
        "relaxed posture, open to the viewer"
    } else {
        "standing naturally"
    }
}

/// 槽位值 → 视觉短语
///
/// 优先用作者配置的映射，回退到内置表，再回退到原值。
pub fn visual_of_slot(
    slot_value: &str,
    author_visual: Option<&std::collections::HashMap<String, String>>,
) -> String {
    if let Some(map) = author_visual {
        if let Some(phrase) = map.get(slot_value) {
            return phrase.clone();
        }
    }

    let builtin: &[(&str, &str)] = &[
        ("自然光", "natural daylight"),
        ("昏暗", "dim, low light"),
        ("漆黑", "pitch dark, barely visible"),
        ("常明", "steady lamp light"),
        ("整洁", "tidy, everything in place"),
        ("寻常", "lived-in, ordinary"),
        ("凌乱", "messy, scattered objects"),
        ("一片狼藉", "trashed, debris scattered"),
        ("完好", "intact, well-kept"),
        ("有损", "slightly worn, minor damage"),
        ("损毁", "badly broken, ruinous"),
        ("堵着", "blocked, obstructed"),
        ("通了", "clear, unobstructed"),
        ("放下", "lowered"),
        ("拉起", "raised"),
        ("停着", "motionless"),
        ("转着", "in motion, spinning"),
    ];

    for (key, phrase) in builtin {
        if *key == slot_value {
            return (*phrase).to_string();
        }
    }

    slot_value.to_string()
}

/// 某个槽位是否值得画进提示词
pub fn is_visually_relevant(slot_key: &str) -> bool {
    const RELEVANT: [&str; 10] = [
        "light", "tidiness", "damage", "smell", "status", "position", "channel", "lit", "weather",
        "season",
    ];
    RELEVANT.contains(&slot_key)
}

/// 地点快照
pub struct LocationSnapshot {
    pub name: String,
    pub description: String,
    pub indoor: bool,
    pub size: &'static str,
    pub ambient_audio: Option<String>,
    pub ambient_smell: Option<String>,
    pub ambient_temp: Option<String>,
    pub time_of_day: Option<String>,
    pub active_slots: Vec<(String, String)>,
}

/// 场景投影结果
#[derive(Clone, Debug)]
pub struct SceneProjection {
    pub setting: String,
    pub lighting: String,
    pub atmosphere: String,
}

/// 把地点状态投影成场景描述
///
/// 关键：声音和气味不直接进图像提示词（模型画不出声音），
/// 但会转成"可见的痕迹"——这是从感官素材到视觉的桥。
pub fn project_location(location: &LocationSnapshot) -> SceneProjection {
    let mut blocks = vec![location.name.clone(), location.description.clone()];
    blocks.push(location.size.to_string());
    if location.indoor {
        blocks.push("interior".to_string());
    }

    for (slot_key, value) in &location.active_slots {
        if !is_visually_relevant(slot_key) {
            continue;
        }
        blocks.push(visual_of_slot(value, None));
    }

    blocks.extend(sensory_to_visible_traces(location));

    let lighting = location
        .time_of_day
        .as_deref()
        .and_then(|time| match time {
            "黎明" => Some("soft dawn light, long shadows"),
            "白天" => Some("bright daylight"),
            "黄昏" => Some("golden hour, warm low sun"),
            "夜晚" => Some("night, dim moonlight"),
            _ => None,
        })
        .unwrap_or("natural light")
        .to_string();

    let atmosphere = match location.ambient_temp.as_deref() {
        Some(temp) if temp.contains('冷') || temp.contains('凉') => "cold, quiet atmosphere",
        Some(temp) if temp.contains('热') || temp.contains('暖') => "warm, enclosed atmosphere",
        _ => "quiet, still atmosphere",
    }
    .to_string();

    SceneProjection {
        setting: blocks
            .into_iter()
            .filter(|block| !block.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        lighting,
        atmosphere,
    }
}

/// 声音与气味转成"看得见的痕迹"
///
/// 这是本模块最有价值的一步：
///   "水轮吱呀" → 画不出来，但"水轮在转"可以
///   "血腥味"   → 画不出气味，但"地上有深色痕迹"可以
pub fn sensory_to_visible_traces(location: &LocationSnapshot) -> Vec<String> {
    let mut traces = Vec::new();

    if let Some(smell) = &location.ambient_smell {
        if smell.contains("血腥") {
            traces.push("dark stains on the floor".to_string());
        }
        if smell.contains('霉') {
            traces.push("mildew on the walls".to_string());
        }
        if smell.contains('焦') {
            traces.push("soot and scorch marks".to_string());
        }
        if smell.contains("面粉") || smell.contains('粉') {
            traces.push("flour dust in the air".to_string());
        }
    }

    if let Some(audio) = &location.ambient_audio {
        if audio.contains("水轮") || audio.contains("水声") {
            traces.push("water wheel visible outside".to_string());
        }
        if audio.contains("犬吠") || audio.contains("鸟") {
            traces.push("open to the outside".to_string());
        }
    }

    traces
}

/// 推导镜头类型
pub fn derive_shot_kind(purpose: Purpose, other_actor_count: usize) -> ShotKind {
    match purpose {
        Purpose::Scene => ShotKind::Scene,
        Purpose::Emotion => ShotKind::Emotion,
        Purpose::Portrait => {
            if other_actor_count > 0 {
                ShotKind::Dialogue
            } else {
                ShotKind::Portrait
            }
        }
    }
}

/// 用途
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Portrait,
    Scene,
    Emotion,
}

/// 角色快照
pub struct ActorSnapshot {
    pub name: String,
    pub appearance_prompt: String,
    pub clothing_prompt: Option<String>,
    pub style: String,
    pub seed_base: Option<i64>,
    pub mood: Mood,
    pub location_name: String,
}

/// 把角色状态投影成完整提示词
///
/// 种子按 `seed_base * 31 + variant`，variant 由用途决定。
/// 同一角色同一用途，种子恒定 —— 脸稳定，变的只是表情。
pub fn project_actor(actor: &ActorSnapshot, shot: ShotKind, variant: i64) -> VisualPrompt {
    VisualPrompt {
        subject: format!("{}, {}", actor.name, actor.appearance_prompt),
        appearance: actor.appearance_prompt.clone(),
        clothing: actor.clothing_prompt.clone().unwrap_or_default(),
        expression: expression_from_mood(&actor.mood).to_string(),
        pose: pose_from_mood(&actor.mood).to_string(),
        setting: actor.location_name.clone(),
        lighting: if shot == ShotKind::Emotion {
            "soft diffused light on face".to_string()
        } else {
            "natural light".to_string()
        },
        style: actor.style.clone(),
        composition: shot.composition().to_string(),
        seed: actor
            .seed_base
            .map(|base| (base * 31 + variant) % 2147483647),
    }
}

/// 拼装正面提示词
///
/// 顺序很重要：多数模型对前置 token 权重更高。
pub fn build_positive_prompt(prompt: &VisualPrompt) -> String {
    [
        &prompt.subject,
        &prompt.appearance,
        &prompt.clothing,
        &prompt.expression,
        &prompt.pose,
        &prompt.setting,
        &prompt.lighting,
        &prompt.style,
        &prompt.composition,
    ]
    .iter()
    .map(|block| block.trim())
    .filter(|block| !block.is_empty())
    .collect::<Vec<_>>()
    .join(", ")
}

// ── 负面提示词四层 ──────────────────────────────────────────

/// 技术层：永远启用
pub const TECHNICAL_NEGATIVE: &str = "lowres, bad quality, worst quality, jpeg artifacts, blurry, out of focus, text, watermark, signature, username, logo, cropped, framed, border";

/// 人体层：有人物时启用
pub const ANATOMY_NEGATIVE: &str = "bad anatomy, bad hands, extra fingers, fewer fingers, mutated hands, malformed limbs, extra limbs, missing limbs, disconnected limbs, floating limbs, long neck, bad proportions, deformed face, asymmetrical eyes, cross-eyed, extra ears, blurry face, cloned face, duplicate";

/// 负面词上限。超过就稀释权重，实际质量反而下降。
pub const MAX_NEGATIVE_TERMS: usize = 150;

/// 负面词组合结果
#[derive(Clone, Debug)]
pub struct NegativeResult {
    pub text: String,
    pub term_count: usize,
    pub truncated: bool,
}

/// 组合负面提示词
pub fn build_negative(
    content_presets: &[String],
    has_figure: bool,
    style_key: Option<&str>,
) -> NegativeResult {
    let mut parts: Vec<String> = vec![TECHNICAL_NEGATIVE.to_string()];

    if has_figure {
        parts.push(ANATOMY_NEGATIVE.to_string());
    }

    if let Some(key) = style_key {
        match key {
            "realistic" => {
                parts.push("3d render, cartoon, anime, illustration, painting, sketch".to_string())
            }
            "anime" => parts.push("realistic, photo, photorealistic, 3d render".to_string()),
            "ink" => parts.push("photo, photorealistic, 3d render, saturated, vivid".to_string()),
            _ => {}
        }
    }

    parts.extend(content_presets.iter().cloned());

    let mut seen = HashSet::new();
    let mut terms = Vec::new();

    for part in &parts {
        for raw in part.split(',') {
            let term = raw.trim();
            if term.is_empty() {
                continue;
            }
            let key = term.to_lowercase();
            if seen.insert(key) {
                terms.push(term.to_string());
            }
        }
    }

    let truncated = terms.len() > MAX_NEGATIVE_TERMS;
    if truncated {
        terms.truncate(MAX_NEGATIVE_TERMS);
    }

    NegativeResult {
        text: terms.join(", "),
        term_count: terms.len(),
        truncated,
    }
}

/// 图片服务
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    OpenAi,
    NovelAi,
    ComfyUi,
}

impl ServiceKind {
    /// 是否支持负面提示词
    ///
    /// 知道这点很重要：OpenAI 不支持，硬塞进去会被忽略。
    pub fn supports_negative(self) -> bool {
        match self {
            ServiceKind::OpenAi => false,
            ServiceKind::NovelAi | ServiceKind::ComfyUi => true,
        }
    }
}

/// 服务配置
#[derive(Clone, Debug)]
pub struct ServiceConfig {
    pub service: ServiceKind,
    pub endpoint: String,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub width: i32,
    pub height: i32,
    pub steps: Option<i32>,
    pub cfg: Option<f64>,
    pub sampler: Option<String>,
}

/// 校验服务配置
pub fn validate_service_config(config: &ServiceConfig) -> Vec<String> {
    let mut problems = Vec::new();

    if config.endpoint.trim().is_empty() {
        problems.push("endpoint 不能为空".to_string());
    }
    if config.width <= 0 || config.height <= 0 {
        problems.push("尺寸必须为正".to_string());
    }
    if config.width % 8 != 0 || config.height % 8 != 0 {
        problems.push("尺寸必须是 8 的倍数".to_string());
    }
    if config.service != ServiceKind::ComfyUi && config.api_key.is_none() {
        problems.push(format!("{:?} 需要 API key", config.service));
    }

    problems
}

/// 校验视觉提示词
pub fn validate_visual_prompt(prompt: &VisualPrompt) -> Vec<String> {
    let mut problems = Vec::new();

    if prompt.subject.trim().is_empty() {
        problems.push("画面主体不能为空".to_string());
    }
    if prompt.appearance.trim().is_empty() && prompt.setting.trim().is_empty() {
        problems.push("外观与场景至少填一个".to_string());
    }
    if prompt.composition.trim().is_empty() {
        problems.push("缺少构图，模型会自由发挥".to_string());
    }
    if prompt.expression.trim().is_empty() {
        problems.push("缺少表情，会画成面瘫".to_string());
    }

    let positive = build_positive_prompt(prompt);
    if positive.chars().count() > 2000 {
        problems.push(format!(
            "正面提示词 {} 字，过长会稀释权重",
            positive.chars().count()
        ));
    }

    problems
}

/// 按变体算种子
///
/// 关键：**不按回合算**。否则同一角色每张图长得都不一样。
pub fn seed_for_variant(seed_base: i64, variant: i64) -> i64 {
    (seed_base * 31 + variant) % 2147483647
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mood(anger: f64, fear: f64, warmth: f64, trust: f64) -> Mood {
        Mood {
            anger,
            fear,
            warmth,
            trust,
            ..Mood::default()
        }
    }

    #[test]
    fn neutral_expression() {
        let neutral = mood(0.0, 0.0, 50.0, 50.0);
        assert_eq!(expression_from_mood(&neutral), EXPRESSION_NEUTRAL);
    }

    #[test]
    fn angry_expression() {
        let angry = mood(60.0, 0.0, 50.0, 50.0);
        assert_eq!(expression_from_mood(&angry), EXPRESSION_ANGRY);
    }

    #[test]
    fn irritated_expression() {
        let mild = mood(20.0, 0.0, 50.0, 50.0);
        assert_eq!(expression_from_mood(&mild), EXPRESSION_IRRITATED);
    }

    #[test]
    fn afraid_beats_anger() {
        let both = mood(50.0, 80.0, 50.0, 50.0);
        assert_eq!(expression_from_mood(&both), EXPRESSION_AFRAID);
    }

    #[test]
    fn warn_expression() {
        let warm = mood(0.0, 0.0, 80.0, 50.0);
        assert_eq!(expression_from_mood(&warm), EXPRESSION_WARM);
    }

    #[test]
    fn pose_changes() {
        assert!(pose_from_mood(&mood(60.0, 0.0, 50.0, 50.0)).contains("rigid"));
        assert!(pose_from_mood(&mood(0.0, 60.0, 50.0, 50.0)).contains("shoulders"));
        assert!(pose_from_mood(&mood(0.0, 0.0, 50.0, 50.0)).contains("naturally"));
    }

    #[test]
    fn slot_visual_builtin() {
        assert_eq!(visual_of_slot("昏暗", None), "dim, low light");
        assert!(visual_of_slot("凌乱", None).contains("messy"));
        assert_eq!(visual_of_slot("未知值", None), "未知值");
    }

    #[test]
    fn slot_visual_author_priority() {
        let mut map = std::collections::HashMap::new();
        map.insert("凌乱".to_string(), "author-custom".to_string());
        assert_eq!(visual_of_slot("凌乱", Some(&map)), "author-custom");
    }

    #[test]
    fn slot_relevance() {
        assert!(is_visually_relevant("light"));
        assert!(is_visually_relevant("tidiness"));
        assert!(!is_visually_relevant("secretNote"));
    }

    #[test]
    fn scene_projection() {
        let location = LocationSnapshot {
            name: "磨房".to_string(),
            description: "石磨占了大半间屋子。".to_string(),
            indoor: true,
            size: "spacious interior",
            ambient_audio: Some("水轮吱呀".to_string()),
            ambient_smell: Some("面粉、陈木".to_string()),
            ambient_temp: Some("凉".to_string()),
            time_of_day: Some("黄昏".to_string()),
            active_slots: vec![
                ("tidiness".to_string(), "凌乱".to_string()),
                ("secretNote".to_string(), "有暗道".to_string()),
            ],
        };

        let projection = project_location(&location);
        assert!(projection.setting.contains("磨房"));
        assert!(projection.setting.contains("interior"));
        assert!(projection.setting.contains("messy"));
        assert!(!projection.setting.contains("暗道"), "无关槽位不该进");
        assert!(projection.lighting.contains("golden hour"));
    }

    #[test]
    fn sensory_becomes_visible() {
        let location = LocationSnapshot {
            name: "磨房".to_string(),
            description: String::new(),
            indoor: true,
            size: "medium",
            ambient_audio: Some("水轮吱呀".to_string()),
            ambient_smell: Some("面粉".to_string()),
            ambient_temp: None,
            time_of_day: None,
            active_slots: vec![],
        };

        let projection = project_location(&location);
        assert!(projection.setting.contains("flour dust"));
        assert!(projection.setting.contains("water wheel"));
    }

    #[test]
    fn blood_smell_becomes_stain() {
        let location = LocationSnapshot {
            name: "巷子".to_string(),
            description: String::new(),
            indoor: false,
            size: "narrow",
            ambient_audio: None,
            ambient_smell: Some("血腥".to_string()),
            ambient_temp: None,
            time_of_day: None,
            active_slots: vec![],
        };
        let projection = project_location(&location);
        assert!(projection.setting.contains("dark stains"));
    }

    #[test]
    fn no_sensory_no_invention() {
        let location = LocationSnapshot {
            name: "空屋".to_string(),
            description: String::new(),
            indoor: true,
            size: "medium",
            ambient_audio: None,
            ambient_smell: None,
            ambient_temp: None,
            time_of_day: None,
            active_slots: vec![],
        };
        let projection = project_location(&location);
        assert!(!projection.setting.contains("stains"));
        assert!(!projection.setting.contains("dust"));
    }

    #[test]
    fn shot_derivation() {
        assert_eq!(derive_shot_kind(Purpose::Scene, 0), ShotKind::Scene);
        assert_eq!(derive_shot_kind(Purpose::Emotion, 3), ShotKind::Emotion);
        assert_eq!(derive_shot_kind(Purpose::Portrait, 0), ShotKind::Portrait);
        assert_eq!(derive_shot_kind(Purpose::Portrait, 1), ShotKind::Dialogue);
    }

    #[test]
    fn actor_projection() {
        let actor = ActorSnapshot {
            name: "周伯".to_string(),
            appearance_prompt: "elderly Chinese miller, white hair".to_string(),
            clothing_prompt: Some("faded blue linen shirt".to_string()),
            style: "realistic".to_string(),
            seed_base: Some(847291),
            mood: mood(0.0, 0.0, 70.0, 70.0),
            location_name: "磨房".to_string(),
        };

        let prompt = project_actor(&actor, ShotKind::Portrait, 0);
        assert!(prompt.subject.contains("周伯"));
        assert!(prompt.appearance.contains("white hair"));
        assert!(!prompt.expression.is_empty());
        assert!(prompt.composition.contains("medium close-up"));
        assert!(prompt.seed.is_some());
    }

    #[test]
    fn seed_stable_per_variant() {
        let actor = ActorSnapshot {
            name: "周伯".to_string(),
            appearance_prompt: "elderly".to_string(),
            clothing_prompt: None,
            style: "realistic".to_string(),
            seed_base: Some(1000),
            mood: Mood::default(),
            location_name: "磨房".to_string(),
        };

        let first = project_actor(&actor, ShotKind::Portrait, 0);
        let second = project_actor(&actor, ShotKind::Portrait, 0);
        assert_eq!(first.seed, second.seed, "同变体同种子");

        let variant = project_actor(&actor, ShotKind::Portrait, 1);
        assert_ne!(first.seed, variant.seed, "不同变体不同种子");
    }

    #[test]
    fn negative_layers() {
        let with_figure = build_negative(&[], true, None);
        assert!(with_figure.text.contains("lowres"));
        assert!(with_figure.text.contains("extra fingers"));

        let without = build_negative(&[], false, None);
        assert!(!without.text.contains("extra fingers"));
        assert!(without.term_count < with_figure.term_count);
    }

    #[test]
    fn negative_style_layer() {
        let styled = build_negative(&[], true, Some("realistic"));
        assert!(styled.text.contains("3d render"));
    }

    #[test]
    fn negative_content_layer() {
        let content = vec!["modern clothing, zipper".to_string()];
        let result = build_negative(&content, true, None);
        assert!(result.text.contains("modern clothing"));
    }

    #[test]
    fn negative_dedupes() {
        let content = vec!["lowres, blurry".to_string()];
        let result = build_negative(&content, false, None);
        let count = result.text.matches("lowres").count();
        assert_eq!(count, 1, "去重后只出现一次");
    }

    #[test]
    fn negative_truncates() {
        let content: Vec<String> = (0..40)
            .map(|index| format!("t{}a, t{}b, t{}c, t{}d", index, index, index, index))
            .collect();
        let result = build_negative(&content, true, None);
        assert!(result.term_count <= MAX_NEGATIVE_TERMS);
        assert!(result.truncated);
    }

    #[test]
    fn service_capabilities() {
        assert!(!ServiceKind::OpenAi.supports_negative());
        assert!(ServiceKind::NovelAi.supports_negative());
        assert!(ServiceKind::ComfyUi.supports_negative());
    }

    #[test]
    fn config_validation() {
        let config = ServiceConfig {
            service: ServiceKind::OpenAi,
            endpoint: "https://api.openai.com/v1".to_string(),
            api_key: Some("sk-x".to_string()),
            model: Some("gpt-image-1".to_string()),
            width: 1024,
            height: 1536,
            steps: None,
            cfg: None,
            sampler: None,
        };

        assert!(validate_service_config(&config).is_empty());

        let bad_size = ServiceConfig {
            width: 1001,
            ..config.clone()
        };
        assert!(!validate_service_config(&bad_size).is_empty());

        let no_key = ServiceConfig {
            api_key: None,
            ..config
        };
        assert!(!validate_service_config(&no_key).is_empty());

        let comfy_no_key = ServiceConfig {
            service: ServiceKind::ComfyUi,
            api_key: None,
            ..no_key
        };
        assert!(validate_service_config(&comfy_no_key).is_empty());
    }

    #[test]
    fn prompt_validation() {
        let prompt = VisualPrompt {
            subject: "elderly miller".to_string(),
            appearance: "white hair".to_string(),
            expression: "calm".to_string(),
            composition: "medium close-up".to_string(),
            ..Default::default()
        };
        assert!(validate_visual_prompt(&prompt).is_empty());

        let empty_subject = VisualPrompt {
            subject: String::new(),
            ..prompt.clone()
        };
        assert!(!validate_visual_prompt(&empty_subject).is_empty());

        let no_composition = VisualPrompt {
            composition: String::new(),
            ..prompt
        };
        assert!(!validate_visual_prompt(&no_composition).is_empty());
    }

    #[test]
    fn seed_for_variant_deterministic() {
        assert_eq!(seed_for_variant(1000, 1), seed_for_variant(1000, 1));
        assert_ne!(seed_for_variant(1000, 1), seed_for_variant(1000, 2));
    }
}
