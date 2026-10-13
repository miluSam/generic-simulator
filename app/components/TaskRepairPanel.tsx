import { useEffect, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { BranchTaskDiagnosticsDto, LegacyTaskPlanPreviewDto } from "@app/tauri/types";
import { createPlayRequestGuard, samePlayScope, type PlayScope } from "@core/state-machine/play-session";
import { prepareTaskRepair, taskPlanToApply, taskPreviewMatches } from "@core/state-machine/task-repair";
import { authoringReviewMessage } from "@core/state-machine/authoring-review";

export function TaskPlanPreview({ preview, diagnostics }: { preview: LegacyTaskPlanPreviewDto; diagnostics: BranchTaskDiagnosticsDto }) {
  const name = (key: string) => diagnostics.targets.find((target) => target.entityKey === key)?.name ?? key;
  return <div className="space-y-4 text-sm">
    <p className="rounded-xl bg-amber-50 px-3 py-3 text-xs leading-6 text-amber-900">这是作者预案，尚未发生。应用只为旧任务补上可执行目标，不会完成调查、扣除资源或把预案加入已知线索。</p>
    <h4 className="font-medium text-[var(--text-primary)]">{preview.taskName}</h4>
    <ol className="space-y-3">{preview.plan.objectives.map((goal, index) => <li key={goal.id} className="rounded-xl border border-[var(--glass-border)] p-3">
      <p className="font-medium text-[var(--text-secondary)]">{index + 1}. {goal.description}</p>
      <p className="mt-1 text-xs text-[var(--text-muted)]">{({ TALK: "交谈", TRAVEL: "前往", INSPECT: "调查" })[goal.kind]} · {name(goal.targetKey)}</p>
      {preview.steps.filter((step) => step.objectiveId === goal.id).map((step, stepIndex) => <div key={`${step.actionId}:${stepIndex}`} className="mt-2 rounded-lg bg-[var(--control-bg)] px-3 py-2 text-xs text-[var(--text-secondary)]">
        <p>{step.actionLabel}</p>
        {step.costs.length ? <ul className="mt-1 space-y-1 text-[var(--text-muted)]">{step.costs.map((cost, index) => <li key={index}>{cost}</li>)}</ul>
          : <p className="mt-1 text-[var(--text-muted)]">无声明的资源成本</p>}
      </div>)}
      {goal.authoredFinding || goal.requiredReplyText ? <details className="mt-2 text-xs text-[var(--text-muted)]"><summary className="cursor-pointer">作者预案（含未发生的线索）</summary>
        {goal.requiredReplyText ? <p className="mt-2 whitespace-pre-wrap break-words">交谈线索要求：{goal.requiredReplyText}</p> : null}
        {goal.authoredFinding ? <><p className="mt-2 font-medium">{goal.authoredFinding.title}</p><p className="mt-1 whitespace-pre-wrap break-words leading-6">{goal.authoredFinding.content}</p></> : null}
      </details> : null}
    </li>)}</ol>
    <details className="rounded-xl bg-[var(--control-bg)] px-3 py-3 text-xs text-[var(--text-muted)]"><summary className="cursor-pointer">查看阶段归纳预案</summary>
      <p className="mt-2 font-medium">{preview.plan.chapter.question}</p>
      <p className="mt-2 whitespace-pre-wrap break-words leading-6">{preview.plan.chapter.resolution}</p>
      <p className="mt-2 leading-6">这是作者依据预设材料作的归纳，尚未发生，并非独立事实证明。</p>
      <p className="mt-2 whitespace-pre-wrap break-words leading-6">后续线索（待核实）：{preview.plan.chapter.nextHook}</p>
    </details>
    {preview.checks.length ? <ul className="space-y-1 text-xs text-[var(--text-muted)]">{preview.checks.map((check, index) => <li key={index}>✓ {check}</li>)}</ul> : null}
    {preview.warnings.length ? <ul className="space-y-1 text-xs text-amber-700">{preview.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul> : null}
  </div>;
}

export function TaskRepairPanel({ scope, taskKey, onClose, onApplied }: {
  scope: PlayScope; taskKey: string; onClose: () => void; onApplied: (value: BranchTaskDiagnosticsDto) => Promise<void>;
}) {
  const [diagnostics, setDiagnostics] = useState<BranchTaskDiagnosticsDto | null>(null);
  const [preview, setPreview] = useState<LegacyTaskPlanPreviewDto | null>(null);
  const [direction, setDirection] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<"propose" | "apply" | null>(null);
  const [uncertainSave, setUncertainSave] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const lock = useRef(false);
  const guard = useRef(createPlayRequestGuard());
  const scopeRef = useRef(scope); scopeRef.current = scope;
  const callbacks = useRef({ onClose, onApplied }); callbacks.current = { onClose, onApplied };
  const panel = useRef<HTMLDivElement>(null), close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    close.current?.focus();
    function keydown(event: KeyboardEvent) {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (!lock.current) callbacks.current.onClose(); }
      if (event.key !== "Tab") return;
      const controls = Array.from(panel.current?.querySelectorAll<HTMLElement>('button:not([disabled]),input:not([disabled]),textarea:not([disabled]),summary') ?? [])
        .filter((item) => item.getClientRects().length > 0 && !item.matches(":disabled"));
      const first = controls[0], last = controls[controls.length - 1];
      if (!first) return;
      if (event.shiftKey && (document.activeElement === first || !panel.current?.contains(document.activeElement))) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && (document.activeElement === last || !panel.current?.contains(document.activeElement))) { event.preventDefault(); first.focus(); }
    }
    document.addEventListener("keydown", keydown, true);
    return () => { guard.current.invalidate(); document.removeEventListener("keydown", keydown, true); if (previous?.isConnected) previous.focus(); };
  }, []);
  useEffect(() => {
    const request = guard.current.begin(scope);
    setLoading(true); setDiagnostics(null); setPreview(null); setError(null); setUncertainSave(false);
    void desktopApi.getBranchTaskDiagnostics(scope.worldbookId, scope.branchId).then((value) => {
      if (!request.isCurrent(scopeRef.current)) return;
      if (!samePlayScope(value, scope)) throw new Error("章节资料与当前时间线不一致。");
      setDiagnostics(value);
    }).catch(() => { if (request.isCurrent(scopeRef.current)) setError("暂时无法读取当前章节，请重新载入；原进度没有变化。"); })
      .finally(() => { if (request.isCurrent(scopeRef.current)) setLoading(false); });
    return () => { guard.current.invalidate(); };
  }, [scope.worldbookId, scope.branchId, taskKey, reload]);

  async function propose() {
    if (lock.current || loading || uncertainSave || !diagnostics) return;
    const request = guard.current.begin(scopeRef.current);
    lock.current = true; setBusy("propose"); setError(null); setPreview(null);
    try {
      const base = prepareTaskRepair(diagnostics, scopeRef.current, taskKey, true);
      const result = await desktopApi.proposeLegacyTaskPlan({ ...base, direction: direction.trim() || null });
      if (!request.isCurrent(scopeRef.current)) return;
      if (!taskPreviewMatches(result, base)) throw new Error("返回的预案与当前任务不一致，未应用。请重新载入。");
      setPreview(result);
    } catch (failure) { if (request.isCurrent(scopeRef.current)) setError(authoringReviewMessage(failure)
      ?? "玩法预案未能完成，尚未应用，原进度与输入已保留。请先重新载入核对当前进度，再决定是否再次提出；不会自动重试。"); }
    finally { if (request.isCurrent(scopeRef.current)) { lock.current = false; setBusy(null); } }
  }
  async function apply() {
    if (lock.current || uncertainSave || !diagnostics || !preview) return;
    const request = guard.current.begin(scopeRef.current);
    lock.current = true; setBusy("apply"); setError(null);
    try {
      const submission = taskPlanToApply(diagnostics, scopeRef.current, preview);
      const result = await desktopApi.applyLegacyTaskPlan(submission.input, submission.previewRevision);
      if (!request.isCurrent(scopeRef.current)) return;
      if (!samePlayScope(result, scopeRef.current)) throw new Error("保存返回的时间线不一致，请重新载入确认。");
      await callbacks.current.onApplied(result);
    } catch (failure) {
      if (request.isCurrent(scopeRef.current)) { setUncertainSave(true); setError(authoringReviewMessage(failure)
        ?? "暂时无法确认预案是否已应用。请先重新载入核对结果，不会重复应用。"); }
    } finally { if (request.isCurrent(scopeRef.current)) { lock.current = false; setBusy(null); } }
  }
  const task = diagnostics?.tasks.find((item) => item.taskKey === taskKey);
  const unavailable = diagnostics?.readOnly ? diagnostics.readOnlyReason || "当前不能修改章节。"
    : diagnostics && !task?.repairable ? task?.reason || "此任务目前不能补全，已有内容保持不变。" : null;
  return <div ref={panel} role="dialog" aria-modal="true" aria-labelledby="task-repair-title" onKeyDown={(event) => event.stopPropagation()}
    className="relative flex h-full min-h-0 w-[min(640px,100%)] flex-col border-l border-[var(--glass-border)] bg-[var(--app-bg)] shadow-2xl">
    <header className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--glass-border)] px-5 py-4">
      <div><h3 id="task-repair-title" className="font-semibold text-[var(--text-primary)]">补全本章节玩法 · 创作</h3><p className="mt-1 text-xs text-[var(--text-muted)]">{diagnostics ? `${diagnostics.worldName} / ${diagnostics.branchName}` : "读取当前时间线…"}</p></div>
      <button ref={close} type="button" disabled={Boolean(busy)} onClick={onClose} className="rounded-lg px-3 py-2 text-sm text-[var(--text-secondary)] disabled:opacity-40">关闭</button>
    </header>
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-5">
      {loading ? <p role="status">正在核对章节、可用人物和地点…</p> : null}
      {error ? <p role="alert" className="whitespace-pre-wrap break-words rounded-lg border-l-2 border-[var(--play-warning)] bg-[var(--play-warning-soft)] px-3 py-3 text-xs leading-6 text-[var(--play-warning)]">{error}</p> : null}
      {unavailable ? <p className="text-sm text-[var(--text-muted)]">{unavailable}</p> : null}
      {!loading && !busy ? <button type="button" onClick={() => setReload((value) => value + 1)} className="text-xs text-indigo-600">重新载入当前进度（丢弃预览）</button> : null}
      {task && !unavailable ? <>
        <div><p className="font-medium text-[var(--text-primary)]">{task.name}</p><p className="mt-2 text-xs leading-6 text-[var(--text-muted)]">这项旧任务还没有明确的目标和完成条件。AI 可提出 2–4 个目标，使用已有地点、人物或工具；你预览确认后才应用。原任务资料和历史保留，新增目标从未完成开始。</p></div>
        <label className="block space-y-2 text-xs text-[var(--text-secondary)]">希望怎样补全（可选）<textarea rows={3} value={direction} disabled={Boolean(busy) || uncertainSave}
          onChange={(event) => { setDirection(event.target.value); setPreview(null); }} placeholder="例如：保留原来的调查方向，增加明确可获得的材料与阶段结局。"
          className="w-full resize-y rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm" /></label>
        <p className="text-xs leading-6 text-[var(--text-secondary)]">应用后将本任务设为当前目标，不会把其他任务标为完成。</p>
        <button type="button" disabled={Boolean(busy) || uncertainSave} onClick={() => void propose()} className="rounded-xl border border-[var(--glass-border)] px-4 py-2 text-sm text-[var(--text-secondary)] disabled:opacity-40">{busy === "propose" ? "正在提出并校验…" : preview ? "重新提出玩法（再次调用模型）" : "让 AI 提出玩法"}</button>
        <p className="text-[11px] leading-5 text-[var(--text-muted)]">每次点击调用一次默认文字模型；失败不自动重试。预览与应用不执行剧情行动。</p>
        {preview ? <TaskPlanPreview preview={preview} diagnostics={diagnostics!} /> : null}
      </> : null}
    </div>
    {preview && !unavailable ? <footer className="shrink-0 border-t border-[var(--glass-border)] px-5 py-4"><button type="button" disabled={Boolean(busy) || uncertainSave} onClick={() => void apply()}
      className="rounded-xl bg-indigo-600 px-4 py-2 text-sm text-white disabled:opacity-40">{busy === "apply" ? "正在应用…" : "应用并设为当前目标"}</button><p className="mt-2 text-[11px] text-[var(--text-muted)]">此步不调用模型，也不执行目标。</p></footer> : null}
  </div>;
}
