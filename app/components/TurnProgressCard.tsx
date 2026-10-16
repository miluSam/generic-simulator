import type { NarrativeProgress } from "../tauri/types";
import { turnProgressPresentation } from "../../core/state-machine/play-feedback";

// 只向页面暴露配色类别，不暴露内部协议 kind
const CHANGE_TONE: Record<string, "npc" | "clue" | "goal" | "place"> = {
  MEMORY: "npc", DECISION: "npc", NPC_SAID: "npc", NPC_REPLY: "npc",
  DISCOVERY_CONFIRMED: "clue", EVIDENCE_SUMMARY: "clue", ITEM_CONSUMED: "clue", RESOURCE_CONSUMED: "clue",
  OBJECTIVE_COMPLETED: "goal", TASK_COMPLETED: "goal", TASK_ACTIVATED: "goal", CHAPTER_STARTED: "goal", CHAPTER_RESOLVED: "goal",
  LOCATION: "place", LOCATION_UNLOCKED: "place",
};

export function TurnProgressCard({ progress, prose = "", onOpenJournal }: { progress: NarrativeProgress; prose?: string; onOpenJournal?: () => void }) {
  const presentation = turnProgressPresentation(progress, prose);
  return <section aria-label="本轮结果" className="play-result mt-4 px-3 py-1 text-xs">
    <p className="font-medium text-[var(--text-secondary)]">{presentation.title}</p>
    {presentation.summary ? <p className="mt-1 whitespace-pre-line leading-5 text-[var(--text-muted)]">{presentation.hasStepResults ? <span className="mr-2 text-[var(--text-faint)]">叙述摘要</span> : null}{presentation.summary}</p> : null}
    {presentation.changes.length > 0 ? <ul className="mt-2 space-y-1 text-[var(--text-secondary)]">
      {presentation.changes.map((change, index) => <li key={`${change.kind}-${index}`} className="play-change leading-5" data-tone={CHANGE_TONE[change.kind]}>{change.label}</li>)}
    </ul> : !presentation.hasStepResults ? <p className="mt-1 text-[var(--text-faint)]">本轮未记录状态变化。</p> : null}
    {presentation.hasStepResults && onOpenJournal ? <button type="button" className="play-link -ml-2 mt-1" onClick={onOpenJournal}>查看步骤与材料</button> : null}
  </section>;
}
