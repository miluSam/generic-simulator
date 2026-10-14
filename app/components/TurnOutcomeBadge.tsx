import type { NarrativeProgress, NarrativeTurnOutcome } from "@app/tauri/types";
import { narrativeNoExecutionFeedback } from "@core/state-machine/play-feedback";

/** This is an execution label for a saved record, not a fabricated error. */
export function TurnOutcomeBadge({ outcome, progress }: { outcome?: NarrativeTurnOutcome | null; progress?: NarrativeProgress | null }) {
  if (outcome !== "NOT_EXECUTED") return null;
  const feedback = narrativeNoExecutionFeedback(outcome, progress)!;
  return <span data-turn-outcome="NOT_EXECUTED"
    title={feedback.explanation}
    className="play-outcome inline-flex items-center gap-1.5 py-1 text-xs font-medium">
    <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-current" />
    {feedback.initialPublicSetup ? "开场旁白未采用" : "本轮未执行"}{feedback.reason !== "UNKNOWN" ? ` · ${feedback.label}` : ""}
  </span>;
}
