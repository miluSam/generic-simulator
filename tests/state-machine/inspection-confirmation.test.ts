import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ActionInputFeedback } from "@app/components/ActionMatchPanel";
import { prepareSceneSubmission } from "@core/state-machine/interaction-inference";
import { currentObjectiveActions, inspectionInputOptions, prepareInspectionSubmission, singleInspectionInputOption, type StoryJournal } from "@core/state-machine/play-feedback";
import type { InteractionAction, SceneInteractionModel } from "../../app/tauri/types";

// Public action shapes captured in the real warehouse acceptance: recall and
// generic observation share observe, but only inspect names the physical site.
function fixture() {
  const action = (id: string, label: string, kind: string, intent = "observe"): InteractionAction => ({ id, label, kind, intent,
    difficulty: "低", available: true, reasons: [] });
  const model: SceneInteractionModel = { worldbookId: 3, branchId: 38, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location: { entityType: "LOCATION", entityKey: "warehouse", name: "堤岸仓库", status: "ACTIVE", summary: null, payload: {} },
    visibleActors: [], activeEvents: [], exits: [], usableItems: [], actionGroups: [
      { targetType: "SELF", targetKey: "warehouse", targetName: "堤岸仓库", actions: [action("observe", "观察四周", "SELF"), action("recall", "翻看随身档案", "SELF"), action("dialogue", "自由交谈", "SELF", "dialogue")] },
      { targetType: "LOCATION", targetKey: "warehouse", targetName: "堤岸仓库", actions: [action("inspect", "检查堤岸仓库", "INTERACT")] },
    ] };
  const journal: StoryJournal = { completed: [], current: { key: "records", name: "检查堤岸仓库的交接记录", completed: 0, total: 1, resolution: null,
    objectives: [{ id: "inspect-records", kind: "INSPECT", targetKey: "warehouse", description: "在堤岸仓库检查靠门铁皮柜里的交接记录。",
      status: "next", heardClue: null, actionExcerpt: null, source: null, observedFinding: null }] } };
  return { model, journal };
}

describe("explicit investigation input confirmation", () => {
  it("keeps an unrecognized ledger request separate from manually choosing the standard investigation", () => {
    const { model, journal } = fixture();
    const input = "翻到接收簿七月十二日那一行，看看日期、收件编号、书名、件数和送件人分别写了什么。";
    const prepared = prepareSceneSubmission({ input, model });
    // The final 么 is currently parsed as a question marker. Preserve that
    // conservative outcome while explaining uncertainty, not a user mistake.
    expect(prepared).toEqual({ status: "blocked", message: "这句话是否现在执行尚不明确；否定、询问或假设不会直接触发行动。" });
    if (prepared.status === "ready") throw new Error("Unrecognized input must not be submitted");
    const feedback = renderToStaticMarkup(createElement(ActionInputFeedback, prepared));
    expect(feedback).toContain("系统尚不能确定这段输入的执行意图"); expect(feedback).toContain("尚未执行");
    expect(feedback).toContain("否定、询问或假设不会直接触发行动");
    expect(inspectionInputOptions(input, journal, model)).toEqual([]);
    const actions = currentObjectiveActions(journal, model);
    expect(actions).toHaveLength(1);
    expect(prepareSceneSubmission({ input, model, interaction: actions[0] })).toMatchObject({ status: "ready", submission: {
      actionId: "inspect", targetEntityType: "LOCATION", targetEntityKey: "warehouse", customInput: null,
    } });
  });

  it("offers the real reading-room investigation with the complete location-first request and limits", () => {
    const { model, journal } = fixture();
    model.location!.name = "阅览间"; model.actionGroups[1].targetName = "阅览间";
    model.actionGroups[1].actions[0].label = "检查阅览间";
    const input = "  在阅览间翻看登记册里的相关栏目，只核对记载，不替模糊的字迹补上结论。\n";
    // The added grammar is an explicit confirmation offer, never automatic
    // conversion into a location action or removal of limiting clauses.
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { actionId: null } });
    const view = { headNodeId: 353, sceneVersion: 8 };
    const option = singleInspectionInputOption(inspectionInputOptions(input, journal, model, view));
    expect(option?.action.id).toBe("inspect");
    expect(prepareInspectionSubmission({ input, model, journal, option: option!, view })).toMatchObject({ status: "ready", submission: {
      actionId: "inspect", targetEntityType: "LOCATION", targetEntityKey: "warehouse", customInput: input,
    } });
    const changed = input.replace("不替", "替");
    expect(prepareInspectionSubmission({ input: changed, model, journal, option: option!, view }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input, model, interaction: option! })).toMatchObject({ status: "ready", submission: { customInput: null } });
    expect(inspectionInputOptions("在阅览间翻看登记册，仅核对相关的栏目，不拿走物品。", journal, model)).toHaveLength(1);
  });

  it.each([
    "在旧码头翻看登记册，只核对记载", "在阅览间门口翻看登记册，只核对记载",
    "在阅览间不要翻看登记册", "不要在阅览间翻看登记册", "在阅览间翻看登记册可以吗", "在阅览间翻看登记册是否有用",
    "如果在阅览间翻看登记册，只核对记载", "在阅览间翻看登记册，然后取走页片", "在阅览间翻看登记册，修复字迹",
    "在阅览间翻看登记册并修理设备", "在阅览间翻看登记册，只核对记载并打开柜门", "在阅览间翻看登记册，取走记录但不破坏",
    "在阅览间翻看登记册，核对记载", "在阅览间翻看登记册，只核对设备电量", "在阅览间翻看登记册，不取走但修复记录",
  ])("does not reinterpret another place, non-execution or additional operation: %s", input => {
    const { model, journal } = fixture(); model.location!.name = "阅览间";
    model.exits.push({ ...model.location!, entityKey: "pier", name: "旧码头" });
    expect(inspectionInputOptions(input, journal, model)).toEqual([]);
  });

  it("does not choose between identically named locations or infer a place from a substring", () => {
    const { model, journal } = fixture(); model.location!.name = "阅览间";
    const input = "在阅览间翻看登记册，只核对记载，不取走物品。";
    model.exits.push({ ...model.location!, entityKey: "other-reading-room" });
    expect(inspectionInputOptions(input, journal, model)).toEqual([]);
    model.exits = [];
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "locked-reading-room", targetName: "阅览间", actions: [] });
    expect(inspectionInputOptions(input, journal, model)).toEqual([]);
    model.actionGroups.pop(); model.location!.name = "东侧阅览间";
    expect(inspectionInputOptions(input, journal, model)).toEqual([]);
  });

  it("uses the unique investigation offer for the main send action without dropping the original limits", () => {
    const { model, journal } = fixture();
    const input = "  核对交接记录，不取走物品。\n";
    const view = { headNodeId: 267, sceneVersion: 4 };
    // The old ordinary-send route had no physical action, although the goal
    // already provided a legitimate investigation that the player can confirm.
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { actionId: null } });
    const primary = singleInspectionInputOption(inspectionInputOptions(input, journal, model, view));
    expect(primary).not.toBeNull();
    expect(prepareInspectionSubmission({ input, model, journal, option: primary!, view: { ...view } }))
      .toMatchObject({ status: "ready", submission: { mode: "CHOICE", actionId: "inspect",
        targetEntityType: "LOCATION", targetEntityKey: "warehouse", customInput: input } });
  });

  it("does not pick a first investigation or silently discard an unavailable alternative", () => {
    const { model, journal } = fixture();
    const input = "核对交接记录";
    model.actionGroups[1].actions.push({ ...model.actionGroups[1].actions[0], id: "inspect-carefully", label: "仔细调查堤岸仓库" });
    const options = inspectionInputOptions(input, journal, model);
    expect(options).toHaveLength(2);
    expect(singleInspectionInputOption(options)).toBeNull();
    expect(singleInspectionInputOption([...options].reverse())).toBeNull();
    expect(singleInspectionInputOption([{ ...options[0], action: { ...options[0].action, available: false } }])).toBeNull();
    expect(singleInspectionInputOption([])).toBeNull();
  });

  it("expires a loaded confirmation after a new node or scene refresh while allowing an unchanged render", () => {
    const { model, journal } = fixture();
    const input = "检查交接记录，不要取走物品";
    const view = { headNodeId: 267, sceneVersion: 4 };
    expect(inspectionInputOptions(input, journal, model, { headNodeId: null, sceneVersion: 4 })).toEqual([]);
    const option = singleInspectionInputOption(inspectionInputOptions(input, journal, model, view))!;
    expect(prepareInspectionSubmission({ input, model, journal, option, view: { ...view } }).status).toBe("ready");
    for (const changedView of [{ headNodeId: null, sceneVersion: 4 }, { headNodeId: 268, sceneVersion: 4 }, { headNodeId: 267, sceneVersion: 5 }, undefined]) {
      expect(prepareInspectionSubmission({ input, model, journal, option, view: changedView })).toMatchObject({ status: "blocked" });
    }
    const refreshed = singleInspectionInputOption(inspectionInputOptions(input, journal, model, { headNodeId: 268, sceneVersion: 5 }))!;
    expect(prepareInspectionSubmission({ input, model, journal, option: refreshed, view: { headNodeId: 268, sceneVersion: 5 } }).status).toBe("ready");
  });

  it.each(["检查交接记录", "  检查交接记录，不要取走物品。\n", "检查交接记录，不移动地点，也不使用物品", "核对交接记录，到此为止"]) (
    "retains the original focus and limits only after explicit confirmation: %s", (input) => {
      const { model, journal } = fixture();
      const ordinary = prepareSceneSubmission({ input, model });
      if (ordinary.status === "ready") expect(ordinary.submission.actionId).toBeNull();
      const options = inspectionInputOptions(input, journal, model);
      expect(options).toHaveLength(1);
      expect(prepareInspectionSubmission({ input, journal, model, option: options[0] })).toMatchObject({ status: "ready", submission: {
        mode: "CHOICE", actionId: "inspect", targetEntityType: "LOCATION", targetEntityKey: "warehouse", customInput: input,
      } });
      expect(prepareSceneSubmission({ input, model, interaction: options[0] })).toMatchObject({ status: "ready", submission: { customInput: null } });
    },
  );

  it.each(["不要检查交接记录", "能否检查交接记录", "检查交接记录吗", "如果检查交接记录", "‘检查交接记录’", "检查交接记录，然后拿走物品",
    "检查交接记录，打开柜门", "检查交接记录，不取走物品但打开柜门", "检查交接记录后前往码头", "检查交接记录之前先问叶岚"]) (
    "does not offer consent for a denial, question, hypothetical or additional positive step: %s", (input) => {
      const { model, journal } = fixture();
      expect(inspectionInputOptions(input, journal, model)).toEqual([]);
      expect(singleInspectionInputOption(inspectionInputOptions(input, journal, model))).toBeNull();
    },
  );

  it("keeps generic observation usable without recommending recall for the objective", () => {
    const { model, journal } = fixture();
    expect(currentObjectiveActions(journal, model).map((item) => item.action.id)).toEqual(["inspect"]);
    expect(prepareSceneSubmission({ input: "翻看随身档案", model })).toMatchObject({ status: "ready", submission: { actionId: "recall", targetEntityType: null } });
    expect(inspectionInputOptions("翻看随身档案", journal, model)).toEqual([]);
    expect(inspectionInputOptions("检查堤岸仓库", journal, model)).toEqual([]); // Already explicitly bound.
    expect(inspectionInputOptions("观察周围", journal, model).map((item) => item.action.id)).toEqual(["inspect"]);
    const input = "观察四周";
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { actionId: "observe", targetEntityType: null } });
    const option = inspectionInputOptions(input, journal, model)[0];
    expect(prepareInspectionSubmission({ input, journal, model, option })).toMatchObject({ status: "ready", submission: { actionId: "inspect", targetEntityType: "LOCATION", customInput: input } });
  });

  it("revalidates input, branch, current objective, target and action availability at confirmation", () => {
    const input = "检查交接记录";
    const initial = fixture();
    const option = inspectionInputOptions(input, initial.journal, initial.model)[0];
    for (const mutate of [
      (value: ReturnType<typeof fixture>) => { value.model.branchId++; },
      (value: ReturnType<typeof fixture>) => { value.model.worldbookId++; },
      (value: ReturnType<typeof fixture>) => { value.journal.current!.objectives[0].id = "next"; },
      (value: ReturnType<typeof fixture>) => { value.journal.current!.objectives[0].status = "completed"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].available = false; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].targetKey = "other"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].id = "other-action"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].intent = "use_item"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].label = "更改后的调查"; },
      (value: ReturnType<typeof fixture>) => { value.model.mode = "STORY_LOCKED"; },
      (value: ReturnType<typeof fixture>) => { value.model.freeInputAllowed = false; },
    ]) {
      const value = fixture(); mutate(value);
      expect(prepareInspectionSubmission({ input, ...value, option }).status).toBe("blocked");
    }
    expect(prepareInspectionSubmission({ input: "检查另一份记录", ...initial, option }).status).toBe("blocked");
    initial.model.actionGroups.pop();
    expect(inspectionInputOptions(input, initial.journal, initial.model)).toEqual([]);
  });

  it("does not spend the current step on what a later step looks at", () => {
    // 真实夜航渡：当前要翻票根，玩家写「看看皮箱的锁扣」，结果给出了票根的材料
    const { model, journal } = fixture();
    journal.current!.objectives.push({ id: "inspect-box", kind: "INSPECT", targetKey: "warehouse", description: "看看门边那只木箱的封条。",
      status: "pending", heardClue: null, actionExcerpt: null, source: null, observedFinding: null });
    expect(inspectionInputOptions("我蹲下来，仔细看看木箱的封条", journal, model)).toEqual([]);
    // 说的是眼前这一步的东西照常调查；「翻一翻」也算
    expect(inspectionInputOptions("我翻一翻铁皮柜里的交接记录", journal, model).map((option) => option.action.id)).toEqual(["inspect"]);
  });


  it("looks at the objects the current step itself names, even when they are carried", () => {
    // 真实白鸥角灯塔第二章：这一步是「查看工具间里的擦镜布和灯油罐」，两件都在背包里；
    // 玩家写「我看看桌上的擦镜布和灯油罐」原先什么都匹配不上
    const { model, journal } = fixture();
    journal.current!.objectives[0].description = "查看堤岸仓库里的擦镜布和灯油罐。";
    for (const [key, name] of [["cloth", "擦镜布"], ["oil", "灯油罐"], ["log", "灯塔日志"]]) {
      model.usableItems.push({ entityType: "ITEM", entityKey: key, name, status: "ACTIVE", summary: null, payload: {} });
      model.actionGroups.push({ targetType: "ITEM", targetKey: key, targetName: name, actions: [
        { id: `inspect_${key}`, label: `查看${name}的已有资料`, kind: "ITEM", intent: "recall", difficulty: "低", available: true, reasons: [] }] });
    }
    for (const input of ["我看看桌上的擦镜布和灯油罐", "仔细查看擦镜布"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    // 这一步没写的物件仍不借道调查
    expect(inspectionInputOptions("看看灯塔日志", journal, model)).toEqual([]);
  });

  it("lets the player open what the current step names before looking inside", () => {
    // 真实白鸥角灯塔第三章：这一步是「拉开工作台抽屉，查看里面的纸边和墨痕」
    const { model, journal } = fixture();
    journal.current!.objectives[0].description = "拉开工作台抽屉，查看里面的纸边和墨痕。";
    for (const input of ["我拉开工作台的抽屉，看看里面有什么", "拉开工作台抽屉，仔细查看纸边"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    // 这一步没写要打开的东西，不算
    expect(inspectionInputOptions("我推开窗户，看看外面有什么", journal, model)).toEqual([]);
  });

  it("understands looking at something phrased with 把", () => {
    // 真实白鸥角灯塔第三章：「我蹲下来，把木箱底下那堆旧纸翻一翻」当成普通旁白，这一步没完成
    const { model, journal } = fixture();
    journal.current!.objectives[0].description = "翻看堤岸仓库里堆着的旧纸。";
    for (const input of ["我蹲下来，把木箱底下那堆旧纸翻一翻", "把那堆旧纸仔细看看"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    for (const input of ["别把旧纸翻一翻", "把旧纸搬走"]) expect(inspectionInputOptions(input, journal, model), input).toEqual([]);
  });

  it("treats turning to a page or spreading something out as getting ready to look", () => {
    // 真实白鸥角灯塔第五章：「我把日志翻到缺页那里，仔细看看两边的纸页和装订缝」交给了普通旁白，这一步没完成
    const { model, journal } = fixture();
    journal.current!.objectives[0].description = "查看缺页两旁的纸页和装订缝。";
    for (const input of ["我把日志翻到缺页那里，仔细看看两边的纸页和装订缝", "把日志摊开，看看装订缝"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    expect(inspectionInputOptions("我把日志撕下来，看看装订缝", journal, model)).toEqual([]);
  });
  it("never redirects another named person, object or place into the current goal", () => {
    const { model, journal } = fixture();
    model.exits.push({ entityType: "LOCATION", entityKey: "pier", name: "旧码头", status: "LOCKED", summary: null, payload: {} });
    model.visibleActors.push({ entityType: "ACTOR", entityKey: "yelan", name: "叶岚", status: "ACTIVE", summary: null, payload: {} });
    for (const input of ["检查旧码头的交接记录", "检查叶岚的记录", "叶岚，检查交接记录"]) expect(inspectionInputOptions(input, journal, model)).toEqual([]);
    // 挪近的小句点名了别处，也不能借道调查
    expect(inspectionInputOptions("走到旧码头边，仔细看看铁皮柜", journal, model)).toEqual([]);
  });

  it("lets the player step closer and bend down before looking", () => {
    // 真实茶馆世界：「我走到柜台边，弯下腰仔细看看里侧摆壶的那块地方」只能「查看行动选项」
    const { model, journal } = fixture();
    for (const input of ["我走到铁皮柜边，弯下腰仔细看看里面的交接记录", "蹲下身看看靠门铁皮柜", "凑近些仔细查看铁皮柜里的记录"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    // 站在别处门口看当前地点里的东西（真实茶馆世界：茶库门在天井）：不是要进去
    model.exits.push({ entityType: "LOCATION", entityKey: "pier", name: "旧码头", status: "ACTIVE", summary: null, payload: {} });
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "pier", targetName: "旧码头", actions: [
      { id: "travel_pier", label: "前往旧码头", kind: "LOCATION", intent: "travel", difficulty: "低", available: true, reasons: [] }] });
    const doorway = "我走到旧码头门口，凑近些看看门上的锁和门框";
    expect(inspectionInputOptions(doorway, journal, model).map((option) => option.action.id)).toEqual(["inspect"]);
    expect(prepareSceneSubmission({ input: doorway, model })).not.toMatchObject({ submission: { actionId: "travel_pier" } });
    expect(prepareSceneSubmission({ input: "我走到旧码头", model })).toMatchObject({ submission: { actionId: "travel_pier" } });
    // 第四章：单独成句的蹲下、「看看…有什么」、拿相邻地点当方位
    for (const input of ["我蹲下身，仔细看看靠旧码头那面墙根的地面", "我弯下腰，看看铁皮柜底下有什么", "看看靠旧码头那边的铁皮柜里有些什么东西",
      "我顺着堤岸仓库走了几步，看看铁皮柜和门边都留下了什么", "往里走了两步，查看铁皮柜",
      "我走到门后墙角，蹲下来看看铁皮柜上都沾了些什么", "我抬头看看旧码头门上方那块铁皮柜铭牌"]) {
      expect(inspectionInputOptions(input, journal, model).map((option) => option.action.id), input).toEqual(["inspect"]);
    }
    // 「旧码头里」才是别处；真正的提问仍不确认
    for (const input of ["看看旧码头里的记录", "铁皮柜里有什么？", "我弯下腰，能看看铁皮柜吗？"]) {
      expect(inspectionInputOptions(input, journal, model), input).toEqual([]);
    }
    // 挪近之后还要再做别的事，仍不确认
    expect(inspectionInputOptions("我走到铁皮柜边，看看记录，然后去问叶岚", journal, model)).toEqual([]);
  });
});
