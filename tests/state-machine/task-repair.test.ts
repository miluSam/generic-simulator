import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { BranchTaskDiagnosticsDto, LegacyTaskPlanPreviewDto, SimulationStateGraph } from "@app/tauri/types";
import { TaskPlanPreview } from "@app/components/TaskRepairPanel";
import { StoryJournalPanel } from "@app/components/StoryJournalPanel";
import { createPlayRequestGuard } from "@core/state-machine/play-session";
import { prepareTaskRepair, taskDiagnosticsMatch, taskPlanToApply, taskPreviewMatches } from "@core/state-machine/task-repair";
import { currentObjectiveActions, storyChapterFeedback, storyJournal } from "@core/state-machine/play-feedback";

const scope = { worldbookId: 1, branchId: 2 };
const diagnostic = (): BranchTaskDiagnosticsDto => ({ ...scope, worldName: "旧海港", branchName: "当前线", revision: "r1", expectedHeadNodeId: 8,
  currentTaskName: "待核对档案", readOnly: false, readOnlyReason: null, continuation: { allowed: false, blockers: ["旧任务没有完成合同"] },
  tasks: [{ taskKey: "legacy", name: "待核对档案", status: "ACTIVE", summary: "旧的任务介绍", contractState: "LEGACY_UNMANAGED", repairable: true, reason: null, completed: 0, total: 0 }],
  targets: [{ entityKey: "archive", name: "档案室", entityType: "LOCATION", knownFacts: [] }], toolActions: [] });
const preview = (): LegacyTaskPlanPreviewDto => ({ ...prepareTaskRepair(diagnostic(), scope, "legacy", true), taskName: "待核对档案", previewRevision: "preview-1",
  plan: { chapter: { question: "记录了什么？", resolution: "确认材料中存在两种记法。", nextHook: "第二种记法的来历仍待核实。" }, objectives: [
    { id: "go", kind: "TRAVEL", targetKey: "archive", description: "前往档案室" },
    { id: "inspect", kind: "INSPECT", targetKey: "archive", description: "核对材料", authoredFinding: { id: "record", title: "纸面记录", content: "这是未来调查才会获得的材料。" } },
  ] }, checks: ["目标路线和行动可执行"], warnings: [], steps: [
    { objectiveId: "go", actionId: "travel_archive", actionLabel: "前往档案室", costs: ["体力从 5 消耗至 4"] },
    { objectiveId: "inspect", actionId: "inspect_archive", actionLabel: "检查档案室", costs: ["电量从 4 消耗至 3"] },
  ] });

describe("legacy chapter repair scope and author confirmation", () => {
  it("requires the actual branch and current head before using continuation diagnostics", () => {
    expect(taskDiagnosticsMatch(diagnostic(), scope, 8)).toBe(true);
    expect(taskDiagnosticsMatch(diagnostic(), { ...scope, branchId: 3 }, 8)).toBe(false);
    expect(taskDiagnosticsMatch(diagnostic(), scope, 9)).toBe(false);
    expect(taskDiagnosticsMatch(null, scope, 8)).toBe(false);
    expect(taskDiagnosticsMatch(diagnostic(), scope)).toBe(true); // Do not guess a restored head from a copied node ID.
  });
  it.each(["MANAGED_PENDING", "MANAGED_COMPLETE", "INVALID"] as const)("does not rewrite an existing %s contract", (contractState) => {
    const value = diagnostic(); value.tasks[0].contractState = contractState;
    expect(() => prepareTaskRepair(value, scope, "legacy", true)).toThrow();
  });
  it("honors readonly and missing/foreign task boundaries", () => {
    expect(() => prepareTaskRepair({ ...diagnostic(), readOnly: true, readOnlyReason: "正在生成" }, scope, "legacy", true)).toThrow("正在生成");
    expect(() => prepareTaskRepair(diagnostic(), scope, "other", true)).toThrow();
    expect(() => prepareTaskRepair(diagnostic(), { ...scope, branchId: 3 }, "legacy", true)).toThrow();
  });
  it("cannot apply a preview to another task, branch, revision, head or activation choice", () => {
    const input = prepareTaskRepair(diagnostic(), scope, "legacy", true);
    for (const change of [{ taskKey: "other" }, { branchId: 3 }, { worldbookId: 2 }, { revision: "r2" }, { expectedHeadNodeId: 9 }, { activate: false }, { previewRevision: "" }]) {
      expect(taskPreviewMatches({ ...preview(), ...change }, input)).toBe(false);
    }
    expect(() => taskPlanToApply({ ...diagnostic(), expectedHeadNodeId: 9 }, scope, preview())).toThrow();
    expect(taskPreviewMatches({ ...preview(), steps: [] }, input)).toBe(false);
  });
  it("applies exactly the approved plan, not diagnostics or a graph patch", () => {
    const value = preview(); const submission = taskPlanToApply(diagnostic(), scope, value);
    expect(submission).toEqual({ input: { ...prepareTaskRepair(diagnostic(), scope, "legacy", true), plan: value.plan }, previewRevision: "preview-1" });
    expect(submission.input).not.toHaveProperty("targets");
    expect(submission.input).not.toHaveProperty("checks");
  });
  it("rejects a late author response even after returning to the same branch", () => {
    const guard = createPlayRequestGuard(), old = guard.begin(scope);
    guard.invalidate(); guard.begin({ ...scope, branchId: 3 }); guard.begin(scope);
    expect(old.isCurrent(scope)).toBe(false);
  });
  it("labels previews as unexecuted author content and keeps findings under disclosure", () => {
    const html = renderToStaticMarkup(createElement(TaskPlanPreview, { preview: preview(), diagnostics: diagnostic() }));
    expect(html).toContain("这是作者预案，尚未发生");
    expect(html).toContain("不会完成调查、扣除资源");
    expect(html).toContain("作者预案（含未发生的线索）");
    expect(html).toContain("<details");
    expect(html).not.toContain("<details open");
    expect(html).toContain("体力从 5 消耗至 4");
    expect(html).toContain("电量从 4 消耗至 3");
    expect(html).toContain("查看阶段归纳预案");
    expect(html).toContain("作者依据预设材料作的归纳，尚未发生，并非独立事实证明");
  });
});

function mixedGraph(): SimulationStateGraph {
  const common = { ...scope, entityType: "TASK", summary: null, lastStateKind: null, lastStateLabel: null, updatedAt: null };
  return { ...scope, relations: [], entities: [
    { ...common, id: 1, entityKey: "done", name: "已完成章", status: "COMPLETED", payload: { progression: { version: 1, objectives: [{ id: "goal", kind: "INSPECT", targetKey: "archive", description: "检查材料" }], completedObjectiveIds: ["goal"] } } },
    { ...common, id: 2, entityKey: "legacy", name: "待核对档案", status: "ACTIVE", payload: {} },
  ] };
}
describe("legacy tasks remain visible without inventing completion", () => {
  it("does not announce a finished chain when a legacy active task remains", () => {
    const graph = mixedGraph();
    const feedback = storyChapterFeedback({ graph, ...scope, currentTaskName: "待核对档案" });
    expect(feedback.chainCompleted).toBe(false);
    expect(feedback.currentObjective).toBe("待核对档案");
    const journal = storyJournal({ graph, ...scope, currentTaskName: "待核对档案" });
    expect(journal.current).toBeNull();
    expect(currentObjectiveActions(journal, null)).toEqual([]);
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, scope, ready: true, diagnostics: diagnostic(), onRepair: () => {}, onClose: () => {} }));
    expect(html).toContain("待核对档案");
    expect(html).toContain("补全本章节玩法（创作）");
    expect(html).not.toContain("暂无可显示的当前任务目标，可以继续自由探索");
  });
  it("does not infer completion from status when a managed contract is malformed", () => {
    const graph = mixedGraph(); graph.entities = [graph.entities[0]];
    graph.entities[0].payload = { progression: null };
    expect(storyChapterFeedback({ graph, ...scope }).chainCompleted).toBe(false);
  });
});
