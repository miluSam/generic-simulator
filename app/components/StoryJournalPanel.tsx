import { useEffect, useRef, useState } from "react";
import type { PublicTaskObjective, PublicTaskRecord, StoryJournal } from "@core/state-machine/play-feedback";
import { createTaskSourceReader, type TaskSourceState } from "@core/state-machine/task-source";
import type { PlayScope } from "@core/state-machine/play-session";
import { desktopApi } from "@app/tauri/api";
import { TaskSourcePanel } from "./TaskSourcePanel";
import type { BranchTaskDiagnosticsDto } from "@app/tauri/types";

function TaskObjectives({ task, canRead, onRead }: { task: PublicTaskRecord; canRead: boolean;
  onRead: (taskKey: string, objective: PublicTaskObjective, button: HTMLButtonElement) => void }) {
  return <ol className="mt-3 space-y-3">
    {task.objectives.map((objective, index) => <li key={objective.id} className="flex items-start gap-2.5 text-sm">
      <span aria-hidden="true" className={`mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[11px] ${objective.status === "completed" ? "bg-emerald-100 text-emerald-700" : objective.status === "next" ? "bg-indigo-600 text-white" : "bg-[var(--control-bg)] text-[var(--text-faint)]"}`}>
        {objective.status === "completed" ? "✓" : index + 1}
      </span>
      <div className="min-w-0 flex-1">
        <p className="leading-6 text-[var(--text-secondary)]">{objective.description}</p>
        <p className={`text-[11px] ${objective.status === "next" ? "font-medium text-indigo-600" : "text-[var(--text-faint)]"}`}>
          {objective.status === "completed" ? "已完成" : objective.status === "next" ? "下一步" : "待进行"}
        </p>
        {objective.heardClue ? <blockquote className="mt-2 rounded-xl border-l-2 border-indigo-200 bg-[var(--control-bg)] px-3 py-2">
          <p className="text-[11px] font-medium text-[var(--text-muted)]">已获得的线索 · 人物说法</p>
          <p className="mt-1 whitespace-pre-wrap break-words text-xs leading-6 text-[var(--text-secondary)]">{objective.heardClue}</p>
          <p className="mt-1 text-[10px] leading-4 text-[var(--text-faint)]">记录对方说过的话，不代表已查证为真。</p>
        </blockquote> : null}
        {objective.observedFinding ? <div className="mt-2 rounded-xl border-l-2 border-emerald-200 bg-[var(--control-bg)] px-3 py-2">
          <p className="text-[11px] font-medium text-[var(--text-muted)]">调查发现 · {objective.observedFinding.title}</p>
          <p className="mt-1 whitespace-pre-wrap break-words text-xs leading-6 text-[var(--text-secondary)]">{objective.observedFinding.content}</p>
          <p className="mt-1 text-[10px] leading-4 text-[var(--text-faint)]">这是现场观察到的材料，其中的说法仍需结合其他证据判断。</p>
        </div> : null}
        {objective.actionExcerpt && !objective.observedFinding ? <blockquote className="mt-2 rounded-xl border-l-2 border-slate-200 bg-[var(--control-bg)] px-3 py-2">
          <p className="text-[11px] font-medium text-[var(--text-muted)]">调查记录 · 旁白摘录</p>
          <p className="mt-1 whitespace-pre-wrap break-words text-xs leading-6 text-[var(--text-secondary)]">{objective.actionExcerpt}</p>
          <p className="mt-1 text-[10px] leading-4 text-[var(--text-faint)]">当时保存的叙述，未经独立核实。</p>
        </blockquote> : null}
        {objective.source ? <button type="button" disabled={!canRead} onClick={(event) => onRead(task.key, objective, event.currentTarget)}
          className="mt-2 rounded-lg px-2 py-1.5 text-xs font-medium text-indigo-600 hover:bg-[var(--control-bg)] disabled:opacity-45">
          {objective.kind === "TALK" ? "查看原话记录" : "查看调查记录"}
        </button> : objective.status === "completed" && ["TALK", "INSPECT"].includes(objective.kind)
          ? <p className="mt-2 text-[10px] leading-5 text-[var(--text-faint)]">{objective.heardClue || objective.actionExcerpt
            ? "仅有已保存摘录，缺少可验证的来源，无法回看完整记录。"
            : "这份旧记录缺少可验证的来源，暂时无法回看完整记录。"}</p> : null}
      </div>
    </li>)}
  </ol>;
}

export function StoryJournalPanel({ journal, ready, scope = null, onClose, diagnostics = null, diagnosticsError = null, repairDisabled = false, onRepair }: {
  journal: StoryJournal; ready: boolean; scope?: PlayScope | null; onClose: () => void;
  diagnostics?: BranchTaskDiagnosticsDto | null; diagnosticsError?: string | null;
  repairDisabled?: boolean; onRepair?: (taskKey: string) => void;
}) {
  const [sourceState, setSourceState] = useState<TaskSourceState>({ status: "closed" });
  const [description, setDescription] = useState("");
  const [reader] = useState(() => createTaskSourceReader((request) => desktopApi.getTaskObjectiveSource(
    request.worldbookId, request.branchId, request.taskKey, request.objectiveId), setSourceState));
  const panelRef = useRef<HTMLElement>(null);
  const sourceButtonRef = useRef<HTMLButtonElement | null>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const sourceVisible = ready && scope && sourceState.status !== "closed"
    && sourceState.request.worldbookId === scope.worldbookId && sourceState.request.branchId === scope.branchId;
  function returnToTasks() {
    reader.close();
    requestAnimationFrame(() => { if (sourceButtonRef.current?.isConnected) sourceButtonRef.current.focus(); });
  }
  const callbacks = useRef({ onClose, returnToTasks, sourceVisible });
  callbacks.current = { onClose, returnToTasks, sourceVisible };
  useEffect(() => {
    reader.close();
    return () => { reader.cancel(); };
  }, [reader, scope?.worldbookId, scope?.branchId, ready]);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    closeRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault(); event.stopPropagation();
        if (callbacks.current.sourceVisible) callbacks.current.returnToTasks();
        else callbacks.current.onClose();
      }
      if (event.key !== "Tab") return;
      const controls = Array.from(panelRef.current?.querySelectorAll<HTMLElement>('button:not([disabled]),summary,[tabindex="0"]') ?? [])
        .filter((element) => !element.closest("[hidden]"));
      // A closed details' summary remains reachable; its content does not.
      const visible = controls.filter((element) => { const details = element.closest("details:not([open])"); return !details || element.tagName === "SUMMARY"; });
      if (!visible.length) return;
      const first = visible[0], last = visible[visible.length - 1];
      if (event.shiftKey && (document.activeElement === first || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && (document.activeElement === last || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); first.focus(); }
    };
    document.addEventListener("keydown", onKey, true);
    return () => { reader.cancel(); document.removeEventListener("keydown", onKey, true); if (previous?.isConnected) previous.focus(); };
  }, []);
  function openSource(taskKey: string, objective: PublicTaskObjective, button: HTMLButtonElement) {
    if (!ready || !scope || !objective.source) return;
    sourceButtonRef.current = button;
    setDescription(objective.description);
    void reader.open({ ...scope, taskKey, objectiveId: objective.id, ...objective.source });
  }
  return <section ref={panelRef} id="story-journal" role="dialog" aria-modal="true" aria-label="剧情与任务记录" className="flex h-full min-h-0 flex-col bg-[var(--app-bg)]">
    {sourceVisible ? <TaskSourcePanel state={sourceState} description={description} onBack={returnToTasks} onClose={onClose} /> : null}
    <header hidden={Boolean(sourceVisible)} className={`${sourceVisible ? "hidden" : "flex"} shrink-0 items-center justify-between gap-3 border-b border-[var(--glass-border)] px-5 py-4`}>
      <div><h3 className="font-semibold text-[var(--text-primary)]">剧情与任务</h3><p className="mt-1 text-xs text-[var(--text-muted)]">当前时间线的目标与已知线索</p></div>
      <button ref={closeRef} type="button" onClick={onClose} aria-label="关闭剧情与任务" className="rounded-lg px-3 py-2 text-sm text-[var(--text-secondary)] hover:bg-[var(--control-bg)]">关闭</button>
    </header>
    <div hidden={Boolean(sourceVisible)} className={`${sourceVisible ? "hidden" : ""} min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-5`}>
      {!ready ? <p role="status" className="text-sm text-[var(--text-muted)]">当前时间线尚未加载完成，请关闭后查看加载提示。</p> : <>
        {diagnosticsError ? <p role="alert" className="text-sm text-amber-700">{diagnosticsError}</p> : null}
        {diagnostics?.tasks.filter((task) => ["LEGACY_UNMANAGED", "INVALID"].includes(task.contractState)).map((task) => <section key={task.taskKey} className="rounded-xl border border-amber-200 px-3 py-3">
          <h4 className="text-sm font-medium text-[var(--text-primary)]">{task.name}</h4>
          <p className="mt-2 text-xs leading-6 text-[var(--text-muted)]">{task.reason || (task.contractState === "INVALID" ? "这项任务的目标记录不完整，需要检查原有作者设置。" : "旧任务尚未定义可完成的目标。自由探索不会自动补全它。")}</p>
          {task.repairable && onRepair ? <button type="button" disabled={repairDisabled || diagnostics.readOnly} onClick={() => onRepair(task.taskKey)}
            className="mt-2 rounded-lg bg-indigo-600 px-3 py-2 text-xs text-white disabled:opacity-40">补全本章节玩法（创作）</button> : null}
        </section>)}
        <section aria-label="当前任务">
          <p className="text-xs font-medium text-[var(--text-muted)]">当前任务</p>
          {journal.current ? <>
            <h4 className="mt-2 text-base font-semibold text-[var(--text-primary)]">{journal.current.name}</h4>
            <p className="mt-1 text-xs text-[var(--text-faint)]">已完成 {journal.current.completed} / {journal.current.total} 个目标</p>
            <TaskObjectives task={journal.current} canRead={Boolean(scope)} onRead={openSource} />
          </> : <p className="mt-2 text-sm text-[var(--text-secondary)]">{diagnostics?.tasks.some((task) => ["LEGACY_UNMANAGED", "INVALID"].includes(task.contractState) && task.status !== "COMPLETED")
            ? "先查看上方任务的玩法说明。你仍可自由探索，但探索本身不会补全缺失的完成规则。" : "暂无可显示的当前任务目标。已发生的线索保留在下方记录中。"}</p>}
        </section>
        <section aria-label="已完成的剧情">
          <h4 className="text-xs font-medium text-[var(--text-muted)]">已完成的剧情{journal.completed.length ? ` · ${journal.completed.length}` : ""}</h4>
          {journal.completed.length ? <div className="mt-3 space-y-2">{journal.completed.map((task) => <details key={task.key} className="rounded-xl border border-[var(--glass-border)] px-3 py-3">
            <summary className="cursor-pointer text-sm text-[var(--text-secondary)]">{task.name}<span className="ml-2 text-xs text-[var(--text-faint)]">{task.completed} / {task.total}</span></summary>
            <TaskObjectives task={task} canRead={Boolean(scope)} onRead={openSource} />
            {task.resolution ? <section className="mt-4 space-y-2 rounded-xl bg-[var(--control-bg)] px-3 py-3 text-xs leading-6 text-[var(--text-secondary)]">
              <h5 className="font-medium">本段结果 · {task.resolution.question}</h5>
              <p className="whitespace-pre-wrap break-words">{task.resolution.summary}</p>
              <p className="text-[var(--text-muted)]">后续线索（待查证）：{task.resolution.nextHook}</p>
            </section> : null}
          </details>)}</div> : <p className="mt-2 text-sm text-[var(--text-faint)]">完成任务后，可以在这里回看目标和线索。</p>}
        </section>
      </>}
    </div>
  </section>;
}
