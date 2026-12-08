import { useEffect, useState } from "react";
import { reviewedWorldCreation, WORLD_CREATION_PHASE_LABEL, type WorldCreationPhase, type WorldCreationSession } from "./world-creation-session";

export const WORLD_CREATION_COST_NOTICE = "每次发送会调用模型：先设计玩法，再构建世界，并按需审核；审核指出的措辞问题会自动只改那几句再审，最多两次。按用量计费；模型已收到的请求不会自动重发。";

function useElapsedSeconds(active: boolean, resetKey: string | null): number {
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    if (!active) {
      setElapsed(0);
      return;
    }
    const startedAt = Date.now();
    setElapsed(0);
    const timer = window.setInterval(() => {
      setElapsed(Math.max(0, Math.floor((Date.now() - startedAt) / 1000)));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [active, resetKey]);
  return elapsed;
}

function phaseDetailHint(phase: WorldCreationPhase, hasStreamingText: boolean): string {
  if (phase === "REVIEWING") return "正在逐项核验世界设定与首章逻辑（思考模型可能需要 10–40 秒）";
  if (phase === "REPAIRING") return "正在按检查结果微调相关措辞，无需手动干预";
  if (phase === "DESIGNING") return "正在构思世界玩法与核心循环";
  if (hasStreamingText) return "回复已显示，正在继续生成世界地图、人物与首章结构数据";
  return "模型正在思考并构建世界设定（思考过程不会显示在正文里）";
}

export function WorldCreationRequestStatus({ session }: { session: WorldCreationSession }) {
  const running = session.request?.status === "RUNNING";
  const creating = session.creation?.status === "RUNNING";
  const active = running || creating;
  const resetKey = running ? `${session.request?.id ?? ""}:${session.request?.phase ?? ""}` : creating ? `create:${session.creation?.id ?? ""}` : null;
  const elapsed = useElapsedSeconds(active, resetKey);
  if (!active) return null;
  const title = running ? WORLD_CREATION_PHASE_LABEL[session.request!.phase] : "创建世界";
  const hint = running
    ? phaseDetailHint(session.request!.phase, Boolean(session.request!.streamingText))
    : "正在写入世界数据并准备第一章";
  return <div role="status" className="world-creation-status">
    <span className="world-creation-status-dot" aria-hidden="true" />
    <span><strong className="font-medium">{title}</strong>
      <span> · {hint}{elapsed > 0 ? `（已用时 ${elapsed} 秒）` : "…"}</span></span>
  </div>;
}

/** 聊天流底部的实时进度提示气泡：覆盖思考中、流式正文后吐 JSON、审核草案、重新检查与创建入库阶段。 */
export function WorldCreationLiveProgress({ session }: { session: WorldCreationSession }) {
  const running = session.request?.status === "RUNNING";
  const creating = session.creation?.status === "RUNNING";
  const active = running || creating;
  const resetKey = running ? `${session.request?.id ?? ""}:${session.request?.phase ?? ""}` : creating ? `create:${session.creation?.id ?? ""}` : null;
  const elapsed = useElapsedSeconds(active, resetKey);
  if (!active) return null;
  const phase = running ? session.request!.phase : null;
  const hasStreamingText = Boolean(session.request?.streamingText);
  const title = phase ? WORLD_CREATION_PHASE_LABEL[phase] : "正在创建世界";
  const detail = phase ? phaseDetailHint(phase, hasStreamingText) : "正在写入世界数据并初始化第一章…";
  return (
    <div role="status" aria-live="polite" className="world-creation-live-card">
      <span className="world-creation-status-dot" aria-hidden="true" />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <strong className="text-xs font-medium text-[var(--text-primary)]">{title}</strong>
          <span className="text-[11px] tabular-nums text-[var(--text-faint)]">
            {elapsed > 0 ? `已用时 ${elapsed}s` : "处理中…"}
          </span>
        </div>
        <p className="mt-0.5 text-xs leading-5 text-[var(--text-muted)]">{detail}</p>
      </div>
    </div>
  );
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

/** 把待调整项整理成一段修正请求，供玩家确认后自行发送。
 *  开头一句与后端 FIX_ONLY_REVISION_PREFIX 一致：后端据此沿用已有玩法蓝图，不再重新设计。 */
export function worldDraftRevisionRequest(missing: string[]): string {
  return ["请只修正草案中的这些问题，其余设定保持不变：", ...missing.map((field) => `- ${field}`)].join("\n");
}

/** 宿主把待调整项也附在助手回复末尾（下一轮作为对话历史给模型看）；下方卡片已逐条列出时，
 *  最后一条回复里不再重复这一段。 */
export function withoutListedIssues(content: string): string {
  return content.replace(/\n\n创建前还需(?:要补充|处理)：[\s\S]*$/, "").trimEnd() || content;
}

/** Authoring-only hints; this component never executes a creation or model call. */
/** 核验没能完成（推理用尽额度、连接失败）不是草案的问题，不该让 AI 去改草案 */
export const REVIEW_UNAVAILABLE_PREFIX = "创作依据核验未能完成";

export function WorldDraftRevisionCard({ session, onSuggest, onRetryReview }: {
  session: WorldCreationSession; onSuggest?: (request: string) => void; onRetryReview?: () => void;
}) {
  if (!session.draft || session.createdWorldId !== null || reviewedWorldCreation(session)) return null;
  const missing = session.missingFields ?? [];
  const reviewUnavailable = missing.length > 0 && missing.every((field) => field.startsWith(REVIEW_UNAVAILABLE_PREFIX));
  if (reviewUnavailable && session.request?.status !== "RUNNING") return <section aria-label="检查没有完成" className="rounded-lg border-l-2 border-[var(--play-warning)] bg-[var(--play-warning-soft)] px-4 py-3 text-xs leading-6 text-[var(--text-secondary)]">
    <h3 className="font-medium text-[var(--play-warning)]">这次检查没有完成</h3>
    <p className="mt-1">{missing[0]}</p>
    <p className="mt-1 text-[var(--text-muted)]">不代表草案有问题，草案已原样保留。可以只重新检查这份草案：不会重新设计或改写，会再调用一次模型，不会自动重试。</p>
    {onRetryReview ? <button type="button" className="play-action mt-2" onClick={onRetryReview}>重新检查这份草案</button> : null}
  </section>;
  const interrupted = session.request?.status === "FAILED" && session.blueprint !== null;
  // 助手以提问结尾时本轮不送审核，这是在等玩家回答，不是出了问题
  const last = session.messages.at(-1);
  const asking = !interrupted && !missing.length && !session.ready && session.request?.status !== "RUNNING"
    && last?.role === "assistant" && /[？?]\s*$/.test(last.content.trim());
  if (asking) return <section aria-label="等待你的回答" className="rounded-lg border-l-2 border-[var(--play-accent)] bg-[var(--control-bg)] px-4 py-3 text-xs leading-6 text-[var(--text-secondary)]">
    <h3 className="font-medium text-[var(--text-primary)]">回答上面的问题就能继续</h3>
    <p className="mt-1">直接在下方回答，或说「就这样」让助手按现在的设定定稿；定稿后会自动检查，通过就能创建世界。每次发送会调用模型，不会自动重试。</p>
  </section>;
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
