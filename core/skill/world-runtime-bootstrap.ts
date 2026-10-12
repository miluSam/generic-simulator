import type { GenerateWorldSkillInput, WorldSkillModuleDetail, WorldSkillSummary } from "../../app/tauri/types";

export const defaultWorldRuntimeModules = [
  { key: "WORLD_CONTEXT_NORMALIZER", name: "世界背景整理" },
  { key: "DIALOGUE_INTENT_PARSER", name: "行动理解" },
  { key: "NARRATIVE_PLANNER", name: "剧情规划" },
  { key: "NARRATIVE_WRITER", name: "故事叙述" },
  { key: "CHOICE_GENERATOR", name: "行动选项" },
  { key: "STATE_UPDATER", name: "状态更新" },
  { key: "MEMORY_EXTRACTOR", name: "经历记录" },
  { key: "MEMORY_COMPRESSOR", name: "记忆整理" },
] as const;

export type RuntimeModuleState = "READY" | "MISSING" | "UNAVAILABLE" | "GENERATING" | "FAILED";
export type RuntimeModuleReadiness = { key: string; name: string; state: RuntimeModuleState; error?: string };
export type WorldRuntimeReadiness = { worldbookVersionId: number; modules: RuntimeModuleReadiness[]; stopped: boolean };
export type RuntimeBusyLease = { scopeKey: string; worldbookVersionId: number; owner: symbol };
export type RuntimeBusyChange = RuntimeBusyLease & { busy: boolean };

/** Only the request that acquired a UI lock may release it, even after leaving
 * and returning to the same world version. */
export function updateRuntimeBusyLease(current: RuntimeBusyLease | null, change: RuntimeBusyChange,
  scopeKey: string, worldbookVersionId: number): RuntimeBusyLease | null {
  if (change.scopeKey !== scopeKey || change.worldbookVersionId !== worldbookVersionId) return current;
  if (change.busy) return change;
  return current?.owner === change.owner ? null : current;
}
export type WorldRuntimeApi = {
  listWorldSkillModules(): Promise<WorldSkillSummary[]>;
  getWorldSkillModuleDetail(moduleId: number): Promise<WorldSkillModuleDetail>;
  generateWorldSkillModule(input: GenerateWorldSkillInput): Promise<WorldSkillModuleDetail>;
};

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function classifyModule(detail: WorldSkillModuleDetail, versionId: number, key: string): Pick<RuntimeModuleReadiness, "state" | "error"> {
  if (detail.worldbookVersionId !== versionId || detail.moduleKey !== key) {
    return { state: "UNAVAILABLE", error: "返回的准备项与当前世界版本不一致，请重新检查。" };
  }
  // moduleStatus can be DRAFT while its previous published version still runs.
  const published = detail.versions.some((version) => version.isPublished);
  if (!published) return { state: "MISSING" };
  return detail.packStatus === "PUBLISHED" ? { state: "READY" }
    : { state: "UNAVAILABLE", error: "已有发布版本，但尚未启用；请在世界技能页检查发布状态。" };
}

function copyReport(report: WorldRuntimeReadiness): WorldRuntimeReadiness {
  return { ...report, modules: report.modules.map((module) => ({ ...module })) };
}

/** A failed read is never interpreted as a missing module and never triggers payment. */
export async function inspectWorldRuntime(api: WorldRuntimeApi, worldbookVersionId: number,
  isCurrent: () => boolean = () => true): Promise<WorldRuntimeReadiness> {
  const report: WorldRuntimeReadiness = { worldbookVersionId, stopped: false,
    modules: defaultWorldRuntimeModules.map((module) => ({ ...module, state: "UNAVAILABLE" })) };
  if (!isCurrent()) return { ...report, stopped: true };
  if (!Number.isSafeInteger(worldbookVersionId) || worldbookVersionId <= 0) {
    report.modules.forEach((module) => { module.error = "尚未确认当前时间线的世界版本。"; });
    return report;
  }
  let summaries: WorldSkillSummary[];
  try { summaries = await api.listWorldSkillModules(); }
  catch (error) {
    report.modules.forEach((module) => { module.error = `检查失败：${errorText(error)}`; });
    return { ...report, stopped: !isCurrent() };
  }
  if (!isCurrent()) return { ...report, stopped: true };
  await Promise.all(report.modules.map(async (module) => {
    const matching = summaries.filter((summary) => summary.worldbookVersionId === worldbookVersionId && summary.moduleKey === module.key);
    if (matching.length === 0) { module.state = "MISSING"; return; }
    if (matching.length > 1) { module.error = "发现重复准备项，请在世界技能页检查后再继续。"; return; }
    if (!isCurrent()) return;
    try { Object.assign(module, classifyModule(await api.getWorldSkillModuleDetail(matching[0].id), worldbookVersionId, module.key)); }
    catch (error) { module.error = `检查失败：${errorText(error)}`; }
  }));
  report.stopped = !isCurrent();
  return report;
}

/** Fixed version, two workers, one request per missing key. Re-entry always rechecks
 * publication first: an ambiguous previous response must not cause a blind retry. */
export async function fillMissingWorldRuntime(api: WorldRuntimeApi, worldbookVersionId: number, options: {
  isCurrent: () => boolean;
  onProgress?: (report: WorldRuntimeReadiness) => void;
}): Promise<WorldRuntimeReadiness> {
  const report = await inspectWorldRuntime(api, worldbookVersionId, options.isCurrent);
  const publish = () => { if (options.isCurrent()) options.onProgress?.(copyReport(report)); };
  if (report.stopped) return report;
  publish();
  const missing = report.modules.filter((module) => module.state === "MISSING");
  let cursor = 0;
  async function worker() {
    while (options.isCurrent() && cursor < missing.length) {
      const module = missing[cursor++];
      module.state = "GENERATING";
      publish();
      try {
        const detail = await api.generateWorldSkillModule({ worldbookVersionId, moduleKey: module.key, force: false });
        const result = classifyModule(detail, worldbookVersionId, module.key);
        Object.assign(module, result.state === "READY" ? result
          : { state: "FAILED", error: result.error ?? "请求已结束，但未确认发布成功；请先重新检查。" });
      } catch (error) {
        module.state = "FAILED";
        module.error = errorText(error);
      }
      // In-flight work belongs to the original version. Only the UI update and
      // requests not yet dispatched are stopped on navigation, never retargeted.
      publish();
    }
  }
  await Promise.all([worker(), worker()]);
  report.stopped = !options.isCurrent();
  return copyReport(report);
}
