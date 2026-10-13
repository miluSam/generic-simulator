import type { InteractionInference, SceneInteraction } from "@core/state-machine/interaction-inference";
import { currentInputActionFeedback, interactionKey, type NoExecutionFeedback, type ObjectiveInteraction } from "@core/state-machine/play-feedback";

export function TurnRecoveryPanel({ feedback, inference, objective, actions, canMatch, disabled, onAction, onMatch, onBrowse, onEdit }: {
  feedback: NoExecutionFeedback; inference: InteractionInference | null; objective: string | null; actions: ObjectiveInteraction[];
  canMatch: boolean; disabled: boolean; onAction: (action: SceneInteraction) => void; onMatch: () => void; onBrowse: () => void; onEdit: () => void;
}) {
  const current = currentInputActionFeedback(inference);
  return <section aria-label="本轮未执行，下一步" className="rounded-2xl border border-amber-300/60 bg-[var(--card-bg)] px-5 py-4 text-sm">
    <h3 className="font-semibold text-[var(--text-primary)]">本轮未执行 · {feedback.label}</h3>
    <p className="mt-2 leading-6 text-[var(--text-secondary)]">{feedback.explanation}</p>
    <p className="mt-2 text-xs text-[var(--text-muted)]">输入仍在下方。不会自动重新生成或重新付费。</p>
    <div className="mt-3 border-t border-[var(--glass-border)] pt-3 text-xs">
      <p className="font-medium">{current.label}</p><p className="mt-1 leading-5 text-[var(--text-muted)]">{current.explanation}</p>
      {objective ? <p className="mt-2">当前目标：{objective}</p> : null}
      {actions.length ? <>
        <p className="mt-2 text-[var(--text-muted)]">可直接选择当前目标的行动；按对应规则执行，保留输入框草稿。</p>
        <div className="mt-2 flex flex-wrap gap-2">{actions.map(action => <button key={interactionKey(action)} type="button"
          disabled={disabled || !action.action.available} onClick={() => onAction(action)}
          className="rounded-lg border border-indigo-200 px-3 py-2 text-left text-indigo-700 disabled:opacity-50">
          {action.guidance ? <span className="mb-1 block text-[var(--text-muted)]">{action.guidance}</span> : null}
          {action.group.targetName} · {action.action.label}
          {!action.action.available ? <span className="mt-1 block text-amber-700">{action.action.reasons.join("；") || "当前不可用"}</span> : null}
        </button>)}</div>
        {actions.some(action => action.group.targetType === "ITEM") ? <p className="mt-1 text-[var(--text-muted)]">工具行动会按真实规则结算资源；查看资料不能代替使用工具。</p> : null}
      </> : <p className="mt-2 text-[var(--text-muted)]">当前目标尚无可推荐的行动；可先查看地点与行动条件，不会把未知能力视为可执行。</p>}
      <div className="mt-3 flex flex-wrap gap-3">
        <button type="button" disabled={disabled} onClick={onBrowse} className="text-indigo-700 disabled:opacity-50">查看人物、地点与行动条件</button>
        <button type="button" disabled={disabled} onClick={onEdit} className="text-indigo-700 disabled:opacity-50">编辑保留的输入</button>
        {canMatch ? <button type="button" disabled={disabled} onClick={onMatch} className="text-indigo-700 disabled:opacity-50">匹配当前行动（调用一次 AI）</button> : null}
      </div>
      {canMatch ? <p className="mt-1 text-[var(--text-muted)]">匹配可能产生模型费用，只提供候选，仍需你确认执行。</p> : null}
    </div>
  </section>;
}
