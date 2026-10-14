import { describe, expect, it } from "vitest";
import type { NarrativeNodeSummary } from "@app/tauri/types";
import { buildOpeningSubmission, canExpandAuthorOpening, isAuthorOpening } from "@core/state-machine/author-opening";
import { createPlaySessionStore, reconcilePlayReceipt } from "@core/state-machine/play-session";

const scope = { worldbookId: 1, branchId: 2 };
const opening: NarrativeNodeSummary = { ...scope, id: 8, nodeType: "START", mode: "DIALOGUE",
  currentScene: "整理桌", currentTask: "核对编号", prosePreview: "从这里开始。", selectedChoice: null,
  inputText: null, choiceSet: [], createdAt: null, outcome: "COMPLETED",
  progress: { summary: "起始处境", changes: [{ kind: "INITIAL_PUBLIC_SETUP_READY", label: "作者设定已显示" }] } };

describe("authored opening lifecycle", () => {
  it.each(["AUTHOR", "AI"] as const)("preserves exact drafts and target after a recovered %s opening receipt", mode => {
    const session = createPlaySessionStore();
    session.update(scope, "chatInput", "  我先不走。\n想问一下编号。  ");
    session.update(scope, "chapterDirection", "尚未发送的方向");
    session.setDialogueTarget(scope, { targetKey: "akui", actionId: "talk" });
    const before = session.read(scope), target = session.dialogueTarget(scope);
    const request = mode === "AUTHOR" ? buildOpeningSubmission() : buildOpeningSubmission(mode);
    expect(request.openingMode).toBe(mode);
    expect(request.customInput).toBeNull();
    expect(request.actionId).toBeNull();
    session.begin(scope, "opening", request.customInput ? "chatInput" : null);
    expect(reconcilePlayReceipt(session, scope, { ...scope, requestId: "opening", running: false,
      startedAtMs: 1, stage: "SUCCEEDED", resultNodeId: 8, failureKind: null, outcome: "COMPLETED" })).toBe(true);
    expect(session.read(scope)).toEqual(before);
    expect(session.dialogueTarget(scope)).toEqual(target);
  });

  it("offers expansion only for the sole successful authored start, never later turns or a failed opening", () => {
    expect(canExpandAuthorOpening([opening])).toBe(true);
    expect(canExpandAuthorOpening([])).toBe(false);
    expect(canExpandAuthorOpening([opening, { ...opening, id: 9, nodeType: "TURN" }])).toBe(false);
    for (const changed of [
      { outcome: "NOT_EXECUTED" as const }, { outcome: undefined }, { nodeType: "SNAPSHOT_RESTORE" },
      { nodeType: "OPENING_EXPANSION" }, { inputText: "去标签台" }, { selectedChoice: "查看" },
      { progress: { summary: "开场未采用", changes: [{ kind: "INITIAL_PUBLIC_SETUP", label: "回退" }] } },
    ]) expect(isAuthorOpening({ ...opening, ...changed })).toBe(false);
  });
});
