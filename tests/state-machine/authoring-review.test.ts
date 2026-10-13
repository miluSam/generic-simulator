import { describe, expect, it } from "vitest";
import { authoringReviewFeedback, authoringReviewMessage } from "@core/state-machine/authoring-review";
import { narrativeErrorMessage, narrativeFailureMessage } from "@core/state-machine/play-feedback";
import { createPlaySessionStore, reconcilePlayReceipt } from "@core/state-machine/play-session";
import type { NarrativeGenerationStatus } from "@app/tauri/types";

const codes = ["QUANTITY_UNSUPPORTED", "IDENTITY_UNSUPPORTED", "CAUSE_UNSUPPORTED", "CERTAINTY_INFLATED",
  "UNOBSERVED_AS_ABSENCE", "ACTION_EFFECT_UNSUPPORTED", "SOURCE_ATTRIBUTION_LOST", "OTHER_UNSUPPORTED"];

describe("authoring revision feedback", () => {
  it("maps only the exact host code set to actionable safe reasons", () => {
    const error = `AUTHORING_REVIEW_REJECTED:${codes.join(",")}`;
    const feedback = authoringReviewFeedback(error)!;
    expect(feedback.kind).toBe("revision");
    expect(feedback.issues).toHaveLength(8);
    expect(feedback.issues.join("\n")).toMatch(/数量或读数.*身份.*因果.*不确定.*没有观察到.*行动规则.*来源归属.*材料无法支持/s);
    expect(narrativeErrorMessage(new Error(error))).toBe(authoringReviewMessage(error));
    expect(narrativeErrorMessage(error)).toContain("原进度没有变化");
    expect(narrativeErrorMessage(error)).toContain("再次生成会调用模型");
    expect(narrativeErrorMessage(error)).not.toContain("AUTHORING_REVIEW");
    expect(authoringReviewFeedback("AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED,CAUSE_UNSUPPORTED")?.issues).toHaveLength(1);
  });

  it("distinguishes incomplete review from a rejected author plan", () => {
    const feedback = authoringReviewFeedback("AUTHORING_REVIEW_UNAVAILABLE")!;
    expect(feedback).toMatchObject({ kind: "unavailable", issues: [] });
    expect(feedback.message).toContain("并不表示你的方向有问题");
    expect(feedback.message).toContain("不会自动重试");
    expect(authoringReviewMessage("AUTHORING_REVIEW_UNAVAILABLE")).not.toContain("需要调整");
  });

  it.each([
    "AUTHORING_REVIEW_REJECTED:", "AUTHORING_REVIEW_REJECTED:UNKNOWN",
    "AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED,SECRET_FINDING",
    "AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED,",
    "AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED\n",
    "AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED\n隐藏材料原文：secret-finding",
    "AUTHORING_REVIEW_REJECTED:CAUSE_UNSUPPORTED {\"quote\":\"secret-finding\"}",
    "AUTHORING_REVIEW_UNAVAILABLE: secret-token", " AUTHORING_REVIEW_UNAVAILABLE",
    "AUTHORING_REVIEW_REJECTED:" + Array(9).fill("CAUSE_UNSUPPORTED").join(","),
  ])("does not echo malformed review envelopes or model quotes: %s", (error) => {
    expect(authoringReviewFeedback(error)).toBeNull();
    expect(narrativeErrorMessage(error)).toBe(narrativeFailureMessage("UNKNOWN"));
    expect(narrativeErrorMessage(error)).not.toMatch(/secret|quote|CAUSE_UNSUPPORTED|AUTHORING_REVIEW/);
  });

  it("keeps the exact continuation direction after rejection and safe reentry without inventing its reason", () => {
    const scope = { worldbookId: 1, branchId: 2 }, other = { ...scope, branchId: 3 };
    const store = createPlaySessionStore();
    const direction = "  核对登记材料，不能据此断定有人调包。\n";
    store.update(scope, "chatInput", "稍后再问人物");
    store.update(scope, "chapterDirection", direction);
    store.update(other, "chapterDirection", "另一条时间线的方向");
    store.begin(scope, "author-1", "chapterDirection");
    expect(store.finish(scope, "author-1", null)).toBe(true);
    expect(store.pending(scope)).toBeNull();
    expect(store.read(scope)).toEqual({ chatInput: "稍后再问人物", chapterDirection: direction });
    expect(store.read(other).chapterDirection).toBe("另一条时间线的方向");
    // A status receipt has no authoring issue codes: reentry stays generic.
    store.begin(scope, "author-2", "chapterDirection");
    const failed = { ...scope, running: false, stage: "FAILED", requestId: "author-2", resultNodeId: null,
      outcome: null, failureKind: "UNKNOWN", startedAt: null, finishedAt: null } as NarrativeGenerationStatus;
    expect(reconcilePlayReceipt(store, scope, failed)).toBe(true);
    expect(store.read(scope).chapterDirection).toBe(direction);
    expect(store.pending(scope)).toBeNull();
    expect(narrativeFailureMessage(failed.failureKind)).not.toContain("因果");
  });
});
