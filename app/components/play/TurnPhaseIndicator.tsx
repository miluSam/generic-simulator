import { useEffect, useState } from "react";
import { turnPhaseStatusText, turnPhaseSteps, turnWaitHint, type TurnPhase } from "../../../core/state-machine/turn-phase";

/** 回合进行中的阶段进度：只显示宿主在做哪一步与已用时间，不显示任何未审正文。 */
export function TurnPhaseIndicator({ phase, npcInvolved, continuingStory, startedAt }: {
  phase: TurnPhase;
  npcInvolved: boolean;
  continuingStory: boolean;
  startedAt: number;
}) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const seconds = Math.max(0, Math.floor((now - startedAt) / 1000));
  const steps = turnPhaseSteps(phase, { npcInvolved, continuingStory });
  return <div className="turn-phase" role="status" aria-live="polite">
    <ol className="turn-phase-steps" aria-hidden="true">
      {steps.map((step) => <li key={step.key} data-state={step.state}><span className="turn-phase-dot" />{step.label}</li>)}
    </ol>
    <p className="turn-phase-text">
      <span>{turnPhaseStatusText(phase, continuingStory)}</span>
      {seconds >= 3 ? <span className="turn-phase-time">{seconds} 秒</span> : null}
    </p>
    {turnWaitHint(phase, continuingStory, seconds) ? <p className="turn-phase-hint">{turnWaitHint(phase, continuingStory, seconds)}</p> : null}
  </div>;
}
