import type { BranchTaskDiagnosticsDto, LegacyTaskPlanBase, LegacyTaskPlanInput, LegacyTaskPlanPreviewDto } from "../../app/tauri/types";
import { samePlayScope, type PlayScope } from "./play-session";

export function taskDiagnosticsMatch(value: BranchTaskDiagnosticsDto | null, scope: PlayScope | null, head?: number | null): value is BranchTaskDiagnosticsDto {
  // A restored branch may still point to its frozen source head. Do not infer
  // the branch head from the ID of a copied narrative shown in the timeline.
  return Boolean(value && scope && samePlayScope(value, scope) && (head === undefined || value.expectedHeadNodeId === head) && value.revision.trim());
}

export function prepareTaskRepair(value: BranchTaskDiagnosticsDto, scope: PlayScope, taskKey: string, activate: boolean): LegacyTaskPlanBase {
  if (!samePlayScope(value, scope) || !value.revision.trim()) throw new Error("章节资料与当前时间线不一致，请重新载入。");
  if (value.readOnly) throw new Error(value.readOnlyReason || "当前章节暂时不能修改。");
  const task = value.tasks.find((task) => task.taskKey === taskKey);
  if (!task?.repairable || task.contractState !== "LEGACY_UNMANAGED") throw new Error(task?.reason || "此任务不属于可补全的旧任务。");
  return { ...scope, taskKey, revision: value.revision, expectedHeadNodeId: value.expectedHeadNodeId, activate };
}

/** Server validation remains authoritative; bind the preview to the exact author request. */
export function taskPreviewMatches(preview: LegacyTaskPlanPreviewDto, input: LegacyTaskPlanBase): boolean {
  return samePlayScope(preview, input) && preview.taskKey === input.taskKey && preview.revision === input.revision
    && preview.expectedHeadNodeId === input.expectedHeadNodeId && preview.activate === input.activate
    && typeof preview.previewRevision === "string" && Boolean(preview.previewRevision.trim())
    && Array.isArray(preview.plan?.objectives) && preview.plan.objectives.length >= 2 && preview.plan.objectives.length <= 4
    && Array.isArray(preview.steps) && preview.steps.every((step) => typeof step.actionLabel === "string" && step.actionLabel.trim()
      && Array.isArray(step.costs) && step.costs.every((cost) => typeof cost === "string")
      && preview.plan.objectives.some((goal) => goal.id === step.objectiveId))
    && preview.plan.objectives.every((goal) => preview.steps.some((step) => step.objectiveId === goal.id))
    && Boolean(preview.plan.chapter);
}

export function taskPlanToApply(value: BranchTaskDiagnosticsDto, scope: PlayScope, preview: LegacyTaskPlanPreviewDto): { input: LegacyTaskPlanInput; previewRevision: string } {
  const base = prepareTaskRepair(value, scope, preview.taskKey, preview.activate);
  if (!taskPreviewMatches(preview, base)) throw new Error("预览对应的章节或进度已改变，请重新载入并生成预览。");
  return { input: { ...base, plan: preview.plan }, previewRevision: preview.previewRevision };
}
