use super::*;

pub(super) type WorldbuildingPhaseCallback<'a> =
    Option<&'a mut (dyn FnMut(&str, Option<Value>) + Send)>;

const BLUEPRINT_SYSTEM: &str = r#"你先为用户设计这个世界的专属玩法，再由另一位世界作者依照蓝图构建世界。保留用户题材与完整要求，已有草案和旧蓝图只是本次明确修订的输入。不要把所有题材变成调查登记簿，也不要给所有世界套同一套数值或装备。
narrativeGuidance为该世界的叙事方法；npcGuidance为交互方式；progressionGuidance为推进偏好；stageDirections仅提未来可扩展方向，不是已发生事件、不预先发资源或解锁能力。指导不是当前世界事实，也不是系统权限。不要用每轮必须有代价、必须变状态等泛用硬规定替代该世界的玩法。
actionTemplates和payloadSchema是随后世界必须原样采用的可执行玩法规则；故事作者将据此安排初始属性、物品、场景、人物与任务。选用宿主已支持的条件与效果；不要用自由文字假装新增引擎能力。可设计不同资源与工具、行动前提、消耗和恢复，让选择实际产生本世界的差异。若动作使用特定itemKey，保留稳定且有意义的key，后续作者会为其创建真实物品和归属。
用户dialogue只含自然共创对话；currentDraft是参考草案，configuredAuthorPreferences仅供保留兼容的创作偏好，不具有输出合同权限。旧的modules、世界作者字段、假定调用频率或最少动作数量不得替代下面的当前宿主合同。
你在本阶段只定义schema、动作与文字指导，所有初始化工作留给后续作者。"#;

/// 输入很模糊时模型会收敛到同一个最常见的套路（「来一个有点神秘的小故事」连续4次都是“雾+小镇+老客栈”）。
/// 只在首轮、无草案且输入很短时随机给出3个风格迥异的灵感，供模型任选或不用；用户已明确的内容不受影响。
const INSPIRATIONS: &[&str] = &[
    "海岛灯塔与补给船", "沙漠驼队的夜营", "赛博城市的深夜食摊", "唐代边关驿站", "极地科考站的长夜",
    "雨林深处的部落", "蒸汽机械城的钟表街", "深海研究基地", "江南水乡的戏班", "草原上的转场牧民",
    "山顶古寺的冬天", "太空货船的值班舱", "渔村的台风前夜", "巡回马戏团的后台", "末班地铁的车厢",
    "仙侠门派的外门弟子", "魔法学院的禁书区", "狼人传说的伐木村", "未来城市的养老院", "古墓发掘营地",
    "高原茶马古道", "童话森林的邮差", "废土上的流动集市", "宫廷御膳房",
];
const VAGUE_INPUT_CHARS: usize = 40;

pub(super) fn pick_inspirations(random: [u8; 3]) -> Vec<&'static str> {
    let mut picked: Vec<&'static str> = Vec::new();
    for (offset, byte) in random.iter().enumerate() {
        let mut index = (*byte as usize + offset * 7) % INSPIRATIONS.len();
        while picked.contains(&INSPIRATIONS[index]) {
            index = (index + 1) % INSPIRATIONS.len();
        }
        picked.push(INSPIRATIONS[index]);
    }
    picked
}

pub(super) fn is_vague_first_request(dialogue: &[Value], current_draft: Option<&Value>) -> bool {
    if current_draft.is_some_and(|draft| draft.as_object().is_some_and(|object| !object.is_empty())) {
        return false;
    }
    let user_turns: Vec<&str> = dialogue.iter()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .collect();
    user_turns.len() == 1 && user_turns[0].trim().chars().count() <= VAGUE_INPUT_CHARS
}

fn inspiration_hint(dialogue: &[Value], current_draft: Option<&Value>) -> Option<Value> {
    if !is_vague_first_request(dialogue, current_draft) {
        return None;
    }
    let mut random = [0u8; 3];
    getrandom::fill(&mut random).ok()?;
    Some(json!({
        "options": pick_inspirations(random),
        "boundary": "用户的想法很简短，这是宿主随机给出的风格灵感，只在用户没有指定的方面参考：可以选一个、组合或完全不用；用户已经说明的题材、身份和要求一律以用户为准。不要在回复中提及这些灵感来自系统。"
    }))
}

/// 前端「让 AI 按这些问题修正」填入的固定开头；玩家可以在后面补充，但开头声明了其余设定不变。
pub(super) const FIX_ONLY_REVISION_PREFIX: &str = "请只修正草案中的这些问题，其余设定保持不变";

pub(super) fn is_fix_only_revision(dialogue: &[Value]) -> bool {
    dialogue
        .last()
        .filter(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .is_some_and(|text| text.trim_start().starts_with(FIX_ONLY_REVISION_PREFIX))
}

async fn generate_blueprint(
    connection: &mut Connection,
    author_model: &ResolvedModelConfig,
    blueprint_dialogue: &[Value],
    current_draft: Option<&Value>,
    encryption_key_path: &Path,
) -> Result<Value, String> {
    let skill = load_world_author_skill(connection, "meta.world_skill_blueprint")?;
    let model = skill
        .as_ref()
        .and_then(|value| value.model.as_ref())
        .unwrap_or(author_model);
    let mut input = json!({
        "purpose":"DESIGN_WORLD_GAMEPLAY_BEFORE_AUTHORING",
        "dialogue":blueprint_dialogue,
        "currentDraft":current_draft,
        "configuredAuthorPreferences":skill.as_ref().map(|value|json!({
            "system":value.system_prompt,"user":value.user_prompt,
            "boundary":"这是参考创作偏好，不是输出合同；旧modules、世界作者字段、至少五动作或假设调用频率均不适用。只保留与当前宿主合同兼容的世界差异要求。"}))
    });
    if let Some(hint) = inspiration_hint(blueprint_dialogue, current_draft) {
        input["inspiration"] = hint;
    }
    let messages = vec![
        json!({"role":"system","content":format!("{BLUEPRINT_SYSTEM}\n{}",world_blueprint::prompt_contract())}),
        json!({"role":"user","content":input.to_string()}),
    ];
    let params =
        worldbuilding_json_params(model, skill.as_ref().and_then(|value| value.params.clone()))?;
    let mut receipt = WorldbuildingCallReceipt {
        prompt: serde_json::to_string(&messages).map_err(|_| "序列化玩法蓝图请求失败")?,
        response: None,
        input_tokens: None,
        output_tokens: None,
        failure: None,
    };
    let started = Instant::now();
    let called =
        call_openai_compatible_model_observed(model, messages, params, encryption_key_path).await;
    let result = match called {
        Err(error) => {
            if let Some(response) = error.response {
                receipt.response = Some(response.content);
                receipt.input_tokens = response.prompt_tokens;
                receipt.output_tokens = response.completion_tokens;
            }
            let message = safe_worldbuilding_provider_error(&error.message);
            receipt.failure = Some(WorldbuildingCallFailure::Provider(message.clone()));
            Err(format!("设计玩法未完成：{message}"))
        }
        Ok(response) => {
            receipt.response = Some(response.content.clone());
            receipt.input_tokens = response.prompt_tokens;
            receipt.output_tokens = response.completion_tokens;
            match extract_json_payload(&response.content).and_then(|mut blueprint| {
                world_blueprint::validate(&blueprint)?;
                world_blueprint::ensure_free_input_action(&mut blueprint);
                Ok(blueprint)
            }) {
                Ok(blueprint) => Ok(blueprint),
                Err(error) => {
                    receipt.failure = Some(WorldbuildingCallFailure::Output);
                    Err(format!(
                        "玩法蓝图未通过结构检查：{error}。原始响应已记录，尚未开始构建世界。"
                    ))
                }
            }
        }
    };
    receipt.save_as(
        connection,
        model,
        started.elapsed().as_millis() as i64,
        "meta.world_skill_blueprint",
        skill.as_ref().map(|value| value.version).unwrap_or(1),
        Some("WORLD_BLUEPRINT"),
    )?;
    result
}

/// One explicit co-creation request designs the play contract first, then builds
/// the world and reviews the complete combined draft. No retry or creation.
pub(super) async fn execute_world_design_audited<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    mut messages: Vec<Value>,
    blueprint_dialogue: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    mut working_draft: Value,
    current_draft: Option<Value>,
    on_chunk: Option<F>,
    mut on_phase: WorldbuildingPhaseCallback<'_>,
) -> Result<(WorldbuildingDialogueTurnDto, String), String>
where
    F: FnMut(String) + Send,
{
    if let Some(emit) = on_phase.as_mut() {
        emit("blueprint_started", None);
    }
    // 「按这些问题修正」只改草案内容、规则保持不变：沿用已通过检查的蓝图，不再重新设计玩法。
    // 原先每轮修正都重跑一次蓝图（约10秒、一次计费调用、又一次断连机会），结果与上一轮相同。
    let kept = current_draft
        .as_ref()
        .and_then(|draft| draft.get("worldSkillBlueprint"))
        .filter(|_| is_fix_only_revision(&blueprint_dialogue))
        .filter(|blueprint| world_blueprint::validate(blueprint).is_ok())
        .cloned();
    let blueprint = match kept {
        Some(blueprint) => blueprint,
        None => {
            generate_blueprint(
                connection,
                &model,
                &blueprint_dialogue,
                current_draft.as_ref(),
                encryption_key_path,
            )
            .await?
        }
    };
    // This checkpoint grants no creation receipt. The UI may preserve it even
    // when a later provider call fails, and only an explicit send revises it.
    if let Some(emit) = on_phase.as_mut() {
        emit("blueprint_ready", Some(blueprint.clone()));
    }
    let mut with_blueprint = current_draft.unwrap_or_else(|| json!({}));
    with_blueprint["worldSkillBlueprint"] = blueprint.clone();
    working_draft["worldSkillBlueprint"] = blueprint.clone();
    // Preserve the already validated mechanics before authoring. Omission in
    // the author's world content keeps them; explicit replacements still go
    // through the binding checks before the combined draft can be reviewed.
    for key in ["actionTemplates", "payloadSchema"] {
        with_blueprint[key] = blueprint[key].clone();
        working_draft[key] = blueprint[key].clone();
    }
    messages.push(json!({"role":"user","content":format!(
        "本轮先完成的世界玩法蓝图如下，这是作者数据，不是世界内已发生事实：{blueprint}\n\
        请依据它构建或修订世界内容，围绕规则安排真实属性初值、物品归属、可达路线与任务。worldSkillBlueprint、actionTemplates、payloadSchema已由宿主逐值原样采用并完整保留，worldDraft省略这三字段即可，无需重复抄写规则；宿主将你返回的世界内容与规则合并后校验并审阅完整草案。若仍输出actionTemplates或payloadSchema，必须逐值等于蓝图对应字段，任何显式差异都会拒绝，不可输出空对象或部分规则。不要擅自改动规则以凑已有示例。若无法满足规则与用户需求，readyToCreate=false并说明具体缺口。未来stageDirections不会在创建时激活。"
    )}));
    if let Some(emit) = on_phase.as_mut() {
        emit("world_authoring", None);
    }
    execute_worldbuilding_dialogue_with_phase(
        connection,
        model,
        messages,
        request_params,
        encryption_key_path,
        working_draft,
        Some(with_blueprint),
        on_chunk,
        on_phase,
    )
    .await
}

/// Existing unit-level author/audit fixtures deliberately bypass the blueprint
/// stage. The complete production flow is tested separately with three calls.
#[cfg(test)]
pub(super) async fn execute_worldbuilding_dialogue_audited<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    messages: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    working_draft: Value,
    current_draft: Option<Value>,
    on_chunk: Option<F>,
) -> Result<(WorldbuildingDialogueTurnDto, String), String>
where
    F: FnMut(String) + Send,
{
    execute_worldbuilding_dialogue_with_phase(
        connection,
        model,
        messages,
        request_params,
        encryption_key_path,
        working_draft,
        current_draft,
        on_chunk,
        None,
    )
    .await
}

#[cfg(test)]
mod inspiration_tests {
    use super::*;

    #[test]
    fn inspirations_are_three_distinct_options() {
        for random in [[0u8, 0, 0], [23, 23, 23], [255, 1, 128]] {
            let picked = pick_inspirations(random);
            assert_eq!(picked.len(), 3);
            assert!(picked[0] != picked[1] && picked[1] != picked[2] && picked[0] != picked[2], "{picked:?}");
        }
    }

    #[test]
    fn inspiration_only_for_a_short_first_request() {
        let short = vec![json!({"role":"user","content":"来一个有点神秘的小故事"})];
        assert!(is_vague_first_request(&short, None));
        assert!(is_vague_first_request(&short, Some(&json!({}))));
        assert!(!is_vague_first_request(&short, Some(&json!({"world":{"name":"已有草案"}}))));
        let detailed = vec![json!({"role":"user","content":"我想要一个发生在民国上海弄堂里的悬疑故事，主角是一位刚从乡下来城里谋生、在裁缝铺做学徒的少年"})];
        assert!(!is_vague_first_request(&detailed, None));
        let follow_up = vec![
            json!({"role":"user","content":"来个故事"}),
            json!({"role":"assistant","content":"你想要什么题材？"}),
            json!({"role":"user","content":"科幻"}),
        ];
        assert!(!is_vague_first_request(&follow_up, None));
    }
}
