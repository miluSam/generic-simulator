use super::*;
use crate::services::world_model::tests::lighthouse;

fn chapter(value: Value) -> Chapter {
    let mut base = json!({"id": "ch1", "title": "点灯", "opening": "傍晚，灯室还暗着。", "resolution": "灯亮了。", "steps": []});
    for (key, item) in value.as_object().unwrap() {
        base[key] = item.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn step(id: &str, goal: Value, description: &str) -> Value {
    json!({"id": id, "goal": goal, "description": description})
}

fn fields(issues: &[Issue]) -> Vec<&str> {
    issues.iter().map(|issue| issue.field.as_str()).collect()
}

#[test]
fn a_non_mystery_chapter_can_make_lighting_the_lamp_its_goal() {
    // 不是解谜：没有问题和答案，步骤是走到灯室、擦净透镜、点亮灯后看到光柱
    let world = lighthouse();
    let state = WorldState::initial(&world);
    let chapter = chapter(json!({"steps": [
        step("go", json!({"type": "AT", "location": "lamproom"}), "上灯室"),
        step("wipe", json!({"type": "SLOT", "entity": "lens", "slot": "surface", "value": "擦净"}), "把透镜擦干净"),
        step("light", json!({"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}), "把灯点亮")]}));
    assert_eq!(validate(&world, &state, &chapter), vec![]);
    let plans = simulate(&extended_world(&world, &chapter.additions), &state, &chapter.steps).unwrap();
    assert_eq!(plans, vec![vec!["go-lamp".to_string()], vec!["wipe".into()], vec!["light".into()]]);
}

#[test]
fn a_mystery_chapter_answers_from_a_material_it_earns() {
    let world = lighthouse();
    let state = WorldState::initial(&world);
    let chapter = chapter(json!({
        "question": "木箱底下压着什么？",
        "steps": [
            step("key", json!({"type": "HOLDS", "item": "key"}), "找到储藏室的钥匙"),
            step("store", json!({"type": "AT", "location": "storeroom"}), "进储藏室"),
            step("box", json!({"type": "REVEALED", "material": "stub-note"}), "翻翻木箱底下")],
        "answer": {"status": "ANSWERED", "values": [{"label": "纸角上的日期", "value": "三月十七", "material": "stub-note", "quote": "能认出「三月十七」"}]}}));
    assert_eq!(validate(&world, &state, &chapter), vec![]);
    // 拿钥匙要先翻抽屉吗？不用：钥匙在抽屉里，人在工具间就能拿；开门再进去
    let plans = simulate(&extended_world(&world, &chapter.additions), &state, &chapter.steps).unwrap();
    assert_eq!(plans[0], vec!["take-key".to_string()]);
    assert_eq!(plans[1], vec!["unlock-store".to_string(), "go-store".into()]);
}

#[test]
fn this_weeks_problems_are_caught_with_what_to_change() {
    let world = lighthouse();
    let state = WorldState::initial(&world);
    // 物品既在身上又被章节放到别处
    let twice = chapter(json!({"steps": [step("go", json!({"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}), "点灯")],
        "additions": {"items": {"cloth": {"type": "AT", "key": "lamproom"}}}}));
    let issues = validate(&world, &state, &twice);
    assert!(issues.iter().any(|i| i.field == "additions.items.cloth" && i.message.contains("擦镜布」已经有位置")), "{issues:?}");
    // 最后一步只是到达
    let arrive = chapter(json!({"steps": [step("go", json!({"type": "AT", "location": "lamproom"}), "上灯室")]}));
    assert_eq!(fields(&validate(&world, &state, &arrive)), ["steps[0].goal"]);
    // 没有任何动作能让它成立（没人能把油槽弄空）
    let impossible = chapter(json!({"steps": [step("empty", json!({"type": "SLOT", "entity": "tank", "slot": "level", "value": "空"}), "把油用光")]}));
    assert!(validate(&world, &state, &impossible)[0].message.contains("没有任何动作能让「油槽的level为「空」」成立"));
    // 引用不存在的材料
    let missing = chapter(json!({"steps": [step("x", json!({"type": "REVEALED", "material": "ghost"}), "找东西")]}));
    assert!(validate(&world, &state, &missing)[0].message.contains("材料「ghost」不存在"));
    // 答案的引文不在材料原文里、值不在引文里、有答案没问题、标完整却列着未知
    let answer = chapter(json!({"steps": [step("box", json!({"type": "REVEALED", "material": "stub-note"}), "翻翻木箱底下")],
        "answer": {"status": "ANSWERED", "remainingUnknowns": ["是谁撕的"], "values": [
            {"label": "日期", "value": "三月十七", "material": "stub-note", "quote": "字迹是鲁伯的"},
            {"label": "日期", "value": "三月十八", "material": "stub-note", "quote": "能认出「三月十七」"}]}}));
    let found = fields(&validate(&world, &state, &answer)).into_iter().map(str::to_string).collect::<Vec<_>>();
    assert!(found.contains(&"answer".into()) && found.contains(&"answer.status".into())
        && found.contains(&"answer.values[0].quote".into()) && found.contains(&"answer.values[1].value".into()), "{found:?}");
}

#[test]
fn unreachable_steps_say_which_action_cannot_be_done_and_why() {
    let world = lighthouse();
    // 灯油用光了：点不了灯
    let mut state = WorldState::initial(&world);
    state.resources.insert("灯油".into(), 0);
    let light = chapter(json!({"steps": [step("light", json!({"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}), "把灯点亮")]}));
    let issues = validate(&world, &state, &light);
    assert_eq!(fields(&issues), ["steps[0].goal"]);
    assert!(issues[0].message.contains("「点灯」此时做不了"), "{issues:?}");
    // 钥匙拿不到：进不了储藏室
    let mut locked = lighthouse();
    locked.actions.retain(|action| action.id != "take-key");
    let state = WorldState::initial(&locked);
    let store = chapter(json!({"steps": [step("box", json!({"type": "REVEALED", "material": "stub-note"}), "翻翻木箱底下")]}));
    let issues = validate(&locked, &state, &store);
    assert!(issues[0].message.contains("6 个动作内达不成") && issues[0].message.contains("「翻翻木箱底下」此时做不了：木箱不在这里"), "{issues:?}");
    // 第二步用掉了第一步之后的资源：先点亮，再要求它又是熄的再点一次
    let world = lighthouse();
    let state = WorldState::initial(&world);
    let twice = chapter(json!({"steps": [
        step("light", json!({"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}), "把灯点亮"),
        step("beam", json!({"type": "REVEALED", "material": "beam"}), "看清光柱")]}));
    let issues = validate(&world, &state, &twice);
    assert!(issues[0].message.contains("第 2 步「看清光柱」"), "{issues:?}");
}

#[test]
fn normalize_fixes_layout_slips_without_guessing() {
    let world = lighthouse();
    let state = WorldState::initial(&world);
    // 步骤与收尾写进 chapter 里、旧字段名、移动步骤漏写描述、可选字段写成 null
    let raw = json!({"id": "ch1", "title": "点灯", "prose": "傍晚，灯室还暗着。", "answer": null,
        "chapter": {"resolution": "灯亮了。", "objectives": [
            {"id": "go", "goal": {"type": "AT", "location": "lamproom"}},
            {"id": "light", "goal": {"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}, "description": "把灯点亮"}]}});
    let (value, fixes) = normalize(&world, &raw);
    assert_eq!(fixes, ["chapter.objectives 移到顶层", "chapter.resolution 移到顶层", "objectives 改名为 steps", "prose 改名为 opening", "第 1 步移动目标补上描述"]);
    let chapter: Chapter = serde_json::from_value(value).unwrap();
    assert_eq!(chapter.steps[0].description, "前往灯室");
    assert_eq!(validate(&world, &state, &chapter), vec![]);
    // 调查步骤漏写描述不替作者补
    let raw = json!({"id": "ch1", "title": "点灯", "opening": "x", "resolution": "y",
        "steps": [{"id": "light", "goal": {"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮"}}]});
    let (value, fixes) = normalize(&world, &raw);
    assert!(fixes.is_empty());
    assert!(value["steps"][0].get("description").is_none());
}

#[test]
fn chapter_additions_join_the_world_and_are_checked_with_it() {
    // 续章新增一个物件与材料：工具间墙上的记事板，看它就能取得材料
    let world = lighthouse();
    let state = WorldState::initial(&world);
    let board = chapter(json!({"steps": [step("board", json!({"type": "REVEALED", "material": "board-note"}), "看看门后的记事板")],
        "additions": {
            "entities": [{"key": "board", "kind": "FIXTURE", "name": "记事板", "location": "toolroom"}],
            "materials": [{"id": "board-note", "title": "记事板", "content": "铅笔写着最近几天的点灯时刻。", "holder": "board"}],
            "actions": [{"id": "look-board", "verb": "LOOK", "target": "board", "label": "看看记事板",
                         "effects": [{"type": "REVEAL", "material": "board-note"}]}]}}));
    assert_eq!(validate(&world, &state, &board), vec![]);
    // 新增物件放在不存在的地点
    let mut bad = board.clone();
    bad.additions.entities[0].location = Some("attic".into());
    assert_eq!(fields(&validate(&world, &state, &bad)), ["additions"]);
}
