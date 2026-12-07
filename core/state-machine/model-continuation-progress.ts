import type { ModelContinuationProgressEvent, ModelContinuationProgressStage, ModelContinueResult } from "../../app/tauri/types";

export const MODEL_CONTINUATION_PROGRESS_EVENT = "model-world-continuation-progress";

export const MODEL_CONTINUATION_STAGE_LABELS: Record<ModelContinuationProgressStage, string> = {
  authoring: "正在编写下一章",
  local_check: "本地检查与预演",
  local_fix: "按本地检查修正章节",
  reviewing: "核验连续性",
  repairing: "按核验意见微调片段",
  rechecking: "复核改动",
  saving: "保存下一章",
};

export const MODEL_REROUTE_STAGE_LABELS: Record<ModelContinuationProgressStage, string> = {
  authoring: "正在按你的想法重排本章",
  local_check: "本地检查与预演",
  local_fix: "按本地检查调整走向",
  reviewing: "核验连续性",
  repairing: "按核验意见微调片段",
  rechecking: "复核改动",
  saving: "保存新走向并结算",
};

export type ModelContinuationMode = "continue" | "reroute";

const KNOWN_STAGES = new Set<ModelContinuationProgressStage>([
  "authoring",
  "local_check",
  "local_fix",
  "reviewing",
  "repairing",
  "rechecking",
  "saving",
]);

export type ModelContinuationProgressState = {
  worldId: number;
  mode: ModelContinuationMode;
  stage: ModelContinuationProgressStage;
  label: string;
  round: number | null;
  startedAt: number;
  sawLocalFix: boolean;
  sawRepair: boolean;
  sawRecheck: boolean;
};

export type ModelContinuationStep = {
  key: "authoring" | "local_check" | "reviewing" | "repairing" | "rechecking" | "saving";
  label: string;
  state: "done" | "active" | "pending";
};

function defaultStageLabel(mode: ModelContinuationMode, stage: ModelContinuationProgressStage): string {
  return mode === "reroute" ? MODEL_REROUTE_STAGE_LABELS[stage] : MODEL_CONTINUATION_STAGE_LABELS[stage];
}

export function parseModelContinuationStage(stage: string | null | undefined): ModelContinuationProgressStage | null {
  if (!stage) return null;
  const trimmed = stage.trim() as ModelContinuationProgressStage;
  return KNOWN_STAGES.has(trimmed) ? trimmed : null;
}

export function createModelContinuationProgress(
  worldId: number,
  startedAt = Date.now(),
  mode: ModelContinuationMode = "continue",
): ModelContinuationProgressState {
  return {
    worldId,
    mode,
    stage: "authoring",
    label: defaultStageLabel(mode, "authoring"),
    round: null,
    startedAt,
    sawLocalFix: false,
    sawRepair: false,
    sawRecheck: false,
  };
}

/** 仅接收当前 worldId 的进度事件，避免切换世界或并发后台任务串台。 */
export function applyModelContinuationProgress(
  current: ModelContinuationProgressState | null,
  event: ModelContinuationProgressEvent | null | undefined,
): ModelContinuationProgressState | null {
  if (!current || !event || event.worldId !== current.worldId) return current;
  const parsedStage = parseModelContinuationStage(event.stage);
  const customLabel = typeof event.label === "string" ? event.label.trim() : "";
  const round = typeof event.round === "number" && Number.isInteger(event.round) && event.round > 0 ? event.round : null;
  if (!parsedStage) {
    return customLabel ? { ...current, label: customLabel, round } : current;
  }
  return {
    ...current,
    stage: parsedStage,
    label: customLabel || defaultStageLabel(current.mode, parsedStage),
    round,
    sawLocalFix: current.sawLocalFix || parsedStage === "local_fix",
    sawRepair: current.sawRepair || parsedStage === "repairing",
    sawRecheck: current.sawRecheck || parsedStage === "rechecking",
  };
}

function stageStepIndex(stage: ModelContinuationProgressStage): number {
  switch (stage) {
    case "authoring": return 0;
    case "local_check":
    case "local_fix": return 1;
    case "reviewing": return 2;
    case "repairing": return 3;
    case "rechecking": return 4;
    case "saving": return 5;
  }
}

export function modelContinuationSteps(progress: ModelContinuationProgressState): ModelContinuationStep[] {
  const activeIndex = stageStepIndex(progress.stage);
  const reroute = progress.mode === "reroute";
  const steps: { key: ModelContinuationStep["key"]; label: string; index: number }[] = [
    { key: "authoring", label: reroute ? "重排本章" : "编写下一章", index: 0 },
    { key: "local_check", label: progress.stage === "local_fix" ? (reroute ? "调整走向" : "修正章节") : "本地检查", index: 1 },
    { key: "reviewing", label: "核验连续性", index: 2 },
  ];
  if (progress.sawRepair || progress.stage === "repairing" || progress.stage === "rechecking") {
    steps.push({ key: "repairing", label: "微调片段", index: 3 });
  }
  if (progress.sawRecheck || progress.stage === "rechecking") {
    steps.push({ key: "rechecking", label: "复核改动", index: 4 });
  }
  if (progress.stage === "saving") {
    steps.push({ key: "saving", label: reroute ? "保存并结算" : "保存章节", index: 5 });
  }
  return steps.map(({ key, label, index }) => ({
    key,
    label,
    state: index < activeIndex ? "done" : index === activeIndex ? "active" : "pending",
  }));
}

export function formatModelContinuationStatus(progress: ModelContinuationProgressState, elapsedSeconds: number): string {
  const safeSeconds = Math.max(0, Math.floor(elapsedSeconds));
  const roundText = progress.round ? `（第 ${progress.round} 轮）` : "";
  return `${progress.label}${roundText} · ${safeSeconds}s`;
}

export function modelContinuationWaitHint(progress: ModelContinuationProgressState, elapsedSeconds: number): string {
  if (elapsedSeconds >= 120) return "耗时比平时略长，仍在等待当前阶段完成；不会重复发送或自动重试。";
  if (progress.stage === "repairing" || progress.stage === "rechecking") return "正在按核验意见微调并复核细节，当前世界状态保持不变。";
  if (progress.stage === "local_fix") {
    return progress.mode === "reroute"
      ? "本地预演发现细节冲突，正在自动按你的想法调整走向。"
      : "本地预演发现细节冲突，正在自动交回作者修正。";
  }
  return progress.mode === "reroute"
    ? "正在按你的想法重排本章剩余步骤并核验，通过前不会改动当前世界。"
    : "正在生成并核验下一章，通过前不会改动当前世界。";
}

export type ModelContinuationRunDeps = {
  worldId: number;
  mode?: ModelContinuationMode;
  listen: (receive: (payload: ModelContinuationProgressEvent) => void) => Promise<() => void>;
  invoke: () => Promise<ModelContinueResult>;
  onProgress: (progress: ModelContinuationProgressState, elapsedSeconds: number) => void;
  now?: () => number;
  setIntervalFn?: (callback: () => void, ms: number) => ReturnType<typeof setInterval>;
  clearIntervalFn?: (handle: ReturnType<typeof setInterval>) => void;
};

export type ActiveModelContinuation = {
  promise: Promise<ModelContinueResult | null>;
  cancel: () => void;
};

/** 托管一次新模型续章或中途改道请求的分阶段监听与秒表计时；完成、报错、卸载或切换世界时确保释放监听与定时器。 */
export function startModelContinuation(deps: ModelContinuationRunDeps): ActiveModelContinuation {
  const now = deps.now ?? Date.now;
  const setIntervalFn = deps.setIntervalFn ?? ((callback, ms) => globalThis.setInterval(callback, ms));
  const clearIntervalFn = deps.clearIntervalFn ?? ((handle) => globalThis.clearInterval(handle));
  const startedAt = now();
  let progress = createModelContinuationProgress(deps.worldId, startedAt, deps.mode ?? "continue");
  let closed = false;
  let release: (() => void) | null = null;
  let timer: ReturnType<typeof setInterval> | null = null;

  const emit = () => {
    if (closed) return;
    const elapsed = Math.max(0, Math.floor((now() - startedAt) / 1000));
    deps.onProgress(progress, elapsed);
  };

  const cleanup = () => {
    if (closed) return;
    closed = true;
    if (timer !== null) {
      clearIntervalFn(timer);
      timer = null;
    }
    if (release) {
      const fn = release;
      release = null;
      fn();
    }
  };

  emit();
  timer = setIntervalFn(emit, 1000);

  const promise = (async (): Promise<ModelContinueResult | null> => {
    try {
      try {
        const unlisten = await deps.listen((payload) => {
          if (closed) return;
          const next = applyModelContinuationProgress(progress, payload);
          if (next && next !== progress) {
            progress = next;
            emit();
          }
        });
        if (closed) {
          unlisten();
          return null;
        }
        release = unlisten;
      } catch {
        if (closed) return null;
      }
      const result = await deps.invoke();
      return closed ? null : result;
    } finally {
      cleanup();
    }
  })();

  return { promise, cancel: cleanup };
}
