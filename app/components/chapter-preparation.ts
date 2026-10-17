/** 章节结束后在后台预备下一章（默认路线）。这里只管前端状态：
 * - 每个时间线位置（世界、时间线、头节点）最多预备一次，失败不自动重试；
 * - 玩家点击时若同一位置的预备还在进行，就等它完成再发送，不重复生成；
 * - 能否真正复用由后端比对完整写作请求决定：写了想法、换了阶段玩法或时间线变了都会重新生成。 */

export type PreparationStatus = "idle" | "preparing" | "ready" | "failed";

export const PREPARE_NEXT_CHAPTER_KEY = "eden.prepare-next-chapter";
/** 章节结束后先等一会儿：玩家正在读结局、可能马上写想法或去探索，没必要立刻花一次调用 */
export const PREPARE_DELAY_MS = 15_000;

export function preparationScope(worldbookId: number, branchId: number, headNodeId: number | null): string {
  return `${worldbookId}:${branchId}:${headNodeId ?? "none"}`;
}

export function createChapterPreparation(deps: {
  prepare: (worldbookId: number, branchId: number) => Promise<boolean>;
  ready: (worldbookId: number, branchId: number) => Promise<boolean>;
  onChange: () => void;
}) {
  const status = new Map<string, PreparationStatus>();
  const running = new Map<string, Promise<boolean>>();
  const set = (scope: string, next: PreparationStatus) => { status.set(scope, next); deps.onChange(); };

  return {
    status(scope: string | null): PreparationStatus {
      return scope ? status.get(scope) ?? "idle" : "idle";
    },
    /** 载入或回到某个位置时查一次后端：应用重启后也能知道已经备好 */
    async check(scope: string, worldbookId: number, branchId: number): Promise<void> {
      if (status.has(scope)) return;
      try {
        if (await deps.ready(worldbookId, branchId) && !status.has(scope)) set(scope, "ready");
      } catch { /* 只影响提示 */ }
    },
    start(scope: string, worldbookId: number, branchId: number): boolean {
      if (status.get(scope) && status.get(scope) !== "idle") return false;
      set(scope, "preparing");
      const task = deps.prepare(worldbookId, branchId)
        .then((ok) => { set(scope, ok ? "ready" : "failed"); return ok; })
        .catch(() => { set(scope, "failed"); return false; })
        .finally(() => running.delete(scope));
      running.set(scope, task);
      return true;
    },
    /** 点击开启时：同一位置的预备还在进行就等它，结束后照常发送（后端会复用或重新生成） */
    async settle(scope: string | null): Promise<void> {
      const task = scope ? running.get(scope) : undefined;
      if (task) await task;
    },
    /** 提交后这一位置的预备已被用掉或已过期 */
    forget(scope: string | null) {
      if (scope && status.delete(scope)) deps.onChange();
    },
  };
}

export function readPrepareSetting(): boolean {
  try { return localStorage.getItem(PREPARE_NEXT_CHAPTER_KEY) !== "off"; } catch { return true; }
}

export function writePrepareSetting(enabled: boolean) {
  try { localStorage.setItem(PREPARE_NEXT_CHAPTER_KEY, enabled ? "on" : "off"); } catch { /* 只影响本机偏好 */ }
}
