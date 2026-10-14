import type { Ref } from "react";
import type { ActionMatchPreview } from "@core/state-machine/action-match";

export function ActionInputFeedback({ status, message }: { status: "blocked" | "ambiguous"; message: string }) {
  // This only explains the existing inference result; it grants no action.
  const reason = message === "请一次明确执行一个行动，多个步骤不会部分结算。"
    ? "暂时无法确定这些表述是否属于同一个行动，不会拆开执行。" : message;
  const uncertain = message === "这句话是否现在执行尚不明确；否定、询问或假设不会直接触发行动。";
  return <p className="text-[var(--play-warning)]">{status === "ambiguous"
    ? <>系统尚不能确定这段输入对应的行动，尚未执行。{reason}</>
    : uncertain ? "系统尚不能确定这段输入的执行意图，尚未执行。为避免误操作，否定、询问或假设不会直接触发行动。" : message}</p>;
}

export function ActionMatchPanel({ busy, disabled, preview, error, optionsRequested = false, panelRef, onMatch, onConfirm, onDismiss }: {
  busy: boolean; disabled: boolean; preview: ActionMatchPreview | null; error: string | null;
  optionsRequested?: boolean; panelRef?: Ref<HTMLElement>;
  onMatch: () => void; onConfirm: () => void; onDismiss: () => void;
}) {
  const candidate = preview?.result.status === "MATCHED" ? preview.result.candidate : null;
  return <section ref={panelRef} tabIndex={-1} aria-label="匹配当前行动" data-preview={Boolean(preview)} className="play-match-panel min-w-0 text-[var(--text-secondary)] focus:outline-2 focus:outline-offset-2 focus:outline-[var(--play-accent)]">
    {busy ? <p role="status">正在为这段输入匹配已有行动…尚未执行。修改输入会使这次结果失效，不会自动重试。</p> : <>
      {optionsRequested && !preview && !error ? <p role="status" className="mb-2 font-medium text-[var(--text-primary)]">输入尚未发送，也未调用模型。</p> : null}
      {error ? <p role="alert" className="mb-3 rounded-md bg-[var(--play-warning-soft)] px-3 py-2 text-[var(--play-warning)]">{error} 输入已保留；不会自动重试。</p> : null}
      {preview ? <div className="play-match-preview" aria-live="polite">
        <div className="play-match-preview-body space-y-3" role="region" aria-label="匹配详情：完整输入与行动结算" tabIndex={0}>
          <p>{preview.result.message}</p>
          {candidate ? <>
          <p className="rounded-md bg-[var(--play-soft)] px-3 py-2 font-medium text-[var(--play-accent)]">拟执行：{candidate.targetName} · {candidate.label}</p>
          <div><p className="text-[var(--text-muted)]">将保留完整输入和限制：</p>
            <p className="mt-1 whitespace-pre-wrap break-words border-l-2 border-[var(--glass-border)] pl-3 text-[var(--text-primary)]">{preview.result.inputText}</p></div>
          <div><p className="font-medium">本地行动结算</p>
            {candidate.costs.length ? <ul className="mt-1 list-inside list-disc space-y-1">{candidate.costs.map((cost, index) => <li key={index}>{cost}</li>)}</ul>
              : <p>无声明的资源变化。</p>}</div>
          </> : <p className="text-[var(--text-muted)]">尚未找到能完整承接这段输入的确定行动，没有执行行动。可以调整表述，或直接选择已有行动。</p>}
        </div>
        <div className="play-match-preview-footer">
          {candidate ? <p className="text-[var(--text-muted)]">请核对上方完整输入与结算。确认后才按当前行动规则执行，可能另需模型费用；输入框内按 Enter 不会执行此建议。</p> : null}
          <div className="flex flex-wrap gap-2">
            {candidate ? <button type="button" disabled={disabled} onClick={onConfirm}
              className="min-h-9 rounded-lg bg-[var(--play-accent)] px-3 py-2 font-medium text-[var(--app-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">确认执行此行动</button> : null}
            <button type="button" disabled={disabled} onClick={onDismiss} className="min-h-9 rounded-lg px-3 py-2 text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">收起建议，保留输入</button>
          </div>
        </div>
      </div> : <>
        <div className="play-match-request"><button type="button" disabled={disabled} onClick={onMatch}
          className="min-h-9 rounded-lg border border-[var(--glass-border)] bg-[var(--play-soft)] px-3 py-2 font-medium text-[var(--play-accent)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-50">{error ? "重新匹配这段输入（AI）" : "匹配这段输入（AI）"}</button>
        <p>调用一次 AI，可能产生模型费用；需另行确认才会执行。</p></div>
        <details className="play-match-details"><summary>匹配范围与限制</summary>
          <p>结合完整输入及其中的限制，只从当前已有行动中提出建议；不会自动重试。先获取候选，再确认行动。</p>
        </details>
      </>}
    </>}
  </section>;
}
