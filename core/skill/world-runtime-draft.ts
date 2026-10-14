import type { WorldRuntimeDraftDetail, WorldSkillBlueprint, WorldbookVersionSummary } from "../../app/tauri/types";
import { actorStatusDisplay } from "../state-machine/actor-status-view";

export type StageDraftReadSnapshot = {
  scopeKey: string;
  versions: readonly WorldbookVersionSummary[];
  status: "loading" | "ready";
  drafts: WorldRuntimeDraftDetail[];
};

export function confirmedRuntimeVersion(status: unknown, scope: { worldbookId: number; branchId: number } | null) {
  return scope ? actorStatusDisplay(status, scope)?.worldbookVersionId ?? null : null;
}

/** A selected ID is not enough: the latest read must still contain the exact draft the user chose. */
export function resolveStageSelection(selected: WorldRuntimeDraftDetail | null, read: StageDraftReadSnapshot | null,
  scopeKey: string, versions: readonly WorldbookVersionSummary[], worldbookId: number, currentVersionId: number | null): {
    status: "none" | "checking" | "invalid" | "ready"; draft: WorldRuntimeDraftDetail | null;
  } {
  if (!selected) return { status: "none", draft: null };
  if (!read || read.scopeKey !== scopeKey || read.versions !== versions || read.status !== "ready") return { status: "checking", draft: null };
  const current = read.drafts.find(draft => draft.worldbookVersionId === selected.worldbookVersionId);
  if (!current || !isEligibleStageDraft(current, worldbookId, currentVersionId)
    || JSON.stringify(current) !== JSON.stringify(selected)) return { status: "invalid", draft: null };
  return { status: "ready", draft: current };
}

export type BlueprintFields = Omit<WorldSkillBlueprint, "version" | "actionTemplates" | "payloadSchema" | "narrativeGuidance" | "npcGuidance" | "progressionGuidance" | "stageDirections"> & {
  narrativeGuidance: string;
  npcGuidance: string;
  progressionGuidance: string;
  stageDirections: string;
  actionTemplates: string;
  payloadSchema: string;
};

export function blueprintFields(blueprint: WorldSkillBlueprint | null): BlueprintFields {
  return {
    name: blueprint?.name ?? "", experience: blueprint?.experience ?? "",
    narrativeGuidance: blueprint?.narrativeGuidance.join("\n") ?? "",
    npcGuidance: blueprint?.npcGuidance.join("\n") ?? "",
    progressionGuidance: blueprint?.progressionGuidance.join("\n") ?? "",
    stageDirections: blueprint?.stageDirections.join("\n") ?? "",
    actionTemplates: JSON.stringify(blueprint?.actionTemplates ?? [], null, 2),
    payloadSchema: JSON.stringify(blueprint?.payloadSchema ?? {}, null, 2),
  };
}

export function parseBlueprintFields(fields: BlueprintFields): WorldSkillBlueprint {
  const lines = (value: string) => value.split("\n").map(line => line.trim()).filter(Boolean);
  if (!fields.name.trim() || !fields.experience.trim()) throw new Error("请填写玩法名称与体验目标。");
  let actionTemplates: unknown, payloadSchema: unknown;
  try { actionTemplates = JSON.parse(fields.actionTemplates); payloadSchema = JSON.parse(fields.payloadSchema); }
  catch { throw new Error("高级规则的 JSON 格式不正确，输入已保留。"); }
  if (!Array.isArray(actionTemplates)) throw new Error("行动规则应为 JSON 数组。");
  if (!payloadSchema || typeof payloadSchema !== "object" || Array.isArray(payloadSchema)) throw new Error("状态规则应为 JSON 对象。");
  return {
    version: 1, name: fields.name.trim(), experience: fields.experience.trim(),
    narrativeGuidance: lines(fields.narrativeGuidance), npcGuidance: lines(fields.npcGuidance),
    progressionGuidance: lines(fields.progressionGuidance), stageDirections: lines(fields.stageDirections),
    actionTemplates, payloadSchema: payloadSchema as Record<string, unknown>,
  };
}

export function prepareStageDesignInput(fields: BlueprintFields, direction: string) {
  if (Array.from(direction.trim()).length > 1000) throw new Error("下一阶段的想法请控制在 1000 字以内。");
  return { currentBlueprint: parseBlueprintFields(fields), direction: direction.trim() };
}

export function isEligibleStageDraft(draft: WorldRuntimeDraftDetail, worldbookId: number, currentVersionId: number | null): boolean {
  return currentVersionId !== null && draft.worldbookId === worldbookId && draft.isRuntimeDraft && draft.isMutable
    && draft.sourceVersionId === currentVersionId && draft.worldbookVersionId !== currentVersionId;
}

/** An unused stage must never become the apparent running version just because it is newer. */
export function displayedWorldVersion(versions: readonly WorldbookVersionSummary[], worldbookId: number, fixedVersionId?: number | null) {
  const matching = versions.filter(version => version.worldbookId === worldbookId);
  if (fixedVersionId != null) return matching.find(version => version.id === fixedVersionId) ?? null;
  return matching.find(version => version.sourceType !== "RUNTIME_DRAFT") ?? null;
}

export async function readEligibleStageDrafts(read: (input: { worldbookId: number; worldbookVersionId: number }) => Promise<WorldRuntimeDraftDetail>,
  versions: readonly WorldbookVersionSummary[], worldbookId: number, currentVersionId: number, isCurrent: () => boolean) {
  if (!isCurrent()) return null;
  const candidates = versions.filter(version => version.worldbookId === worldbookId && version.sourceType === "RUNTIME_DRAFT");
  const results = await Promise.allSettled(candidates.map(version => read({ worldbookId, worldbookVersionId: version.id })));
  if (!isCurrent()) return null;
  return {
    drafts: results.flatMap((result, index) => result.status === "fulfilled"
      && result.value.worldbookVersionId === candidates[index].id
      && isEligibleStageDraft(result.value, worldbookId, currentVersionId) ? [result.value] : []),
    failed: results.some((result, index) => result.status === "rejected" || result.status === "fulfilled"
      && (result.value.worldbookVersionId !== candidates[index].id || result.value.worldbookId !== worldbookId)),
  };
}
