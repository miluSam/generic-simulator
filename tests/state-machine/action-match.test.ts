import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { SceneInteractionModel } from "@app/tauri/types";
import { ActionInputFeedback, ActionMatchPanel } from "@app/components/ActionMatchPanel";
import { actionMatchPreviewCurrent, canOfferActionMatching, ordinarySendNeedsActionOptions, prepareMatchedActionSubmission, routeUnboundInputSend, sameActionMatchView, type ActionMatchPreview, type ActionMatchView } from "@core/state-machine/action-match";
import { createPlayRequestGuard, createPlaySessionStore } from "@core/state-machine/play-session";
import { inferSceneInteraction, prepareSceneSubmission, type InteractionInference } from "@core/state-machine/interaction-inference";
import { shouldSubmitTextOnEnter } from "@core/ui/text-submit";

function fixture() {
  const input = "  我把材料扫描器对准样片，读取一份仪器记录。不要取走物品。\n";
  const view: ActionMatchView = { worldbookId: 3, branchId: 8, headNodeId: 42, sceneVersion: 6, inputText: input };
  const candidate = { actionId: "scan_material_scanner", kind: "ITEM", intent: "use_item", label: "使用材料扫描器 · 读取记录",
    targetEntityType: "ITEM" as const, targetEntityKey: "material_scanner", targetName: "材料扫描器", costs: ["电量从 5 消耗至 3"] };
  const preview: ActionMatchPreview = { view: { ...view }, result: { worldbookId: 3, branchId: 8, expectedHeadNodeId: 42, inputText: input,
    revision: "opaque-receipt", status: "MATCHED", message: "找到一个当前行动，请核对后确认。", candidate } };
  const model: SceneInteractionModel = { worldbookId: 3, branchId: 8, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location: { entityType: "LOCATION", entityKey: "lab", name: "检测间", status: "ACTIVE", payload: {}, summary: null },
    visibleActors: [], usableItems: [], exits: [], activeEvents: [], actionGroups: [{ targetType: "ITEM", targetKey: candidate.targetEntityKey,
      targetName: candidate.targetName, actions: [{ id: candidate.actionId, kind: candidate.kind, intent: candidate.intent, label: candidate.label,
        available: true, reasons: [], difficulty: "中" }] },
      { targetType: "SELF", targetKey: "lab", targetName: "检测间", actions: [{ id: "dialogue", kind: "SELF", intent: "dialogue", label: "自由交谈",
        available: true, reasons: [], difficulty: "低" }] }] };
  return { input, view, preview, model };
}

describe("explicit AI action confirmation", () => {
  it("routes the real unbound register request to free options for both the primary button and Enter", () => {
    const { model, view } = fixture();
    const input = "翻到接收簿七月十二日那一行，看看日期、收件编号、书名、件数和送件人分别写了什么。";
    const inference = inferSceneInteraction(input, model);
    expect(inference).toEqual({ status: "blocked", message: "这句话是否现在执行尚不明确；否定、询问或假设不会直接触发行动。" });
    expect(ordinarySendNeedsActionOptions(inference, true)).toBe(true);
    const session = createPlaySessionStore(); session.update(view, "chatInput", input);
    const showOptions = vi.fn(), sendTurn = vi.fn();
    const send = () => {
      if (routeUnboundInputSend(inference, true, showOptions)) return;
      const prepared = prepareSceneSubmission({ input: session.read(view).chatInput, model });
      if (prepared.status === "ready") sendTurn(prepared.submission);
    };
    send(); // Primary click.
    if (shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, isComposing: false })) send();
    expect(showOptions).toHaveBeenCalledTimes(2);
    expect(sendTurn).not.toHaveBeenCalled();
    expect(session.read(view).chatInput).toBe(input); expect(session.pending(view)).toBeNull();
    // Composition confirmation/newlines still cannot even open options.
    for (const event of [{ key: "Enter", shiftKey: true }, { key: "Enter", shiftKey: false, isComposing: true }]) {
      if (shouldSubmitTextOnEnter(event)) send();
    }
    expect(showOptions).toHaveBeenCalledTimes(2);
  });

  it("offers clarification for ambiguity but never offers matching to remove known action or scene gates", () => {
    const showOptions = vi.fn();
    const ambiguity: InteractionInference = { status: "ambiguous", message: "两处都有接收簿。" };
    expect(routeUnboundInputSend(ambiguity, true, showOptions)).toBe(true);
    for (const reasonCode of ["SCENE_LOCKED", "ACTION_UNAVAILABLE"] as const) {
      const blocked: InteractionInference = { status: "blocked", reasonCode, message: "本地条件尚未满足。" };
      expect(canOfferActionMatching(blocked)).toBe(false);
      expect(routeUnboundInputSend(blocked, true, showOptions)).toBe(false);
    }
    expect(routeUnboundInputSend(ambiguity, false, showOptions)).toBe(false); // Unloaded or changed scope.
    expect(showOptions).toHaveBeenCalledTimes(1);
    const { model } = fixture(); model.freeInputAllowed = false; model.lockedReason = "当前事件未结束";
    expect(prepareSceneSubmission({ input: "检查记录", model })).toEqual({ status: "blocked", message: "当前事件未结束" });
  });

  it("keeps ordinary unmatched narration on its original send path instead of forcing AI action matching", () => {
    const { model } = fixture(), input = "风从窗缝吹过，我安静地听着。";
    const inference = inferSceneInteraction(input, model), showOptions = vi.fn();
    expect(inference).toEqual({ status: "no-match" });
    expect(canOfferActionMatching(inference)).toBe(true); // Remains optional.
    expect(routeUnboundInputSend(inference, true, showOptions)).toBe(false);
    expect(showOptions).not.toHaveBeenCalled();
    expect(prepareSceneSubmission({ input, model })).toMatchObject({ status: "ready", submission: { mode: "DIALOGUE", customInput: input, actionId: null } });
  });

  it("holds unmatched free text when nobody here can be talked to and the world has no free-talk action", () => {
    // 草原世界河湾：没有人，世界规则也没有「自由交谈」；宿主会拒绝，提前说明并保留草稿
    const { model } = fixture(), input = "蹲到水边看看泥地上有什么印子";
    model.actionGroups = model.actionGroups.filter((group) => group.targetType !== "SELF");
    model.actionGroups.push({ targetType: "ACTOR", targetKey: "batu", targetName: "巴图",
      actions: [{ id: "talk", kind: "INTERACT", intent: "talk", label: "与巴图说话", available: false, reasons: ["不在这里"], difficulty: "低" }] });
    const prepared = prepareSceneSubmission({ input, model });
    expect(prepared).toMatchObject({ status: "blocked" });
    expect(prepared.status === "blocked" && prepared.message).toContain("这里没有可以交谈的人");
  });

  it("binds the opened options to the exact draft, head and view while giving existing bound actions priority", () => {
    const { view, model } = fixture();
    expect(sameActionMatchView({ ...view }, view)).toBe(true);
    for (const changed of [{ ...view, branchId: 9 }, { ...view, worldbookId: 4 }, { ...view, headNodeId: 43 },
      { ...view, sceneVersion: 7 }, { ...view, inputText: view.inputText.trim() }, null])
      expect(sameActionMatchView(view, changed)).toBe(false);
    const bound: InteractionInference = { status: "matched", group: model.actionGroups[0], action: model.actionGroups[0].actions[0] };
    expect(canOfferActionMatching(bound)).toBe(false);
    expect(ordinarySendNeedsActionOptions(bound, true)).toBe(false);
  });

  it("marks options as unsent and free to view, keeping the paid match button and separate confirmation", () => {
    const onMatch = vi.fn(), onConfirm = vi.fn();
    const html = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: null, error: null,
      optionsRequested: true, onMatch, onConfirm, onDismiss: vi.fn() }));
    expect(html).toContain('tabindex="-1"'); expect(html).toContain("输入尚未发送，也未调用模型");
    expect(html).toContain("匹配这段输入（AI）"); expect(html).toContain("可能产生模型费用");
    expect(html).toContain("需另行确认才会执行"); expect(html).not.toContain("确认执行此行动");
    const detailsIndex = html.indexOf('<details class="play-match-details">');
    expect(detailsIndex).toBeGreaterThan(html.indexOf("可能产生模型费用"));
    expect(detailsIndex).toBeGreaterThan(html.indexOf("需另行确认才会执行"));
    expect(html.slice(detailsIndex)).toContain("完整输入及其中的限制");
    expect(onMatch).not.toHaveBeenCalled(); expect(onConfirm).not.toHaveBeenCalled();
    for (const patch of [{ busy: true }, { error: "请求未完成" }, { preview: fixture().preview }]) {
      const afterRequest = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: null,
        error: null, optionsRequested: true, onMatch, onConfirm, onDismiss: vi.fn(), ...patch }));
      expect(afterRequest).not.toContain("也未调用模型");
    }
  });

  it("preserves the entire original request and binds the receipt only on explicit confirmation", () => {
    const f = fixture();
    expect(prepareMatchedActionSubmission(f)).toEqual({ status: "ready", submission: { mode: "CHOICE", selectedChoice: f.preview.result.candidate!.label,
      customInput: f.input, targetEntityType: "ITEM", targetEntityKey: "material_scanner", actionId: "scan_material_scanner", interactionMode: "FREE_ROAM",
      intentMatchConfirmation: { revision: "opaque-receipt" } } });
    // Ordinary card clicks retain their existing draft-preserving behavior.
    expect(prepareSceneSubmission({ input: f.input, model: f.model, interaction: { group: f.model.actionGroups[0], action: f.model.actionGroups[0].actions[0] } }))
      .toMatchObject({ status: "ready", submission: { customInput: null } });
  });

  it("normalizes SELF group location targets without treating the display name as permission", () => {
    const f = fixture();
    Object.assign(f.preview.result.candidate!, { actionId: "tidy", kind: "SELF", intent: "tidy", label: "整理工作台", targetEntityType: "SELF", targetEntityKey: null, targetName: "自身" });
    Object.assign(f.model.actionGroups[0], { targetType: "SELF", targetKey: "lab", targetName: "检测间" });
    Object.assign(f.model.actionGroups[0].actions[0], { id: "tidy", kind: "SELF", intent: "tidy", label: "整理工作台" });
    expect(prepareMatchedActionSubmission(f)).toMatchObject({ status: "ready", submission: { actionId: "tidy", targetEntityType: null, targetEntityKey: null, customInput: f.input } });
  });

  it("invalidates scope, head, refresh and even whitespace edits instead of mixing a new draft with an old receipt", () => {
    const f = fixture();
    for (const view of [{ ...f.view, worldbookId: 4 }, { ...f.view, branchId: 9 }, { ...f.view, headNodeId: 43 },
      { ...f.view, sceneVersion: 7 }, { ...f.view, inputText: f.input.trim() }, null]) {
      expect(actionMatchPreviewCurrent(f.preview, view)).toBe(false);
      expect(prepareMatchedActionSubmission({ ...f, view }).status).toBe("blocked");
    }
    expect(actionMatchPreviewCurrent(f.preview, { ...f.view })).toBe(true);
  });

  it("does not accept a reply for another source, an ambiguity, no match or an empty receipt", () => {
    for (const change of [{ worldbookId: 4 }, { branchId: 9 }, { expectedHeadNodeId: 43 }, { inputText: "仅部分请求" },
      { status: "AMBIGUOUS" as const }, { status: "NO_MATCH" as const }, { candidate: null }, { revision: " " }]) {
      const f = fixture(); Object.assign(f.preview.result, change);
      expect(prepareMatchedActionSubmission(f).status).toBe("blocked");
    }
  });

  it("rechecks the exact current action, availability and event gates without picking a replacement", () => {
    for (const mutate of [
      (f: ReturnType<typeof fixture>) => { f.model.worldbookId = 4; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].targetKey = "other"; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].actions[0].available = false; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].actions[0].id = "new-action"; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].actions[0].label = "新的动作"; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].actions[0].intent = "view_item_record"; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups[0].actions[0].kind = "NARRATIVE_CHOICE"; },
      (f: ReturnType<typeof fixture>) => { f.model.actionGroups.push(f.model.actionGroups[0]); },
      (f: ReturnType<typeof fixture>) => { f.model.mode = "EVENT_LOCKED"; },
      (f: ReturnType<typeof fixture>) => { f.model.mode = "STORY_LOCKED"; },
      (f: ReturnType<typeof fixture>) => { f.model.freeInputAllowed = false; },
    ]) { const f = fixture(); mutate(f); expect(prepareMatchedActionSubmission(f).status).toBe("blocked"); }
  });

  it("discards a late response after departure or editing and leaves the player's draft intact", async () => {
    const f = fixture(), guard = createPlayRequestGuard(), session = createPlaySessionStore();
    session.update(f.view, "chatInput", f.input);
    let resolve!: (value: ActionMatchPreview) => void;
    const match = vi.fn(() => new Promise<ActionMatchPreview>(done => { resolve = done; }));
    const request = guard.begin(f.view), response = match();
    guard.invalidate(); session.update(f.view, "chatInput", "新的完整输入"); resolve(f.preview);
    await response;
    expect(request.isCurrent(f.view)).toBe(false); expect(match).toHaveBeenCalledTimes(1);
    expect(session.read(f.view).chatInput).toBe("新的完整输入"); expect(session.pending(f.view)).toBeNull();
  });

  it("shows the native costs, original limits and separate confirmation without invoking a model during render", () => {
    const f = fixture(), onMatch = vi.fn(), onConfirm = vi.fn();
    const html = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: f.preview,
      error: null, onMatch, onConfirm, onDismiss: vi.fn() }));
    expect(html).toContain("确认执行此行动"); expect(html).toContain("电量从 5 消耗至 3"); expect(html).toContain("不要取走物品");
    expect(html).toContain("确认后才按当前行动规则执行"); expect(html).not.toContain("重新匹配这段输入");
    expect(onMatch).not.toHaveBeenCalled(); expect(onConfirm).not.toHaveBeenCalled();
    const idle = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: null,
      error: "网络连接未完成", onMatch, onConfirm, onDismiss: vi.fn() }));
    expect(idle).toContain("调用一次 AI"); expect(idle).toContain("不会自动重试"); expect(idle).not.toContain("确认执行此行动");
    expect(idle).toContain("重新匹配这段输入（AI）"); expect(idle).toContain("完整输入及其中的限制");
    expect(idle).toContain("需另行确认才会执行");
    const initial = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: null,
      error: null, onMatch, onConfirm, onDismiss: vi.fn() }));
    expect(initial).toContain("匹配这段输入（AI）"); expect(initial).toContain("可能产生模型费用");
    expect(onMatch).not.toHaveBeenCalled(); expect(onConfirm).not.toHaveBeenCalled();
  });

  it("describes ambiguity as unresolved inference while preserving target details and hard restrictions", () => {
    const compound = renderToStaticMarkup(createElement(ActionInputFeedback, { status: "ambiguous",
      message: "请一次明确执行一个行动，多个步骤不会部分结算。" }));
    expect(compound).toContain("系统尚不能确定"); expect(compound).toContain("尚未执行");
    expect(compound).toContain("是否属于同一个行动"); expect(compound).toContain("不会拆开执行");
    expect(compound).not.toContain("请一次明确执行");
    const targetReason = "这句话可能指向多个目标：接收簿、登记册。请明确本次行动的目标。";
    expect(renderToStaticMarkup(createElement(ActionInputFeedback, { status: "ambiguous", message: targetReason })))
      .toContain(targetReason);
    const locked = renderToStaticMarkup(createElement(ActionInputFeedback, { status: "blocked", message: "当前事件锁定，不能移动。" }));
    expect(locked).toContain("当前事件锁定，不能移动。"); expect(locked).not.toContain("尚不能确定");
  });

  it("keeps a long exact draft and every cost in one keyboard-readable region with actions outside it", () => {
    const f = fixture();
    const longInput = "  只核对已写明的记录，不取走物品。\n".repeat(80);
    f.preview.result.inputText = longInput;
    f.preview.result.candidate!.costs = Array.from({ length: 18 }, (_, index) => `资源 ${index + 1}：从 ${index + 5} 消耗至 ${index + 3}；仅按本项规则结算。`);
    const onConfirm = vi.fn(), onDismiss = vi.fn();
    const html = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: f.preview,
      error: null, onMatch: vi.fn(), onConfirm, onDismiss }));
    expect(html).toContain(longInput);
    for (const cost of f.preview.result.candidate!.costs) expect(html).toContain(cost);
    expect(html).toContain('role="region" aria-label="匹配详情：完整输入与行动结算" tabindex="0"');
    const footer = html.slice(html.indexOf('class="play-match-preview-footer"'));
    expect(footer).toContain("确认执行此行动"); expect(footer).toContain("收起建议，保留输入");
    expect(footer).toContain("可能另需模型费用"); expect(footer).toContain("输入框内按 Enter 不会执行");
    expect(footer).not.toContain(longInput); expect(html).not.toContain("max-h-28");
    expect(onConfirm).not.toHaveBeenCalled(); expect(onDismiss).not.toHaveBeenCalled();
  });

  it("never offers confirmation for ambiguous or missing matches even if a malformed response includes a candidate", () => {
    for (const status of ["AMBIGUOUS", "NO_MATCH"] as const) {
      const f = fixture(); f.preview.result.status = status;
      const html = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: f.preview,
        error: null, onMatch: vi.fn(), onConfirm: vi.fn(), onDismiss: vi.fn() }));
      expect(html).not.toContain("确认执行此行动"); expect(html).toContain("没有执行行动");
    }
  });
});
