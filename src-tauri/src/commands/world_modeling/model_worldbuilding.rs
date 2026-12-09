//! 新模型的世界共创（架构重设计第 3 阶段；默认关，前端开关打开时才走这里）。
//!
//! 一轮：作者写出新结构草案 → 本地整理与检查（不通过就把具体问题交回作者自动修一轮，最多两轮，
//! 不经过玩家）→ 统一创作管线（核验、片段修订、复核）。旧流程的玩法蓝图、动作模板、属性表都不需要：
//! 规则就是草案里声明的动作与效果。
use super::authoring_pipeline::{review_with_repair, PipelineOutcome, ReviewSubject};
use super::*;
use crate::services::authoring_review::model as model_review;
use crate::services::world_model::draft::{self, check_draft, issue_lines, MODEL_VERSION};
use crate::services::world_model::modules::EnabledModulesMask;

/// 本地检查不通过时自动交回作者的轮数（每轮一次作者调用，只交回改动的部分）
const AUTO_LOCAL_FIX_ROUNDS: usize = 2;
/// 一次最多给玩家看这么多条本地问题
const SHOWN_ISSUES: usize = 6;

const EXAMPLE_PASTURE: &str = include_str!("../../services/world_model/examples/pasture.json");
const EXAMPLE_MILL: &str = include_str!("../../services/world_model/examples/mill.json");

const AUTHOR_SKILL: &str = "world_generation_dialogue";

pub(crate) const CONTRACT: &str = r#"## 世界草案的结构（声明式世界模型）
worldDraft = {"modelVersion":2,"meta":{"genre","language"},"world":{...},"model":{...},"answerPlan":[...],"chapter":{...}}。规则不再另写模板：玩家能做的事就是 model.actions 里声明的动作，状态只由动作的效果改变。

### world
name（2–8 字的具体名称）、summary、tone、background、secrets（作者私有设定数组，不进人物知识与公开文字，可为空）。

### model.entities：世界里的东西，每项 {key,kind,name,aliases?,location?,description,slots?,profile?}
- key 用小写英文、数字、连字符或下划线，全草案唯一；name 是显示名；aliases 是玩家可能的叫法（「码头」之于「岸边码头」）。
- kind 只有四种：LOCATION 地点；ACTOR 人物（含玩家）；FIXTURE 场景里固定的物件（灯座、抽屉、木箱、闸门），不能拿走，可以有状态、可以装物品；ITEM 能拿在手里的物品。
- ACTOR 与 FIXTURE 必须写 location（所在地点的 key）；LOCATION 与 ITEM 不写 location，物品的位置只写在 model.initial.items。
- 每个地点写一句 description；物件与物品也写一句外观。人物写 profile:{role,biography,agenda?,motivation?,traits?}，玩家写 motivation，别人写 agenda（不公开）。traits:{reactivity,forgiveness}（0–1，不写按 0.5）是性情：reactivity 越大被冒犯时反应越大，forgiveness 越大越容易消气。
- slots 是物件或物品会变的状态：{"状态名":{"values":[至少两个取值],"initial":"初始值","visibility":"VISIBLE"|"ON_LOOK"|"HIDDEN"}}。VISIBLE 在场就看得到（灯亮着），ON_LOOK 要看过这个物件才知道（油槽里还剩多少油），HIDDEN 只能经材料或别人说才知道。只给步骤会用到的东西写状态。

### model.routes：[{from,to,locked?}]
写一条就是双向路线。locked:true 表示进 to 要先开锁（出来不用），要有动作用 UNLOCK 效果打开它。每个地点都要能从开场地点走到。

### model.actions：玩家能做的具体动作，每项 {id,verb,target,object?,label,preconditions?,effects?}
- verb 只用这些：GO 去某地、LOOK 看、SEARCH 翻找、READ 读、TALK 交谈、USE 用某物、OPERATE 操作物件、TAKE 拿起、PUT 放下、GIVE 给、REST 歇、WAIT 等。target 是对象 key：GO→地点；TALK→人物；LOOK/SEARCH→地点/物件/物品/人物；READ→物品/物件；USE/TAKE/PUT/GIVE→物品；OPERATE→物件；REST/WAIT 不写。USE 的 object 是作用对象（用柴刀砍「闸门」上的树枝）。
- 宿主已自动提供：前往每个相连地点、与每个非玩家人物交谈、观察所在地点。不要再写这三类；只写针对具体物件、物品的动作。
- label 是玩家看到的按钮文字，只承诺它的效果真的会做到的事。
- 动作要做得了：目标在玩家所在地点（物品在身上也算）。preconditions 是额外条件，effects 按顺序执行，每个效果可带 when:[条件] 表示执行到这一步时条件成立才生效。
- 条件（preconditions、when、步骤 goal 共用）：{"type":"AT","location"}、{"type":"SLOT","entity","slot","value"}、{"type":"HOLDS","item"}、{"type":"ITEM_AT","item","place"}、{"type":"REVEALED","material"}、{"type":"HEARD","statement"}、{"type":"RESOURCE","resource","atLeast"}、{"type":"RELATION","actor","measure","atLeast"?,"atMost"?}（人物此刻对玩家的 trust 信任 / affinity 好感，或他的 warmth 亲近 / anger 怒气 / fear 害怕，0–100；一开始信任、好感、亲近都是 50，怒气、害怕是 0）。
- 效果：{"type":"SET_SLOT","entity","slot","value"}、{"type":"MOVE_ITEM","item","to":位置}、{"type":"REVEAL","material"}、{"type":"UNLOCK","location"}、{"type":"CONSUME_RESOURCE","resource","amount"}、{"type":"RESTORE_RESOURCE","resource","amount"}、{"type":"CONSUME_ITEM","item"}、{"type":"ADVANCE_TIME","segments":1}（只在启用时间的世界）、{"type":"ADJUST_RELATION","actor","measure","amount"}（改变某人的情绪或对玩家的关系，amount 是 -20 到 20 的整数，不为 0：给他送一壶酒，信任 +15）。没有别的效果；想要的结果做不成就不要写进按钮、步骤与收尾。
- 位置：{"type":"HELD_BY","key":人物}、{"type":"AT","key":地点}、{"type":"IN","key":物件}。拿起物品用 TAKE + MOVE_ITEM 到玩家身上；一件物品只能有一个位置。

### model.materials：可观察材料 [{id,title,content,holder}]
纸上的字、痕迹、外观、声音等玩家亲自观察到的内容，只写一次，挂在 holder（某个实体 key）上，只有执行了 REVEAL 它的动作才取得。content ≤1200 字。材料只写看得到、读得到的东西：写出的日期和署名可以照录，但凭笔迹、外观、位置相似不能断定是谁写的、是同一件东西；没看到某样东西只能说没看到；不写原因与身份的结论。材料可以留给后面的章节（暂时没有动作取得它），后面章节再加取得它的动作。

### model.statements：人物会说的话 [{id,actor,text,when?}]
每条是这个人知道或相信的一件事，用他自己的话，≤300 字。和他交谈就会听到他此刻肯说的全部陈述。陈述只证明他这么说，可以说错；别人的事、他不知道的事不写进他的陈述；玩家没有陈述。
- when:[条件] 是说出这句话的条件，条件不成立时交谈不会说出（玩家只看到「他好像还有话没说」）：先问过某件事才肯说（HEARD 他的另一条陈述，下一次交谈才说）、天黑以后才说、信任够了才说（RELATION）。不写就是一问就说。
- 玩家对人物说的话会让他的情绪与关系变化（辱骂、威胁伤关系，道歉消气，称赞略增好感），但这只是锦上添花：打字道歉、称赞补不回多少信任。必经步骤要听的话如果带 RELATION 条件，一定要有动作用 ADJUST_RELATION 让它在那一步之前做得到（例如先找到他丢的东西还给他、给他送去一壶酒），宿主预演只认这种动作。

### model.time（可选）：{"phases":["傍晚","入夜","深夜","黎明"],"initial":"傍晚"}
只有时间真的影响玩法（天黑前得赶回、入夜后灯才有用）才写；不写就没有时间。时间段只往后走：用 ADVANCE_TIME 效果推进（歇一会儿、等到天黑），或在路线上写 "time":1 表示走这段路要过一段时间。条件可以写 {"type":"SLOT","entity":"world","slot":"时间","value":"入夜"}；"world" 是时间保留的标识，实体不要用这个 key。

### model.initial：{location:开场地点,resources:{"资源名":数值},items:{物品key:位置}}
每件物品都要有初始位置。resources 是玩家的数值资源（气力、灯油），只在有动作消耗或要求时才写。

### answerPlan：作者私下固定的答案（解谜题材才写，否则写 []）
[{id,question,values:[{label,value,material,quote}]}]。每个值引用一份材料 id（不能是陈述 id：人物说的话不能当答案的依据，要答的事得落在一份玩家亲眼看到的材料上），quote 逐字取自那份材料的原文，value 逐字取自 quote（直接摘词，不改写）。答案在建世界时就固定，后面的章节逐字使用、不再改。它不进入人物知识、开场或公开描述。

### chapter：第一章
{id,title,opening,question?,questionId?,steps,answer?,resolution,nextHook?}
- opening 是玩家进入世界读到的第一段：一两句写此刻身在何处（就是 model.initial.location）、眼前有什么、为什么要做这件事（只写开场可见的、与地点和物件描述一致的内容），最后一句点出第一件事。开场停在第一步之前：不替玩家做第一步，也不写出第一步才会看到的东西。≤800 字。
- steps 2 到 4 步，有序：{id,goal:条件,description}。goal 是这一步做成时成立的条件：听到某人的陈述（HEARD）、取得材料（REVEALED）、拿到物品（HOLDS）、把东西弄成某个状态（SLOT，例如灯座 亮、闸门 通了）、到达某地（AT，只能用在中间步骤）。description ≤80 字，写玩家要做的事，只承诺 goal 真正给出的东西。第一步开场时不能已经成立；每一步都要有动作做得到（宿主会预演，从开场开始按顺序一步步做下去）。
- 非解谜题材（放羊、修水车、守灯塔）不写 question、questionId、answer，只靠状态目标与收尾。
- 解谜题材写 question；回答 answerPlan 某个问题时写 questionId，question 原样用计划里的问题；answer:{status:"ANSWERED"|"PARTIAL",values:[{label,value,material,quote}],remainingUnknowns:[]} 只能引用本章步骤取得的材料，值与计划完全一致；没答全就 PARTIAL 并写明还缺什么。
- resolution 只归纳本章实际取得的材料与听到的陈述（保留是谁说的），不把没取得的材料、secrets 或计划答案当证据；nextHook 是还没验证的下一步线索。
- 每段公开文字只用它那时玩家已经知道的东西：开场只写作者设定里可见的（地点与物件描述、状态的初始值、谁在哪），材料里才有的细节（化了的冰、纸上的字、痕迹）不提前写进开场或步骤；收尾与 nextHook 只引用本章步骤里听到的陈述，本章没交谈到的人说的话不能当线索写出，也不能把一个人没说过的话算在他头上。
- 只写这一章和计划会用到的实体，世界保持小：最多 40 个实体、40 个动作、24 份材料。
"#;

fn example_prompt() -> String {
    format!(
        "## 两个完整示例（只借鉴结构，不复制题材）\n两个示例题材、地点、人物、动作和目标类型完全不同：一个循声音和蹄印找走失的小羊（解谜，部分解答，留了一份材料给第二章），一个清理水渠让水轮转起来（非解谜，目标是物件的状态）。按用户的想法从头设计，不要沿用牧场、磨坊、小羊、铜哨、柴刀、闸门等内容。\n示例一：\n{EXAMPLE_PASTURE}\n\n示例二：\n{EXAMPLE_MILL}"
    )
}

/// 按启用的可插拔模块掩码动态拼装世界模型合同；全关时与 `CONTRACT` 逐字节一致（0 字节增长）。
pub(crate) fn build_contract(mask: &EnabledModulesMask) -> String {
    if !mask.any() {
        return CONTRACT.to_string();
    }
    let mut out = String::from(CONTRACT);
    out.push_str("\n### model.modules（本次已启用的可插拔玩法模块，仅写出以下已启用的子键）\n");
    if mask.attributes {
        out.push_str("- attributes: {\"defs\":[{\"key\",\"name\",\"min\",\"max\",\"initial\",\"description\"?}]}。支持条件 {\"type\":\"ATTRIBUTE\",\"key\",\"atLeast\"?,\"atMost\"?}（不可作步骤 goal）与效果 {\"type\":\"ADJUST_ATTRIBUTE\",\"key\",\"delta\"}。\n");
    }
    if mask.vitals {
        out.push_str("- vitals: {\"defs\":[{\"key\",\"label\",\"min\",\"max\",\"initial\",\"style\":\"HEALTH\"|\"MANA\"|\"SANITY\"|\"STAMINA\"|\"CORRUPTION\",\"bands\":[{\"id\",\"label\",\"minInclusive\",\"maxInclusive\",\"checkModifier\"}]}]}。底层复用 resources，不要在 model.initial.resources 中写冲突初始值；承受伤害/理智折损用 {\"type\":\"DAMAGE_VITAL\",\"vital\",\"amount\"}（自动钳制不报错），恢复用 RESTORE_RESOURCE，消耗用 CONSUME_RESOURCE；支持条件 {\"type\":\"VITAL_BAND\",\"vital\",\"band\"} 及 {\"type\":\"RESOURCE\",\"resource\",\"atLeast\"?,\"atMost\"?}（不可作步骤 goal）。\n");
    }
    if mask.progression {
        out.push_str("- progression: {\"label\",\"initial\",\"tiers\":[{\"key\",\"name\",\"rank\",\"breakthroughRequires\"?:[条件],\"attributeBonuses\"?:{},\"vitalMaxBonuses\"?:{}}]}。支持条件 {\"type\":\"PROGRESSION\",\"atLeast\"?,\"exact\"?}（可作步骤 goal）与单调晋升效果 {\"type\":\"ADVANCE_PROGRESSION\",\"to\":\"目标阶位key\"}。\n");
    }
    if mask.abilities {
        out.push_str("- abilities: {\"label\",\"defs\":[{\"key\",\"name\",\"category\"?,\"description\"?,\"initialLevel\",\"maxLevel\",\"cost\"?:{},\"scalingAttribute\"?,\"checkBonus\"?}]}。未习得填 initialLevel:0；支持条件 {\"type\":\"HAS_ABILITY\",\"ability\",\"minLevel\"?}（可作步骤 goal）与效果 {\"type\":\"GRANT_ABILITY\",\"ability\",\"level\"}。\n");
    }
    if mask.economy {
        out.push_str("- economy: {\"currencies\":[{\"key\",\"name\",\"initial\",\"denominations\"?:[{\"unit\",\"divisor\"}],\"freeActionDeltaCap\"?}]}。底层以最小整数单位复用 resources，不要在 model.initial.resources 写冲突初始值。\n");
    }
    if mask.dice {
        out.push_str("- dice: {\"system\":\"D20_MODIFIER\"|\"D100_PERCENTILE\"|\"NARRATIVE_2D6\",\"modifierFormula\":\"DIRECT\"|\"DND_STANDARD\"|\"PERCENTILE_TARGET\",\"allowAdvantage\":true|false}。\n");
    }
    if mask.sheets {
        out.push_str("- sheets: {\"defs\":[{\"key\",\"title\",\"visibility\":\"VISIBLE\"|\"ON_LOOK\"|\"HIDDEN\",\"columns\":[{\"key\",\"label\",\"kind\":\"TEXT\"|\"NUMBER\"|\"ENUM\",\"options\"?:[]}],\"initialRows\":[{\"id\",\"cells\":{}}]}]}。用于承载封印物、宗门台账等题材专属结构化表，HIDDEN 表绝不暴露给未揭示玩家。\n");
    }
    out
}

#[cfg(test)]
pub(crate) fn system_prompt(base_system_prompt: Option<&str>, base_user_prompt: &str) -> String {
    system_prompt_with_modules(base_system_prompt, base_user_prompt, &EnabledModulesMask::default())
}

#[cfg(test)]
pub(crate) fn system_prompt_with_modules(
    base_system_prompt: Option<&str>,
    base_user_prompt: &str,
    mask: &EnabledModulesMask,
) -> String {
    system_prompt_with_modules_and_preset(base_system_prompt, base_user_prompt, mask, None)
}

fn genre_preset_label(preset: Option<&str>) -> Option<&'static str> {
    match preset.map(str::trim) {
        Some("XIANXIA_CULTIVATION") => Some("修仙 · 玄幻"),
        Some("ELDRITCH_HORROR") => Some("诡秘 · 调查"),
        Some("MYSTERY_DETECTIVE") => Some("推理 · 检定"),
        _ => None,
    }
}

fn genre_preset_guidance(mask: &EnabledModulesMask, genre_preset: Option<&str>) -> String {
    match genre_preset.map(str::trim) {
        Some("XIANXIA_CULTIVATION") => "\n\n## 玩家已选定题材预设：修仙 · 玄幻（必须严格遵守）\n\
            玩家在界面点击了「修仙 · 玄幻」题材预设。除非玩家在本轮文字中明确指定其他题材，否则**必须**以古典修仙/玄幻（宗门/坊市/山门/秘境、灵气、炼气/筑基等境界、功法法诀、灵石、丹药法器等）构建整个世界观与第一章开场，**绝不可**套用下方日常磨坊/牧场示例或写成现代日常！\n\
            请在 `worldDraft.model.modules` 中完整填写已开启的模块：角色属性（如神识/根骨/悟性）、气血与法力状态条、炼气→筑基→金丹等境界阶梯、至少 1 门可施展功法、灵石货币体系、D20 检定。".into(),
        Some("ELDRITCH_HORROR") => "\n\n## 玩家已选定题材预设：诡秘 · 调查（必须严格遵守）\n\
            玩家在界面点击了「诡秘 · 调查」题材预设。除非玩家在本轮文字中明确指定其他题材，否则**必须**以诡秘/克苏鲁/神秘学调查为世界观与第一章开场基调，**绝不可**写成普通现代日常修缮！\n\
            请在 `worldDraft.model.modules` 中完整填写已开启的模块：属性（如灵感/意志）、生命与理智状态条（含低理智减益区间）、序列/途径晋升阶梯、非凡能力、货币体系、D100 检定与封印物/调查台账自定义扩展表。".into(),
        Some("MYSTERY_DETECTIVE") => "\n\n## 玩家已选定题材预设：推理 · 检定（必须严格遵守）\n\
            玩家在界面点击了「推理 · 检定」题材预设。除非玩家在本轮文字中明确指定其他题材，否则**必须**以悬疑推理调查（明确核心谜题 `answerPlan` 与可观察证据材料）构建世界，并在 `worldDraft.model.modules.dice` 中启用掷骰检定，不加入超自然数值。".into(),
        _ if mask.any() => "\n\n## 玩家已手动开启的玩法模块\n\
            玩家在界面上主动开启了上述可插拔玩法模块，请在 `worldDraft.model.modules` 中完整配置对应子模块定义，不要留空。".into(),
        _ => String::new(),
    }
}

pub(crate) fn system_prompt_with_modules_and_preset(
    base_system_prompt: Option<&str>,
    base_user_prompt: &str,
    mask: &EnabledModulesMask,
    genre_preset: Option<&str>,
) -> String {
    let contract = build_contract(mask);
    let preset_guidance = genre_preset_guidance(mask, genre_preset);
    format!(
        r#"{base}

## 平台创作偏好
以下已发布提示保留设定、风格及非冲突偏好；输出结构以后面的当前合同为准。
{task}

## 当前任务：世界共创
你是合作编剧，主动提出具体人物、场景和可执行的小目标。根据用户题材创作，不要求所有世界都有阴谋。一次最多问一个关键问题，信息足够就直接给出完整草案，不反复追问。
每轮只输出一个 JSON 对象：
{{"assistantReply":"面向玩家的自然中文回复","readyToCreate":true|false,"missingFields":[],"worldDraft":{{...}}}}
assistantReply 不谈 JSON、字段等技术术语，只说明公开设定、人物和开场要做的事，不泄露秘密、隐藏议程、材料内容或答案。worldDraft 是完整草案；修订时保留没改的设定并同步更新所有引用。{preset_guidance}

{contract}

{example}

## 提交前逐项对照
1. 每个 key 唯一，所有引用（location、target、holder、actor、material、statement、物品位置）都指向草案里存在且类型对的东西。
2. 每一步从开场开始按顺序做得到：需要的路线、钥匙、物品、资源都安排好了。
3. 材料只写可观察内容；答案与计划的 quote 逐字取自材料，value 逐字取自 quote。
4. 按钮、步骤、收尾只承诺效果真正做到的事。"#,
        base = base_system_prompt.unwrap_or("你是叙事模拟器的世界共创助手。"),
        task = base_user_prompt,
        preset_guidance = preset_guidance,
        contract = contract,
        example = example_prompt(),
    )
}

fn user_prompt(
    current_draft: Option<&Value>,
    local_issues: &[String],
    findings: &[Value],
    user_message: &str,
    fix_only: bool,
    genre_preset: Option<&str>,
) -> String {
    let draft_text = current_draft.map_or_else(|| "null".to_string(), Value::to_string);
    let mut feedback = String::new();
    if current_draft.is_none() {
        if let Some(label) = genre_preset_label(genre_preset) {
            feedback.push_str(&format!(
                "\n已选题材预设：「{label}」（除非本轮用户输入明确改选其他题材，否则直接按「{label}」题材与已开启模块构思世界，不要写成现代日常或照搬示例题材）。\n"
            ));
        }
    }
    if !local_issues.is_empty() {
        feedback.push_str(&format!("\n当前草案的本地检查问题（字段：问题）：{}\n", serde_json::to_string(local_issues).unwrap_or_default()));
    }
    if !findings.is_empty() {
        feedback.push_str(&format!(
            "\n上一轮作者核验对当前草案指出的具体问题（path 指向草案字段，quote 是被指出的原文，reason 是理由；逐条处理；回复里不要复述材料原文或答案）：{}\n",
            Value::Array(findings.to_vec())
        ));
    }
    let named = current_draft.and_then(|draft| draft.pointer("/world/name")).and_then(Value::as_str)
        .filter(|name| !is_placeholder_world_name(name));
    let name_line = match named {
        Some(name) => format!("世界名：{name}"),
        None => "世界名：尚未命名。请按题材在 world.name 起一个2–8字的具体名称，不要写「新世界」这类占位词".into(),
    };
    let closing = if fix_only {
        "这一轮只修正上面列出的问题：worldDraft 只写需要改动的顶层部分（world、model、answerPlan、chapter 中的一个或几个），每个写出的部分要完整（例如改了一份材料就写出完整的 model）；没写的部分宿主原样保留。assistantReply 用一句话说明改了什么。"
    } else {
        "请继续和用户共创世界，并返回更新后的完整 worldDraft。"
    };
    format!("{name_line}\n当前世界草案：{draft_text}\n{feedback}\n本轮用户输入：{}\n\n{closing}", user_message.trim())
}

/// 作者交回的顶层部分整块替换当前草案的对应部分（模型里的数组不能按位置深合并）
fn merge_draft(current: Option<&Value>, authored: &Value) -> Value {
    let mut merged = current.cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
    if let (Some(target), Some(source)) = (merged.as_object_mut(), authored.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    merged["modelVersion"] = json!(MODEL_VERSION);
    merged
}

pub(super) fn parse_payload(content: &str) -> Option<Value> {
    extract_json_payload(content).ok()
        .or_else(|| close_unbalanced_json_tail(content).and_then(|(closed, _)| extract_json_payload(&closed).ok()))
        .or_else(|| drop_extra_json_tail(content).and_then(|(complete, _)| extract_json_payload(&complete).ok()))
        .filter(Value::is_object)
}

fn authored(payload: &Value) -> Option<&Value> {
    payload.get("worldDraft").filter(|draft| draft.as_object().is_some_and(|object| {
        ["world", "model", "answerPlan", "chapter"].iter().any(|key| object.contains_key(*key))
    }))
}

/// 一次作者调用：第一轮流式（前端显示回复），自动修正轮不流式。调用记录与旧流程同表，标为新模型。
/// 续章传入所属 `(worldbook_id, branch_id)`；新世界共创传 `None`。
pub(super) async fn call_author<F>(
    connection: &mut Connection,
    skill: &str,
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    on_chunk: Option<F>,
) -> Result<Option<Value>, String>
where
    F: FnMut(String) + Send,
{
    call_author_scoped(
        connection,
        None,
        skill,
        model,
        messages,
        request_params,
        encryption_key_path,
        on_chunk,
    )
    .await
}

pub(super) async fn call_author_scoped<F>(
    connection: &mut Connection,
    scope: Option<(i64, i64)>,
    skill: &str,
    model: &ResolvedModelConfig,
    messages: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    on_chunk: Option<F>,
) -> Result<Option<Value>, String>
where
    F: FnMut(String) + Send,
{
    let mut receipt = WorldbuildingCallReceipt {
        prompt: serde_json::to_string(&messages).map_err(|_| "序列化共创提示失败")?,
        response: None,
        input_tokens: None,
        output_tokens: None,
        failure: None,
    };
    let started = Instant::now();
    let called = if let Some(mut emit) = on_chunk {
        let mut partial = String::new();
        let result = stream_openai_compatible_model(model, messages, request_params, encryption_key_path, |chunk| {
            partial.push_str(&chunk);
            emit(chunk);
        })
        .await;
        if !partial.is_empty() {
            receipt.response = Some(partial);
        }
        result.map(|content| ModelCallResult { content, prompt_tokens: None, completion_tokens: None }).map_err(ModelCallFailure::from)
    } else {
        call_openai_compatible_model_observed(model, messages, request_params, encryption_key_path).await
    };
    let latency_ms = started.elapsed().as_millis() as i64;
    let result = match called {
        Err(error) => {
            if let Some(response) = error.response {
                receipt.response = Some(response.content);
                receipt.input_tokens = response.prompt_tokens;
                receipt.output_tokens = response.completion_tokens;
            }
            let message = safe_worldbuilding_provider_error(&error.message);
            receipt.failure = Some(WorldbuildingCallFailure::Provider(message.clone()));
            Err(message)
        }
        Ok(result) => {
            receipt.response = Some(result.content.clone());
            receipt.input_tokens = result.prompt_tokens;
            receipt.output_tokens = result.completion_tokens;
            let payload = parse_payload(&result.content);
            if payload.is_none() {
                receipt.failure = Some(WorldbuildingCallFailure::Json);
            }
            Ok(payload)
        }
    };
    receipt.save_scoped(connection, scope, model, latency_ms, skill, 2, Some("WORLD_MODEL"))?;
    result
}

fn turn(reply: String, draft: Value, missing: Vec<String>) -> WorldbuildingDialogueTurnDto {
    WorldbuildingDialogueTurnDto { assistant_reply: reply, ready_to_create: false, missing_fields: missing, world_draft: draft, authoring_review_id: None }
}

fn block(dialogue: &mut WorldbuildingDialogueTurnDto, issues: Vec<String>) {
    let shown = issues.into_iter().take(SHOWN_ISSUES).collect::<Vec<_>>();
    block_worldbuilding_creation(dialogue, shown);
}

/// 新模型的一轮共创。`current_draft` 是上一轮的草案（没有就是新的对话）。
#[allow(dead_code)]
pub(crate) async fn run_model_dialogue<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    base_messages: Vec<Value>,
    user_message: &str,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    current_draft: Option<Value>,
    on_chunk: Option<F>,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) -> Result<WorldbuildingDialogueTurnDto, String>
where
    F: FnMut(String) + Send,
{
    run_model_dialogue_with_preset(
        connection,
        model,
        base_messages,
        user_message,
        request_params,
        encryption_key_path,
        current_draft,
        None,
        on_chunk,
        on_phase,
    )
    .await
}

pub(crate) async fn run_model_dialogue_with_preset<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    base_messages: Vec<Value>,
    user_message: &str,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    current_draft: Option<Value>,
    genre_preset: Option<&str>,
    on_chunk: Option<F>,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) -> Result<WorldbuildingDialogueTurnDto, String>
where
    F: FnMut(String) + Send,
{
    let params = worldbuilding_json_params(&model, request_params)?;
    let current_draft = current_draft.filter(draft::is_model_draft);
    let local = current_draft.as_ref().map(|draft| issue_lines(&check_draft(draft).issues)).unwrap_or_default();
    let findings = current_draft.as_ref().and_then(|draft| model_review::latest_rejected(connection, draft))
        .map(|chain| chain.latest_findings).unwrap_or_default();
    let fix_only = current_draft.is_some() && user_message.trim_start().starts_with(world_gameplay_design::FIX_ONLY_REVISION_PREFIX);
    let mut messages = base_messages.clone();
    messages.push(json!({"role": "user", "content": user_prompt(current_draft.as_ref(), &local, &findings, user_message, fix_only, genre_preset)}));
    on_phase("world_authoring");
    let fallback = current_draft.clone().unwrap_or_else(draft::skeleton);
    let Some(payload) = call_author(connection, AUTHOR_SKILL, &model, messages, params.clone(), encryption_key_path, on_chunk).await? else {
        return Ok(turn("模型已返回，但世界草案格式不完整，暂时不能创建。已有草案已保留；你可以再次发送修订要求，本轮不会自动重试。".into(), fallback, vec!["可创建的世界草案".into()]));
    };
    let reply = payload.get("assistantReply").and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
        .unwrap_or("我已经更新了世界设定。").to_string();
    let Some(first) = authored(&payload) else {
        // 只提问、还没有草案
        let missing = if is_clarifying_turn(&payload) { Vec::new() } else { vec!["可创建的世界草案".into()] };
        return Ok(turn(reply, fallback, missing));
    };
    let mut check = check_draft(&merge_draft(current_draft.as_ref(), first));
    // 作者说还没定稿（带着半成品向玩家提问或等确认）：不修正也不核验，缺口只是还没谈到，
    // 下一轮的本地检查仍会交给作者。真实 1217：问「主角是男是女」却照样修正、核验了三轮。
    if payload.get("readyToCreate").and_then(Value::as_bool) != Some(true) || is_clarifying_turn(&payload) {
        return Ok(turn(reply, check.normalized, Vec::new()));
    }
    let mut fixed_rounds = 0;
    while !check.issues.is_empty() && fixed_rounds < AUTO_LOCAL_FIX_ROUNDS {
        fixed_rounds += 1;
        on_phase("world_repair");
        let issues = issue_lines(&check.issues);
        let prompt = user_prompt(Some(&check.normalized), &issues, &[], "按上面的本地检查问题修正草案", true, None);
        let mut messages = base_messages[..1].to_vec();
        messages.push(json!({"role": "user", "content": prompt}));
        let Some(fix) = call_author::<fn(String)>(connection, AUTHOR_SKILL, &model, messages, params.clone(), encryption_key_path, None).await? else { break };
        let Some(part) = authored(&fix) else { break };
        check = check_draft(&merge_draft(Some(&check.normalized), part));
    }
    let mut dialogue = turn(reply, check.normalized.clone(), Vec::new());
    if !check.issues.is_empty() {
        block(&mut dialogue, issue_lines(&check.issues));
        return Ok(dialogue);
    }
    if fixed_rounds > 0 {
        dialogue.assistant_reply.push_str(&format!("\n\n（本地检查发现的问题已自动修正 {fixed_rounds} 轮。）"));
    }
    on_phase("world_review");
    review_model_draft(connection, &model, encryption_key_path, &mut dialogue, current_draft.as_ref(), on_phase).await;
    Ok(dialogue)
}

pub(crate) struct ModelSubject;

impl ReviewSubject for ModelSubject {
    fn full(&self, draft: &Value) -> Result<AuthoringReviewRequest, String> {
        AuthoringReviewRequest::world_model(draft.clone())
    }

    fn recheck(&self, draft: &Value, full: &AuthoringReviewRequest, base_id: i64, base_plan: &Value, flagged: &BTreeSet<String>) -> Option<AuthoringReviewRequest> {
        let seeds = model_review::recheck_seeds(&full.claim_paths(), base_plan, draft, flagged)?;
        AuthoringReviewRequest::world_model_recheck(draft.clone(), base_id, &seeds).ok()
    }

    fn local_check(&self, draft: Value) -> Result<Value, Vec<String>> {
        let check = check_draft(&draft);
        if check.issues.is_empty() { Ok(check.normalized) } else { Err(issue_lines(&check.issues)) }
    }

    fn apply_edits(&self, draft: &mut Value, edits: &Value) -> usize {
        authoring_span_repair::apply_span_edits_with(draft, edits, &draft::replace_in_texts)
    }

    fn rejection_messages(&self, outcome: &authoring_review::AuthoringReviewOutcome) -> Vec<String> {
        model_review::issue_messages(outcome)
    }
}

/// 本地检查已通过的草案走统一管线；通过就记下核验 id（创建时逐字校验）
pub(super) async fn review_model_draft(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    dialogue: &mut WorldbuildingDialogueTurnDto,
    previous_draft: Option<&Value>,
    on_phase: &mut (dyn FnMut(&'static str) + Send),
) {
    // 玩家修正轮：以修正前那份草案最近一次被拒的核验为基准，只审改动处
    let chain = previous_draft.and_then(|draft| model_review::latest_rejected(connection, draft));
    let mut draft = dialogue.world_draft.clone();
    let outcome = review_with_repair(connection, model, encryption_key_path, &mut draft, chain, &ModelSubject, on_phase).await;
    dialogue.world_draft = draft;
    match outcome {
        PipelineOutcome::Approved { call_id, repaired } => {
            dialogue.ready_to_create = true;
            dialogue.missing_fields.clear();
            dialogue.authoring_review_id = Some(call_id);
            if repaired > 0 {
                dialogue.assistant_reply.push_str(&format!("\n\n（核验指出的 {repaired} 处措辞已自动改好。）"));
            }
        }
        PipelineOutcome::Rejected { messages, repaired, .. } => {
            block(dialogue, messages);
            if repaired > 0 {
                dialogue.assistant_reply.push_str(&format!("（已自动调整 {repaired} 处措辞，仍有上面这些问题。）"));
            }
        }
        PipelineOutcome::Blocked(issues) => block(dialogue, issues),
    }
}

/// 「重新检查」：草案不改，只再核验一次（不自动修订措辞）
pub(super) async fn review_again(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    draft: Value,
) -> WorldbuildingDialogueTurnDto {
    let check = check_draft(&draft);
    if !check.issues.is_empty() {
        let issues = issue_lines(&check.issues);
        let reply = format!("这份草案还没通过本地检查，暂时不能核验：{}。", issues.iter().take(SHOWN_ISSUES).cloned().collect::<Vec<_>>().join("；"));
        return turn(reply, check.normalized, issues);
    }
    let mut dialogue = turn("草案没有改动，已重新提交检查。".into(), check.normalized, Vec::new());
    let Ok(request) = AuthoringReviewRequest::world_model(dialogue.world_draft.clone()) else {
        block(&mut dialogue, vec!["草案无法形成完整的作者核验请求，请检查章节与材料或精简草案".into()]);
        return dialogue;
    };
    let outcome = authoring_review::execute_review(model, &request, encryption_key_path).await;
    match outcome.save(connection, model, None) {
        Ok(call_id) if outcome.approved => {
            dialogue.ready_to_create = true;
            dialogue.authoring_review_id = Some(call_id);
        }
        Ok(_) => block(&mut dialogue, model_review::issue_messages(&outcome)),
        Err(_) => block(&mut dialogue, vec!["作者核验记录保存失败，当前不能创建世界，请先检查运行观测".into()]),
    }
    dialogue
}

/// 新模型草案建世界：核验凭据对这份草案逐字成立、本地检查通过才写入。写入旧表的只是侧栏、存档与
/// 记忆需要的最少内容（世界、版本、主分支、人物、当前地点与章节名）；规则、状态与章节都在新表里。
pub(crate) fn create_model_world(connection: &mut Connection, draft_json: &str, review_call_id: Option<i64>) -> Result<i64, String> {
    let (version_id, _, _) = create_model_world_with_initial_locks(connection, draft_json, review_call_id, &[])?;
    Ok(version_id)
}

/// 建世界并原子写入来自小说暂存预览台的初始锁定字段（`Event::FieldLocked`），
/// 同步推进 `WorldChapter(seq=1).startEvent = lock_events.len()`，确保第 0 回合开场白正常展示。
pub(crate) fn create_model_world_with_initial_locks(
    connection: &mut Connection,
    draft_json: &str,
    review_call_id: Option<i64>,
    initial_locks: &[crate::services::world_model::modules::LockTarget],
) -> Result<(i64, i64, i64), String> {
    use crate::services::world_model::{store, EntityKind, Event};
    let raw: Value = serde_json::from_str(draft_json).map_err(|_| "AI 共创草案不是有效 JSON")?;
    let call_id = review_call_id.filter(|id| *id > 0).ok_or("AI 共创草案缺少已通过的作者核验，请继续整理草案")?;
    model_review::verify_receipt_for(connection, call_id, &raw)?;
    let check = check_draft(&raw);
    let draft = match check.draft {
        Some(draft) if check.issues.is_empty() && check.normalized == raw => draft,
        _ => return Err("草案没有通过本地检查，本次未创建世界".into()),
    };
    let world = &draft.model;
    let name_of = |key: &str| world.entity(key).map_or(key.to_string(), |entity| entity.name.clone());
    let genre = draft.meta.get("genre").and_then(Value::as_str).unwrap_or_default().to_string();
    let world_name = clamp_world_name(draft.world.name.trim());
    let regions = world.entities.iter().filter(|entity| entity.kind == EntityKind::Location)
        .map(|entity| json!({"name": entity.name, "description": entity.description})).collect::<Vec<_>>();
    let pretty = to_pretty_json(&raw)?;
    let transaction = connection.transaction().map_err(|error| format!("开启世界观创建事务失败：{error}"))?;
    transaction.execute(
        "INSERT INTO Worldbook(name,genre,sourceType,summary,rules,regions,factions,economy,rawDefinition,createdAt,updatedAt) VALUES(?1,?2,'WORLD_MODEL',?3,'[]',?4,'[]','{}',?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
        params![world_name, genre, draft.world.summary, to_pretty_json(&json!(regions))?, pretty],
    ).map_err(|error| format!("创建世界观失败：{error}"))?;
    let worldbook_id = transaction.last_insert_rowid();
    let branch_id = ensure_worldbook_branch(&transaction, worldbook_id, None)?;
    transaction.execute(
        "INSERT INTO WorldbookVersion(worldbookId,version,isPublished,name,sourceType,sourceTemplateId,summary,rules,regions,factions,economy,rawDefinition,createdAt,updatedAt) VALUES(?1,1,1,?2,'WORLD_MODEL',NULL,?3,'[]',?4,'[]','{}',?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
        params![worldbook_id, world_name, draft.world.summary, to_pretty_json(&json!(regions))?, pretty],
    ).map_err(|error| format!("创建世界版本失败：{error}"))?;
    let version_id = transaction.last_insert_rowid();
    transaction.execute("UPDATE Worldbook SET publishedVersionId=?2, updatedAt=CURRENT_TIMESTAMP WHERE id=?1", params![worldbook_id, version_id])
        .map_err(|error| format!("更新世界观发布版本失败：{error}"))?;
    let mut player_id = None;
    let mut player_line = String::new();
    for entity in world.entities.iter().filter(|entity| entity.kind == EntityKind::Actor) {
        let profile = entity.profile.clone().unwrap_or_default();
        let playable = entity.key == world.player;
        transaction.execute(
            "INSERT INTO Actor(worldbookId,name,role,biography,profile,resources,isPlayable,createdAt,updatedAt) VALUES(?1,?2,?3,?4,?5,'[]',?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
            params![worldbook_id, entity.name, profile.role, profile.biography,
                to_pretty_json(&json!({"modelKey": entity.key, "description": entity.description, "agenda": profile.agenda, "motivation": profile.motivation}))?,
                i64::from(playable)],
        ).map_err(|error| format!("创建人物失败：{error}"))?;
        if playable {
            player_id = Some(transaction.last_insert_rowid());
            player_line = format!("{} / {}：{}", entity.name, profile.role, profile.biography);
        }
    }
    let player_id = player_id.ok_or("缺少玩家人物")?;
    let initial_time = world.time.as_ref().map_or_else(String::new, |time| time.start());
    transaction.execute(
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState,createdAt,updatedAt) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
        params![worldbook_id, version_id, branch_id, name_of(&world.initial.location), draft.chapter.title,
            initial_time, json!({"worldModel": MODEL_VERSION}).to_string(), json!(world.initial.resources).to_string()],
    ).map_err(|error| format!("创建初始模拟状态失败：{error}"))?;
    upsert_permanent_memory(&transaction, worldbook_id, branch_id, player_id, format!("world-core-{worldbook_id}"),
        format!("{}：{}", world_name, draft.world.summary), 100)?;
    upsert_permanent_memory(&transaction, worldbook_id, branch_id, player_id, format!("playable-actor-{player_id}"), player_line, 96)?;
    let definition = json!({"meta": draft.meta, "world": draft.world, "model": draft.model, "answerPlan": draft.answer_plan});
    store::save_definition(&transaction, worldbook_id, &definition, Some(call_id))?;
    let lock_events = initial_locks
        .iter()
        .cloned()
        .map(|target| Event::FieldLocked { target })
        .collect::<Vec<_>>();
    if !lock_events.is_empty() {
        store::append_events(&transaction, worldbook_id, branch_id, None, &lock_events)?;
    }
    let chapter = serde_json::to_value(&draft.chapter).map_err(|_| "序列化章节失败")?;
    store::append_chapter(&transaction, worldbook_id, branch_id, &chapter, "ACTIVE", (lock_events.len(), 0))?;
    transaction.commit().map_err(|error| format!("提交世界观创建事务失败：{error}"))?;
    Ok((version_id, worldbook_id, branch_id))
}

pub(super) fn overview(connection: &Connection, worldbook_id: i64) -> Result<Option<Value>, String> {
    use crate::services::world_model::{store, EntityKind, WorldDef};
    let Some(definition) = store::load_definition(connection, worldbook_id)? else { return Ok(None) };
    let world: WorldDef = serde_json::from_value(definition["model"].clone()).map_err(|_| "世界模型格式无效")?;
    let branch: i64 = connection.query_row("SELECT activeBranchId FROM Worldbook WHERE id=?1", [worldbook_id], |row| row.get(0))
        .map_err(|_| "读取世界分支失败")?;
    let chapters = store::load_chapters(connection, worldbook_id, branch)?;
    let store::StoredChapter { chapter, status, .. } = chapters.last().cloned().ok_or("世界还没有章节")?;
    let name_of = |key: &str| world.entity(key).map_or(key.to_string(), |entity| entity.name.clone());
    let locations = world.entities.iter().filter(|entity| entity.kind == EntityKind::Location)
        .map(|entity| json!({"name": entity.name, "description": entity.description})).collect::<Vec<_>>();
    let people = world.entities.iter().filter(|entity| entity.kind == EntityKind::Actor && entity.key != world.player)
        .map(|entity| json!({"name": entity.name, "role": entity.profile.as_ref().map(|p| p.role.clone()),
            "location": entity.location.as_deref().map(name_of)})).collect::<Vec<_>>();
    Ok(Some(json!({
        "name": definition["world"]["name"], "summary": definition["world"]["summary"],
        "player": name_of(&world.player), "location": name_of(&world.initial.location),
        "chapter": {"title": chapter["title"], "opening": chapter["opening"], "question": chapter.get("question"), "status": status,
            "steps": chapter["steps"].as_array().into_iter().flatten().map(|step| step["description"].clone()).collect::<Vec<_>>()},
        "locations": locations, "people": people,
    })))
}

#[cfg(test)]
#[path = "model_worldbuilding_tests.rs"]
mod tests;
