import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { desktopApi } from "@app/tauri/api";
import type { NarrativeGenerationStatus, StoryContinuationRevisionDto } from "@app/tauri/types";
import { StoryContinuationRevisionCard, StoryContinuationRevisionPanel } from "@app/components/StoryContinuationRevisionPanel";
import { continuationRevisionStillRelevant, createContinuationRevisionReader, prepareContinuationRevision, continuationRevisionIssues,
  type ContinuationRevisionView, type ContinuationRevisionState } from "@core/state-machine/story-continuation-revision";
import { buildStoryContinuationSubmission, narrativeFailureKind, narrativeFailureMessage } from "@core/state-machine/play-feedback";
import { createPlaySessionStore, reconcilePlayReceipt } from "@core/state-machine/play-session";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const view: ContinuationRevisionView = { worldbookId: 22, branchId: 67, headNodeId: 372, sceneVersion: 9 };
function candidate(extra: Partial<StoryContinuationRevisionDto> = {}): StoryContinuationRevisionDto {
  return { reviewCallId: 456, worldbookId: 22, branchId: 67, worldbookVersionId: 22,
    sourceNodeId: 372, canRevise: true, issueCodes: ["IDENTITY_UNSUPPORTED"], createdAt: "2026-10-14", ...extra };
}
function deferred<T>() { let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; }); return { promise, resolve }; }

describe("explicit continuation revision recovery", () => {
  it("reads only the requested scope and attaches a rejected candidate solely to an explicit continuation", async () => {
    vi.mocked(invoke).mockReset(); vi.mocked(invoke).mockResolvedValueOnce(candidate()).mockResolvedValueOnce("request-1");
    const saved = await desktopApi.getStoryContinuationRevision(view.worldbookId, view.branchId);
    expect(invoke).toHaveBeenCalledExactlyOnceWith("get_story_continuation_revision", { worldbookId: 22, branchId: 67 });
    const direction = "只记录可见笔画，不据此确定书写者。\n保留待查问题。";
    const submission = prepareContinuationRevision(saved!, view, view, direction)!;
    expect(submission).toEqual({ ...buildStoryContinuationSubmission(direction), continuationRevisionCallId: 456 });
    expect(submission).toMatchObject({ mode: "CONTINUE_STORY", selectedChoice: null, customInput: direction,
      actionId: null, targetEntityType: null, targetEntityKey: null });
    expect(buildStoryContinuationSubmission(direction)).not.toHaveProperty("continuationRevisionCallId");
    await desktopApi.streamNarrativeTurn({ worldbookId: 22, branchId: 67, ...submission,
      requestId: "request-1", progressEventName: "revision-result" });
    expect(invoke).toHaveBeenLastCalledWith("stream_narrative_turn", { input: {
      worldbookId: 22, branchId: 67, ...submission, requestId: "request-1", progressEventName: "revision-result" } });
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("rejects changed world, branch, head, refresh epoch and invalid or expired candidates", () => {
    for (const changed of [{ ...view, worldbookId: 23 }, { ...view, branchId: 68 },
      { ...view, headNodeId: 373 }, { ...view, sceneVersion: 10 }, null]) {
      expect(prepareContinuationRevision(candidate(), view, changed, "新方向")).toBeNull();
    }
    for (const extra of [{ worldbookId: 23 }, { branchId: 68 }, { sourceNodeId: 371 }, { reviewCallId: 0 },
      { reviewCallId: 1.2 }, { worldbookVersionId: -1 }, { canRevise: false }]) {
      expect(prepareContinuationRevision(candidate(extra), view, view, "新方向")).toBeNull();
    }
  });

  it("recovers the candidate on entry and displays expired candidates without granting a revision", async () => {
    const states: ContinuationRevisionState[] = [];
    const read = vi.fn().mockResolvedValueOnce(candidate()).mockResolvedValueOnce(candidate({ canRevise: false, sourceNodeId: 370 }));
    const reader = createContinuationRevisionReader(read, state => states.push(state));
    await reader.load(view);
    expect(states.at(-1)).toEqual({ status: "ready", view, candidate: candidate() });
    await reader.load(view);
    expect(states.at(-1)).toMatchObject({ status: "ready", candidate: { canRevise: false, sourceNodeId: 370 } });
    expect(read).toHaveBeenCalledTimes(2);
    const html = renderToStaticMarkup(createElement(StoryContinuationRevisionCard,
      { candidate: candidate({ canRevise: false }), disabled: false, onRevise: vi.fn() }));
    expect(html).toContain("不能直接修订"); expect(html).not.toContain("<button");
  });


  it("stops showing a rejected plan once the story has moved past where it was drafted", () => {
    // 真实白鸥角灯塔：第一章末被拒的预案，第二章打完仍在章末说「旧预案不能直接修订」
    expect(continuationRevisionStillRelevant(candidate({ canRevise: false, sourceNodeId: 370 }), view)).toBe(false);
    expect(continuationRevisionStillRelevant(candidate({ canRevise: false }), view)).toBe(true);
    expect(continuationRevisionStillRelevant(candidate(), view)).toBe(true);
  });
  it("drops delayed replies after navigation or a newer read, even on return to the same branch", async () => {
    const old = deferred<StoryContinuationRevisionDto | null>(), fresh = deferred<StoryContinuationRevisionDto | null>();
    const states: ContinuationRevisionState[] = [];
    const read = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
    const reader = createContinuationRevisionReader(read, state => states.push(state));
    const oldLoad = reader.load(view); reader.cancel();
    const newLoad = reader.load(view);
    fresh.resolve(candidate({ reviewCallId: 460 })); await newLoad;
    old.resolve(candidate()); await oldLoad;
    expect(states.at(-1)).toMatchObject({ status: "ready", candidate: { reviewCallId: 460 } });
    expect(states.filter(state => state.status === "ready")).toHaveLength(1);
    reader.cancel();
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("hides absent candidates and handles stale or failed reads without leaking errors or retrying", async () => {
    const states: ContinuationRevisionState[] = [];
    const read = vi.fn().mockResolvedValueOnce(null).mockResolvedValueOnce(candidate({ branchId: 99 }))
      .mockResolvedValueOnce(candidate({ sourceNodeId: 399 })).mockRejectedValueOnce(new Error("private raw draft: hidden-finding"));
    const reader = createContinuationRevisionReader(read, state => states.push(state));
    await reader.load(view); expect(states.at(-1)).toEqual({ status: "hidden" });
    for (let i = 0; i < 3; i++) {
      await reader.load(view);
      expect(states.at(-1)).toMatchObject({ status: "error" });
      expect(JSON.stringify(states.at(-1))).not.toMatch(/private|hidden-finding/);
    }
    expect(read).toHaveBeenCalledTimes(4);
  });

  it("shows safe reasons and paid-call distinction without unpublished content or source IDs", () => {
    const confirm = vi.fn();
    const saved = { ...candidate(), rawDraft: "future-secret-finding", quote: "future-hidden-quote" };
    const html = renderToStaticMarkup(createElement(StoryContinuationRevisionCard,
      { candidate: saved, disabled: true, onRevise: confirm }));
    expect(html).toContain("身份待核实"); expect(html).toContain("修订这份预案");
    expect(html).toContain("可能产生费用"); expect(html).toContain("不会自动重试");
    expect(html).toContain("原稿已保留，可补充方向后修订");
    expect(html).not.toContain("方向已保留");
    expect(html).toContain("另外构思新预案"); expect(html).toContain("disabled");
    expect(html).not.toMatch(/456|372|future-secret|future-hidden|IDENTITY_UNSUPPORTED/);
    expect(confirm).not.toHaveBeenCalled();
    expect(continuationRevisionIssues(candidate({ issueCodes: ["UNKNOWN:future-secret"] })).join()).not.toContain("future-secret");
    vi.mocked(invoke).mockClear();
    renderToStaticMarkup(createElement(StoryContinuationRevisionPanel, { view, disabled: false, onRevise: vi.fn() }));
    expect(invoke).not.toHaveBeenCalled();
  });

  it("keeps the revision action visible while collapsing detailed reasons and call policy", () => {
    const html = renderToStaticMarkup(createElement(StoryContinuationRevisionCard,
      { candidate: candidate({ issueCodes: ["IDENTITY_UNSUPPORTED", "CAUSE_UNSUPPORTED"] }), disabled: false, onRevise: vi.fn() }));
    const main = html.slice(0, html.indexOf("<details"));
    expect(main).toContain("修订这份预案"); expect(main).toContain("不会自动重试");
    expect(main).not.toContain("身份待核实"); expect(main).not.toContain("因果结论");
    expect(html).toMatch(/<details[^>]*><summary/); expect(html).not.toMatch(/<details[^>]*\bopen\b/);
    expect(html).toContain("身份待核实"); expect(html).toContain("因果结论");
  });

  it.each(["AUTHORING_REVIEW_REJECTED", "AUTHORING_REVIEW_UNAVAILABLE", "CONTINUATION_STRUCTURE_REJECTED"] as const)("keeps direction and ordinary input after a recovered %s", (failureKind) => {
    const session = createPlaySessionStore(), direction = "  只写材料能证明的结论。\n";
    session.update(view, "chapterDirection", direction); session.update(view, "chatInput", "稍后询问人物");
    session.begin(view, "revision-1", "chapterDirection");
    const receipt: NarrativeGenerationStatus = { worldbookId: 22, branchId: 67, running: false,
      requestId: "revision-1", startedAtMs: 1, stage: "FAILED", resultNodeId: null, failureKind, outcome: null };
    expect(reconcilePlayReceipt(session, view, receipt)).toBe(true);
    expect(session.read(view)).toEqual({ chapterDirection: direction, chatInput: "稍后询问人物" });
    expect(session.pending(view)).toBeNull();
    expect(narrativeFailureMessage(failureKind)).toContain("作者预案");
    expect(narrativeFailureMessage(failureKind)).toContain("不会自动重试");
    expect(narrativeFailureMessage(failureKind)).not.toContain("本轮正文");
    session.begin(view, "revision-2", "chapterDirection");
    session.finish(view, "revision-2", "COMPLETED");
    expect(session.read(view)).toEqual({ chapterDirection: "", chatInput: "稍后询问人物" });
  });

  it("classifies only exact safe authoring envelopes", () => {
    expect(narrativeFailureKind("AUTHORING_REVIEW_REJECTED:IDENTITY_UNSUPPORTED")).toBe("AUTHORING_REVIEW_REJECTED");
    expect(narrativeFailureKind(new Error("AUTHORING_REVIEW_UNAVAILABLE"))).toBe("AUTHORING_REVIEW_UNAVAILABLE");
    expect(narrativeFailureKind("AUTHORING_REVIEW_REJECTED:IDENTITY_UNSUPPORTED\nsecret")).toBe("UNKNOWN");
    expect(narrativeFailureKind("CONTINUATION_STRUCTURE_REJECTED")).toBe("CONTINUATION_STRUCTURE_REJECTED");
    expect(narrativeFailureKind("CONTINUATION_STRUCTURE_REJECTED:future-secret")).toBe("UNKNOWN");
  });

  it("uses the same explicit revision for local structure failures without claiming content review", async () => {
    const saved = candidate({ candidateKind: "STRUCTURE_REJECTED", issueCodes: ["CHAPTER_REPEATS_EARNED_INFORMATION"] });
    const confirm = vi.fn();
    const states: ContinuationRevisionState[] = [];
    const reader = createContinuationRevisionReader(vi.fn().mockResolvedValue(saved), state => states.push(state));
    await reader.load(view);
    expect(states.at(-1)).toMatchObject({ status: "ready", candidate: saved });
    const html = renderToStaticMarkup(createElement(StoryContinuationRevisionCard,
      { candidate: saved, disabled: false, onRevise: confirm }));
    expect(html).toContain("未通过玩法检查");
    expect(html).toContain("已经听到并确认的人物信息");
    expect(html).toContain("尚未进行内容审核");
    expect(html).toContain("会调用模型，不会自动重试");
    expect(html).not.toMatch(/CHAPTER_REPEATS|456|372/);
    expect(confirm).not.toHaveBeenCalled();
    const direction = "保留原稿，调查新材料。\n不要重复已知说法。";
    expect(prepareContinuationRevision(saved, view, view, direction)).toEqual({
      ...buildStoryContinuationSubmission(direction), continuationRevisionCallId: 456,
    });
    expect(continuationRevisionIssues(candidate({ candidateKind: "STRUCTURE_REJECTED", issueCodes: ["raw-future-secret"] })))
      .toEqual(["目标、完成条件或章节解答不符合当前可执行规则，需要修订后重新检查；尚未进行内容审核。"]);
    expect(prepareContinuationRevision(candidate({ candidateKind: "unknown" as never }), view, view, direction)).toBeNull();
  });
});
