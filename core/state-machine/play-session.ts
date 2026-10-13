import type { NarrativeGenerationStatus, NarrativeTurnOutcome } from "../../app/tauri/types";

export type PlayScope = { worldbookId: number; branchId: number };
export type PlayDraft = { chatInput: string; chapterDirection: string };
export type PlayDialogueTarget = { targetKey: string; actionId: string };
type PendingTurn = { requestId: string; field: keyof PlayDraft | null; value: string };
const emptyDraft = (): PlayDraft => ({ chatInput: "", chapterDirection: "" });
const scopeKey = (scope: PlayScope) => `${scope.worldbookId}:${scope.branchId}`;

/** App-session only. Player drafts never enter localStorage, telemetry or model settings. */
export function createPlaySessionStore() {
  const drafts = new Map<string, PlayDraft>();
  const pending = new Map<string, PendingTurn>();
  const attempted = new Set<string>();
  const dialogueTargets = new Map<string, PlayDialogueTarget>();
  return {
    read(scope: PlayScope): PlayDraft { return { ...(drafts.get(scopeKey(scope)) ?? emptyDraft()) }; },
    update(scope: PlayScope, field: keyof PlayDraft, value: string) {
      const key = scopeKey(scope);
      drafts.set(key, { ...(drafts.get(key) ?? emptyDraft()), [field]: value });
    },
    dialogueTarget(scope: PlayScope): PlayDialogueTarget | null {
      const target = dialogueTargets.get(scopeKey(scope));
      return target ? { ...target } : null;
    },
    setDialogueTarget(scope: PlayScope, target: PlayDialogueTarget | null) {
      if (target) dialogueTargets.set(scopeKey(scope), { ...target });
      else dialogueTargets.delete(scopeKey(scope));
    },
    begin(scope: PlayScope, requestId: string, field: keyof PlayDraft | null) {
      attempted.add(scopeKey(scope));
      pending.set(scopeKey(scope), { requestId, field, value: field ? this.read(scope)[field] : "" });
    },
    hasAttempted(scope: PlayScope): boolean { return attempted.has(scopeKey(scope)); },
    pending(scope: PlayScope): string | null { return pending.get(scopeKey(scope))?.requestId ?? null; },
    finish(scope: PlayScope, requestId: string, outcome: NarrativeTurnOutcome | null | undefined): boolean {
      const key = scopeKey(scope);
      const turn = pending.get(key);
      if (!turn || turn.requestId !== requestId) return false;
      // A saved no-op is still a committed node, but did not execute the input.
      // An older response without an outcome must not silently erase it either.
      if (outcome === "COMPLETED" && turn.field) {
        const draft = this.read(scope);
        // An older response must never erase something the player wrote later.
        if (draft[turn.field] === turn.value) drafts.set(key, { ...draft, [turn.field]: "" });
      }
      pending.delete(key);
      return true;
    },
  };
}
export type PlaySessionStore = ReturnType<typeof createPlaySessionStore>;

export function samePlayScope(left: PlayScope | null, right: PlayScope | null): boolean {
  return Boolean(left && right && left.worldbookId === right.worldbookId && left.branchId === right.branchId);
}

export function reconcilePlayReceipt(store: PlaySessionStore, scope: PlayScope, status: NarrativeGenerationStatus): boolean {
  if (!samePlayScope(scope, status) || status.running || !status.requestId) return false;
  if (status.stage === "SUCCEEDED" && Number.isSafeInteger(status.resultNodeId) && status.resultNodeId! > 0) {
    return store.finish(scope, status.requestId, status.outcome);
  }
  if (status.stage === "FAILED") return store.finish(scope, status.requestId, null);
  return false;
}

/** Called only after a live status was confirmed. Never retries a model request,
 * overlaps status reads or keeps polling an idle/failed/succeeded branch. */
export function watchNarrativeGeneration({ scope, readStatus, isCurrent, onComplete, onError, intervalMs = 1800 }: {
  scope: PlayScope;
  readStatus: (scope: PlayScope) => Promise<NarrativeGenerationStatus>;
  isCurrent: () => boolean;
  onComplete: (status: NarrativeGenerationStatus) => Promise<void> | void;
  onError: (error: unknown) => void;
  intervalMs?: number;
}): () => void {
  let cancelled = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const current = () => !cancelled && isCurrent();
  async function poll() {
    if (!current()) return;
    try {
      const status = await readStatus(scope);
      if (!current()) return;
      if (!samePlayScope(scope, status)) throw new Error("生成状态与当前时间线不一致");
      if (status.running) { timer = setTimeout(poll, intervalMs); return; }
      await onComplete(status);
    } catch (error) {
      if (current()) onError(error);
    }
  }
  timer = setTimeout(poll, intervalMs);
  return () => { cancelled = true; if (timer) clearTimeout(timer); };
}

/** Invalidates even a leave-and-return to the same branch. */
export function createPlayRequestGuard() {
  let epoch = 0;
  return {
    invalidate() { epoch += 1; },
    begin(scope: PlayScope) {
      const owner = ++epoch;
      const captured = { ...scope };
      return { isCurrent(current: PlayScope | null) { return owner === epoch && samePlayScope(captured, current); } };
    },
  };
}
