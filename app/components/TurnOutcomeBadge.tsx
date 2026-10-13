import type { NarrativeTurnOutcome } from "@app/tauri/types";

/** This is an execution label for a saved record, not a fabricated error. */
export function TurnOutcomeBadge({ outcome }: { outcome?: NarrativeTurnOutcome | null }) {
  if (outcome !== "NOT_EXECUTED") return null;
  return <span data-turn-outcome="NOT_EXECUTED"
    title="已保存未执行记录，没有确认新的行动结果。"
    className="inline-flex rounded-md border border-amber-300/40 bg-amber-500/10 px-2 py-0.5 text-[11px] font-medium text-amber-700 dark:text-amber-300">
    本轮未执行
  </span>;
}
