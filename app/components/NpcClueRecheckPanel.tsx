import { useEffect, useMemo, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { NpcClueRecheckDto, NpcClueRecheckResult } from "@app/tauri/types";
import { createNpcClueRecheckReader, npcClueRecheckMessage, sameNpcClueRecheckView,
  type NpcClueRecheckState, type NpcClueRecheckView } from "@core/state-machine/npc-clue-recheck";

export function NpcClueRecheckCard({ preview, disabled, busy, attempted, feedback, onConfirm, onReload }: {
  preview: NpcClueRecheckDto; disabled: boolean; busy: boolean; attempted: boolean; feedback: string | null; onConfirm: () => void;
  onReload?: () => void;
}) {
  return <details className="mt-4 border-t border-[var(--glass-border)] pt-2 text-xs text-[var(--text-secondary)]">
    <summary className="play-link w-fit cursor-pointer">复核这段对话 · {preview.npcName}</summary>
    <section aria-label="复核已存人物原话" className="mt-2 space-y-3 rounded-lg bg-[var(--card-bg)] px-4 py-3 leading-6">
      <div><p className="font-medium text-[var(--text-primary)]">当前目标：{preview.objectiveText}</p>
        <p className="text-[var(--text-muted)]">{preview.taskName} · 之前保存的发言</p></div>
      <blockquote tabIndex={0} aria-label={`${preview.npcName}已保存的完整原话`}
        className="max-h-52 overflow-y-auto whitespace-pre-wrap break-words border-l-2 border-[var(--play-accent)] pl-3 text-sm leading-7">{preview.npcReply}</blockquote>
      <p className="text-[var(--text-muted)]">确认后调用一次判定，可能产生模型费用。只复核这段已保存的原话；不会重演对白或再次结算情绪、关系、物品及资源。复核结果不保证能完成目标。</p>
      {feedback ? <p role="status" className="text-[var(--play-accent)]">{feedback}</p> : null}
      {busy ? <p role="status">正在复核这段原话…不会自动重试。</p> : null}
      <button type="button" disabled={disabled || busy || attempted} onClick={onConfirm} className="play-action">
        {busy ? "复核中…" : attempted ? "本次复核已结束" : "确认复核一次"}
      </button>
      {onReload ? <button type="button" disabled={disabled || busy} onClick={onReload} className="play-link ml-2">重新查看复核条件</button> : null}
      {onReload ? <p className="text-[var(--text-muted)]">只重新读取进度与可复核原话，不会调用模型。</p> : null}
      <p className="text-[var(--text-faint)]">输入框里的新内容会保留，不会在这次复核中发送。</p>
    </section>
  </details>;
}

export function NpcClueRecheckPanel({ view, sourceIds, disabled, onConfirm, onReload }: {
  view: NpcClueRecheckView; sourceIds: number[]; disabled: boolean;
  onConfirm: (preview: NpcClueRecheckDto, view: NpcClueRecheckView) => Promise<NpcClueRecheckResult | null>;
  onReload: () => void;
}) {
  const [state, setState] = useState<NpcClueRecheckState>({ status: "hidden" });
  const [busy, setBusy] = useState(false);
  const [attempted, setAttempted] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [canReload, setCanReload] = useState(false);
  const submitRef = useRef(false), mounted = useRef(true);
  const currentView = useRef(view); currentView.current = view;
  const reader = useMemo(() => createNpcClueRecheckReader((scope, sourceNodeId) =>
    desktopApi.getNpcClueRecheck(scope.worldbookId, scope.branchId, sourceNodeId), setState), []);
  const sourceKey = sourceIds.join(",");
  useEffect(() => {
    mounted.current = true;
    submitRef.current = false; setAttempted(false); setFeedback(null); setCanReload(false); setBusy(false);
    void reader.load(view, sourceIds);
    return () => { mounted.current = false; reader.cancel(); };
  }, [reader, view, sourceKey]);

  async function confirm() {
    if (disabled || submitRef.current || attempted || state.status !== "ready" || !sameNpcClueRecheckView(state.view, view)) return;
    submitRef.current = true; setAttempted(true); setBusy(true);
    const captured = state.view;
    try {
      const result = await onConfirm(state.preview, captured);
      if (!mounted.current || !sameNpcClueRecheckView(currentView.current, captured)) return;
      setFeedback(result ? npcClueRecheckMessage(result.status) : "当前进度已变化，请刷新后重新查看。原输入已保留。");
      setCanReload(!result || result.status === "UNAVAILABLE");
    } catch {
      if (mounted.current && sameNpcClueRecheckView(currentView.current, captured)) {
        setFeedback("复核结果暂未能载入。请先重新查看复核条件，核对是否已有进展；输入保留，不会自动重试。");
        setCanReload(true);
      }
    } finally {
      if (mounted.current && sameNpcClueRecheckView(currentView.current, captured)) setBusy(false);
    }
  }
  if (state.status === "error") return <div className="mt-3 text-xs text-[var(--text-muted)]"><p role="status">{state.message}</p>
    <button type="button" disabled={disabled} className="play-link mt-1" onClick={onReload}>重新查看复核条件</button></div>;
  if (state.status !== "ready" || !sameNpcClueRecheckView(state.view, view)) return null;
  return <NpcClueRecheckCard preview={state.preview} disabled={disabled} busy={busy} attempted={attempted}
    feedback={feedback} onConfirm={() => void confirm()} onReload={canReload ? onReload : undefined} />;
}
