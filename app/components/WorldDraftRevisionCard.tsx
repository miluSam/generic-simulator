import { reviewedWorldCreation, WORLD_CREATION_PHASE_LABEL, type WorldCreationSession } from "./world-creation-session";

export const WORLD_CREATION_COST_NOTICE = "每次发送会调用模型：先设计玩法，再构建世界，并按需审核，最多三个阶段，按用量计费；不会自动重试。";

export function WorldCreationRequestStatus({ session }: { session: WorldCreationSession }) {
  const running = session.request?.status === "RUNNING";
  if (!running && session.creation?.status !== "RUNNING") return null;
  return <div role="status" className="world-creation-status">
    <span className="world-creation-status-dot" aria-hidden="true" />
    <span><strong className="font-medium">{running ? WORLD_CREATION_PHASE_LABEL[session.request!.phase] : "创建世界"}</strong>
      <span> · 可以先查看其他页面，回来后继续；本次请求不会重复发送。</span></span>
  </div>;
}

/** Full authoring checkpoint, kept apart from readiness and review receipts. */
export function WorldBlueprintCard({ session }: { session: WorldCreationSession }) {
  const blueprint = session.blueprint;
  if (!blueprint || session.createdWorldId !== null) return null;
  const guidance = [
    ["叙事风格", blueprint.narrativeGuidance], ["人物互动", blueprint.npcGuidance],
    ["推进方式", blueprint.progressionGuidance], ["后续阶段", blueprint.stageDirections],
  ] as const;
  return <details aria-label="世界玩法蓝图" className="min-w-0 border-y border-[var(--glass-border)] py-3 text-sm leading-6 text-[var(--text-secondary)] [overflow-wrap:anywhere]">
    <summary className="cursor-pointer rounded-sm font-medium text-[var(--text-primary)] focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-[var(--play-accent)]">
      玩法蓝图 · {blueprint.name}
    </summary>
    <div className="mt-3 space-y-4">
      <p className="whitespace-pre-wrap">{blueprint.experience}</p>
      {guidance.filter(([, entries]) => entries.length > 0).map(([title, entries]) => <section key={title}>
        <h3 className="text-xs font-medium text-[var(--text-primary)]">{title}</h3>
        <ul className="mt-1 list-inside list-disc space-y-1">{entries.map((entry, index) => <li className="whitespace-pre-wrap" key={index}>{entry}</li>)}</ul>
      </section>)}
      <details className="text-xs">
        <summary className="cursor-pointer rounded-sm focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-[var(--play-accent)]">行动与属性设计 · {blueprint.actionTemplates.length} 项行动</summary>
        <pre className="mt-2 whitespace-pre-wrap break-words font-mono leading-5">{JSON.stringify({ actionTemplates: blueprint.actionTemplates, payloadSchema: blueprint.payloadSchema }, null, 2)}</pre>
      </details>
      <p className="text-xs text-[var(--text-muted)]">蓝图会保留在草案中；是否可以创建，以完整世界草案的审核结果为准。</p>
    </div>
  </details>;
}

/** 把待调整项整理成一段修正请求，供玩家确认后自行发送。 */
export function worldDraftRevisionRequest(missing: string[]): string {
  return ["请只修正草案中的这些问题，其余设定保持不变：", ...missing.map((field) => `- ${field}`)].join("\n");
}

/** Authoring-only hints; this component never executes a creation or model call. */
export function WorldDraftRevisionCard({ session, onSuggest }: { session: WorldCreationSession; onSuggest?: (request: string) => void }) {
  if (!session.draft || session.createdWorldId !== null || reviewedWorldCreation(session)) return null;
  const missing = session.missingFields ?? [];
  const interrupted = session.request?.status === "FAILED" && session.blueprint !== null;
  return <section aria-label="世界草案待调整" className="rounded-lg border-l-2 border-[var(--play-warning)] bg-[var(--play-warning-soft)] px-4 py-3 text-xs leading-6 text-[var(--text-secondary)]">
    <h3 className="font-medium text-[var(--play-warning)]">{interrupted ? "玩法蓝图已保留，本次共创未完成" : missing.length ? "创建前还需要调整" : "创建前还需要审核"}</h3>
    {missing.length ? <ul className="mt-1 list-inside list-disc space-y-1">{missing.map((field, index) => <li key={index}>{field}</li>)}</ul>
      : <p className="mt-1">{session.ready ? "这份旧草案还没有可用的审核凭据，请再发送补充说明，完成审核后创建。" : "当前草案尚未完成创建审核，暂时不能创建。"}</p>}
    <p className="mt-2">草案已保留。请在下方补充说明并发送，完成审核后再创建世界。每次发送会调用模型，不会自动重试。</p>
    {missing.length && onSuggest ? <button type="button" className="play-action mt-2" onClick={() => onSuggest(worldDraftRevisionRequest(missing))}>
      让 AI 按这些问题修正（填入输入框，由你发送）
    </button> : null}
  </section>;
}
