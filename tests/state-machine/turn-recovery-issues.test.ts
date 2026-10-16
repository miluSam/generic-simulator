import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { narrativeNoExecutionFeedback } from "../../core/state-machine/play-feedback";
import { TurnRecoveryPanel } from "../../app/components/TurnRecoveryPanel";
import type { NarrativeProgress } from "../../app/tauri/types";

const rejectedNotice = "AI 旁白未通过事实验收，已采用本地结果；没有执行未确认的行动，也未推进任务。";
const lowConfidenceNotice = "AI 旁白的事实核验信心不足，已采用本地结果；没有执行未确认的行动，也未推进任务。";

function progress(changes: NarrativeProgress["changes"]): NarrativeProgress {
  return { summary: "", changes } as NarrativeProgress;
}

function panel(feedback: NonNullable<ReturnType<typeof narrativeNoExecutionFeedback>>, hasDraft: boolean) {
  return renderToStaticMarkup(createElement(TurnRecoveryPanel, {
    feedback, inference: null, objective: null, actions: [], canMatch: false, disabled: false, hasDraft,
    onAction: () => {}, onMatch: () => {}, onBrowse: () => {}, onEdit: () => {}, onRegenerate: () => {},
  }));
}

describe("rejected turn recovery", () => {
  it("collects host review issue categories without any rejected prose", () => {
    const feedback = narrativeNoExecutionFeedback("NOT_EXECUTED", progress([
      { kind: "MECHANICAL_REVIEW", label: rejectedNotice },
      { kind: "REVIEW_ISSUE", label: "旁白补写了资料里没有的内容" },
      { kind: "REVIEW_ISSUE", label: "旁白替你做了你没有做的事" },
    ]))!;
    expect(feedback.reason).toBe("FACT_REVIEW_REJECTED");
    expect(feedback.issues).toEqual(["旁白补写了资料里没有的内容", "旁白替你做了你没有做的事"]);
    const html = panel(feedback, true);
    expect(html).toContain("核验指出");
    expect(html).toContain("旁白替你做了你没有做的事");
    expect(html).toContain("用保留的输入重新生成这一轮");
    expect(html).toContain("按用量计费");
  });

  it("does not claim a violation for low confidence or old records", () => {
    const low = narrativeNoExecutionFeedback("NOT_EXECUTED", progress([{ kind: "MECHANICAL_REVIEW", label: lowConfidenceNotice }]))!;
    expect(low.issues).toEqual([]);
    expect(panel(low, true)).not.toContain("核验指出");
    const unknown = narrativeNoExecutionFeedback("NOT_EXECUTED", progress([]))!;
    expect(unknown.reason).toBe("UNKNOWN");
    expect(panel(unknown, true)).not.toContain("用保留的输入重新生成");
  });

  it("offers regeneration only when the original input is still kept", () => {
    const feedback = narrativeNoExecutionFeedback("NOT_EXECUTED", progress([{ kind: "MECHANICAL_REVIEW", label: rejectedNotice }]))!;
    expect(panel(feedback, false)).not.toContain("用保留的输入重新生成");
    expect(panel(feedback, true)).toContain("用保留的输入重新生成");
  });
});
