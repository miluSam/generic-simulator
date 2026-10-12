import { useEffect, useRef } from "react";
import type { PublicTaskRecord, StoryJournal } from "@core/state-machine/play-feedback";

function TaskObjectives({ task }: { task: PublicTaskRecord }) {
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
      </div>
    </li>)}
  </ol>;
}

export function StoryJournalPanel({ journal, ready, onClose }: { journal: StoryJournal; ready: boolean; onClose: () => void }) {
  const closeRef = useRef<HTMLButtonElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    closeRef.current?.focus();
    const closeOnEscape = (event: KeyboardEvent) => { if (event.key === "Escape") onCloseRef.current(); };
    document.addEventListener("keydown", closeOnEscape);
    return () => { document.removeEventListener("keydown", closeOnEscape); previous?.focus(); };
  }, []);
  return <section id="story-journal" aria-label="剧情与任务记录" className="flex h-full min-h-0 flex-col bg-[var(--app-bg)]">
    <header className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--glass-border)] px-5 py-4">
      <div><h3 className="font-semibold text-[var(--text-primary)]">剧情与任务</h3><p className="mt-1 text-xs text-[var(--text-muted)]">当前时间线的目标与已知线索</p></div>
      <button ref={closeRef} type="button" onClick={onClose} aria-label="关闭剧情与任务" className="rounded-lg px-3 py-2 text-sm text-[var(--text-secondary)] hover:bg-[var(--control-bg)]">关闭</button>
    </header>
    <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-5">
      {!ready ? <p role="status" className="text-sm text-[var(--text-muted)]">当前时间线尚未加载完成，请关闭后查看加载提示。</p> : <>
        <section aria-label="当前任务">
          <p className="text-xs font-medium text-[var(--text-muted)]">当前任务</p>
          {journal.current ? <>
            <h4 className="mt-2 text-base font-semibold text-[var(--text-primary)]">{journal.current.name}</h4>
            <p className="mt-1 text-xs text-[var(--text-faint)]">已完成 {journal.current.completed} / {journal.current.total} 个目标</p>
            <TaskObjectives task={journal.current} />
          </> : <p className="mt-2 text-sm text-[var(--text-secondary)]">暂无可显示的当前任务目标，可以继续自由探索。</p>}
        </section>
        <section aria-label="已完成的剧情">
          <h4 className="text-xs font-medium text-[var(--text-muted)]">已完成的剧情{journal.completed.length ? ` · ${journal.completed.length}` : ""}</h4>
          {journal.completed.length ? <div className="mt-3 space-y-2">{journal.completed.map((task) => <details key={task.key} className="rounded-xl border border-[var(--glass-border)] px-3 py-3">
            <summary className="cursor-pointer text-sm text-[var(--text-secondary)]">{task.name}<span className="ml-2 text-xs text-[var(--text-faint)]">{task.completed} / {task.total}</span></summary>
            <TaskObjectives task={task} />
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
