//! 输入理解（架构重设计第 6 阶段，设计 4.11）：玩家写的一句话，以当前目标为准，读成
//! 「按当前目标做某个动作」「做另一个合法动作」「拦下」或「只是描写」。
//!
//! 不按世界维护句型：动词按基本动词的固定词表，目标按名称、别名与口语简称；场景（此处能做的动作、
//! 哪个动作推进当前步骤）由调用方给出，游玩与说法语料都用同一个场景结构。保守：否定、假设、
//! 自问、一次几件事都拦下；话里指向能完成当前步骤的动作就够了，不要求句型。
use std::collections::BTreeSet;

use serde::Serialize;

use super::Verb;

/// 场景里的一个可选动作
#[derive(Clone, Debug)]
pub(crate) struct Choice {
    pub id: String,
    pub label: String,
    pub verb: Verb,
    /// 目标与作用对象的叫法（名称与别名）；目标是地点时 `target_is_place`
    pub target: Vec<String>,
    pub object: Vec<String>,
    pub target_is_place: bool,
    /// 做了就能让当前步骤成立
    pub advances: bool,
}

/// 一个场景：此处能做的动作、此处的叫法、别处的地点（及去那里的第一段路）、看这一处时用哪个动作
#[derive(Clone, Debug, Default)]
pub(crate) struct Scene {
    pub here: Vec<String>,
    pub choices: Vec<Choice>,
    /// 不在这里的地点：叫法，以及沿路线去那里的第一段（相邻的就是它自己的前往动作）
    pub elsewhere: Vec<(Vec<String>, Option<String>)>,
    /// 当前步骤是查看/翻找/阅读这里的东西时，那个动作（「看看这里」就是它）
    pub step_look: Option<String>,
    /// 观察所在地点的动作
    pub here_look: Option<String>,
    /// 玩家已习得的功法/非凡能力（仅 level >= 1，(key, name)），用于 0ms 识别自由施展
    pub abilities: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Reading {
    /// 按当前目标做这个动作
    Step { action: String },
    /// 做另一个合法动作
    Action { action: String },
    /// 说的像几个动作中的一个，请玩家选
    Ambiguous { actions: Vec<String> },
    /// 拦下：为什么
    Blocked { reason: String },
    /// 轻量自由行动（可掷骰检定或无骰裁定，受 ClampPolicy C1–C10 约束）
    FreeAction {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ability: Option<String>,
    },
    /// 明显跨场景战略转向，建议一键升级为章节动态改道
    RerouteSuggested,
    /// 只是描写，不改变世界
    Narration,
}

const HYPOTHETICAL: [&str; 5] = ["如果", "假如", "要是", "万一", "会怎么样"];
const DELIBERATE: [&str; 6] = ["要不要", "该不该", "是不是该", "能不能", "可不可以", "怎么办"];
/// 静静看着、发呆之类：描写，不是动作
const CONTEMPLATIVE: [&str; 11] = ["静静", "安静", "发呆", "发了会儿呆", "望着", "看着", "听着", "闻到", "想着", "盯着", "愣"];
/// 看的不是这一处
const AWAY: [&str; 4] = ["窗外", "远处", "天边", "外头"];
/// 原未支持的交互动作词 + 跑团/修仙/调查创意动词：在无现成 ActionDef 时转入自由行动裁定
const FREE_ACTION_VERBS: [&str; 30] = [
    "撬", "取下", "补好", "修补", "拆", "砸", "拔", "剪", "偷", "扔",
    "爬", "翻墙", "潜行", "搜身", "施法", "运转", "施展", "催动", "占卜", "调息",
    "打坐", "威慑", "恐吓", "塞钱", "贿赂", "试探", "套话", "推演", "感应", "侦查",
];
/// 明确的跨场景战略转向词（不与单纯否定「不去北坡了」「别借了」冲突），建议一键升级章节改道
const REROUTE_CUES: [&str; 8] = [
    "换条路", "改道", "干脆改去", "放弃原计划", "换个方案", "另想办法", "不按原计划", "改走",
];
const SEQUENCE: [&str; 5] = ["然后", "接着", "再", "之后", "完了"];
/// 两个字的名字最后一个字是量词时，第一个字也是它（盐块 → 盐，羊群 → 羊）
const CLASSIFIERS: &str = "块群堆片条张只个根串把盒袋罐箱座本册瓶包捆";

fn verbs(verb: Verb) -> &'static [&'static str] {
    match verb {
        Verb::Go => &["去", "前往", "走", "到", "回", "进", "上", "下", "往", "过去", "赶"],
        Verb::Talk => &["问", "聊", "说", "谈", "招呼", "打听", "请教", "告诉", "商量"],
        Verb::Look => &["看", "瞧", "查", "观察", "打量", "检查", "端详", "察看", "凑近", "听", "数", "核对", "辨", "翻", "摸摸", "摸一摸"],
        Verb::Search => &["翻", "找", "搜", "掏", "摸摸", "摸一摸", "拉开", "打开", "搬开", "看"],
        Verb::Read => &["读", "看", "翻", "念", "查", "核对", "数", "对一遍", "摊开"],
        Verb::Take => &["拿", "取", "捡", "带上", "借", "抱", "揣", "搬出", "扛", "提", "要回", "拿回", "讨回", "收回", "还给我", "还回来"],
        Verb::Use => &["用", "使", "吃", "喝", "啃", "擦", "照", "测", "点", "喂", "加", "添", "换", "生", "烧", "打开", "砍", "锯", "吹", "敲", "挖", "浇", "绑", "系", "扫", "撬"],
        Verb::Operate => &["拉", "推", "转", "打开", "关", "点", "开", "生", "调", "按", "拧", "合", "烧", "吆喝", "赶", "拢", "练", "泡", "摇", "敲", "修", "绑", "扫"],
        // 作者也用「给」写对方把东西给玩家（请王悦把手电筒还回来）
        Verb::Put | Verb::Give => &["放", "给", "递", "交", "分给", "喂", "送", "要回", "还给我", "还回来", "借给我"],
        Verb::Rest | Verb::Wait => &["歇", "休息", "坐", "等", "喘口气", "躺"],
    }
}

/// 查看这一处时会用的说法
const INSPECT: [&str; 14] = ["看看", "查看", "检查", "察看", "观察", "瞧瞧", "端详", "仔细看", "凑近", "翻", "找找", "摸摸", "摸一摸", "数数"];

/// 一个名字在口语里的叫法：原名、末尾几个字（老船长 → 船长）、「的」后面的部分、去掉量词的头一个字，
/// 以及三个字以上名字的最后一个字（检验灯 → 灯，只作弱匹配）
fn forms(name: &str) -> (Vec<String>, Option<String>) {
    let chars = name.chars().collect::<Vec<_>>();
    let mut strong = vec![name.to_string()];
    if let Some((_, tail)) = name.rsplit_once('的') {
        if tail.chars().count() >= 1 {
            strong.push(tail.to_string());
        }
    }
    if chars.len() >= 3 {
        for start in 1..chars.len() - 1 {
            strong.push(chars[start..].iter().collect());
        }
    }
    // 一捆柴 → 柴
    if chars.len() >= 3 && chars[0] == '一' {
        strong.push(chars[2..].iter().collect());
    }
    if chars.len() >= 2 && CLASSIFIERS.contains(chars[chars.len() - 1]) {
        strong.push(chars[..chars.len() - 1].iter().collect());
    }
    strong.retain(|form| !form.is_empty() && !form.starts_with('的'));
    strong.sort_by_key(|form| std::cmp::Reverse(form.chars().count()));
    strong.dedup();
    // 弱匹配：最后一个字，「屋里」「柜上」这类方位字往前挪一个（护林站屋里 → 屋）
    let last = chars.iter().rev().position(|ch| !"里内中上下边旁".contains(*ch)).map(|offset| chars[chars.len() - 1 - offset]);
    let weak = (chars.len() >= 3).then_some(last).flatten().map(|ch| ch.to_string());
    (strong, weak)
}

/// 句子里出现的位置（字节区间）
fn spans(text: &str, form: &str) -> Vec<(usize, usize)> {
    text.match_indices(form).map(|(at, found)| (at, at + found.len())).collect()
}

/// 一个实体在这一句里被说到的程度：2 = 名称、别名或简称，1 = 只有最后一个字；以及说到它的位置
fn mention(text: &str, names: &[String]) -> (u8, Vec<(usize, usize)>) {
    let mut best = 0;
    let mut found = Vec::new();
    for name in names {
        let (strong, weak) = forms(name);
        for form in &strong {
            let at = spans(text, form);
            if !at.is_empty() {
                best = 2;
                found.extend(at);
            }
        }
        // 最后一个字加「子」是口语的说法（铁牌 → 牌子）
        if let Some(weak) = weak.as_ref().filter(|weak| !["子", "头"].contains(&weak.as_str())) {
            let at = spans(text, &format!("{weak}子"));
            if !at.is_empty() {
                best = 2;
                found.extend(at);
            }
        }
        if best < 2 {
            if let Some(weak) = &weak {
                let at = spans(text, weak);
                if !at.is_empty() {
                    best = best.max(1);
                    found.extend(at);
                }
            }
        }
    }
    (best, found)
}

/// 被更长的别的名字包住的位置不算（「茶库门」里的「茶库」不是说茶库这个地点）
fn shadowed(span: (usize, usize), others: &[(usize, usize)]) -> bool {
    others.iter().any(|other| other.0 <= span.0 && span.1 <= other.1 && (other.1 - other.0) > (span.1 - span.0))
}

/// 去掉名字后剩下的文字里有没有这个动词的说法（「擦镜布」里的「擦」不算擦）
fn has_verb(masked: &str, verb: Verb) -> bool {
    verbs(verb).iter().any(|word| masked.contains(word))
}

/// 去掉名字（「擦镜布」里的「擦」不算擦）与「一点」「喝点水」里的「点」后，用来找动词的文字
fn mask(text: &str, spans: &[(usize, usize)]) -> String {
    let mut out = String::new();
    for (index, ch) in text.char_indices() {
        if spans.iter().any(|(start, end)| *start <= index && index < *end) {
            out.push('□');
        } else {
            out.push(ch);
        }
    }
    for little in ["一点", "点儿", "喝点", "吃点", "添点", "加点", "喂点", "放点", "拿点", "给点", "倒点"] {
        let kept = little.replace('点', "□");
        out = out.replace(little, &kept);
    }
    out
}

/// 非「查看所在地点」的社交、活动、观感或抽象「看」搭配，避免无目标时误落入观察地点
const NON_INSPECT_LOOK: [&str; 59] = [
    "看见", "看着", "看到", "看样子", "看来", "好看", "难看", "看不清", "看不见", "看不到",
    "看不出", "看得出", "看看情况", "看情况", "看心情", "看天气", "看看热闹", "看热闹",
    "看戏", "看看电影", "看电影", "看演出", "看看风景", "看风景", "看看日出", "看日出",
    "看看日落", "看日落", "看晚霞", "看看月偏食", "看月偏食", "看看月食", "看月食",
    "看看月亮", "看月亮", "看看星星", "看星星", "看流星", "看彗星", "看夜景",
    "一起去看看", "一起去看", "一起看看", "一起看", "一块儿看", "一块看", "一同看",
    "陪你去看", "陪你看看", "陪你看", "陪我去看", "陪我看看", "陪我看", "陪他看", "陪她看",
    "看你", "看我", "看他", "看她",
];

const NON_INSPECT_LOOK_EXTRA: [&str; 2] = ["看咱们", "看我们"];

fn strip_non_inspect_look(text: &str) -> String {
    let mut rest = text.to_string();
    for phrase in NON_INSPECT_LOOK.iter().chain(&NON_INSPECT_LOOK_EXTRA) {
        rest = rest.replace(phrase, "");
    }
    // 排除「给……看」「让……看」（含给/让 + 1~4 字称呼/代词 + 看/看看）
    let chars: Vec<char> = rest.chars().collect();
    let mut keep = vec![true; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        if matches!(chars[i], '给' | '让') {
            let limit = (i + 6).min(chars.len());
            if let Some(pos) = (i + 1..limit).find(|&j| chars[j] == '看') {
                keep[pos] = false;
                if pos + 1 < chars.len() && chars[pos + 1] == '看' {
                    keep[pos + 1] = false;
                }
                i = pos + 1;
                continue;
            }
        }
        i += 1;
    }
    chars
        .into_iter()
        .zip(keep)
        .filter_map(|(ch, kept)| kept.then_some(ch))
        .collect()
}

/// 在看这一处（「看看」「查看」，或单独一个「看」，但「看见」「看着」「一起看」「看月食」等不算）
fn inspects(clause: &str) -> bool {
    let cleaned = strip_non_inspect_look(clause);
    if INSPECT.iter().any(|word| cleaned.contains(word)) {
        return true;
    }
    cleaned.contains('看')
}

/// 句子里的否定（不做、别做），「会不会」「有没有」「不对劲」这类不算
fn negated(clause: &str) -> bool {
    let mut cleaned = clause.to_string();
    for phrase in ["不对劲", "不对", "不远", "不错", "差不多", "了不起", "说不准", "看不清", "不知道", "没别的", "什么都没有",
        "分别", "特别", "区别", "差别", "识别", "告别", "别人", "别处", "别的", "不少", "不久"] {
        cleaned = cleaned.replace(phrase, "");
    }
    let chars = cleaned.chars().collect::<Vec<_>>();
    chars.iter().enumerate().any(|(index, ch)| {
        if !"不别甭没".contains(*ch) {
            return false;
        }
        // A不A：会不会、有没有、对不对
        let around = index > 0 && index + 1 < chars.len() && chars[index - 1] == chars[index + 1];
        !around
    })
}

fn clauses(text: &str) -> Vec<String> {
    text.split(|ch: char| "，。；！？,.;!?\n、".contains(ch))
        .map(str::trim).filter(|part| !part.is_empty()).map(str::to_string).collect()
}

/// 标签里大部分字都在话里（「烧壶水泡茶」之于「烧水泡一壶茶」）。标签里不属于目标名字的字（做什么）
/// 至少要有一个出现在名字以外：「我看看桌上的擦镜布」不是「擦镜」
fn label_covered(clause: &str, masked: &str, choice: &Choice) -> bool {
    let names = choice.target.iter().chain(&choice.object).flat_map(|name| name.chars()).collect::<BTreeSet<_>>();
    let chars = choice.label.chars().filter(|ch| !"一的了个把着".contains(*ch)).collect::<BTreeSet<_>>();
    if !chars.iter().any(|ch| !names.contains(ch) && masked.contains(*ch)) {
        return false;
    }
    if clause.contains(&choice.label) {
        return true;
    }
    let hit = chars.iter().filter(|ch| clause.contains(**ch)).count();
    chars.len() >= 3 && hit >= 3 && hit * 4 >= chars.len() * 3
}

#[derive(Default)]
struct Found {
    /// 动作 id → 分数（3 标签、2 名称+动词、1 末字+动词）与出现在第几个分句
    hits: Vec<(String, u8, usize)>,
    /// 去不相邻的地方时走的第一段路：照常是一个动作，不算按当前目标
    hops: BTreeSet<String>,
}

impl Found {
    fn add(&mut self, id: &str, score: u8, clause: usize) {
        if let Some(hit) = self.hits.iter_mut().find(|hit| hit.0 == id) {
            hit.1 = hit.1.max(score);
        } else {
            self.hits.push((id.to_string(), score, clause));
        }
    }
}

/// 一个分句里能对上的动作
fn candidates(scene: &Scene, clause: &str, index: usize, found: &mut Found) {
    // 先找出所有说到的名字，被更长的别的名字包住的不算
    let mut all = Vec::new();
    let mentions = scene.choices.iter().map(|choice| {
        let target = mention(clause, &choice.target);
        let object = mention(clause, &choice.object);
        all.extend(target.1.iter().copied());
        all.extend(object.1.iter().copied());
        (target, object)
    }).collect::<Vec<_>>();
    let here = mention(clause, &scene.here);
    all.extend(here.1.iter().copied());
    let elsewhere = scene.elsewhere.iter().map(|(names, _)| mention(clause, names)).collect::<Vec<_>>();
    elsewhere.iter().for_each(|(_, at)| all.extend(at.iter().copied()));
    let alive = |(score, at): &(u8, Vec<(usize, usize)>)| -> u8 {
        if at.iter().any(|span| !shadowed(*span, &all)) { *score } else { 0 }
    };
    let masked = mask(clause, &all);
    // 「电杆上钉着的那块牌子」：「的」前面说到的东西只是修饰，做的是后面那样
    let first_at = |(score, at): &(u8, Vec<(usize, usize)>)| -> Option<(usize, usize)> {
        (*score >= 2).then(|| at.iter().filter(|span| !shadowed(**span, &all)).min().copied()).flatten()
    };
    let heads = mentions.iter().filter_map(|(target, _)| first_at(target)).collect::<Vec<_>>();
    let modifier = |span: Option<(usize, usize)>| span.is_some_and(|(_, end)| heads.iter().any(|other| {
        other.0 > end && clause.get(end..other.0).is_some_and(|between| between.contains('的') && !between.contains('和'))
    }));
    let entering = ["进去", "进门", "进屋"].iter().any(|word| clause.contains(word));
    for (choice, (target, object)) in scene.choices.iter().zip(&mentions) {
        if !choice.target.is_empty() && modifier(first_at(target)) {
            continue;
        }
        if label_covered(clause, &masked, choice) {
            found.add(&choice.id, 3, index);
            continue;
        }
        let masked_for_place_look = (choice.verb == Verb::Look && choice.target_is_place)
            .then(|| strip_non_inspect_look(&masked));
        let verb_text = masked_for_place_look.as_deref().unwrap_or(&masked);
        if !has_verb(verb_text, choice.verb) {
            continue;
        }
        let named = match (choice.target.is_empty(), choice.verb) {
            // 歇一会儿、等一等：不需要目标
            (true, Verb::Rest | Verb::Wait) => 2,
            (true, _) => 0,
            // 「推开茶库门进去」：进去时门里的地点也算说到了
            (false, Verb::Go) if entering && target.0 > 0 => target.0,
            // 「听」只用来听具体的东西，不是查看所在地点
            (false, Verb::Look) if choice.target_is_place && !verbs(Verb::Look).iter().any(|word| *word != "听" && verb_text.contains(word)) => 0,
            (false, _) => alive(target).max(if choice.object.is_empty() { 0 } else { alive(object).min(1) }),
        };
        if named > 0 {
            found.add(&choice.id, named, index);
        }
    }
    // 说到不相邻的地点要去：先走第一段路
    if has_verb(&masked, Verb::Go) {
        for ((names, hop), mentioned) in scene.elsewhere.iter().zip(&elsewhere) {
            if let (Some(hop), 2) = (hop, alive(mentioned)) {
                // 相邻的地点（去找那里的人）就是直接过去，不算第一段路
                let direct = scene.choices.iter().any(|choice| &choice.id == hop && choice.target.iter().any(|name| names.contains(name)));
                if !direct && !found.hits.iter().any(|hit| &hit.0 == hop) {
                    found.hops.insert(hop.clone());
                }
                found.add(hop, 2, index);
            }
        }
    }
}

/// 向人要东西的说法：开口跟人要，算要东西的那个动作，不算闲聊
const REQUEST: [&str; 7] = ["还给我", "还回来", "要回", "借给我", "给我", "递给我", "借我"];

/// 在场有人且未命中任何具体实物/移动/操作动作时，用于识别对在场人物的口语提议、商量或调侃
const INTERPERSONAL_CUES: [&str; 24] = [
    "一起", "一块儿", "咱们", "咱俩", "我们", "要不", "不如", "干脆", "算了",
    "好不好", "行不行", "行吗", "行吧", "好吗", "成不成", "怎么样",
    "增进感情", "别借了", "不用借", "不借了", "够坐", "挤一挤", "挤点", "别去借",
];

fn has_quoted_speech(text: &str) -> bool {
    for (open, close) in [('「', '」'), ('『', '』'), ('“', '”')] {
        if let Some(start) = text.find(open) {
            let rest = &text[start + open.len_utf8()..];
            if let Some(end) = rest.find(close) {
                if !rest[..end].trim().is_empty() {
                    return true;
                }
            }
        }
    }
    if let Some(start) = text.find('"') {
        let rest = &text[start + 1..];
        if let Some(end) = rest.find('"') {
            if !rest[..end].trim().is_empty() {
                return true;
            }
        }
    }
    false
}

fn resolve_talks(hits: &[&Choice]) -> Option<Reading> {
    match hits {
        [] => None,
        [one] => Some(if one.advances {
            Reading::Step { action: one.id.clone() }
        } else {
            Reading::Action { action: one.id.clone() }
        }),
        many => Some(match many.iter().find(|choice| choice.advances) {
            Some(step) => Reading::Step { action: step.id.clone() },
            None => Reading::Ambiguous {
                actions: many.iter().map(|choice| choice.id.clone()).collect(),
            },
        }),
    }
}

/// 话是对在场的哪个人说的：开头直接称呼、「问/跟……说」带名字、或者对「你/您」发问
fn addressed(scene: &Scene, text: &str, positive: &[&String]) -> Option<Reading> {
    let talks = scene.choices.iter().filter(|choice| choice.verb == Verb::Talk && !choice.target.is_empty()).collect::<Vec<_>>();
    if talks.is_empty() {
        return None;
    }
    let trimmed = text.trim_start_matches(['我', '嗯', '那']);
    let called = |choice: &&Choice| choice.target.iter().any(|name| forms(name).0.iter().any(|form| {
        trimmed.starts_with(form.as_str()) && trimmed[form.len()..].starts_with(['，', ',', '！', '!', '早', '：', ':', '、'])
    }));
    let mut hits = talks.iter().copied().filter(called).collect::<Vec<_>>();
    if hits.is_empty() {
        for clause in positive {
            let masked = mask(clause, &talks.iter().flat_map(|choice| mention(clause, &choice.target).1).collect::<Vec<_>>());
            if has_verb(&masked, Verb::Talk) {
                hits.extend(talks.iter().filter(|choice| mention(clause, &choice.target).0 == 2).copied());
            }
        }
    }
    // 「给陈老先生添点水，顺便问问他」：问「他」，指话里说到的那个人；没说名字时指在场唯一的人
    if hits.is_empty() && positive.iter().any(|clause| has_verb(clause, Verb::Talk) && (clause.contains('他') || clause.contains('她'))) {
        let named = talks.iter().filter(|choice| positive.iter().any(|clause| mention(clause, &choice.target).0 == 2)).copied().collect::<Vec<_>>();
        if named.len() == 1 {
            hits = named;
        } else if named.is_empty() && talks.len() == 1 {
            // 在场只有一个人：问「他」就是问他
            hits = talks.clone();
        }
    }
    // 在场只有一个人时，「打听」「问问」就是问他
    if hits.is_empty() && talks.len() == 1
        && positive.iter().any(|clause| ["问", "打听", "请教", "聊"].iter().any(|word| clause.contains(word)))
    {
        hits = talks.clone();
    }
    if hits.is_empty() {
        let speech = positive.iter().any(|clause| clause.contains('你') || clause.contains('您'))
            && (text.contains('？') || text.contains('?') || text.contains('吗') || text.contains('呢') || text.contains('说'));
        if speech {
            hits = talks.clone();
        }
    }
    hits.dedup_by(|a, b| a.id == b.id);
    // 「王悦，手电筒还给我吧」：跟人要的东西正是当前步骤要的，就按当前步骤
    if !hits.is_empty() && REQUEST.iter().any(|word| text.contains(word)) {
        let mut found = Found::default();
        let joined = positive.iter().map(|clause| clause.as_str()).collect::<Vec<_>>().join("，");
        candidates(scene, &joined, 0, &mut found);
        let wanted = found.hits.iter().find(|hit| hit.1 >= 2 && scene.choices.iter()
            .any(|choice| choice.id == hit.0 && choice.advances && matches!(choice.verb, Verb::Give | Verb::Take)));
        if let Some(hit) = wanted {
            return Some(Reading::Step { action: hit.0.clone() });
        }
    }
    resolve_talks(&hits)
}

/// 未命中具体实物/移动/操作动作且非静态发呆描写时，若在场有可交谈人物且句子带有明显人际提议/商量/调侃/引号对白语义，
/// 读作与在场人物交谈（排除明确拒绝交谈本身的句子，如「先别问船长了」）。
fn colloquial_addressed(
    scene: &Scene,
    text: &str,
    positive: &[&String],
    refused: &Found,
    contemplative: bool,
) -> Option<Reading> {
    if contemplative {
        return None;
    }
    let talks = scene
        .choices
        .iter()
        .filter(|choice| choice.verb == Verb::Talk && !choice.target.is_empty())
        .collect::<Vec<_>>();
    if talks.is_empty() {
        return None;
    }
    if refused
        .hits
        .iter()
        .any(|hit| talks.iter().any(|talk| talk.id == hit.0))
    {
        return None;
    }
    let has_cue = has_quoted_speech(text)
        || positive
            .iter()
            .any(|clause| INTERPERSONAL_CUES.iter().any(|cue| clause.contains(cue)))
        || ["别借了", "不用借", "不借了", "别去借"]
            .iter()
            .any(|cue| text.contains(cue));
    if !has_cue {
        return None;
    }
    resolve_talks(&talks)
}

/// 读一句话
pub(crate) fn interpret(scene: &Scene, text: &str) -> Reading {
    let text = text.trim();
    if text.is_empty() {
        return Reading::Narration;
    }
    let parts = clauses(text);
    let positive = parts.iter().filter(|clause| !negated(clause)).collect::<Vec<_>>();
    if let Some(talk) = addressed(scene, text, &positive) {
        return talk;
    }
    // 开口叫的人不在这里
    let opening = text.trim_start_matches(['我', '嗯', '那']);
    for (names, _) in &scene.elsewhere {
        if let Some(person) = names.iter().skip(1).find(|name| opening.starts_with(name.as_str())
            && opening[name.len()..].starts_with(['，', ',', '！', '!', '：']))
        {
            return Reading::Blocked { reason: format!("{person}不在这里（在{}），先过去再说", names[0]) };
        }
    }
    if HYPOTHETICAL.iter().any(|word| text.contains(word)) {
        return Reading::Blocked { reason: "这是在设想，不会照着去做；想做就直接写要做什么".into() };
    }
    if DELIBERATE.iter().any(|word| text.contains(word)) {
        return Reading::Blocked { reason: "这是在犹豫要不要做；决定了就直接写要做什么".into() };
    }
    // 说的是在别处做事
    for (names, _) in &scene.elsewhere {
        if let Some(name) = names.iter().find(|name| text.contains(&format!("在{name}"))) {
            return Reading::Blocked { reason: format!("你现在不在{name}，先过去再做") };
        }
    }
    let mut found = Found::default();
    let mut refused = Found::default();
    for (index, clause) in parts.iter().enumerate() {
        if negated(clause) {
            let before = refused.hits.len();
            candidates(scene, clause, index, &mut refused);
            if refused.hits.len() == before && (inspects(clause)
                || [Verb::Talk, Verb::Go, Verb::Take, Verb::Use, Verb::Operate, Verb::Give].iter().any(|verb| has_verb(clause, *verb)))
            {
                refused.add("", 1, index);
            }
        } else {
            candidates(scene, clause, index, &mut found);
        }
    }
    let advancing = |id: &str| scene.choices.iter().any(|choice| choice.id == id && choice.advances);
    // 观察所在地点也就是「看看这一处」：当前步骤要看这里的东西时就按当前步骤
    let resolve = |found: &Found, id: &str| -> Reading {
        match (&scene.step_look, &scene.here_look) {
            (Some(step), Some(look)) if look == id => Reading::Step { action: step.clone() },
            _ if advancing(id) && !found.hops.contains(id) => Reading::Step { action: id.to_string() },
            _ => Reading::Action { action: id.to_string() },
        }
    };
    // 不做的话里提到的东西不算；肯定的部分合起来指向当前步骤，就按当前步骤（不要求句型）
    let joined = positive.iter().map(|clause| clause.as_str()).collect::<Vec<_>>().join("，");
    let mut whole = Found::default();
    candidates(scene, &joined, 0, &mut whole);
    if let Some(step) = whole.hits.iter().find(|hit| hit.1 >= 2 && advancing(&hit.0) && !whole.hops.contains(&hit.0)) {
        return resolve(&whole, &step.0);
    }
    let contemplative = CONTEMPLATIVE.iter().any(|word| text.contains(word));
    let strong = found.hits.iter().filter(|hit| hit.1 >= 2).cloned().collect::<Vec<_>>();
    let mut picked = if strong.is_empty() { found.hits.clone() } else { strong };
    if contemplative {
        picked.retain(|hit| hit.1 >= 3);
    }
    // 说到具体的东西时，所在地点只是修饰（「售票台上昨晚的票根」）
    if picked.iter().any(|hit| Some(&hit.0) != scene.here_look.as_ref()) {
        picked.retain(|hit| Some(&hit.0) != scene.here_look.as_ref());
    }
    if picked.is_empty() {
        if let Some(talk) = colloquial_addressed(scene, text, &positive, &refused, contemplative) {
            return talk;
        }
        if REROUTE_CUES.iter().any(|cue| text.contains(cue)) {
            return Reading::RerouteSuggested;
        }
        if !refused.hits.is_empty() {
            return Reading::Blocked { reason: "你写的是先不做；想做什么就直接写".into() };
        }
        // 已习得功法/非凡能力点名优先于原地观察（如「运转灵视看看四周」-> 自由行动而非普通 look）
        if !contemplative {
            if let Some((ab_key, _)) = scene
                .abilities
                .iter()
                .find(|(_, ab_name)| !ab_name.is_empty() && positive.iter().any(|clause| clause.contains(ab_name.as_str())))
            {
                return Reading::FreeAction { ability: Some(ab_key.clone()) };
            }
        }
        let inspecting = !contemplative && !AWAY.iter().any(|word| text.contains(word)) && positive.iter().any(|clause| inspects(clause));
        if inspecting {
            if let Some(step) = &scene.step_look {
                return Reading::Step { action: step.clone() };
            }
            if let Some(look) = &scene.here_look {
                return Reading::Action { action: look.clone() };
            }
        }
        if !contemplative && FREE_ACTION_VERBS.iter().any(|word| positive.iter().any(|clause| clause.contains(word))) {
            return Reading::FreeAction { ability: None };
        }
        return Reading::Narration;
    }
    if let Some(step) = picked.iter().find(|hit| advancing(&hit.0) && !found.hops.contains(&hit.0)) {
        return resolve(&found, &step.0);
    }
    let mut ids = picked.iter().map(|hit| hit.0.clone()).collect::<Vec<_>>();
    ids.dedup();
    // 几个分句各做一件事，或者「先……再……」：一次只做一件
    let clauses_used = picked.iter().map(|hit| hit.2).collect::<BTreeSet<_>>();
    if ids.len() > 1 && (clauses_used.len() > 1 || SEQUENCE.iter().any(|word| text.contains(word))) {
        return Reading::Blocked { reason: "一次只做一件事；先写第一件".into() };
    }
    // 「电杆和牌子」：一句里说了两样，请玩家选
    if ids.len() > 1 && ["和", "跟", "与", "还有"].iter().any(|word| text.contains(word)) {
        return Reading::Ambiguous { actions: ids };
    }
    let top = picked.iter().map(|hit| hit.1).max().unwrap_or(0);
    let mut best = picked.iter().filter(|hit| hit.1 == top).map(|hit| hit.0.clone()).collect::<Vec<_>>();
    best.dedup();
    if best.len() == 1 {
        return resolve(&found, &best[0]);
    }
    Reading::Ambiguous { actions: best }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
