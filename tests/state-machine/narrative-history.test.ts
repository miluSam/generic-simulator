import { describe, expect, it } from "vitest";
import { compareHistoryNodes, createNarrativeHistoryStore, prependScrollTop } from "@core/state-machine/narrative-history";
import type { NarrativeNodePage, NarrativeNodeSummary } from "@app/tauri/types";

const scope = { worldbookId: 1, branchId: 10 };
function node(id: number, createdAt = "2026-10-11 12:00:00"): NarrativeNodeSummary {
  return { ...scope, id, nodeType: "TURN", mode: "DIALOGUE", currentScene: "大厅", currentTask: "寻找线索",
    prosePreview: `第${id}轮完整正文\n${"长篇段落。".repeat(400)}`, selectedChoice: null, inputText: `原话${id}`,
    choiceSet: [], createdAt };
}
function page(ids: number[], nextBeforeNodeId: number | null): NarrativeNodePage {
  return { ...scope, nodes: ids.map((id) => node(id)), nextBeforeNodeId };
}
const ids = (from: number, to: number) => Array.from({ length: from - to + 1 }, (_, index) => from - index);

describe("narrative history pagination cache", () => {
  it("merges full pages in the existing timestamp/id order without duplicates or truncating prose", () => {
    const store = createNarrativeHistoryStore();
    store.latest(scope, page(ids(150, 101), 101));
    const loaded = store.earlier(scope, 101, page(ids(100, 51), 51));
    expect(loaded.nodes.map((item) => item.id)).toEqual(ids(150, 51));
    expect(loaded.nodes.every((item) => item.prosePreview.length > 1500)).toBe(true);
    expect(loaded.nodes.at(-1)?.inputText).toBe("原话51");
  });
  it("keeps previously loaded pages across generation refresh and visits to another branch", () => {
    const store = createNarrativeHistoryStore();
    store.latest(scope, page(ids(100, 51), 51));
    store.earlier(scope, 51, page(ids(50, 1), null));
    const refreshed = store.latest(scope, page(ids(101, 52), 52));
    expect(refreshed.nodes.map((item) => item.id)).toEqual(ids(101, 1));
    expect(refreshed.nextBeforeNodeId).toBeNull();
    const other = { worldbookId: 1, branchId: 11 };
    store.latest(other, { ...other, nodes: [{ ...node(300), branchId: 11 }], nextBeforeNodeId: null });
    expect(store.read(scope).nodes).toHaveLength(101);
    expect(store.read(other).nodes.map((item) => item.id)).toEqual([300]);
  });
  it("exposes and fills a gap after more than one page was added while away", () => {
    const store = createNarrativeHistoryStore();
    store.latest(scope, page(ids(100, 51), 51));
    store.earlier(scope, 51, page(ids(50, 21), 21));
    const recent = store.latest(scope, page(ids(210, 161), 161));
    expect(recent.fillingGap).toBe(true);
    expect(recent.nextBeforeNodeId).toBe(161);
    expect(recent.nodes.some((item) => item.id === 21)).toBe(true);
    const gap = store.earlier(scope, 161, page(ids(160, 111), 111));
    expect(gap.fillingGap).toBe(true);
    const joined = store.earlier(scope, 111, page(ids(110, 61), 61));
    expect(joined.nodes.map((item) => item.id)).toEqual(ids(210, 21));
    expect(joined.fillingGap).toBe(false);
    expect(joined.nextBeforeNodeId).toBe(21); // resume before the original loaded tail
  });
  it("does not reset a pending gap when the newest page is refreshed again", () => {
    const store = createNarrativeHistoryStore();
    store.latest(scope, page(ids(100, 51), 51));
    store.latest(scope, page(ids(210, 161), 161));
    store.earlier(scope, 161, page(ids(160, 111), 111));
    const refreshed = store.latest(scope, page(ids(211, 162), 162));
    expect(refreshed.nextBeforeNodeId).toBe(111);
    expect(refreshed.resumeBeforeNodeId).toBe(51);
    expect(refreshed.fillingGap).toBe(true);
  });
  it("rejects foreign nodes, foreign cursors, duplicates, invalid order and stale in-flight page responses without changing history", () => {
    const store = createNarrativeHistoryStore();
    store.latest(scope, page([5, 4], 4));
    const original = store.read(scope);
    for (const invalid of [
      { ...page([3, 2], 2), worldbookId: 2 },
      { ...page([3, 2], 2), branchId: 11 },
      { ...page([3, 2], 2), nodes: [{ ...node(3), branchId: 11 }] },
      page([3, 3], 3), page([2, 3], 3), page([3, 2], 99), page([], 4),
    ]) expect(() => store.earlier(scope, 4, invalid)).toThrow();
    expect(() => store.earlier(scope, 999, page([3, 2], 2))).toThrow();
    expect(store.read(scope)).toEqual(original);
    store.earlier(scope, 4, page([3, 2], 2));
    expect(() => store.earlier(scope, 4, page([3, 2], 2))).toThrow();
  });
  it("handles empty history and a final empty page without dropping existing nodes", () => {
    const store = createNarrativeHistoryStore();
    expect(store.latest(scope, page([], null)).nodes).toEqual([]);
    store.latest(scope, page([3, 2], 2));
    const final = store.earlier(scope, 2, page([], null));
    expect(final.nodes.map((item) => item.id)).toEqual([3, 2]);
    expect(final.nextBeforeNodeId).toBeNull();
  });
  it("uses timestamp then ID, including equal timestamps, rather than assuming IDs are chronology", () => {
    const nodes = [node(20, "2026-10-10 12:00:00"), node(2), node(3)];
    expect(nodes.sort(compareHistoryNodes).map((item) => item.id)).toEqual([3, 2, 20]);
  });
  it("anchors the same visible content when older messages increase scroll height", () => {
    expect(prependScrollTop({ scrollHeight: 2000, scrollTop: 150 }, 3600)).toBe(1750);
    expect(prependScrollTop({ scrollHeight: 2000, scrollTop: 150 }, 2000)).toBe(150);
    expect(prependScrollTop({ scrollHeight: 2000, scrollTop: 0 }, 1900)).toBe(0);
  });
});
