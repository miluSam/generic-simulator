import type { GenerateNarrativeTurnInput, StoryContinuationRevisionDto } from "../../app/tauri/types";
import { authoringReviewFeedback } from "./authoring-review";
import { buildStoryContinuationSubmission } from "./play-feedback";

export type ContinuationRevisionView = {
  worldbookId: number; branchId: number; headNodeId: number; sceneVersion: number;
};
export type ContinuationRevisionState = { status: "hidden" | "loading" }
  | { status: "ready"; view: ContinuationRevisionView; candidate: StoryContinuationRevisionDto }
  | { status: "error"; message: string };

export function sameContinuationRevisionView(a: ContinuationRevisionView | null, b: ContinuationRevisionView | null): boolean {
  return Boolean(a && b && a.worldbookId === b.worldbookId && a.branchId === b.branchId
    && a.headNodeId === b.headNodeId && a.sceneVersion === b.sceneVersion);
}

function candidateMatchesScope(candidate: StoryContinuationRevisionDto, view: ContinuationRevisionView): boolean {
  return candidate.worldbookId === view.worldbookId && candidate.branchId === view.branchId
    && Number.isSafeInteger(candidate.reviewCallId) && candidate.reviewCallId > 0
    && Number.isSafeInteger(candidate.sourceNodeId) && candidate.sourceNodeId > 0
    && (candidate.worldbookVersionId === null || Number.isSafeInteger(candidate.worldbookVersionId) && candidate.worldbookVersionId > 0)
    && typeof candidate.canRevise === "boolean" && Array.isArray(candidate.issueCodes)
    && (candidate.candidateKind === undefined || candidate.candidateKind === "AUTHORING_REVIEW_REJECTED" || candidate.candidateKind === "STRUCTURE_REJECTED")
    && candidate.issueCodes.length <= 8 && candidate.issueCodes.every(code => typeof code === "string");
}

export function prepareContinuationRevision(candidate: StoryContinuationRevisionDto, captured: ContinuationRevisionView,
  current: ContinuationRevisionView | null, direction: string, currentWorldbookVersionId?: number | null): Omit<GenerateNarrativeTurnInput, "worldbookId" | "branchId"> | null {
  if (!sameContinuationRevisionView(captured, current) || !candidateMatchesScope(candidate, captured)
    || !candidate.canRevise || candidate.sourceNodeId !== captured.headNodeId) return null;
  if (currentWorldbookVersionId === null && candidate.worldbookVersionId !== null) return null;
  const stageVersionId = currentWorldbookVersionId !== undefined && candidate.worldbookVersionId !== currentWorldbookVersionId
    ? candidate.worldbookVersionId : null;
  return { ...buildStoryContinuationSubmission(direction), continuationRevisionCallId: candidate.reviewCallId,
    ...(stageVersionId !== null ? { continuationWorldbookVersionId: stageVersionId } : {}) };
}

/** Only fixed host issue codes become visible. No raw draft, quote, reason or source ID is rendered. */
export function continuationRevisionIssues(candidate: StoryContinuationRevisionDto): string[] {
  if (candidate.candidateKind === "STRUCTURE_REJECTED") return candidate.issueCodes.includes("CHAPTER_REPEATS_EARNED_INFORMATION")
    ? ["这份预案要求再次获取已经听到并确认的人物信息，需要改为真正的新目标；尚未进行内容审核。"]
    : ["目标、完成条件或章节解答不符合当前可执行规则，需要修订后重新检查；尚未进行内容审核。"];
  return authoringReviewFeedback(`AUTHORING_REVIEW_REJECTED:${candidate.issueCodes.join(",")}`)?.issues
    ?? ["这份预案需要调整后重新审核。"];
}

/** A read never dispatches an author request. Cancel also invalidates a leave-and-return to the same scope. */
export function createContinuationRevisionReader(read: (view: ContinuationRevisionView) => Promise<StoryContinuationRevisionDto | null>,
  onState: (state: ContinuationRevisionState) => void) {
  let epoch = 0;
  return {
    cancel() { epoch += 1; },
    async load(view: ContinuationRevisionView) {
      const token = ++epoch, captured = { ...view };
      onState({ status: "loading" });
      try {
        const candidate = await read(captured);
        if (token !== epoch) return;
        if (!candidate) { onState({ status: "hidden" }); return; }
        if (!candidateMatchesScope(candidate, captured)
          || candidate.canRevise && candidate.sourceNodeId !== captured.headNodeId) throw new Error("stale continuation candidate");
        onState({ status: "ready", view: captured, candidate });
      } catch {
        if (token === epoch) onState({ status: "error", message: "暂时无法读取待修订预案。原进度与方向输入已保留，可重新读取；不会调用模型。" });
      }
    },
  };
}

/** 被拒预案是从更早的进度写的（白鸥角灯塔：第一章末被拒的预案，第二章打完仍挂在章末）：剧情已经
 *  往前走，它既不能修订也不再相关，不显示。同一进度下只是不能修订的照常说明原因。 */
export function continuationRevisionStillRelevant(candidate: StoryContinuationRevisionDto, view: ContinuationRevisionView): boolean {
  return candidate.canRevise || candidate.sourceNodeId === view.headNodeId;
}
