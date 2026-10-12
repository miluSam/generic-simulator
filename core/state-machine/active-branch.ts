import type { BranchSummary, SimulationStateGraph } from "../../app/tauri/types";

export function resolveCurrentBranch({
  worldbookId,
  confirmedBranchId,
  graph,
  branches,
}: {
  worldbookId: number;
  confirmedBranchId: number | null;
  graph: Pick<SimulationStateGraph, "worldbookId" | "branchId"> | null;
  branches: readonly BranchSummary[];
}): BranchSummary | null {
  // A successful turn/switch confirms its branch immediately. On re-entry the
  // graph query resolves the backend's active branch, even before its first turn.
  const branchId = confirmedBranchId
    ?? (graph?.worldbookId === worldbookId ? graph.branchId : null);
  return branches.find((branch) => branch.worldbookId === worldbookId && branch.id === branchId) ?? null;
}
