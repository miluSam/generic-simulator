import type { NarrativeProgress, NarrativeTurnOutcome } from "@app/tauri/types";
import { narrativeNoExecutionFeedback } from "@core/state-machine/play-feedback";

/** This is an execution label for a saved record, not a fabricated error. */
export function TurnOutcomeBadge({ outcome, progress }: { outcome?: NarrativeTurnOutcome | null; progress?: NarrativeProgress | null }) {
  if (outcome !== "NOT_EXECUTED") return null;
  const feedback = narrativeNoExecutionFeedback(outcome, progress)!;
  return <span data-turn-outcome="NOT_EXECUTED"
    title={feedback.explanation}
    className="inline-flex rounded-md border border-amber-300/40 bg-amber-500/10 px-2 py-0.5 text-[11px] font-medium text-amber-700 dark:text-amber-300">
    本轮未执行{feedback.reason !== "UNKNOWN" ? ` · ${feedback.label}` : ""}
  </span>;
}
