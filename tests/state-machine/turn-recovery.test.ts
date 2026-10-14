import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { NarrativeProgress } from "@app/tauri/types";
import { TurnOutcomeBadge } from "@app/components/TurnOutcomeBadge";
import { TurnRecoveryPanel } from "@app/components/TurnRecoveryPanel";
import { currentInputActionFeedback, narrativeNoExecutionFeedback, narrativeOutcomeMessage, type ObjectiveInteraction } from "@core/state-machine/play-feedback";

const rejected = "AI 旁白未通过事实验收，已采用本地结果；没有执行未确认的行动，也未推进任务。";
const unavailable = "AI 旁白的事实验收未能完成，已采用本地结果；没有执行未确认的行动，也未推进任务。";
const lowConfidence = "AI 旁白的事实核验信心不足，已采用本地结果；没有执行未确认的行动，也未推进任务。";
const progress = (label: string, kind = "MECHANICAL_REVIEW"): NarrativeProgress => ({ summary: "未确认行动", changes: [{ kind, label }], currentObjective: "核对接收册" });
const action: ObjectiveInteraction = { group: { targetType: "LOCATION", targetKey: "desk", targetName: "接收台", actions: [] },
  action: { id: "inspect_desk", label: "调查接收台", intent: "inspect_location", kind: "INTERACT", difficulty: "低", available: true, reasons: [] } };

describe("no-execution recovery", () => {
  it("shows distinct host-confirmed rejection and incomplete-review reasons in live, recovery and history", () => {
    for (const [notice, reason, text] of [[rejected, "FACT_REVIEW_REJECTED", "正文核验未通过"],
      [unavailable, "FACT_REVIEW_UNAVAILABLE", "正文核验未完成"],
      [lowConfidence, "FACT_REVIEW_LOW_CONFIDENCE", "核验信心不足"]] as const) {
      const details = progress(notice);
      expect(narrativeNoExecutionFeedback("NOT_EXECUTED", details)?.reason).toBe(reason);
      expect(narrativeOutcomeMessage("NOT_EXECUTED", false, details)).toBe(narrativeOutcomeMessage("NOT_EXECUTED", true, details));
      const history = renderToStaticMarkup(createElement(TurnOutcomeBadge, { outcome: "NOT_EXECUTED", progress: details }));
      expect(history).toContain(text); expect(history).toContain("本轮未执行");
      expect(history).not.toContain("未保存");
    }
    expect(narrativeNoExecutionFeedback("NOT_EXECUTED", progress(rejected))?.explanation).toContain("不表示你的目标一定不可行");
    expect(narrativeNoExecutionFeedback("NOT_EXECUTED", progress(unavailable))?.explanation).toContain("不是行动规则已拒绝");
    expect(narrativeNoExecutionFeedback("NOT_EXECUTED", progress(lowConfidence))?.explanation).toContain("不表示已发现具体违规");
  });

  it("does not guess causes from old records, arbitrary model labels, raw details or normal completed turns", () => {
    for (const details of [null, progress("概率 0.84"), progress("consistent=true confidence=0.86"),
      progress(lowConfidence, "MODEL_TEXT"), progress(`${lowConfidence} secret-token`), progress(rejected, "MODEL_TEXT"), progress(`${rejected} secret-token`),
      { ...progress("其他信息"), summary: rejected }]) {
      const feedback = narrativeNoExecutionFeedback("NOT_EXECUTED", details);
      expect(feedback?.reason).toBe("UNKNOWN");
      expect(feedback?.explanation).not.toMatch(/secret-token|0\.84|余额/);
    }
    expect(narrativeNoExecutionFeedback("COMPLETED", progress(rejected))).toBeNull();
    expect(narrativeNoExecutionFeedback(undefined, progress(rejected))).toBeNull();
    // Legacy host rejection remains generic even when an old node also has a
    // probability; the absent decision kind cannot be reconstructed from it.
    expect(narrativeNoExecutionFeedback("NOT_EXECUTED", { ...progress(rejected), summary: "probability=0.86" })?.reason).toBe("FACT_REVIEW_REJECTED");
  });

  it("separates present rule gates from unbound language and from the previous turn's review result", () => {
    const rule = currentInputActionFeedback({ status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: "电量不足，至少需要 2 点" });
    expect(rule.label).toBe("当前行动条件未满足"); expect(rule.explanation).toContain("至少需要 2 点");
    expect(currentInputActionFeedback({ status: "blocked", reasonCode: "SCENE_LOCKED", message: "请先完成当前事件" }).label).toBe(rule.label);
    expect(currentInputActionFeedback({ status: "blocked", message: "是否执行尚不明确" }).label).toContain("尚未明确绑定");
    expect(currentInputActionFeedback({ status: "ambiguous", message: "有两个候选" }).label).toContain("明确选择");
    expect(currentInputActionFeedback({ status: "matched", ...action }).label).toContain("已绑定行动");
    expect(currentInputActionFeedback({ status: "no-match" }).explanation).not.toContain("规则拒绝");
  });

  it("offers actual target actions and a separately paid matcher without retrying or granting imaginary actions", () => {
    const callbacks = { onAction: vi.fn(), onMatch: vi.fn(), onBrowse: vi.fn(), onEdit: vi.fn() };
    const html = renderToStaticMarkup(createElement(TurnRecoveryPanel, { feedback: narrativeNoExecutionFeedback("NOT_EXECUTED", progress(rejected))!,
      inference: { status: "no-match" }, objective: "核对接收册", actions: [action], canMatch: true, disabled: false, hasDraft: true, ...callbacks }));
    expect(html).toContain("正文核验未通过"); expect(html).toContain("当前输入按自由描述处理"); expect(html).toContain("接收台 · 调查接收台");
    expect(html).toContain("不必改成别的行动");
    expect(html).toContain("保留输入框草稿"); expect(html).toContain("调用一次 AI"); expect(html).toContain("仍需你确认执行");
    expect(html).not.toContain("重新发送");
    for (const callback of Object.values(callbacks)) expect(callback).not.toHaveBeenCalled();
  });

  it("retains unavailable reasons and does not invent a playable option when none exists", () => {
    const props = { feedback: narrativeNoExecutionFeedback("NOT_EXECUTED", null)!, inference: null, objective: "前往档案室",
      canMatch: false, disabled: false, hasDraft: false, onAction: vi.fn(), onMatch: vi.fn(), onBrowse: vi.fn(), onEdit: vi.fn() };
    const unavailableAction = { ...action, action: { ...action.action, available: false, reasons: ["需要先到达目标地点"] } };
    const html = renderToStaticMarkup(createElement(TurnRecoveryPanel, { ...props, actions: [unavailableAction] }));
    expect(html).toContain("需要先到达目标地点"); expect(html).toContain('disabled=""'); expect(html).not.toContain("调用一次 AI");
    const empty = renderToStaticMarkup(createElement(TurnRecoveryPanel, { ...props, actions: [] }));
    expect(empty).toContain("尚无可推荐的行动"); expect(empty).toContain("不会把未知能力视为可执行");
  });

  it("identifies the host's initial setup without promoting a no-op or inventing a cause", () => {
    const setup = { kind: "INITIAL_PUBLIC_SETUP", label: "以下为作者设定的起始处境；AI 开场未获确认，任务尚未推进。" };
    for (const notice of [rejected, unavailable, lowConfidence]) {
      const details = progress(notice); details.changes.push(setup);
      const feedback = narrativeNoExecutionFeedback("NOT_EXECUTED", details)!;
      expect(feedback.initialPublicSetup).toBe(true);
      expect(feedback.reason).toBe(narrativeNoExecutionFeedback("NOT_EXECUTED", progress(notice))!.reason);
      const html = renderToStaticMarkup(createElement(TurnRecoveryPanel, { feedback, inference: null, objective: "核对接收册",
        actions: [action], hasDraft: false, canMatch: false, disabled: false,
        onAction: vi.fn(), onMatch: vi.fn(), onBrowse: vi.fn(), onEdit: vi.fn() }));
      expect(html).toContain("开场旁白未采用"); expect(html).toContain("作者设定的起始处境"); expect(html).toContain("任务尚未推进");
      expect(html).toContain("写下新输入"); expect(html).not.toContain("输入仍在下方"); expect(html).not.toContain("编辑保留的输入");
      expect(html).toContain("接收台 · 调查接收台"); expect(html).not.toContain("调用一次 AI");
      const badge = renderToStaticMarkup(createElement(TurnOutcomeBadge, { outcome: "NOT_EXECUTED", progress: details }));
      expect(badge).toContain('data-turn-outcome="NOT_EXECUTED"'); expect(badge).toContain("开场旁白未采用");
      expect(narrativeOutcomeMessage("NOT_EXECUTED", false, details)).toContain("可从当前可用行动继续");
      expect(narrativeOutcomeMessage("NOT_EXECUTED", false, details)).not.toContain("输入已保留");
    }
    const unknown = { ...progress("unknown"), changes: [setup] };
    expect(narrativeNoExecutionFeedback("NOT_EXECUTED", unknown)?.reason).toBe("UNKNOWN");
    for (const change of [{ ...setup, kind: "MODEL_TEXT" }, { ...setup, label: setup.label + "已完成" }]) {
      expect(narrativeNoExecutionFeedback("NOT_EXECUTED", { ...unknown, changes: [change] })?.initialPublicSetup).toBe(false);
    }
    expect(narrativeNoExecutionFeedback("COMPLETED", unknown)).toBeNull();
    expect(narrativeNoExecutionFeedback(undefined, unknown)).toBeNull();
  });

  it("only claims a retained input when the current view actually has a draft", () => {
    const props = { feedback: narrativeNoExecutionFeedback("NOT_EXECUTED", null)!, inference: null, objective: null, actions: [],
      canMatch: false, disabled: false, onAction: vi.fn(), onMatch: vi.fn(), onBrowse: vi.fn(), onEdit: vi.fn() };
    const empty = renderToStaticMarkup(createElement(TurnRecoveryPanel, { ...props, hasDraft: false }));
    expect(empty).toContain("写下新输入"); expect(empty).not.toContain("输入仍在下方");
    expect(empty).not.toContain("当前输入按自由描述处理");
    const retained = renderToStaticMarkup(createElement(TurnRecoveryPanel, { ...props, hasDraft: true }));
    expect(retained).toContain("输入仍在下方"); expect(retained).toContain("编辑保留的输入");
    expect(retained).toContain("当前输入按自由描述处理");
  });
});
