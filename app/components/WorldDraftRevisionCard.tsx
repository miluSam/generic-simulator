import { reviewedWorldCreation, type WorldCreationSession } from "./world-creation-session";

/** Authoring-only hints; this component never executes a creation or model call. */
export function WorldDraftRevisionCard({ session }: { session: WorldCreationSession }) {
  if (!session.draft || session.createdWorldId !== null || reviewedWorldCreation(session)) return null;
  const missing = session.missingFields ?? [];
  return <section aria-label="世界草案待调整" className="rounded-lg border-l-2 border-[var(--play-warning)] bg-[var(--play-warning-soft)] px-4 py-3 text-xs leading-6 text-[var(--text-secondary)]">
    <h3 className="font-medium text-[var(--play-warning)]">{missing.length ? "创建前还需要调整" : "创建前还需要审核"}</h3>
    {missing.length ? <ul className="mt-1 list-inside list-disc space-y-1">{missing.map((field, index) => <li key={index}>{field}</li>)}</ul>
      : <p className="mt-1">{session.ready ? "这份旧草案还没有可用的审核凭据，请再发送补充说明，完成审核后创建。" : "当前草案尚未完成创建审核，暂时不能创建。"}</p>}
    <p className="mt-2">草案已保留。请在下方补充说明并发送，完成审核后再创建世界。每次发送会调用模型，不会自动重试。</p>
  </section>;
}
