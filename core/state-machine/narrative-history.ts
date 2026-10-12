import type { NarrativeNodePage, NarrativeNodeSummary } from "../../app/tauri/types";
import { samePlayScope, type PlayScope } from "./play-session";

export type LoadedNarrativeHistory = {
  nodes: NarrativeNodeSummary[];
  nextBeforeNodeId: number | null;
  fillingGap: boolean;
  resumeBeforeNodeId: number | null;
};
const key = (scope: PlayScope) => `${scope.worldbookId}:${scope.branchId}`;
const empty = (): LoadedNarrativeHistory => ({ nodes: [], nextBeforeNodeId: null, fillingGap: false, resumeBeforeNodeId: null });
/** Match SQLite's existing TEXT timestamp ordering, with id as its tie breaker. */
export function compareHistoryNodes(a: NarrativeNodeSummary, b: NarrativeNodeSummary): number {
  const left = a.createdAt ?? ""; const right = b.createdAt ?? "";
  return left === right ? b.id - a.id : left < right ? 1 : -1;
}
function validatePage(scope: PlayScope, page: NarrativeNodePage) {
  if (!samePlayScope(scope, page) || page.nodes.some((node) => !samePlayScope(scope, { worldbookId: node.worldbookId, branchId: node.branchId ?? 0 })
    || !Number.isSafeInteger(node.id) || node.id <= 0) || new Set(page.nodes.map((node) => node.id)).size !== page.nodes.length
    || page.nodes.some((node, index) => index > 0 && compareHistoryNodes(page.nodes[index - 1], node) >= 0)
    || (page.nextBeforeNodeId !== null && page.nextBeforeNodeId !== page.nodes.at(-1)?.id)) throw new Error("剧情历史分页与当前时间线不一致，请重新加载。");
}
function mergeNodes(old: NarrativeNodeSummary[], incoming: NarrativeNodeSummary[]) {
  return [...new Map([...old, ...incoming].map((node) => [node.id, node])).values()].sort(compareHistoryNodes);
}

/** Cache only pages the player actually requested, scoped to the App session.
 * A large background append leaves a loadable gap instead of silently skipping it. */
export function createNarrativeHistoryStore() {
  const histories = new Map<string, LoadedNarrativeHistory>();
  const read = (scope: PlayScope): LoadedNarrativeHistory => {
    const value = histories.get(key(scope)) ?? empty();
    return { ...value, nodes: [...value.nodes] };
  };
  return {
    read,
    latest(scope: PlayScope, page: NarrativeNodePage) {
      validatePage(scope, page);
      const previous = histories.get(key(scope));
      let next: LoadedNarrativeHistory;
      if (!previous?.nodes.length || !page.nodes.length) next = { ...empty(), nodes: [...page.nodes], nextBeforeNodeId: page.nextBeforeNodeId };
      else {
        const overlaps = page.nodes.some((node) => previous.nodes.some((old) => old.id === node.id));
        next = { ...previous, nodes: mergeNodes(previous.nodes, page.nodes) };
        if (!overlaps && page.nextBeforeNodeId !== null) {
          next = { ...next, nextBeforeNodeId: page.nextBeforeNodeId, fillingGap: true,
            resumeBeforeNodeId: previous.nextBeforeNodeId };
        }
      }
      histories.set(key(scope), next);
      return read(scope);
    },
    earlier(scope: PlayScope, beforeNodeId: number, page: NarrativeNodePage) {
      validatePage(scope, page);
      const previous = histories.get(key(scope));
      if (!previous || previous.nextBeforeNodeId !== beforeNodeId) throw new Error("这次历史请求已过期，请重新查看更早内容。");
      const overlaps = page.nodes.some((node) => previous.nodes.some((old) => old.id === node.id));
      const closesGap = previous.fillingGap && overlaps;
      const next = { ...previous, nodes: mergeNodes(previous.nodes, page.nodes),
        nextBeforeNodeId: closesGap ? previous.resumeBeforeNodeId : page.nextBeforeNodeId,
        fillingGap: previous.fillingGap && !closesGap && page.nextBeforeNodeId !== null,
        resumeBeforeNodeId: closesGap || page.nextBeforeNodeId === null ? null : previous.resumeBeforeNodeId };
      histories.set(key(scope), next);
      return read(scope);
    },
  };
}
export type NarrativeHistoryStore = ReturnType<typeof createNarrativeHistoryStore>;

export function prependScrollTop(before: { scrollHeight: number; scrollTop: number }, afterHeight: number): number {
  return Math.max(0, before.scrollTop + afterHeight - before.scrollHeight);
}
