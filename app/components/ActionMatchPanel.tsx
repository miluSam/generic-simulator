import type { ActionMatchPreview } from "@core/state-machine/action-match";

export function ActionMatchPanel({ busy, disabled, preview, error, onMatch, onConfirm, onDismiss }: {
  busy: boolean; disabled: boolean; preview: ActionMatchPreview | null; error: string | null;
  onMatch: () => void; onConfirm: () => void; onDismiss: () => void;
}) {
  const candidate = preview?.result.status === "MATCHED" ? preview.result.candidate : null;
  return <section aria-label="匹配当前行动" className="min-w-0 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-3 py-3 text-xs leading-5 text-[var(--text-secondary)]">
    {busy ? <p role="status">正在匹配已有行动…尚未执行。修改输入会使这次结果失效，不会自动重试。</p> : <>
      {error ? <p role="alert" className="mb-3 rounded-md bg-[var(--play-warning-soft)] px-3 py-2 text-[var(--play-warning)]">{error} 输入已保留；不会自动重试。</p> : null}
      {preview ? <div className="space-y-3" aria-live="polite">
        <p>{preview.result.message}</p>
        {candidate ? <>
          <p className="rounded-md bg-[var(--play-soft)] px-3 py-2 font-medium text-[var(--play-accent)]">拟执行：{candidate.targetName} · {candidate.label}</p>
          <div><p className="text-[var(--text-muted)]">将保留完整输入和限制：</p>
            <p className="mt-1 max-h-28 overflow-y-auto whitespace-pre-wrap break-words border-l-2 border-[var(--glass-border)] pl-3 text-[var(--text-primary)]">{preview.result.inputText}</p></div>
          <div><p className="font-medium">本地行动结算</p>
            {candidate.costs.length ? <ul className="mt-1 list-inside list-disc space-y-1">{candidate.costs.map((cost, index) => <li key={index}>{cost}</li>)}</ul>
              : <p>无声明的资源变化。</p>}</div>
          <p className="text-[var(--text-muted)]">匹配仅是建议。请点击下方确认，Enter 不会执行此建议。确认后才按当前行动规则执行；不代表已完成，执行可能另需模型调用。</p>
          <button type="button" disabled={disabled} onClick={onConfirm}
            className="min-h-9 rounded-lg bg-[var(--play-accent)] px-3 py-2 font-medium text-[var(--app-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">确认执行此行动</button>
        </> : <p className="text-[var(--text-muted)]">没有执行行动。请修改输入，明确本次要做的一件事，或直接选择已有行动。</p>}
        <button type="button" disabled={disabled} onClick={onDismiss} className="ml-2 min-h-9 rounded-lg px-3 py-2 text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">收起建议，保留输入</button>
      </div> : <>
        <button type="button" disabled={disabled} onClick={onMatch}
          className="min-h-9 rounded-lg border border-[var(--glass-border)] bg-[var(--play-soft)] px-3 py-2 font-medium text-[var(--play-accent)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">{error ? "重新匹配一次" : "匹配当前行动"}</button>
        <p className="mt-2 text-[var(--text-muted)]">点击会调用一次 AI，只从当前真实行动中提出建议；可能产生模型费用，确认前不会执行。</p>
      </>}
    </>}
  </section>;
}
