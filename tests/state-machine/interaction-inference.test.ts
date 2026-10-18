import { describe, expect, it } from "vitest";
import { inferSceneInteraction, interactionEntityNames, prepareSceneSubmission } from "@core/state-machine/interaction-inference";
import type { InteractionAction, InteractionActionGroup, InteractionEntity, InteractionTargetType, NarrativeChoice, SceneInteractionModel } from "../../app/tauri/types";
import lockedLocationScene from "./fixtures/locked-location-scene.json";

function entity(type: InteractionTargetType, key: string, name: string, payload: unknown = {}): InteractionEntity {
  return { entityType: type, entityKey: key, name, summary: null, status: "ACTIVE", payload };
}

function action(intent: string, key: string, label: string, available = true): InteractionAction {
  return { id: `${intent}:${key}`, intent, label, available, kind: "INTERACT", difficulty: "低", reasons: available ? [] : ["当前事件禁止此行动"] };
}

function group(target: InteractionEntity, ...actions: InteractionAction[]): InteractionActionGroup {
  return { targetType: target.entityType as InteractionTargetType, targetKey: target.entityKey, targetName: target.name, actions };
}

function fixture(): SceneInteractionModel {
  const chen = entity("ACTOR", "chen", "老陈", { aliases: [" 陈叔 ", "陈叔", ""], nicknames: ["阿陈", 42], nickname: "陈哥", description: "老张" });
  const zhang = entity("ACTOR", "zhang", "张科长");
  const courtyard = entity("LOCATION", "yard", "院子");
  const smell = entity("TASK", "smell", "奇怪气味");
  const phone = entity("ITEM", "phone", "旧手机");
  return {
    worldbookId: 1, branchId: 1, mode: "FREE_ROAM", location: null,
    visibleActors: [chen, zhang], activeEvents: [smell], exits: [courtyard], usableItems: [phone],
    freeInputAllowed: true, lockedReason: null,
    actionGroups: [
      group(chen, action("talk", "chen", "询问老陈")),
      group(zhang, action("talk", "zhang", "询问张科长")),
      group(courtyard, action("travel", "yard", "前往院子")),
      group(smell, action("inspect_task", "smell", "调查奇怪气味")),
      group(phone, action("use_item", "phone", "使用旧手机")),
    ],
  };
}

describe("scene interaction inference", () => {
  it.each(["转头看看窗外", "看一看天花板", "观察窗边的光线"])(
    "lets casual looking at unmodelled surroundings through as ordinary narration: %s", (input) => {
      const model = fixture();
      expect(inferSceneInteraction(input, model)).toEqual({ status: "no-match" });
      expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { customInput: input } });
      expect(prepareSceneSubmission({ input, model })).not.toMatchObject({ submission: { actionId: expect.anything() } });
    },
  );

  it.each([
    ["调查保险箱", "blocked"], ["检查暗门", "blocked"], ["打开保险箱", "blocked"],
    ["不要看看窗外", "blocked"], ["看看窗外再去院子", "ambiguous"],
  ])("still requires a known target or a clear single action for %s", (input, status) => {
    expect(inferSceneInteraction(input, fixture()).status).toBe(status);
  });

  function observationScene() {
    const model = fixture();
    model.location = entity("LOCATION", "hall", "大厅", { alias: "接待厅" });
    model.actionGroups.push({ targetType: "SELF", targetKey: null, targetName: "自身", actions: [action("observe", "self", "观察当前地点")] });
    return model;
  }

  it.each(["观察周围", "检查这里", "看看四周", "我想查看一下现场", "现在请看一看当前地点吧", "调查大厅", "观察接待厅"]) (
    "binds %s to an existing current-scene SELF action without inventing a target", (input) => {
      const model = observationScene();
      expect(inferSceneInteraction(input, model)).toMatchObject({ status: "matched", group: { targetType: "SELF", targetKey: null }, action: { id: "observe:self" } });
      expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { actionId: "observe:self", targetEntityType: null, targetEntityKey: null, customInput: input } });
    },
  );

  it("uses the explicit location action before SELF and preserves its unavailable reason", () => {
    const model = observationScene();
    model.actionGroups.push(group(model.location!, action("inspect_location", "hall", "勘查大厅", false)));
    expect(inferSceneInteraction("观察大厅", model)).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "当前事件禁止此行动" });
    model.actionGroups.at(-1)!.actions[0].available = true;
    expect(inferSceneInteraction("查看大厅", model)).toMatchObject({ status: "matched", action: { id: "inspect_location:hall" } });
    expect(inferSceneInteraction("观察周围", model).status).toBe("ambiguous");
    model.actionGroups.reverse();
    expect(inferSceneInteraction("观察周围", model).status).toBe("ambiguous");
  });

  it("does not invent an observation or bypass its availability and scene lock", () => {
    const model = observationScene();
    model.actionGroups.at(-1)!.actions[0].available = false;
    model.actionGroups.at(-1)!.actions[0].reasons = ["当前不能观察"];
    expect(inferSceneInteraction("检查这里", model)).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "当前不能观察" });
    model.actionGroups.pop();
    expect(inferSceneInteraction("观察周围", model).status).toBe("blocked");
    expect(inferSceneInteraction("观察院子", observationScene()).status).toBe("blocked");
    model.mode = "STORY_LOCKED";
    expect(inferSceneInteraction("看看这里", model).status).toBe("blocked");
  });

  it.each(["不要观察周围", "能不能检查这里", "看看四周吗？", "如果观察周围", "他观察周围", "老陈观察周围", "‘观察周围’", "观察周围再去院子", "观察周围然后检查这里", "去院子然后观察周围"]) (
    "does not settle an observation from unconfirmed or multiple actions: %s", (input) => {
      expect(inferSceneInteraction(input, observationScene()).status).not.toBe("matched");
    },
  );

  it("keeps an addressed NPC's observation suggestion in dialogue", () => {
    expect(inferSceneInteraction("老陈，看看周围", observationScene())).toMatchObject({ status: "matched", group: { targetKey: "chen" }, action: { intent: "talk" } });
  });

  it.each([
    ["去院子", "LOCATION", "yard", "travel"],
    ["问老陈刚才发生了什么", "ACTOR", "chen", "talk"],
    ["调查奇怪气味", "TASK", "smell", "inspect_task"],
    ["使用旧手机拍照", "ITEM", "phone", "use_item"],
    ["向陈叔打听消息", "ACTOR", "chen", "talk"],
    ["阿陈，你好", "ACTOR", "chen", "talk"],
    ["和陈哥聊天", "ACTOR", "chen", "talk"],
  ])("binds %s to its intended action", (input, type, key, intent) => {
    expect(inferSceneInteraction(input, fixture())).toMatchObject({ status: "matched", group: { targetType: type, targetKey: key }, action: { intent } });
  });

  it("normalizes explicit names without treating arbitrary payload text as aliases", () => {
    const model = fixture();
    expect(interactionEntityNames(model.visibleActors[0])).toEqual(["老陈", "陈叔", "陈哥", "阿陈"]);
    expect(inferSceneInteraction("询问老张", model)).toEqual({ status: "no-match" });
  });

  it.each(["问老陈张科长的事", "问老陈关于张科长的事", "问老陈怎么去院子", "向老陈打听奇怪气味", "我去问老陈去院子的路"]) (
    "uses the directly addressed actor in %s", (input) => {
      const model = fixture();
      model.visibleActors.reverse();
      model.actionGroups.reverse();
      expect(inferSceneInteraction(input, model)).toMatchObject({ status: "matched", group: { targetKey: "chen" }, action: { intent: "talk" } });
    },
  );

  it.each(["问老陈和张科长", "和老陈与张科长聊天"])("does not choose an arbitrary actor in %s", (input) => {
    const model = fixture();
    expect(inferSceneInteraction(input, model).status).toBe("ambiguous");
    model.visibleActors.reverse();
    expect(inferSceneInteraction(input, model).status).toBe("ambiguous");
  });

  it("keeps identical aliases on distinct entities ambiguous", () => {
    const model = fixture();
    model.visibleActors[1].payload = { alias: "陈叔" };
    expect(inferSceneInteraction("问陈叔", model).status).toBe("ambiguous");
  });

  it("does not treat a short name inside a longer name as a second target", () => {
    const model = fixture();
    model.visibleActors[1].payload = { alias: "陈" };
    expect(inferSceneInteraction("问老陈", model)).toMatchObject({ status: "matched", group: { targetKey: "chen" } });
  });

  it("does not infer travel from a location mentioned as a conversation topic", () => {
    expect(inferSceneInteraction("问一下去院子的路", fixture())).toEqual({ status: "no-match" });
    expect(inferSceneInteraction("院子很安静", fixture())).toEqual({ status: "no-match" });
  });

  it("does not replace a blocked intended action with another available one", () => {
    const model = fixture();
    model.actionGroups[0].actions = [action("trade", "chen", "与老陈交易"), action("talk", "chen", "询问老陈", false)];
    expect(inferSceneInteraction("问老陈", model)).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "当前事件禁止此行动" });
    expect(prepareSceneSubmission({ input: "问老陈", model }).status).toBe("blocked");
  });

  it("does not substitute another available actor mentioned in the question", () => {
    const model = fixture();
    model.actionGroups[0].actions[0].available = false;
    expect(inferSceneInteraction("问老陈张科长的事", model).status).toBe("blocked");
  });

  it("blocks an intended target with a missing group or missing action", () => {
    const model = fixture();
    model.actionGroups = model.actionGroups.filter((item) => item.targetKey !== "yard");
    expect(inferSceneInteraction("去院子", model).status).toBe("blocked");
    expect(inferSceneInteraction("攻击老陈", model).status).toBe("blocked");
  });

  it("does not choose by action order when multiple actions match the intention", () => {
    const model = fixture();
    model.actionGroups[0].actions.push({ ...action("talk", "chen-private", "私下询问老陈"), available: false });
    expect(inferSceneInteraction("问老陈", model).status).toBe("ambiguous");
  });

  it("does not match an action merely because its intent contains talk", () => {
    const model = fixture();
    model.actionGroups[0].actions = [action("force_talk", "chen", "强迫老陈回答")];
    expect(inferSceneInteraction("问老陈", model).status).toBe("blocked");
  });

  it("returns no-match for an unbound action and no loaded model", () => {
    expect(inferSceneInteraction("我继续等待", fixture())).toEqual({ status: "no-match" });
    expect(inferSceneInteraction("问老陈", null)).toEqual({ status: "no-match" });
  });
});

describe("scene submission contract", () => {
  const choice: NarrativeChoice = { id: "story-choice-1", label: "留在原地", intent: "wait", difficulty: "低", available: true, reasons: [] };

  it("preserves the original free text together with its structured target", () => {
    const input = "  问陈叔：刚才的气味是怎么回事？\n";
    expect(prepareSceneSubmission({ input, model: fixture() })).toMatchObject({
      status: "ready", submission: { mode: "CHOICE", customInput: input, selectedChoice: "询问老陈", targetEntityType: "ACTOR", targetEntityKey: "chen", actionId: "talk:chen" },
    });
  });

  it.each(["追问叶岚：怎么去院子？", "我去追问叶岚去院子的路"]) (
    "keeps the normalized generated ask action and original words for %s", (input) => {
      const model = fixture();
      model.visibleActors[0].name = "叶岚";
      model.actionGroups[0].targetName = "叶岚";
      // The runtime canonicalizes the draft's ask / engage / 追问{targetName}.
      model.actionGroups[0].actions = [{ ...action("talk", "chen", "追问叶岚"), id: "ask" }];
      expect(prepareSceneSubmission({ input, model })).toMatchObject({
        status: "ready", submission: { customInput: input, selectedChoice: "追问叶岚", targetEntityType: "ACTOR", targetEntityKey: "chen", actionId: "ask" },
      });
    },
  );

  it("keeps a generated current-location inspection targeted to LOCATION", () => {
    const model = fixture();
    model.location = entity("LOCATION", "warehouse", "堤岸仓库");
    const inspect = { ...action("observe", "warehouse", "检查堤岸仓库"), id: "inspect", kind: "LOCATION" };
    const targetGroup = group(model.location, inspect);
    model.actionGroups.push(targetGroup);
    const interaction = { group: targetGroup, action: inspect };
    expect(prepareSceneSubmission({ input: "检查堤岸仓库", model })).toMatchObject({
      status: "ready", submission: { actionId: "inspect", targetEntityType: "LOCATION", targetEntityKey: "warehouse", customInput: "检查堤岸仓库" },
    });
    expect(prepareSceneSubmission({ input: "", model, interaction })).toMatchObject({
      status: "ready", submission: { actionId: "inspect", targetEntityType: "LOCATION", targetEntityKey: "warehouse", selectedChoice: "检查堤岸仓库", customInput: null },
    });
  });

  it("preserves free input when no known target is involved", () => {
    expect(prepareSceneSubmission({ input: " 我继续等待 ", model: fixture() })).toMatchObject({ status: "ready", submission: { mode: "DIALOGUE", customInput: " 我继续等待 ", actionId: null } });
  });

  it("keeps manual actions as labels and narrative choices as explicit IDs", () => {
    const model = fixture();
    expect(prepareSceneSubmission({ input: "尚未发送的草稿", model, interaction: { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] } })).toMatchObject({ status: "ready", submission: { selectedChoice: "询问老陈", customInput: null, actionId: "talk:chen" } });
    expect(prepareSceneSubmission({ input: "尚未发送的草稿", model, choice })).toMatchObject({ status: "ready", submission: { selectedChoice: "story-choice-1", customInput: null, actionId: null } });
  });

  it("revalidates stale manual actions against the current scene", () => {
    const model = fixture();
    const interaction = { group: model.actionGroups[0], action: { ...model.actionGroups[0].actions[0] } };
    model.actionGroups[0].actions[0].available = false;
    expect(prepareSceneSubmission({ input: "", model, interaction }).status).toBe("blocked");
    model.actionGroups = [];
    expect(prepareSceneSubmission({ input: "", model, interaction }).status).toBe("blocked");
  });

  it("keeps a SELF action ID without presenting its UI location key as an action target", () => {
    const model = fixture();
    const selfGroup: InteractionActionGroup = {
      targetType: "SELF", targetKey: "hall", targetName: "大厅", actions: [action("observe", "self", "继续观察")],
    };
    model.actionGroups.push(selfGroup);
    expect(prepareSceneSubmission({ input: "", model, interaction: { group: selfGroup, action: selfGroup.actions[0] } }))
      .toMatchObject({ status: "ready", submission: { actionId: "observe:self", selectedChoice: "继续观察", targetEntityType: null, targetEntityKey: null } });
  });

  it.each(["FREE_ROAM", "EVENT_LOCKED", "DIALOGUE"] as const)("honors freeInputAllowed=false in %s, including the first turn", (mode) => {
    const model = { ...fixture(), mode, freeInputAllowed: false, lockedReason: "先完成当前事件" };
    for (const input of ["问老陈", "我继续等待", ""]) {
      expect(prepareSceneSubmission({ input, model, isFirstTurn: true })).toEqual({ status: "blocked", message: "先完成当前事件" });
    }
    const targetGroup = model.actionGroups[0];
    expect(prepareSceneSubmission({ input: "", model, interaction: { group: targetGroup, action: targetGroup.actions[0] } }).status).toBe("ready");
  });

  it("allows only narrative choices during STORY_LOCKED, even if free input is set true", () => {
    const model = { ...fixture(), mode: "STORY_LOCKED" as const };
    const interaction = { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] };
    expect(prepareSceneSubmission({ input: "问老陈", model }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input: "", model, interaction }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input: "", model, isFirstTurn: true }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input: "", model, choice }).status).toBe("ready");
    expect(prepareSceneSubmission({ input: "", model, choice: { ...choice, available: false } }).status).toBe("blocked");
  });

  it("allows EVENT_LOCKED text only under the configured free-input and action policies", () => {
    const model = { ...fixture(), mode: "EVENT_LOCKED" as const };
    expect(prepareSceneSubmission({ input: "问老陈", model }).status).toBe("ready");
    model.actionGroups[0].actions[0].available = false;
    expect(prepareSceneSubmission({ input: "问老陈", model }).status).toBe("blocked");
  });

  it("permits an empty opening but requires a loaded scene for later or typed input", () => {
    expect(prepareSceneSubmission({ input: "", model: null, isFirstTurn: true })).toMatchObject({ status: "ready", submission: { customInput: null } });
    expect(prepareSceneSubmission({ input: "问老陈", model: null }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input: "", model: fixture() }).status).toBe("blocked");
  });

  it("sends text to an explicitly selected NPC without requiring its name in the utterance", () => {
    const model = fixture();
    const dialogueTarget = { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] };
    expect(prepareSceneSubmission({ input: "  你知道那封信的下落吗？\n", model, dialogueTarget }))
      .toMatchObject({ status: "ready", submission: { customInput: "  你知道那封信的下落吗？\n", targetEntityKey: "chen", actionId: "talk:chen" } });
    expect(prepareSceneSubmission({ input: "", model, dialogueTarget }).status).toBe("blocked");
    model.actionGroups[0].actions[0].available = false;
    expect(prepareSceneSubmission({ input: "你好", model, dialogueTarget }).status).toBe("blocked");
  });

  it("honors free input locks for explicit NPC text and rejects non-dialogue target actions", () => {
    const model = fixture();
    const dialogueTarget = { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] };
    model.freeInputAllowed = false;
    expect(prepareSceneSubmission({ input: "你好", model, dialogueTarget }).status).toBe("blocked");
    model.freeInputAllowed = true;
    const item = { group: model.actionGroups[4], action: model.actionGroups[4].actions[0] };
    expect(prepareSceneSubmission({ input: "你好", model, dialogueTarget: item }).status).toBe("blocked");
  });

  it("blocks both typed and manual travel to the current location", () => {
    const model = fixture();
    model.location = model.exits[0];
    expect(inferSceneInteraction("去院子", model)).toMatchObject({ status: "blocked", message: expect.stringContaining("已经在院子") });
    const interaction = { group: model.actionGroups[2], action: model.actionGroups[2].actions[0] };
    expect(prepareSceneSubmission({ input: "", model, interaction }).status).toBe("blocked");
  });
});

function routineFixture(): SceneInteractionModel {
  const model = fixture();
  const tea = entity("ITEM", "tea", "温茶");
  const rice = entity("ITEM", "rice", "米糕");
  model.usableItems.push(tea, rice);
  model.actionGroups.push(
    group(tea, { ...action("use_item", "tea", "喝温茶"), id: "drink_tea", kind: "ITEM" }),
    group(rice, { ...action("consume", "rice", "吃米糕"), id: "eat_rice", kind: "ITEM" }),
    { targetType: "SELF", targetKey: "counter", targetName: "柜台", actions: [
      { ...action("arrange", "self", "整理柜台"), id: "tidy_counter", kind: "SELF" },
      { ...action("rest", "self", "稍作休息"), id: "rest_here", kind: "SELF" },
    ] },
  );
  return model;
}

describe("typed everyday actions use the same submission as actual buttons", () => {
  function namedWorktable() {
    const model = routineFixture();
    model.location = entity("LOCATION", "worktable", "整理桌", { aliases: ["休息台"], description: "休息间" });
    model.actionGroups.push(group(model.location, action("inspect_location", "worktable", "查看整理桌")));
    return model;
  }

  it.each([
    "我先不问编号，也不碰录音带。只在整理桌旁听一会儿窗边的声音，留意纸张和光线。",
    "整理桌旁有纸张轻响。",
    "我先在休息台旁听窗声。",
  ])("keeps public names containing routine verbs as nouns in %s", (input) => {
    expect(prepareSceneSubmission({ input, model: namedWorktable() })).toMatchObject({
      status: "ready", submission: { mode: "DIALOGUE", actionId: null,
        targetEntityKey: null, targetEntityType: null, customInput: input },
    });
  });

  it("keeps actual predicates, explicit labels, locks and unavailable actions around these names", () => {
    const model = namedWorktable();
    for (const input of ["我不在整理桌使用温茶", "我暂时不在休息台喝温茶", "使用温茶然后休息", "休息间旁听窗声"])
      expect(prepareSceneSubmission({ input, model }).status).not.toBe("ready");
    const tidy = { ...action("arrange", "worktable", "整理整理桌"), id: "tidy_worktable", kind: "SELF" };
    model.actionGroups.push({ targetType: "SELF", targetKey: null, targetName: "自身", actions: [tidy] });
    expect(prepareSceneSubmission({ input: "我先整理整理桌", model })).toMatchObject({
      status: "ready", submission: { actionId: tidy.id, customInput: "我先整理整理桌" },
    });
    tidy.available = false;
    expect(prepareSceneSubmission({ input: "整理整理桌", model }).status).toBe("blocked");
    model.freeInputAllowed = false;
    expect(prepareSceneSubmission({ input: "整理桌旁有纸张轻响。", model }).status).toBe("blocked");
  });

  it("does not hide a predicate that extends beyond a short public alias", () => {
    const model = namedWorktable();
    model.usableItems.find(item => item.entityKey === "tea")!.payload = { alias: "使" };
    expect(prepareSceneSubmission({ input: "使用温茶", model })).toMatchObject({
      status: "ready", submission: { actionId: "drink_tea", targetEntityKey: "tea" },
    });
  });

  it.each([
    ["喝温茶", "drink_tea", "ITEM", "tea"],
    ["  我先喝一口温茶恢复体力。\n", "drink_tea", "ITEM", "tea"],
    ["使用温茶", "drink_tea", "ITEM", "tea"],
    ["使用“温茶”", "drink_tea", "ITEM", "tea"],
    ["吃米糕", "eat_rice", "ITEM", "rice"],
    ["我服用米糕", "eat_rice", "ITEM", "rice"],
    ["整理柜台", "tidy_counter", null, null],
    ["整理一下柜台", "tidy_counter", null, null],
    ["我先整理柜台上的书", "tidy_counter", null, null],
    ["我休息一下", "rest_here", null, null],
    ["我稍微休息一下", "rest_here", null, null],
    ["我坐下来休息一下", "rest_here", null, null],
    ["我歇一会儿", "rest_here", null, null],
    ["歇息一会儿", "rest_here", null, null],
    ["稍作休息", "rest_here", null, null],
  ])("submits the real authored action for %s", (input, actionId, targetEntityType, targetEntityKey) => {
    expect(prepareSceneSubmission({ input: input!, model: routineFixture() })).toMatchObject({
      status: "ready", submission: { mode: "CHOICE", actionId, targetEntityType, targetEntityKey, customInput: input },
    });
  });

  it("never replaces an unavailable action with free dialogue or another available action", () => {
    const model = routineFixture();
    const tea = model.actionGroups.find((group) => group.targetKey === "tea")!;
    tea.actions[0].available = false;
    tea.actions[0].reasons = ["温茶已用完"];
    expect(prepareSceneSubmission({ input: "喝温茶", model })).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "温茶已用完" });
    model.usableItems = model.usableItems.filter((item) => item.entityKey !== "tea");
    model.actionGroups = model.actionGroups.filter((group) => group.targetKey !== "tea");
    expect(prepareSceneSubmission({ input: "喝温茶", model }).status).toBe("blocked");
    const self = model.actionGroups.find((group) => group.targetType === "SELF")!;
    self.actions[1].available = false;
    self.actions[1].reasons = ["体力已达上限"];
    expect(prepareSceneSubmission({ input: "休息一下", model })).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "体力已达上限" });
  });

  it("keeps multiple real templates ambiguous and lets the complete label disambiguate", () => {
    const model = routineFixture();
    const self = model.actionGroups.find((group) => group.targetType === "SELF")!;
    self.actions.push({ ...action("arrange", "shelf", "整理书架"), kind: "SELF" });
    expect(prepareSceneSubmission({ input: "整理一下", model }).status).toBe("ambiguous");
    expect(prepareSceneSubmission({ input: "整理柜台", model })).toMatchObject({ status: "ready", submission: { actionId: "tidy_counter" } });
    const tea = model.actionGroups.find((group) => group.targetKey === "tea")!;
    tea.actions.push({ ...action("use_item", "tea-other", "品尝温茶", false), kind: "ITEM" });
    expect(prepareSceneSubmission({ input: "使用温茶", model }).status).toBe("ambiguous");
  });

  it.each(["喝温茶和米糕", "喝温茶然后休息", "整理柜台并去院子", "吃米糕再喝温茶", "喝温茶，去院子", "去院子，喝温茶"])("does not execute compound input %s", (input) => {
    expect(prepareSceneSubmission({ input, model: routineFixture() }).status).toBe("ambiguous");
  });

  it.each(["我不喝温茶", "不要使用温茶", "我今天不使用温茶", "我不想休息", "如果喝温茶", "我能使用温茶吗？", "昨天使用温茶", "使用温茶？", "整理别人的柜台", "喝老陈的温茶"])("does not settle an unconfirmed or different action: %s", (input) => {
    expect(prepareSceneSubmission({ input, model: routineFixture() }).status).not.toBe("ready");
  });

  it.each([
    "喝温茶吗", "喝温茶会不会中毒", "吃米糕是不是能恢复体力", "使用温茶可不可以", "使用温茶会消耗多少",
    "喝温茶这件事先不做", "喝温茶这个行动不执行", "整理柜台暂时不做", "休息以后再说",
    "喝温茶之前先问老陈", "吃米糕前先问老陈", "整理柜台以前先去院子",
  ])("does not consume or settle when the suffix questions, defers or orders the action: %s", (input) => {
    expect(prepareSceneSubmission({ input, model: routineFixture() }).status).toBe("blocked");
  });

  it.each(["不去院子", "我今天不去院子", "去院子吗", "去院子可以吗", "去院子之前先问老陈", "如果去院子", "不要调查奇怪气味"])("does not execute a negated or unconfirmed legacy action: %s", (input) => {
    expect(prepareSceneSubmission({ input, model: routineFixture() }).status).toBe("blocked");
  });

  it.each(["老陈，休息一下吧", "老陈，使用温茶", "我对老陈说使用温茶", "问老陈能不能喝温茶", "告诉老陈我想休息", "老陈，‘喝温茶’是什么意思？"])("keeps %s as speech to the NPC", (input) => {
    expect(prepareSceneSubmission({ input, model: routineFixture() })).toMatchObject({
      status: "ready", submission: { actionId: "talk:chen", targetEntityType: "ACTOR", targetEntityKey: "chen", customInput: input },
    });
  });

  it.each(["“使用温茶”", "‘使用温茶’", "我说‘喝温茶’", "老陈使用温茶", "她使用温茶"])("does not turn quotation or another actor's action into my inventory use: %s", (input) => {
    const result = prepareSceneSubmission({ input, model: routineFixture() });
    expect(result).toMatchObject({ status: "ready", submission: { actionId: null, targetEntityKey: null, customInput: input } });
  });

  it("retains explicitly selected NPC scope even when the utterance names a usable item", () => {
    const model = routineFixture();
    const dialogueTarget = { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] };
    expect(prepareSceneSubmission({ input: "喝温茶吧", model, dialogueTarget })).toMatchObject({ status: "ready", submission: { actionId: "talk:chen", targetEntityKey: "chen" } });
  });
});

describe("typed waiting uses only an existing authored wait", () => {
  function waitingScene(): SceneInteractionModel {
    const model = routineFixture();
    model.actionGroups.find((group) => group.targetType === "SELF")!.actions.push({
      ...action("wait", "self", "等候片刻（体力 −1）"), id: "wait_for_a_moment", kind: "SELF",
    });
    return model;
  }

  it.each(["我继续等待", "继续等候", "我等待一下", "再等待一会儿", "  我继续等待。\n"]) (
    "binds %s to the authored action while preserving the input", (input) => {
      expect(prepareSceneSubmission({ input, model: waitingScene() })).toMatchObject({
        status: "ready", submission: {
          mode: "CHOICE", actionId: "wait_for_a_moment", selectedChoice: "等候片刻（体力 −1）",
          customInput: input, targetEntityType: null, targetEntityKey: null,
        },
      });
    },
  );

  it("does not invent a wait or bind waiting to an unrelated rest template", () => {
    expect(prepareSceneSubmission({ input: "我继续等待", model: routineFixture() })).toMatchObject({
      status: "ready", submission: { mode: "DIALOGUE", actionId: null, targetEntityKey: null, customInput: "我继续等待" },
    });
  });

  it("keeps disabled wait reasons and respects the scene input lock", () => {
    const model = waitingScene();
    const wait = model.actionGroups.find((group) => group.targetType === "SELF")!.actions.at(-1)!;
    wait.available = false;
    wait.reasons = ["此处不能停留"];
    expect(prepareSceneSubmission({ input: "我继续等待", model })).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "此处不能停留" });
    wait.available = true;
    model.freeInputAllowed = false;
    model.lockedReason = "当前事件尚未结束";
    expect(prepareSceneSubmission({ input: "我继续等待", model })).toEqual({ status: "blocked", message: "当前事件尚未结束" });
  });

  it("does not select one of multiple waits, including a disabled alternative", () => {
    const model = waitingScene();
    const self = model.actionGroups.find((group) => group.targetType === "SELF")!;
    self.actions.push({ ...action("wait", "shift", "等候换班", false), kind: "SELF" });
    expect(prepareSceneSubmission({ input: "我继续等待", model }).status).toBe("ambiguous");
    expect(prepareSceneSubmission({ input: "等候片刻", model })).toMatchObject({ status: "ready", submission: { actionId: "wait_for_a_moment" } });
    expect(prepareSceneSubmission({ input: "等候换班", model }).status).toBe("blocked");
  });

  it.each(["我不继续等待", "不要等待", "如果等待", "我能继续等待吗？", "继续等待多久", "等待以后再说", "昨天等待"]) (
    "does not settle negated, hypothetical, past or unconfirmed input: %s", (input) => {
      expect(prepareSceneSubmission({ input, model: waitingScene() }).status).toBe("blocked");
    },
  );

  it.each(["等待然后喝温茶", "喝温茶然后等待", "等待并去院子", "整理柜台，继续等待", "等待然后继续等候"]) (
    "does not settle part of a compound action: %s", (input) => {
      expect(prepareSceneSubmission({ input, model: waitingScene() }).status).toBe("ambiguous");
    },
  );

  it.each(["“继续等待”", "我说‘等待’", "他继续等待", "老陈继续等待", "这是同等规格", "我的等级不够"]) (
    "does not bind a quotation, another actor or incidental character: %s", (input) => {
      expect(prepareSceneSubmission({ input, model: waitingScene() })).toMatchObject({
        status: "ready", submission: { actionId: null, targetEntityKey: null, customInput: input },
      });
    },
  );

  it("does not append arbitrary time or conditions to a generic wait label", () => {
    const model = waitingScene();
    model.actionGroups.find((group) => group.targetType === "SELF")!.actions.at(-1)!.label = "等待";
    for (const input of ["等待三天", "等待雨停", "等待老陈"]) {
      expect(prepareSceneSubmission({ input, model }).status).toBe("blocked");
    }
  });

  it("keeps waiting suggestions addressed to an NPC in dialogue", () => {
    const model = waitingScene();
    const input = "老陈，继续等待吧";
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready",
      submission: { actionId: "talk:chen", targetEntityKey: "chen", customInput: input },
    });
    expect(prepareSceneSubmission({ input: "我继续等待", model,
      dialogueTarget: { group: model.actionGroups[0], action: model.actionGroups[0].actions[0] },
    })).toMatchObject({ status: "ready", submission: { actionId: "talk:chen", targetEntityKey: "chen", customInput: "我继续等待" } });
  });
});

describe("non-executing narration in the captured world 13 / branch 33 scene", () => {
  // Public names/actions from grounding-inspect.json; no profile, task content
  // or inventory payload is needed to reproduce these two live UI failures.
  function groundingScene(): SceneInteractionModel {
    const desk = entity("LOCATION", "location-933724f21ba39e42", "温室值班台");
    const corridor = entity("LOCATION", "location-f31dd03b0bee0d04", "灌溉走廊");
    const maintenance = entity("LOCATION", "location-cb92bc5ae5ee0a71", "维修间");
    const tang = entity("ACTOR", "actor-39", "唐岑");
    const wrench = entity("ITEM", "seal_wrench", "密封扳手");
    const diagnostic = entity("ITEM", "handheld_diagnostic", "手持诊断仪");
    const oxygen = entity("ITEM", "spare_oxy_tank", "便携补氧瓶");
    const cell = entity("ITEM", "portable_power_cell", "备用电源块");
    return {
      worldbookId: 13, branchId: 33, mode: "FREE_ROAM", location: desk,
      visibleActors: [tang], activeEvents: [], exits: [corridor], usableItems: [wrench, diagnostic, oxygen, cell],
      freeInputAllowed: true, lockedReason: null,
      actionGroups: [
        { targetType: "SELF", targetKey: desk.entityKey, targetName: desk.name, actions: [
          { ...action("observe", "self", "观察周围"), id: "observe", kind: "SELF" },
          { ...action("engage", "self", "说点什么"), id: "dialogue", kind: "SELF" },
        ] },
        group(tang, { ...action("talk", tang.entityKey, "与唐岑交谈"), id: "talk_actor-39" }),
        group(desk, action("inspect", desk.entityKey, "检查温室值班台")),
        group(corridor, { ...action("travel", corridor.entityKey, "前往灌溉走廊"), kind: "LOCATION" }),
        group(maintenance, action("inspect", maintenance.entityKey, "检查维修间", false)),
        group(diagnostic, { ...action("use_item", diagnostic.entityKey, "用诊断仪测一次（手持诊断仪）"), id: "scan_with_diagnostic", kind: "ITEM" }),
        group(oxygen, { ...action("use_item", oxygen.entityKey, "接上便携补氧瓶补氧"), id: "hook_spare_tank", kind: "ITEM" }),
        group(cell, { ...action("use_item", cell.entityKey, "换上备用电源块"), id: "swap_power_cell", kind: "ITEM" }),
      ],
    };
  }

  it.each([
    "我仍留在值班台，核对随身的密封扳手和诊断仪。先不操作阀门，也不消耗或补充资源。",
    "我留在原地，安静听一会儿风机的声音，不接触物品，也不执行其它行动。",
    "我随身带着密封扳手和手持诊断仪。",
    "密封扳手还在包里。",
    "我想起了温室值班台和灌溉走廊。",
    "我停在这里，静静听着雨声，不使用手持诊断仪。",
    "我留在原地，倾听风声，也不去维修间。",
    "我仍站在温室值班台，不接触密封扳手。",
  ])("preserves passive description without binding an action or target: %s", (input) => {
    expect(prepareSceneSubmission({ input, model: groundingScene() })).toEqual({
      status: "ready", submission: {
        mode: "DIALOGUE", selectedChoice: null, customInput: input,
        targetEntityType: null, targetEntityKey: null, actionId: null, interactionMode: "FREE_ROAM",
      },
    });
  });

  it.each([
    "不使用手持诊断仪", "不去维修间", "如果我留在原地，不使用手持诊断仪", "我留在原地，不使用手持诊断仪可以吗？",
    "我留在原地，使用手持诊断仪。", "我安静听风声，同时使用手持诊断仪。",
    "我留在原地，不去维修间，但使用手持诊断仪。", "我留在原地，不接触物品也使用手持诊断仪。",
    "我留在原地，不接触物品就打开便携补氧瓶。", "我留在原地，不停地使用手持诊断仪。",
    "我留在原地，不接触物品，也打开便携补氧瓶。", "我留在原地，使用便携补氧瓶和备用电源块。",
    "我安静听风声，检查维修间。",
  ])("does not turn an unconfirmed, unavailable or compound action into free narration: %s", (input) => {
    const model = groundingScene();
    model.actionGroups.find((group) => group.targetKey === "handheld_diagnostic")!.actions[0].available = false;
    expect(prepareSceneSubmission({ input, model }).status).not.toBe("ready");
  });

  it("lists what can be done here when a chore sentence matches nothing", () => {
    // 真实灯塔：「我先用擦镜布把透镜擦干净，再点上灯」只得到「当前没有匹配的日常行动」
    const model = groundingScene();
    // 物品本身没有「使用」动作（灯塔的擦镜布要靠「擦镜」这个动作用）
    model.actionGroups = model.actionGroups.filter((group) => !(group.targetType === "ITEM" && group.targetKey === "handheld_diagnostic"));
    const result = prepareSceneSubmission({ input: "我先用手持诊断仪把灰擦掉", model });
    expect(result.status).not.toBe("ready");
    if (result.status !== "ready") expect(result.message, result.message).toMatch(/这里能做的有：.+一次做一件/);
  });

  it("sends an unnamed question to the only person who can talk here", () => {
    // 真实茶馆世界：灶间只有周师傅，「师傅早。今天先做什么？……那把壶还没找着吗？」里的「找」
    // 原先被当成动作、又因「没」被挡下，只能花钱让 AI 匹配
    const model = groundingScene();
    const input = "早。今天先做什么？还有……那东西到现在还没找着吗？";
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready",
      submission: { actionId: "talk_actor-39", targetEntityKey: "actor-39", customInput: input },
    });
    expect(prepareSceneSubmission({ input: "你说我该先忙哪样", model })).toMatchObject({ status: "ready", submission: { actionId: "talk_actor-39" } });
    // 不是问句、也没对人说话时照旧
    expect(prepareSceneSubmission({ input: "我安静听风声。", model })).toMatchObject({ status: "ready", submission: { actionId: null } });
  });

  it("retains actual observation, NPC addressing and disabled action checks", () => {
    const model = groundingScene();
    expect(prepareSceneSubmission({ input: "观察周围", model })).toMatchObject({ status: "ready", submission: { actionId: "observe" } });
    const input = "唐岑，我留在原地，安静听风声，不接触物品。";
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready",
      submission: { actionId: "talk_actor-39", targetEntityKey: "actor-39", customInput: input },
    });
    const diagnostic = model.actionGroups.find((group) => group.targetKey === "handheld_diagnostic")!.actions[0];
    diagnostic.available = false;
    diagnostic.reasons = ["电量不足"];
    expect(prepareSceneSubmission({ input: "使用手持诊断仪", model })).toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "电量不足" });
    expect(prepareSceneSubmission({ input: "手持诊断仪还在包里", model })).toMatchObject({ status: "ready", submission: { actionId: null } });
  });

  it("applies scene locks before allowing passive descriptions", () => {
    const model = groundingScene();
    const input = "我留在原地，静静听风声，不使用手持诊断仪。";
    model.freeInputAllowed = false;
    model.lockedReason = "当前不可自由行动";
    expect(prepareSceneSubmission({ input, model })).toEqual({ status: "blocked", message: "当前不可自由行动" });
    model.freeInputAllowed = true;
    model.mode = "STORY_LOCKED";
    expect(prepareSceneSubmission({ input, model }).status).toBe("blocked");
  });
});

describe("the native locked-location scene contract", () => {
  // Captured from get_scene_interactions for world 12 / branch 27 after the
  // real UI reproduction. Only payloads and summaries were removed: names,
  // action groups, availability and the empty exits array are the native DTO.
  function capturedScene(): SceneInteractionModel {
    return structuredClone(lockedLocationScene) as SceneInteractionModel;
  }

  it("retains the actual split between unlocked exits and disabled destination chips", () => {
    const model = capturedScene();
    expect(model.exits).toEqual([]);
    expect(model.actionGroups.filter((group) => group.targetType === "LOCATION")).toHaveLength(2);
    expect(model.actionGroups.filter((group) => group.targetType === "LOCATION")
      .every((group) => group.actions.every((action) => !action.available))).toBe(true);
  });

  it.each(["不去山岚书店·阅读角", "我不去山岚书店·储藏间", "去山岚书店·阅读角吗"])("does not send %s as unbound paid dialogue", (input) => {
    expect(prepareSceneSubmission({ input, model: capturedScene() }).status).toBe("blocked");
  });

  it.each(["去山岚书店·阅读角", "去山岚书店·储藏间", "去“山岚书店·阅读角”"])("keeps the native lock reason for %s", (input) => {
    expect(prepareSceneSubmission({ input, model: capturedScene() }))
      .toEqual({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "目标地点尚未解锁" });
  });

  it.each(["不去不存在的侧院", "去不存在的侧院吗", "去不存在的侧院"])("does not rely on an entity mention to guard physical action: %s", (input) => {
    expect(prepareSceneSubmission({ input, model: capturedScene() }).status).toBe("blocked");
  });

  it("preserves NPC questions and explicit dialogue even when they discuss a locked destination", () => {
    const model = capturedScene();
    const input = "问林青为什么不去山岚书店·阅读角";
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready",
      submission: { actionId: "engage", targetEntityKey: "actor-36", customInput: input } });
    const group = model.actionGroups.find((group) => group.targetKey === "actor-36")!;
    expect(prepareSceneSubmission({ input: "不去山岚书店·阅读角", model, dialogueTarget: { group, action: group.actions[0] } }))
      .toMatchObject({ status: "ready", submission: { actionId: "engage", targetEntityKey: "actor-36", customInput: "不去山岚书店·阅读角" } });
  });

  it("matches the short authored action while retaining the real signed-cost button label", () => {
    const model = capturedScene();
    expect(prepareSceneSubmission({ input: "整理柜台", model })).toMatchObject({ status: "ready",
      submission: { actionId: "tidy_desk", selectedChoice: "整理柜台（体力 −2）", customInput: "整理柜台", targetEntityKey: null } });
    expect(prepareSceneSubmission({ input: "整理柜台（体力 −2）", model })).toMatchObject({ status: "ready", submission: { actionId: "tidy_desk" } });
    model.actionGroups.find((group) => group.targetType === "SELF")!.actions.push({
      ...action("rest", "breath", "喘口气（体力 +1）"), kind: "SELF",
    });
    for (const input of ["喘口气", "喘口气（体力 +1）"]) {
      expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { actionId: "rest:breath" } });
    }
  });

  it.each(["整理柜台（手持诊断仪）", "整理柜台（需店长在场）", "整理柜台（限2次）"])("does not erase a semantic parenthesis from %s", (label) => {
    const model = capturedScene();
    const action = model.actionGroups.find((group) => group.targetType === "SELF")!.actions.find((action) => action.id === "tidy_desk")!;
    action.label = label;
    expect(prepareSceneSubmission({ input: "整理柜台", model }).status).toBe("blocked");
    expect(prepareSceneSubmission({ input: label, model })).toMatchObject({ status: "ready", submission: { actionId: "tidy_desk", selectedChoice: label } });
  });
});

describe("reading a carried item through the world's own reading action", () => {
  it("matches 翻开…看看 to the item's read action, never the host record view", () => {
    // 真实白鸥角灯塔：「我翻开灯塔日志看看」得到「当前没有与“灯塔日志”及这次意图匹配的行动」，
    // 而背包里明明有「翻阅灯塔日志」（intent 是世界自己定义的 read_logbook）
    const model = fixture();
    const logbook = entity("ITEM", "logbook", "灯塔日志");
    model.usableItems.push(logbook);
    model.actionGroups.push(group(logbook,
      { ...action("read_logbook", "logbook", "翻阅灯塔日志"), id: "examine_logbook_logbook", kind: "ITEM" },
      { ...action("recall", "logbook", "查看灯塔日志的已有资料"), id: "host:view_item_record:logbook", kind: "ITEM" }));
    for (const input of ["我翻开灯塔日志看看", "看看灯塔日志"]) {
      expect(inferSceneInteraction(input, model), input).toMatchObject({ status: "matched", action: { id: "examine_logbook_logbook" } });
    }
  });
});
