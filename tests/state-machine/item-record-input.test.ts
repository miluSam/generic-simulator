import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { itemRecordActions, itemRecordInputOption, prepareItemRecordSubmission } from "@core/state-machine/play-feedback";
import { prepareSceneSubmission } from "@core/state-machine/interaction-inference";
import { createPlaySessionStore } from "@core/state-machine/play-session";
import { ItemRecordInputConfirmation } from "@app/components/ItemRecordInputConfirmation";
import { ActorStatusView } from "@app/components/play/ActorStatusView";
import type { InteractionAction, InteractionEntity, SceneInteractionModel } from "../../app/tauri/types";

const request = "我仍留在值班台，核对随身的密封扳手和诊断仪。先不操作阀门，也不消耗或补充资源。";
const entity = (key: string, name: string, kind = "ITEM"): InteractionEntity => ({ entityKey: key, name, entityType: kind, status: "ACTIVE", summary: null, payload: {} });
const action = (id: string, intent: string, label: string, kind = "ITEM"): InteractionAction => ({ id, intent, label, kind, difficulty: "低", available: true, reasons: [] });
function scene(): SceneInteractionModel {
  const location = entity("desk", "温室值班台", "LOCATION");
  const items = [entity("wrench", "密封扳手"), entity("meter", "手持诊断仪")];
  return { worldbookId: 13, branchId: 33, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location, visibleActors: [], activeEvents: [], exits: [], usableItems: items,
    actionGroups: [
      ...items.map((item) => ({ targetType: "ITEM" as const, targetKey: item.entityKey, targetName: item.name,
        actions: [action(`host:view_item_record:${item.entityKey}`, "view_item_record", `查看${item.name}的已有资料`)] })),
      { targetType: "SELF", targetKey: location.entityKey, targetName: location.name,
        actions: [action("host:view_inventory_records", "view_inventory_records", "查看整个背包的已有资料", "SELF")] },
    ] };
}

describe("explicit local item-record confirmation", () => {
  it("binds the original two-tool request to the whole bag with every restriction intact", () => {
    const model = scene();
    const option = itemRecordInputOption(request, model)!;
    expect(option.wholeInventory).toBe(true);
    expect(option.itemKeys).toEqual(["wrench", "meter"]);
    const prepared = prepareItemRecordSubmission({ input: request, model, option });
    expect(prepared).toMatchObject({ status: "ready", submission: {
      mode: "CHOICE", actionId: "host:view_inventory_records", targetEntityType: null, targetEntityKey: null, customInput: request,
    } });
    // Text alone is never silently routed into the host's completed read action.
    const natural = prepareSceneSubmission({ input: request, model });
    expect(natural.status === "ready" ? natural.submission.actionId ?? "" : "").not.toMatch(/^host:view_/u);
  });

  it("offers one item or an explicitly complete collection without dropping unknown nouns", () => {
    const model = scene();
    expect(itemRecordInputOption("查看密封扳手的规格，不使用物品。", model)?.group.targetKey).toBe("wrench");
    expect(itemRecordInputOption("我核对一下工具", model)?.wholeInventory).toBe(true);
    expect(itemRecordInputOption("查看整个背包资料", model)?.wholeInventory).toBe(true);
    for (const input of ["核对密封扳手和陌生检测器", "查看工具和别人的扳手", "检查叶岚的密封扳手", "核对诊断仪和38mm专用头"]) {
      expect(itemRecordInputOption(input, model), input).toBeNull();
    }
  });

  it.each([
    "不要核对密封扳手", "能否查看诊断仪", "查看诊断仪吗", "查看诊断仪？", "对叶岚说核对密封扳手", "我说‘查看诊断仪’",
    "使用密封扳手", "修理诊断仪", "查看密封扳手然后操作阀门", "核对密封扳手，打开阀门", "核对密封扳手并修理诊断仪",
    "查看诊断仪，不操作阀门然后修理设备", "查看诊断仪，先休息", "拿出密封扳手查看资料", "核对密封扳手，不要使用它而是操作阀门",
  ])("keeps negation, speech, questions and mixed intents out of completed local reads: %s", (input) => {
    expect(itemRecordInputOption(input, scene())).toBeNull();
  });

  it("allows only unambiguous current-place references, including official aliases", () => {
    const model = scene();
    expect(itemRecordInputOption("我留在原地，核对工具", model)).not.toBeNull();
    model.location!.payload = { aliases: ["值守桌"] };
    expect(itemRecordInputOption("我留在值守桌，核对工具", model)).not.toBeNull();
    expect(itemRecordInputOption("我留在温室，核对工具", model)).toBeNull();
    model.exits = [entity("other-desk", "备用值班台", "LOCATION")];
    expect(itemRecordInputOption(request, model)).toBeNull();
    expect(itemRecordInputOption("我留在维修间，核对工具", model)).toBeNull();
  });

  it("accepts only a unique multi-character item-name suffix, including explicit aliases", () => {
    const model = scene();
    expect(itemRecordInputOption(request, model)?.itemKeys).toEqual(["wrench", "meter"]);
    expect(itemRecordInputOption("查看诊断仪", model)?.group.targetKey).toBe("meter");
    expect(itemRecordInputOption("查看诊断", model)).toBeNull();
    expect(itemRecordInputOption("查看仪", model)).toBeNull();
    model.usableItems[1].payload = { aliases: ["随身读数器"] };
    expect(itemRecordInputOption("查看读数器", model)?.group.targetKey).toBe("meter");
    const other = entity("portable-meter", "便携诊断仪");
    model.usableItems.push(other);
    model.actionGroups.push({ targetType: "ITEM", targetKey: other.entityKey, targetName: other.name,
      actions: [action(`host:view_item_record:${other.entityKey}`, "view_item_record", `查看${other.name}的已有资料`)] });
    expect(itemRecordInputOption(request, model)).toBeNull();
    expect(itemRecordInputOption("查看诊断仪", model)).toBeNull();
    expect(itemRecordInputOption("查看手持诊断仪", model)?.group.targetKey).toBe("meter");
  });

  it("does not confirm a partial multi-item read when the whole-bag action is unavailable", () => {
    const model = scene();
    model.actionGroups.pop();
    expect(itemRecordInputOption(request, model)).toBeNull();
    expect(itemRecordInputOption("查看密封扳手", model)?.wholeInventory).toBe(false);
  });

  it("uses the host ITEM group when old unknown-quantity records are not usable items", () => {
    const model = scene();
    model.usableItems = [];
    expect(itemRecordInputOption("查看诊断仪", model)?.group.targetKey).toBe("meter");
    expect(itemRecordInputOption(request, model)?.itemKeys).toEqual(["wrench", "meter"]);
  });

  it("confirms a known empty bag when the host offers the whole-bag capability", () => {
    const model = scene();
    model.usableItems = [];
    model.actionGroups = [model.actionGroups[2]];
    const option = itemRecordInputOption("查看背包", model)!;
    expect(option.wholeInventory).toBe(true);
    expect(option.itemKeys).toEqual([]);
    expect(prepareItemRecordSubmission({ input: "查看背包", model, option })).toMatchObject({ status: "ready",
      submission: { actionId: "host:view_inventory_records", customInput: "查看背包" } });
    expect(itemRecordInputOption("查看密封扳手和诊断仪", model)).toBeNull();
  });

  it("does not infer known-empty inventory from missing items without a host capability", () => {
    const model = scene();
    model.usableItems = [];
    model.actionGroups = [];
    expect(itemRecordInputOption("查看背包", model)).toBeNull();
    expect(itemRecordActions(model)).toEqual([]);
  });

  it("rechecks scope, original input, current availability and host identity at confirmation", () => {
    const model = scene();
    const option = itemRecordInputOption(request, model)!;
    expect(prepareItemRecordSubmission({ input: `${request}然后修理设备`, model, option }).status).toBe("blocked");
    expect(prepareItemRecordSubmission({ input: request, model: { ...model, branchId: 34 }, option }).status).toBe("blocked");
    expect(prepareItemRecordSubmission({ input: request, model: { ...model, worldbookId: 14 }, option }).status).toBe("blocked");
    model.actionGroups[2].actions[0].available = false;
    expect(prepareItemRecordSubmission({ input: request, model, option }).status).toBe("blocked");
    model.actionGroups[2].actions[0].available = true;
    model.actionGroups[2].actions[0].intent = "use";
    expect(prepareItemRecordSubmission({ input: request, model, option }).status).toBe("blocked");
  });

  it("keeps locked, duplicate and model-named lookalike actions out of the host entry", () => {
    for (const patch of [{ mode: "STORY_LOCKED" }, { freeInputAllowed: false }, { lockedReason: "事件中" }] as const) {
      expect(itemRecordActions({ ...scene(), ...patch })).toEqual([]);
    }
    const model = scene();
    model.actionGroups[0].actions[0].id = "look-at-records";
    expect(itemRecordInputOption("查看密封扳手", model)).toBeNull();
    model.actionGroups.push({ ...model.actionGroups[2], targetKey: "elsewhere" });
    expect(itemRecordInputOption("核对工具", model)).toBeNull();
  });

  it("manual item buttons submit only their own action and preserve an unrelated multi-action draft", () => {
    const model = scene();
    const input = "核对密封扳手，然后去维修间修理设备";
    const interaction = itemRecordActions(model).find((item) => item.group.targetKey === "wrench")!;
    const prepared = prepareSceneSubmission({ input, model, interaction });
    expect(prepared).toMatchObject({ status: "ready", submission: { customInput: null,
      actionId: "host:view_item_record:wrench", targetEntityType: "ITEM", targetEntityKey: "wrench" } });
    const store = createPlaySessionStore();
    const scope = { worldbookId: 13, branchId: 33 };
    store.update(scope, "chatInput", input);
    store.begin(scope, "manual-record", null);
    store.finish(scope, "manual-record", "COMPLETED");
    expect(store.read(scope).chatInput).toBe(input);
  });

  it("renders an explicit narrowed confirmation and current-bag buttons, never legacy inventory authority", () => {
    const model = scene();
    const option = itemRecordInputOption(request, model)!;
    const html = renderToStaticMarkup(createElement(ItemRecordInputConfirmation, { option }));
    expect(html).toContain("可以直接查看整个背包的已有资料");
    expect(html).toContain("密封扳手、手持诊断仪");
    expect(html).toContain("不代表使用、检测或修理");
    expect(html).toContain("不会完成调查目标");
    expect(html).toContain("查看背包资料");
    expect(html).toContain("按 Enter 确认");
    expect(html).not.toContain("<button");
    const display = { worldbookId: 13, branchId: 33, worldbookVersionId: 13, name: "乔安", role: "值班员", attributes: [], warnings: [],
      inventorySource: "CURRENT", items: [{ key: "wrench", name: "密封扳手", quantity: 1, status: "AVAILABLE", attributes: [] }] };
    const props = { status: { display }, scope: { worldbookId: 13, branchId: 33 },
      itemRecords: { actions: itemRecordActions(model), disabled: false, onAction() {} } };
    const current = renderToStaticMarkup(createElement(ActorStatusView, props));
    expect(current).toContain("查看整个背包资料");
    expect(current).toContain("查看密封扳手的已有资料");
    expect(current).toContain("输入框草稿会保留");
    expect(renderToStaticMarkup(createElement(ActorStatusView, { ...props, status: { display: { ...display, inventorySource: "LEGACY" } } })))
      .not.toContain("查看资料</button>");
    expect(renderToStaticMarkup(createElement(ActorStatusView, { ...props, scope: { worldbookId: 13, branchId: 34 } })))
      .not.toContain("查看整个背包资料");
  });
});
