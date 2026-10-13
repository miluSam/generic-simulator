import { useEffect, useRef } from "react";
import type { TaskSourceState } from "@core/state-machine/task-source";

/** The node is a narrative record, not necessarily the NPC's complete reply. */
export function TaskSourcePanel({ state, description, onBack, onClose }: {
  state: Exclude<TaskSourceState, { status: "closed" }>;
  description: string; onBack: () => void; onClose: () => void;
}) {
  const backRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { backRef.current?.focus(); }, []);
  const source = state.status === "ready" ? state.source : null;
  const fullNode = source && ["BRANCH_NODE", "FROZEN_SNAPSHOT"].includes(source.sourceKind)
    && source.claimScope === "GENERATED_NARRATIVE_CLAIM";
  const isTalk = state.request.kind === "TALK";
  return <section aria-label={isTalk ? "人物原话来源" : "调查记录来源"} className="flex h-full min-h-0 flex-col">
    <header className="shrink-0 space-y-3 border-b border-[var(--glass-border)] px-5 py-4">
      <div className="flex items-center justify-between gap-3">
        <button ref={backRef} type="button" onClick={onBack} className="rounded-lg px-2 py-1.5 text-sm text-indigo-600 hover:bg-[var(--control-bg)]">← 返回任务</button>
        <button type="button" onClick={onClose} aria-label="关闭剧情与任务" className="rounded-lg px-3 py-2 text-sm text-[var(--text-secondary)] hover:bg-[var(--control-bg)]">关闭</button>
      </div>
      <div><h3 className="font-semibold text-[var(--text-primary)]">{isTalk ? "人物原话" : "调查记录"}</h3>
        <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">{description}</p></div>
    </header>
    <div tabIndex={0} aria-label="来源正文" className="min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-5">
      {state.status === "loading" ? <p role="status" className="text-sm text-[var(--text-muted)]">正在读取这条时间线已保存的来源…</p> : null}
      {state.status === "error" ? <div role="alert" className="space-y-2 text-sm leading-6 text-[var(--text-secondary)]">
        <p>暂时无法回看这条来源。</p><p>{state.message}</p>
        <p className="text-xs text-[var(--text-muted)]">可以返回任务查看已有摘录，再手动打开。不会重发行动或生成新的剧情。</p>
      </div> : null}
      {source ? <>
        <p className="text-[11px] leading-5 text-[var(--text-faint)]">来源节点 {source.sourceNodeId}{source.sourceKind === "FROZEN_SNAPSHOT" ? " · 存档保留的原记录" : ""}</p>
        {source.message ? <p role="status" className="rounded-xl bg-[var(--control-bg)] px-3 py-2 text-xs leading-6 text-[var(--text-muted)]">{source.message}</p> : null}
        {isTalk ? <section className="space-y-2" aria-label="人物说过的话">
          <h4 className="text-sm font-medium text-[var(--text-primary)]">{source.npcReply ? "完整人物原话" : "已保存的人物原话摘录"}</h4>
          <p className="text-xs leading-5 text-[var(--text-muted)]">人物原话只证明对方说过，不代表已证实的世界事实。</p>
          {!source.npcReply ? <p className="text-xs leading-5 text-[var(--text-faint)]">这份旧记录无法恢复完整人物原话；下方仅展示已保存的摘录。</p> : null}
          <blockquote className="whitespace-pre-wrap break-words rounded-xl border-l-2 border-indigo-200 bg-[var(--control-bg)] px-3 py-3 text-sm leading-7 text-[var(--text-secondary)]">{source.npcReply || source.evidenceText || "没有可显示的原话摘录。"}</blockquote>
        </section> : null}
        {fullNode && source.text ? <section className="space-y-2" aria-label="当时的剧情记录">
          <h4 className="text-sm font-medium text-[var(--text-primary)]">当时的剧情记录 · 完整正文</h4>
          <p className="text-xs leading-5 text-[var(--text-muted)]">这是当时保存的旁白，未经独立核实；记录中的推测不自动成为世界事实。{isTalk ? "正文可能含场景或结局叙述，不全是人物原话。" : ""}</p>
          <div className="whitespace-pre-wrap break-words text-sm leading-7 text-[var(--text-secondary)]">{source.text}</div>
        </section> : !isTalk ? <section className="space-y-2" aria-label="调查摘录">
          <h4 className="text-sm font-medium text-[var(--text-primary)]">已保存的调查摘录</h4>
          <p className="text-xs leading-5 text-[var(--text-muted)]">完整剧情来源不可回看，以下仅为完成证据中的摘录，旁白内容未经独立核实。</p>
          <div className="whitespace-pre-wrap break-words text-sm leading-7 text-[var(--text-secondary)]">{source.evidenceText || "这份旧记录没有可显示的摘录。"}</div>
        </section> : null}
      </> : null}
    </div>
  </section>;
}
