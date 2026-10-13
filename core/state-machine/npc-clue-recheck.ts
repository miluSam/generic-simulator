import type { NarrativeNodeSummary, NpcClueRecheckDto, NpcClueRecheckInput, NpcClueRecheckResult } from "../../app/tauri/types";

export type NpcClueRecheckView = {
  worldbookId: number; branchId: number; headNodeId: number; sceneVersion: number;
  taskKey: string; taskName: string; objectiveId: string;
};
export type NpcClueRecheckState = { status: "hidden" | "loading" }
  | { status: "ready"; view: NpcClueRecheckView; preview: NpcClueRecheckDto }
  | { status: "error"; message: string };

export function sameNpcClueRecheckView(a: NpcClueRecheckView | null, b: NpcClueRecheckView | null): boolean {
  return Boolean(a && b && a.worldbookId === b.worldbookId && a.branchId === b.branchId
    && a.headNodeId === b.headNodeId && a.sceneVersion === b.sceneVersion
    && a.taskKey === b.taskKey && a.objectiveId === b.objectiveId);
}

/** History is only a search hint. Only the read-only native command may establish
 * that a saved utterance is eligible for the current unfinished TALK objective. */
export function npcClueRecheckSources(nodes: NarrativeNodeSummary[], view: NpcClueRecheckView): number[] {
  return [...new Set(nodes.filter(node => node.worldbookId === view.worldbookId && node.branchId === view.branchId
    && Number.isSafeInteger(node.id) && node.id > 0 && node.outcome !== "NOT_EXECUTED"
    && (!node.currentTask || node.currentTask === view.taskName)
    && ["DIALOGUE", "CHOICE", "MIXED", "NARRATIVE", "START", "SNAPSHOT_RESTORE"].includes(node.nodeType))
    .map(node => node.id))].sort((a, b) => b - a).slice(0, 50);
}

export function prepareNpcClueRecheck(preview: NpcClueRecheckDto, captured: NpcClueRecheckView,
  current: NpcClueRecheckView | null): NpcClueRecheckInput | null {
  if (!sameNpcClueRecheckView(captured, current) || !preview.available || !preview.revision.trim()
    || !preview.npcReply.trim() || !preview.npcName.trim() || !preview.objectiveText.trim()
    || preview.worldbookId !== captured.worldbookId || preview.branchId !== captured.branchId
    || preview.expectedHeadNodeId !== captured.headNodeId || !Number.isSafeInteger(preview.sourceNodeId) || preview.sourceNodeId <= 0) return null;
  return { worldbookId: preview.worldbookId, branchId: preview.branchId, sourceNodeId: preview.sourceNodeId,
    expectedHeadNodeId: preview.expectedHeadNodeId, revision: preview.revision };
}

export function npcClueRecheckResultMatches(result: NpcClueRecheckResult, input: NpcClueRecheckInput): boolean {
  return result.worldbookId === input.worldbookId && result.branchId === input.branchId && result.sourceNodeId === input.sourceNodeId
    && (result.status === "CONFIRMED" ? Number.isSafeInteger(result.nodeId) && result.nodeId! > input.expectedHeadNodeId
      : ["NOT_CONFIRMED", "UNAVAILABLE"].includes(result.status) && result.nodeId === null);
}

export function npcClueRecheckMessage(status: NpcClueRecheckResult["status"]): string {
  if (status === "CONFIRMED") return "已用这段原话确认当前交谈目标，进度已更新。输入已保留，没有重新生成对白。";
  if (status === "NOT_CONFIRMED") return "这次判定仍未确认这段原话已满足当前目标，进度未改变。建议继续向人物询问，不必反复复核同一段原话；不会自动重试。";
  return "这次复核未能完成，进度和输入保持不变。没有重新生成对白，也不会自动重试。";
}

export function createNpcClueRecheckReader(read: (view: NpcClueRecheckView, sourceNodeId: number) => Promise<NpcClueRecheckDto>,
  onState: (state: NpcClueRecheckState) => void) {
  let epoch = 0;
  return {
    cancel() { epoch += 1; },
    async load(view: NpcClueRecheckView, sourceIds: number[]) {
      const token = ++epoch, captured = { ...view };
      onState({ status: "loading" });
      try {
        for (const sourceNodeId of sourceIds) {
          const preview = await read(captured, sourceNodeId);
          if (token !== epoch) return;
          if (preview.worldbookId !== captured.worldbookId || preview.branchId !== captured.branchId
            || preview.sourceNodeId !== sourceNodeId) throw new Error("scope mismatch");
          if (!preview.available) continue;
          if (!prepareNpcClueRecheck(preview, captured, captured)) throw new Error("stale source");
          onState({ status: "ready", view: captured, preview }); return;
        }
        if (token === epoch) onState({ status: "hidden" });
      } catch {
        if (token === epoch) onState({ status: "error", message: "已存对话的复核信息暂不可用。已有进度和输入不受影响。" });
      }
    },
  };
}
