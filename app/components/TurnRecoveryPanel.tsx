import type { InteractionInference, SceneInteraction } from "@core/state-machine/interaction-inference";
import { currentInputActionFeedback, interactionKey, type NoExecutionFeedback, type ObjectiveInteraction } from "@core/state-machine/play-feedback";

export function TurnRecoveryPanel({ feedback, inference, objective, actions, canMatch, disabled, hasDraft, onAction, onMatch, onBrowse, onEdit, onRegenerate }: {
  feedback: NoExecutionFeedback; inference: InteractionInference | null; objective: string | null; actions: ObjectiveInteraction[];
  canMatch: boolean; disabled: boolean; hasDraft: boolean; onAction: (action: SceneInteraction) => void; onMatch: () => void; onBrowse: () => void; onEdit: () => void;
  /** 用保留的输入明确重新生成一次；只在有草稿且原因是正文核验时提供。 */
  onRegenerate?: () => void;
}) {
  const canRegenerate = Boolean(onRegenerate) && hasDraft && feedback.reason !== "UNKNOWN";
  const current = currentInputActionFeedback(inference);
  return <section aria-label={feedback.initialPublicSetup ? "开场旁白未采用，下一步" : "本轮未执行，下一步"} className="play-recovery px-4 py-4 text-sm sm:px-5">
    <h3 className="font-semibold text-[var(--text-primary)]">{feedback.initialPublicSetup ? "开场旁白未采用" : "本轮未执行"} · {feedback.label}</h3>
    <p className="mt-2 leading-6 text-[var(--text-secondary)]">{feedback.explanation}</p>
    {feedback.issues.length ? <div className="mt-2">
      <p className="text-xs text-[var(--text-muted)]">核验指出：</p>
      <ul className="mt-1 list-disc space-y-0.5 pl-5 leading-6 text-[var(--text-secondary)]">{feedback.issues.map(issue => <li key={issue}>{issue}</li>)}</ul>
      <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">这是旁白写作的问题，不是你的行动被规则拒绝；重新生成通常就能通过。</p>
    </div> : null}
    {canRegenerate ? <div className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1">
      <button type="button" disabled={disabled} onClick={onRegenerate} className="play-action">用保留的输入重新生成这一轮</button>
      <span className="text-xs text-[var(--text-muted)]">调用一次文字模型，按用量计费</span>
    </div> : null}
    {feedback.initialPublicSetup ? <p className="mt-2 leading-6 text-[var(--text-secondary)]">上方是作者设定的起始处境。任务尚未推进，可选择当前可用行动继续。</p> : null}
    <p className="mt-2 text-xs leading-5 text-[var(--text-muted)]">{hasDraft ? "输入仍在下方。" : "可在下方写下新输入，或直接选择可用行动。"}不会自动重新生成或重新付费。</p>
    <div className="mt-4 text-xs">
      {objective ? <p className="mb-2 font-medium leading-6 text-[var(--text-primary)]">当前目标：{objective}</p> : null}
      {hasDraft ? <details className="text-[var(--text-muted)]">
        <summary className="w-fit cursor-pointer py-1">{current.label}</summary>
        <p className="mt-1 leading-5">{current.explanation}</p>
      </details> : null}
      {actions.length ? <>
        <p className="mt-2 text-[var(--text-muted)]">可直接选择当前目标的行动；按对应规则执行，保留输入框草稿。</p>
        <div className="mt-2 flex flex-wrap gap-2">{actions.map(action => <button key={interactionKey(action)} type="button"
          disabled={disabled || !action.action.available} onClick={() => onAction(action)}
          className="play-action min-w-0 max-w-full break-words">
          {action.guidance ? <span className="mb-1 block text-[var(--text-muted)]">{action.guidance}</span> : null}
          {action.group.targetName} · {action.action.label}
          {!action.action.available ? <span className="mt-1 block text-amber-700">{action.action.reasons.join("；") || "当前不可用"}</span> : null}
        </button>)}</div>
        {actions.some(action => action.group.targetType === "ITEM") ? <p className="mt-1 text-[var(--text-muted)]">工具行动会按真实规则结算资源；查看资料不能代替使用工具。</p> : null}
      </> : <p className="mt-2 text-[var(--text-muted)]">当前目标尚无可推荐的行动；可先查看地点与行动条件，不会把未知能力视为可执行。</p>}
      <div className="-ml-2 mt-3 flex flex-wrap gap-x-2 gap-y-1">
        <button type="button" disabled={disabled} onClick={onBrowse} className="play-link">查看人物、地点与行动条件</button>
        <button type="button" disabled={disabled} onClick={onEdit} className="play-link">{hasDraft ? "编辑保留的输入" : "写下新输入"}</button>
        {canMatch ? <button type="button" disabled={disabled} onClick={onMatch} className="play-link">匹配当前行动（调用一次 AI）</button> : null}
      </div>
      {canMatch ? <p className="mt-1 text-[var(--text-muted)]">匹配可能产生模型费用，只提供候选，仍需你确认执行。</p> : null}
    </div>
  </section>;
}
