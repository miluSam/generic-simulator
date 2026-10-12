import type { NarrativeProgress } from "../tauri/types";
import { turnProgressPresentation } from "../../core/state-machine/play-feedback";

export function TurnProgressCard({ progress, prose = "" }: { progress: NarrativeProgress; prose?: string }) {
  const presentation = turnProgressPresentation(progress, prose);
  return <section aria-label="本轮结果" className="mt-2 rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3 text-xs">
    <p className="font-medium text-[var(--text-secondary)]">{presentation.title}</p>
    {presentation.summary ? <p className="mt-1 whitespace-pre-line leading-5 text-[var(--text-muted)]">{presentation.summary}</p> : null}
    {presentation.changes.length > 0 ? <ul className="mt-2 space-y-1 text-[var(--text-secondary)]">
      {presentation.changes.map((change, index) => <li key={`${change.kind}-${index}`} className="leading-5">· {change.label}</li>)}
    </ul> : <p className="mt-1 text-[var(--text-faint)]">本轮未记录状态变化。</p>}
  </section>;
}
