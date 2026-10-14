import { afterEach, describe, expect, it, vi } from "vitest";
import { createPlaySessionStore, createPlayRequestGuard, reconcilePlayReceipt, samePlayScope, watchNarrativeGeneration } from "@core/state-machine/play-session";
import type { NarrativeGenerationStatus } from "@app/tauri/types";

const main = { worldbookId: 1, branchId: 2 };
const otherBranch = { worldbookId: 1, branchId: 3 };
const otherWorld = { worldbookId: 2, branchId: 2 };
function receipt(extra: Partial<NarrativeGenerationStatus> = {}): NarrativeGenerationStatus {
  return { ...main, running: false, requestId: "turn-1", startedAtMs: 10, stage: "SUCCEEDED", resultNodeId: 15, failureKind: null, outcome: "COMPLETED", ...extra };
}

describe("play session drafts and background receipts", () => {
  it("retains exact drafts across page visits while isolating worlds, branches and continuation text", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "  我想问问\n你记得吗？  ");
    session.update(main, "chapterDirection", "想去海边");
    session.update(otherBranch, "chatInput", "另一条路线");
    expect(session.read(main)).toEqual({ chatInput: "  我想问问\n你记得吗？  ", chapterDirection: "想去海边" });
    expect(session.read(otherBranch)).toEqual({ chatInput: "另一条路线", chapterDirection: "" });
    expect(session.read(otherWorld)).toEqual({ chatInput: "", chapterDirection: "" });
    const copy = session.read(main); copy.chatInput = "外部修改";
    expect(session.read(main).chatInput).toContain("你记得吗");
  });

  it("clears only the submitted field on a matching committed receipt, once", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "明天再见");
    session.update(main, "chapterDirection", "尚未提交的想法");
    session.begin(main, "turn-1", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt())).toBe(true);
    expect(session.read(main)).toEqual({ chatInput: "", chapterDirection: "尚未提交的想法" });
    session.update(main, "chatInput", "刚写的新话");
    expect(reconcilePlayReceipt(session, main, receipt())).toBe(false);
    expect(session.read(main).chatInput).toBe("刚写的新话");
  });

  it.each(["live", "recovered"] as const)("retains exact input and target for a committed no-op (%s), without a pending retry", (source) => {
    const session = createPlaySessionStore();
    const input = "  我留在原地，听听风机。\n先不操作任何物品。  ";
    session.update(main, "chatInput", input);
    session.update(main, "chapterDirection", "尚未提交的方向");
    session.setDialogueTarget(main, { targetKey: "actor-4", actionId: "talk" });
    session.begin(main, "turn-1", "chatInput");
    const completed = source === "live" ? session.finish(main, "turn-1", "NOT_EXECUTED")
      : reconcilePlayReceipt(session, main, receipt({ outcome: "NOT_EXECUTED" }));
    expect(completed).toBe(true);
    expect(session.read(main)).toEqual({ chatInput: input, chapterDirection: "尚未提交的方向" });
    expect(session.dialogueTarget(main)).toEqual({ targetKey: "actor-4", actionId: "talk" });
    expect(session.pending(main)).toBeNull();
    expect(session.hasAttempted(main)).toBe(true);
    // A saved no-op cannot clear the text when the same receipt is read again.
    expect(reconcilePlayReceipt(session, main, receipt({ outcome: "NOT_EXECUTED" }))).toBe(false);
    // Only a new explicit request can consume the preserved/edited draft.
    session.update(main, "chatInput", "我想换个问题");
    session.begin(main, "turn-2", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt())).toBe(false);
    expect(session.read(main).chatInput).toBe("我想换个问题");
    expect(reconcilePlayReceipt(session, main, receipt({ requestId: "turn-2" }))).toBe(true);
    expect(session.read(main).chatInput).toBe("");
  });

  it.each([null, undefined])("preserves drafts when an older committed result has no explicit outcome (%s)", (outcome) => {
    const session = createPlaySessionStore();
    session.update(main, "chapterDirection", "先留着这段想法");
    session.begin(main, "turn-1", "chapterDirection");
    expect(reconcilePlayReceipt(session, main, receipt({ outcome }))).toBe(true);
    expect(session.read(main).chapterDirection).toBe("先留着这段想法");
    expect(session.pending(main)).toBeNull();
    session.update(main, "chatInput", "也不能因收到 done 就清掉");
    session.begin(main, "turn-2", "chatInput");
    expect(session.finish(main, "turn-2", outcome)).toBe(true);
    expect(session.read(main).chatInput).toBe("也不能因收到 done 就清掉");
  });

  it("remembers only scoped dialogue identifiers, without leaking a target into another branch", () => {
    const session = createPlaySessionStore();
    session.setDialogueTarget(main, { targetKey: "actor-4", actionId: "talk" });
    expect(session.dialogueTarget(main)).toEqual({ targetKey: "actor-4", actionId: "talk" });
    expect(session.dialogueTarget(otherBranch)).toBeNull();
    expect(session.dialogueTarget(otherWorld)).toBeNull();
    const copy = session.dialogueTarget(main)!; copy.targetKey = "actor-9";
    expect(session.dialogueTarget(main)?.targetKey).toBe("actor-4");
    session.setDialogueTarget(main, null);
    expect(session.dialogueTarget(main)).toBeNull();
  });

  it("never treats idle, missing node, wrong request or another branch receipt as success", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "失败后仍需发送");
    session.begin(main, "turn-1", "chatInput");
    for (const status of [receipt({ stage: "IDLE", requestId: null, resultNodeId: null }),
      receipt({ running: true, stage: "STREAMING" }), receipt({ resultNodeId: null }), receipt({ resultNodeId: 0 }),
      receipt({ requestId: "other" }), receipt(otherBranch), receipt(otherWorld)]) {
      expect(reconcilePlayReceipt(session, main, status)).toBe(false);
      expect(session.read(main).chatInput).toBe("失败后仍需发送");
    }
    expect(session.pending(main)).toBe("turn-1");
  });

  it("preserves failed input and records attempts so returning to an empty world cannot auto-retry", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "我的开场");
    session.begin(main, "turn-1", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ stage: "FAILED", resultNodeId: null }))).toBe(true);
    expect(session.read(main).chatInput).toBe("我的开场");
    expect(session.hasAttempted(main)).toBe(true);
    expect(session.hasAttempted(otherBranch)).toBe(false);
    expect(session.pending(main)).toBeNull();
  });

  it.each(["MODEL_OUTPUT_INVALID", "FACT_REVIEW_REJECTED", "FACT_REVIEW_LOW_CONFIDENCE", "FACT_REVIEW_UNAVAILABLE", "UNKNOWN"] as const)("preserves input and dialogue target for %s, then allows a new explicit request", (failureKind) => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "  我再仔细看看\n");
    session.update(main, "chapterDirection", "还未提交的续章方向");
    session.setDialogueTarget(main, { targetKey: "actor-4", actionId: "talk" });
    session.begin(main, "turn-1", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ stage: "FAILED", resultNodeId: null, failureKind }))).toBe(true);
    expect(session.read(main)).toEqual({ chatInput: "  我再仔细看看\n", chapterDirection: "还未提交的续章方向" });
    expect(session.dialogueTarget(main)).toEqual({ targetKey: "actor-4", actionId: "talk" });
    expect(session.pending(main)).toBeNull();
    session.begin(main, "turn-2", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ stage: "FAILED", resultNodeId: null, failureKind }))).toBe(false);
    expect(session.pending(main)).toBe("turn-2");
    expect(reconcilePlayReceipt(session, main, receipt({ requestId: "turn-2" }))).toBe(true);
    expect(session.read(main).chatInput).toBe("");
  });

  it("keeps original input and target after an immediate invalid-output error, then ignores late failed receipts", () => {
    const session = createPlaySessionStore();
    const text = "  检查交接记录，不要取走物品。\n";
    session.update(main, "chatInput", text);
    session.setDialogueTarget(main, { targetKey: "actor-4", actionId: "talk" });
    session.begin(main, "turn-1", "chatInput");
    expect(session.finish(main, "turn-1", null)).toBe(true);
    expect(session.read(main).chatInput).toBe(text);
    expect(session.dialogueTarget(main)).toEqual({ targetKey: "actor-4", actionId: "talk" });
    expect(session.pending(main)).toBeNull();
    expect(session.hasAttempted(main)).toBe(true);
    session.update(main, "chatInput", "这次只看看，不取走");
    session.begin(main, "turn-2", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ stage: "FAILED", outcome: null,
      resultNodeId: null, failureKind: "MODEL_OUTPUT_INVALID" }))).toBe(false);
    expect(session.pending(main)).toBe("turn-2");
    expect(session.read(main).chatInput).toBe("这次只看看，不取走");
  });

  it("does not erase edited drafts, unsent chat beside a button action, or another pending request", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "旧输入");
    session.begin(main, "turn-1", "chatInput");
    session.update(main, "chatInput", "新输入");
    reconcilePlayReceipt(session, main, receipt());
    expect(session.read(main).chatInput).toBe("新输入");
    session.begin(main, "turn-2", null);
    reconcilePlayReceipt(session, main, receipt({ requestId: "turn-2" }));
    expect(session.read(main).chatInput).toBe("新输入");
    session.begin(main, "turn-3", "chatInput");
    expect(session.finish(main, "turn-2", "COMPLETED")).toBe(false);
    expect(session.pending(main)).toBe("turn-3");
  });

  it("recovers a successful continuation without clearing ordinary chat", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "以后再问");
    session.update(main, "chapterDirection", "寻找新线索");
    session.begin(main, "turn-1", "chapterDirection");
    reconcilePlayReceipt(session, main, receipt());
    expect(session.read(main)).toEqual({ chatInput: "以后再问", chapterDirection: "" });
  });

  it("does not accept outcome alone without a successful matching receipt", () => {
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "仍需确认的输入");
    session.begin(main, "turn-1", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ stage: "FAILED", resultNodeId: null, outcome: "COMPLETED" }))).toBe(true);
    expect(session.read(main).chatInput).toBe("仍需确认的输入");
    session.begin(main, "turn-2", "chatInput");
    expect(reconcilePlayReceipt(session, main, receipt({ ...otherBranch, requestId: "turn-2", outcome: "NOT_EXECUTED" }))).toBe(false);
    expect(session.pending(main)).toBe("turn-2");
  });

  it("invalidates callbacks across request replacement, switching branches and leaving then returning", () => {
    const guard = createPlayRequestGuard();
    const first = guard.begin(main);
    expect(first.isCurrent(main)).toBe(true);
    expect(first.isCurrent(otherBranch)).toBe(false);
    expect(first.isCurrent(otherWorld)).toBe(false);
    const second = guard.begin(main);
    expect(first.isCurrent(main)).toBe(false);
    expect(second.isCurrent(main)).toBe(true);
    guard.invalidate();
    expect(second.isCurrent(main)).toBe(false);
    expect(samePlayScope(null, main)).toBe(false);
  });
});

describe("branch generation status polling", () => {
  afterEach(() => vi.useRealTimers());
  it("polls only the captured live branch, then refreshes once and stops on success", async () => {
    vi.useFakeTimers();
    const readStatus = vi.fn().mockResolvedValueOnce(receipt({ running: true, stage: "STREAMING", resultNodeId: null }))
      .mockResolvedValueOnce(receipt());
    const onComplete = vi.fn(); const onError = vi.fn();
    const stop = watchNarrativeGeneration({ scope: main, readStatus, isCurrent: () => true, onComplete, onError });
    expect(readStatus).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1800);
    expect(readStatus).toHaveBeenCalledWith(main);
    expect(onComplete).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1800);
    expect(onComplete).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(10000);
    expect(readStatus).toHaveBeenCalledTimes(2);
    expect(onError).not.toHaveBeenCalled(); stop();
  });
  it("stops on failure or idle without inventing a successful node or retrying generation", async () => {
    vi.useFakeTimers();
    for (const stage of ["FAILED", "IDLE"] as const) {
      const readStatus = vi.fn().mockResolvedValue(receipt({ stage, resultNodeId: null }));
      const onComplete = vi.fn();
      watchNarrativeGeneration({ scope: main, readStatus, isCurrent: () => true, onComplete, onError: vi.fn() });
      await vi.advanceTimersByTimeAsync(10000);
      expect(readStatus).toHaveBeenCalledTimes(1);
      expect(onComplete).toHaveBeenCalledWith(expect.objectContaining({ stage, resultNodeId: null }));
    }
  });
  it("stops polling a committed no-op and preserves the input during background reconciliation", async () => {
    vi.useFakeTimers();
    const session = createPlaySessionStore();
    session.update(main, "chatInput", "我还想把这件事说清楚");
    session.begin(main, "turn-1", "chatInput");
    const readStatus = vi.fn().mockResolvedValue(receipt({ outcome: "NOT_EXECUTED" }));
    const onComplete = vi.fn((status: NarrativeGenerationStatus) => { reconcilePlayReceipt(session, main, status); });
    watchNarrativeGeneration({ scope: main, readStatus, isCurrent: () => true, onComplete, onError: vi.fn() });
    await vi.advanceTimersByTimeAsync(20000);
    expect(readStatus).toHaveBeenCalledTimes(1);
    expect(onComplete).toHaveBeenCalledTimes(1);
    expect(session.pending(main)).toBeNull();
    expect(session.read(main).chatInput).toBe("我还想把这件事说清楚");
  });
  it("cleans scheduled work and ignores a response arriving after departure", async () => {
    vi.useFakeTimers();
    let finish!: (value: NarrativeGenerationStatus) => void;
    const readStatus = vi.fn(() => new Promise<NarrativeGenerationStatus>((resolve) => { finish = resolve; }));
    const onComplete = vi.fn(); const onError = vi.fn();
    const stop = watchNarrativeGeneration({ scope: main, readStatus, isCurrent: () => true, onComplete, onError });
    await vi.advanceTimersByTimeAsync(1800);
    await vi.advanceTimersByTimeAsync(6000);
    expect(readStatus).toHaveBeenCalledTimes(1); // no overlapping reads
    stop(); finish(receipt());
    await vi.advanceTimersByTimeAsync(6000);
    expect(onComplete).not.toHaveBeenCalled(); expect(onError).not.toHaveBeenCalled();
    const neverStarted = vi.fn();
    const cancel = watchNarrativeGeneration({ scope: main, readStatus: neverStarted, isCurrent: () => true, onComplete, onError });
    cancel(); await vi.advanceTimersByTimeAsync(6000);
    expect(neverStarted).not.toHaveBeenCalled();
  });
  it("does not accept a mismatched branch or repeatedly retry a status read error", async () => {
    vi.useFakeTimers();
    for (const readStatus of [vi.fn().mockResolvedValue(receipt(otherBranch)), vi.fn().mockRejectedValue(new Error("offline"))]) {
      const onComplete = vi.fn(); const onError = vi.fn();
      watchNarrativeGeneration({ scope: main, readStatus, isCurrent: () => true, onComplete, onError });
      await vi.advanceTimersByTimeAsync(10000);
      expect(readStatus).toHaveBeenCalledTimes(1);
      expect(onComplete).not.toHaveBeenCalled(); expect(onError).toHaveBeenCalledTimes(1);
    }
  });
});
