import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { SceneInteractionModel } from "@app/tauri/types";
import { ActionMatchPanel } from "@app/components/ActionMatchPanel";
import { actionMatchPreviewCurrent, prepareMatchedActionSubmission, type ActionMatchPreview, type ActionMatchView } from "@core/state-machine/action-match";
import { createPlayRequestGuard, createPlaySessionStore } from "@core/state-machine/play-session";
import { prepareSceneSubmission } from "@core/state-machine/interaction-inference";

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
        available: true, reasons: [], difficulty: "中" }] }] };
  return { input, view, preview, model };
}

describe("explicit AI action confirmation", () => {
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
    expect(html).toContain("确认后才按当前行动规则执行"); expect(html).not.toContain("重新匹配一次");
    expect(onMatch).not.toHaveBeenCalled(); expect(onConfirm).not.toHaveBeenCalled();
    const idle = renderToStaticMarkup(createElement(ActionMatchPanel, { busy: false, disabled: false, preview: null,
      error: "网络连接未完成", onMatch, onConfirm, onDismiss: vi.fn() }));
    expect(idle).toContain("调用一次 AI"); expect(idle).toContain("不会自动重试"); expect(idle).not.toContain("确认执行此行动");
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
