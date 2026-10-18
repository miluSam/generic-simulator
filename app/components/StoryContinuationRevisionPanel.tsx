import { useEffect, useMemo, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { StoryContinuationRevisionDto } from "@app/tauri/types";
import { continuationRevisionIssues, continuationRevisionStillRelevant, createContinuationRevisionReader, sameContinuationRevisionView,
  type ContinuationRevisionState, type ContinuationRevisionView } from "@core/state-machine/story-continuation-revision";

export function StoryContinuationRevisionCard({ candidate, disabled, currentWorldbookVersionId, onRevise }: {
  candidate: StoryContinuationRevisionDto; disabled: boolean; onRevise: () => void;
  currentWorldbookVersionId?: number | null;
}) {
  return <section aria-label="待修订续章" className="mt-2 rounded-lg border-l-2 border-[var(--play-warning)] bg-[var(--play-warning-soft)] px-3 py-2 text-xs leading-5 text-[var(--text-secondary)]">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <p className="font-medium text-[var(--text-primary)]">{candidate.candidateKind === "STRUCTURE_REJECTED" ? "上一份续章预案未通过玩法检查" : "上一份续章预案尚未通过审核"}</p>
      {candidate.canRevise ? <button type="button" className="play-action" disabled={disabled} onClick={onRevise}>修订这份预案</button> : null}
    </div>
    <p className="mt-1 text-[var(--text-muted)]">{candidate.canRevise
      ? "原稿已保留，可补充方向后修订。会调用模型，不会自动重试。"
      : "当前进度或创作依据已变化，旧预案不能直接修订。原稿与失败记录保留，不会自动重试。"}</p>
    {currentWorldbookVersionId != null && candidate.worldbookVersionId != null && candidate.worldbookVersionId !== currentWorldbookVersionId
      ? <p className="mt-1">修订将沿用这份预案的阶段玩法，成功保存后才切换。上方新预案的阶段选择不影响此次修订。</p> : null}
    <details className="mt-1">
      <summary className="play-link w-fit cursor-pointer">{candidate.candidateKind === "STRUCTURE_REJECTED" ? "检查原因与说明" : "审核原因与说明"}</summary>
      <div className="mt-2 space-y-1">
        <ul className="list-inside list-disc">{continuationRevisionIssues(candidate).map(issue => <li key={issue}>{issue}</li>)}</ul>
        {candidate.canRevise ? <p>可在上方补充方向，修订原稿后重新审核，可能产生费用；未通过前不发布剧情。</p> : null}
        <p>“开启下一段剧情”会另外构思新预案，不修订这份原稿。</p>
      </div>
    </details>
  </section>;
}

export function StoryContinuationRevisionPanel({ view, disabled, currentWorldbookVersionId, onRevise, onRevisableChange }: {
  view: ContinuationRevisionView; disabled: boolean;
  currentWorldbookVersionId?: number | null;
  onRevise: (candidate: StoryContinuationRevisionDto, view: ContinuationRevisionView) => Promise<void>;
  /** 是否真的有可修订的被拒预案；外层据此决定“开启下一段”是不是主操作。 */
  onRevisableChange?: (revisable: boolean) => void;
}) {
  const [state, setState] = useState<ContinuationRevisionState>({ status: "hidden" });
  const submitRef = useRef(false);
  const reader = useMemo(() => createContinuationRevisionReader(scope =>
    desktopApi.getStoryContinuationRevision(scope.worldbookId, scope.branchId), setState), []);
  useEffect(() => { void reader.load(view); return () => reader.cancel(); }, [reader, view]);
  const revisable = state.status === "ready" && state.candidate.canRevise && sameContinuationRevisionView(state.view, view);
  useEffect(() => { onRevisableChange?.(revisable); }, [onRevisableChange, revisable]);
  useEffect(() => () => onRevisableChange?.(false), [onRevisableChange]);

  async function revise() {
    if (disabled || submitRef.current || state.status !== "ready" || !state.candidate.canRevise
      || !sameContinuationRevisionView(state.view, view)) return;
    submitRef.current = true;
    try { await onRevise(state.candidate, state.view); } finally { submitRef.current = false; }
  }
  if (state.status === "error") return <div className="mt-3 text-xs leading-6 text-[var(--text-muted)]">
    <p role="status">{state.message}</p>
    <button type="button" className="play-link" disabled={disabled} onClick={() => void reader.load(view)}>重新读取预案</button>
  </div>;
  if (state.status !== "ready" || !sameContinuationRevisionView(state.view, view)
    || !continuationRevisionStillRelevant(state.candidate, view)) return null;
  return <StoryContinuationRevisionCard candidate={state.candidate} disabled={disabled} currentWorldbookVersionId={currentWorldbookVersionId} onRevise={() => void revise()} />;
}
