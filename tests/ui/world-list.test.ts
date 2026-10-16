import { describe, expect, it } from "vitest";
import { worldListView } from "../../core/ui/world-list";

const worlds = Array.from({ length: 12 }, (_, index) => ({ worldbookId: index + 1, worldbookName: index === 10 ? "雾港 Harbor" : `世界${index + 1}` }));
const base = { collapsed: false, showAll: false, query: "", activeId: null, limit: 8 };

describe("world list view", () => {
  it("shows everything without search when the list is short", () => {
    const view = worldListView(worlds.slice(0, 5), base);
    expect(view.items).toHaveLength(5);
    expect(view.searchable).toBe(false);
    expect(view.hiddenCount).toBe(0);
  });

  it("truncates long lists and keeps the active world visible", () => {
    const view = worldListView(worlds, { ...base, activeId: 12 });
    expect(view.items.map((world) => world.worldbookId)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 12]);
    expect(view.hiddenCount).toBe(3);
    expect(view.searchable).toBe(true);
  });

  it("shows all when asked", () => {
    expect(worldListView(worlds, { ...base, showAll: true }).items).toHaveLength(12);
  });

  it("collapses to only the active world", () => {
    expect(worldListView(worlds, { ...base, collapsed: true, activeId: 3 }).items.map((world) => world.worldbookId)).toEqual([3]);
    expect(worldListView(worlds, { ...base, collapsed: true }).items).toEqual([]);
  });

  it("searches case-insensitively without truncating", () => {
    expect(worldListView(worlds, { ...base, query: "harbor" }).items.map((world) => world.worldbookId)).toEqual([11]);
    expect(worldListView(worlds, { ...base, query: "世界1" }).items.map((world) => world.worldbookId)).toEqual([1, 10, 12]);
  });

  it("ignores the query for short lists that have no search box", () => {
    expect(worldListView(worlds.slice(0, 3), { ...base, query: "不存在" }).items).toHaveLength(3);
  });
});
