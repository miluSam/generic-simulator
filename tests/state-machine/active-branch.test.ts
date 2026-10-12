import { describe, expect, it } from "vitest";
import { resolveCurrentBranch } from "@core/state-machine/active-branch";
import type { BranchSummary } from "../../app/tauri/types";

const main: BranchSummary = {
  id: 1, worldbookId: 1, key: "main", name: "主线分支",
  sourceSnapshotId: null, headNodeId: 10, createdAt: null,
};
const restored: BranchSummary = {
  id: 2, worldbookId: 1, key: "save-7", name: "茶馆存档的新时间线",
  sourceSnapshotId: 7, headNodeId: 10, createdAt: null,
};
const branches = [main, restored];

describe("current branch display", () => {
  it("uses the backend active branch when re-entering a restored world", () => {
    expect(resolveCurrentBranch({ worldbookId: 1, confirmedBranchId: null,
      graph: { worldbookId: 1, branchId: 2 }, branches })).toBe(restored);
  });

  it("does not guess main before the backend confirms a branch", () => {
    expect(resolveCurrentBranch({ worldbookId: 1, confirmedBranchId: null,
      graph: null, branches })).toBeNull();
  });

  it("prefers a completed snapshot/tree switch over the previous graph response", () => {
    expect(resolveCurrentBranch({ worldbookId: 1, confirmedBranchId: 2,
      graph: { worldbookId: 1, branchId: 1 }, branches })).toBe(restored);
  });

  it("waits for the branch catalog to refresh without falling back to the old branch", () => {
    const input = { worldbookId: 1, confirmedBranchId: 2,
      graph: { worldbookId: 1, branchId: 1 } };
    expect(resolveCurrentBranch({ ...input, branches: [main] })).toBeNull();
    expect(resolveCurrentBranch({ ...input, branches })).toBe(restored);
  });

  it("ignores stale graph data and branch summaries from another world", () => {
    expect(resolveCurrentBranch({ worldbookId: 3, confirmedBranchId: null,
      graph: { worldbookId: 1, branchId: 2 }, branches })).toBeNull();
    expect(resolveCurrentBranch({ worldbookId: 3, confirmedBranchId: 2,
      graph: null, branches })).toBeNull();
  });

  it("uses the refreshed backend name rather than constructing a timeline label", () => {
    const renamed = { ...restored, name: "平行世界：雨停之后" };
    expect(resolveCurrentBranch({ worldbookId: 1, confirmedBranchId: null,
      graph: { worldbookId: 1, branchId: 2 }, branches: [main, renamed] })?.name).toBe(renamed.name);
  });
});
