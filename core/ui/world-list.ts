// 侧边栏「我的世界」列表的折叠、截断与搜索。

export const WORLD_LIST_PREVIEW_LIMIT = 8;

export type WorldListOptions = {
  collapsed: boolean;
  showAll: boolean;
  query: string;
  activeId: number | null;
  limit?: number;
};

export type WorldListView<T> = {
  items: T[];
  /** 因截断而未显示的数量（搜索时不截断，为 0）。 */
  hiddenCount: number;
  /** 世界较多时才提供搜索与「显示全部」。 */
  searchable: boolean;
};

/**
 * 折叠时只保留当前所在的世界，避免玩家失去位置感；
 * 展开且世界较多时默认显示前若干个，当前世界不在其中则补在末尾；
 * 搜索按名称不区分大小写匹配，结果不截断。
 */
export function worldListView<T extends { worldbookId: number; worldbookName: string }>(worlds: T[], options: WorldListOptions): WorldListView<T> {
  const limit = options.limit ?? WORLD_LIST_PREVIEW_LIMIT;
  const searchable = worlds.length > limit;
  const active = worlds.find((world) => world.worldbookId === options.activeId);

  if (options.collapsed) return { items: active ? [active] : [], hiddenCount: 0, searchable };

  const query = options.query.trim().toLowerCase();
  if (searchable && query) {
    return { items: worlds.filter((world) => world.worldbookName.toLowerCase().includes(query)), hiddenCount: 0, searchable };
  }
  if (!searchable || options.showAll) return { items: worlds, hiddenCount: 0, searchable };

  const items = worlds.slice(0, limit);
  if (active && !items.includes(active)) items.push(active);
  return { items, hiddenCount: worlds.length - items.length, searchable };
}
