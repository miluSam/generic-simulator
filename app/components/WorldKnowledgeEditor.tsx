import { useEffect, useRef, useState } from "react";
import { desktopApi } from "../tauri/api";
import type { BranchWorldKnowledgeDto } from "../tauri/types";
import { createWorldKnowledgeRequestGuard, newWorldKnowledgeEntry, prepareWorldKnowledgeSave,
  worldKnowledgeDraft, worldKnowledgeEntryMatchesSearch, worldKnowledgeMatchesScope,
  type WorldKnowledgeDraftEntry, type WorldKnowledgeScope } from "@core/state-machine/world-knowledge-editor";

const inputClass = "w-full rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none focus:border-indigo-400 disabled:opacity-60";
const buttonClass = "rounded-xl border border-[var(--glass-border)] px-3 py-2 text-xs text-[var(--text-secondary)] disabled:cursor-not-allowed disabled:opacity-45";

export function WorldKnowledgeFieldsEditor({ entry, npcOptions, disabled, onChange, onDelete }: {
  entry: WorldKnowledgeDraftEntry; npcOptions: BranchWorldKnowledgeDto["npcOptions"]; disabled: boolean;
  onChange: (entry: WorldKnowledgeDraftEntry) => void; onDelete: () => void;
}) {
  return <section aria-label="知识条目编辑" className="space-y-4 rounded-2xl border border-[var(--glass-border)] p-4">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
        <input type="checkbox" checked={entry.enabled} disabled={disabled} onChange={(event) => onChange({ ...entry, enabled: event.target.checked })} />
        启用这条知识
      </label>
      <button type="button" className={buttonClass} disabled={disabled} onClick={onDelete}>删除条目</button>
    </div>
    {!entry.enabled ? <p className="text-xs leading-5 text-[var(--text-muted)]">已停用，保存后不会提供给后续对话。</p> : null}
    <label className="block space-y-1.5"><span className="text-xs font-medium text-[var(--text-secondary)]">标题</span>
      <input aria-label="知识标题" className={inputClass} value={entry.title} disabled={disabled} placeholder="例如：镇上的渡船班次"
        onChange={(event) => onChange({ ...entry, title: event.target.value })} />
      <span className="text-[11px] text-[var(--text-faint)]">1–100 字</span>
    </label>
    <label className="block space-y-1.5"><span className="text-xs font-medium text-[var(--text-secondary)]">内容</span>
      <textarea aria-label="知识内容" rows={6} className={`${inputClass} max-h-80 resize-y`} value={entry.content} disabled={disabled}
        placeholder="描述可供人物使用的设定。传闻或猜测请明确写出来源与不确定性。"
        onChange={(event) => onChange({ ...entry, content: event.target.value })} />
      <span className="text-[11px] text-[var(--text-faint)]">1–2,000 字；这不会改写已发生的剧情。</span>
    </label>
    <label className="block space-y-1.5"><span className="text-xs font-medium text-[var(--text-secondary)]">关键词{entry.activation === "ALWAYS" ? "（常驻时可留空）" : ""}</span>
      <textarea aria-label="知识关键词" rows={2} className={inputClass} value={entry.keywordsText} disabled={disabled}
        placeholder="渡船，码头，班次" onChange={(event) => onChange({ ...entry, keywordsText: event.target.value })} />
      <span className="block text-[11px] leading-5 text-[var(--text-faint)]">用逗号或换行分隔，最多 16 个，每个最多 64 字。谈及这些词时提供相关知识。</span>
    </label>
    <fieldset className="space-y-2" disabled={disabled}>
      <legend className="mb-1 text-xs font-medium text-[var(--text-secondary)]">谁知道</legend>
      <select aria-label="知识知情范围" className={inputClass} value={entry.audience}
        onChange={(event) => onChange({ ...entry, audience: event.target.value as "PUBLIC" | "NPC", npcEntityKeys: event.target.value === "PUBLIC" ? [] : entry.npcEntityKeys })}>
        <option value="PUBLIC">公开 · 所有人物知道</option>
        <option value="NPC">仅指定角色知道</option>
      </select>
      {entry.audience === "NPC" ? <div className="space-y-2">
        <p className="text-[11px] leading-5 text-[var(--text-muted)]">只提供给所选角色，旁白和其他角色不会收到。选择 1–16 位。</p>
        {npcOptions.length ? <div className="grid max-h-48 grid-cols-1 gap-2 overflow-y-auto sm:grid-cols-2">
          {npcOptions.map((npc) => <label key={npc.entityKey} className="flex items-start gap-2 rounded-lg bg-[var(--control-bg)] px-3 py-2 text-xs text-[var(--text-secondary)]">
            <input type="checkbox" className="mt-0.5 shrink-0" checked={entry.npcEntityKeys.includes(npc.entityKey)}
              disabled={disabled || (entry.npcEntityKeys.length >= 16 && !entry.npcEntityKeys.includes(npc.entityKey))}
              onChange={(event) => onChange({ ...entry, npcEntityKeys: event.target.checked ? [...entry.npcEntityKeys, npc.entityKey] : entry.npcEntityKeys.filter((key) => key !== npc.entityKey) })} />
            <span className="break-words">{npc.name}</span>
          </label>)}
        </div> : <p className="text-xs text-[var(--text-muted)]">此时间线暂无可选角色，请使用公开知识或暂不保存本条。</p>}
      </div> : <p className="text-[11px] leading-5 text-[var(--text-muted)]">公开内容可提供给旁白与所有人物；不要放入仅某位人物知道的秘密。</p>}
    </fieldset>
    <details className="rounded-xl bg-[var(--control-bg)] px-3 py-2">
      <summary className="cursor-pointer text-xs text-[var(--text-secondary)]">高级设置</summary>
      <div className="mt-3 grid gap-3 sm:grid-cols-2">
        <label className="space-y-1.5 text-xs text-[var(--text-secondary)]">提供方式
          <select aria-label="知识提供方式" className={inputClass} disabled={disabled} value={entry.activation}
            onChange={(event) => onChange({ ...entry, activation: event.target.value as "ALWAYS" | "KEYWORD" })}>
            <option value="KEYWORD">按关键词提供</option><option value="ALWAYS">常驻</option>
          </select>
        </label>
        <label className="space-y-1.5 text-xs text-[var(--text-secondary)]">优先级（0–100）
          <input type="number" aria-label="知识优先级" min={0} max={100} step={1} className={inputClass} disabled={disabled}
            value={Number.isFinite(entry.priority) ? entry.priority : ""}
            onChange={(event) => onChange({ ...entry, priority: event.target.value === "" ? Number.NaN : Number(event.target.value) })} />
        </label>
      </div>
      <p className="mt-2 text-[11px] leading-5 text-[var(--text-faint)]">内容较多时优先提供较高优先级条目；常驻知识也受上下文容量限制。</p>
    </details>
  </section>;
}

export function WorldKnowledgeEditor({ scope, onClose, onSaved }: {
  scope: WorldKnowledgeScope; onClose: () => void; onSaved: (value: BranchWorldKnowledgeDto) => Promise<void>;
}) {
  const [value, setValue] = useState<BranchWorldKnowledgeDto | null>(null);
  const [draft, setDraft] = useState<WorldKnowledgeDraftEntry[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [saveFailed, setSaveFailed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const guard = useRef(createWorldKnowledgeRequestGuard());
  const scopeRef = useRef(scope); scopeRef.current = scope;
  const actionLock = useRef(false);
  const panelRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const callbacks = useRef({ onClose, onSaved }); callbacks.current = { onClose, onSaved };
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    closeRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault(); event.stopPropagation();
        if (!actionLock.current) callbacks.current.onClose();
      }
      if (event.key !== "Tab") return;
      const controls = Array.from(panelRef.current?.querySelectorAll<HTMLElement>(
        'button:not([disabled]),input:not([disabled]),textarea:not([disabled]),select:not([disabled]),summary,[tabindex="0"]') ?? [])
        .filter((control) => control.getClientRects().length > 0 && !control.matches(":disabled"));
      if (!controls.length) return;
      const first = controls[0], last = controls[controls.length - 1];
      if (event.shiftKey && (document.activeElement === first || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && (document.activeElement === last || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); first.focus(); }
    };
    document.addEventListener("keydown", onKey, true);
    return () => { guard.current.invalidate(); document.removeEventListener("keydown", onKey, true); if (previous?.isConnected) previous.focus(); };
  }, []);
  useEffect(() => {
    const request = guard.current.begin(scope);
    actionLock.current = false;
    setLoading(true); setSaving(false); setSaveFailed(false); setError(null); setValue(null); setDraft([]); setQuery("");
    desktopApi.getBranchWorldKnowledge(scope.worldbookId, scope.branchId).then((loaded) => {
      if (!request.isCurrent(scopeRef.current)) return;
      if (!worldKnowledgeMatchesScope(loaded, scope)) throw new Error("返回的世界知识与当前时间线不一致，请关闭后重试。");
      const next = worldKnowledgeDraft(loaded);
      setValue(loaded); setDraft(next); setSelectedId(next[0]?.id ?? null);
    }).catch((failure: unknown) => {
      if (request.isCurrent(scopeRef.current)) setError(failure instanceof Error ? failure.message : String(failure));
    }).finally(() => { if (request.isCurrent(scopeRef.current)) setLoading(false); });
    return () => { guard.current.invalidate(); };
  }, [scope.worldbookId, scope.branchId, reload]);

  async function save() {
    if (actionLock.current || loading || saveFailed || !value) return;
    const prepared = prepareWorldKnowledgeSave(value, draft, scopeRef.current);
    if (!prepared.ok) { setError(prepared.error); return; }
    const request = guard.current.begin(scopeRef.current);
    actionLock.current = true; setSaving(true); setError(null);
    try {
      const saved = await desktopApi.saveBranchWorldKnowledge(prepared.input);
      if (!request.isCurrent(scopeRef.current)) return;
      if (!worldKnowledgeMatchesScope(saved, scopeRef.current)) throw new Error("保存返回的时间线不一致，请重新载入确认。");
      const next = worldKnowledgeDraft(saved);
      setValue(saved); setDraft(next);
      await callbacks.current.onSaved(saved);
    } catch (failure) {
      if (request.isCurrent(scopeRef.current)) {
        setSaveFailed(true);
        setError(failure instanceof Error ? failure.message : String(failure));
      }
    } finally {
      if (request.isCurrent(scopeRef.current)) { actionLock.current = false; setSaving(false); }
    }
  }
  const unchanged = value && JSON.stringify(draft) === JSON.stringify(worldKnowledgeDraft(value));
  const visible = draft.filter((entry) => worldKnowledgeEntryMatchesSearch(entry, query));
  const selected = visible.find((entry) => entry.id === selectedId) ?? visible[0] ?? null;
  const disabled = saving || value?.readOnly !== false;
  return <div ref={panelRef} role="dialog" aria-modal="true" aria-labelledby="world-knowledge-title" onKeyDown={(event) => event.stopPropagation()}
    className="relative flex h-full min-h-0 w-[min(680px,100%)] flex-col border-l border-[var(--glass-border)] bg-[var(--app-bg)] shadow-2xl">
    <header className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--glass-border)] px-5 py-4">
      <div className="min-w-0"><h3 id="world-knowledge-title" className="font-semibold text-[var(--text-primary)]">世界知识（创作）</h3>
        {value ? <p className="mt-1 break-words text-xs text-[var(--text-muted)]">{value.worldName} · {value.branchName}</p> : null}</div>
      <button ref={closeRef} type="button" disabled={saving} className={`${buttonClass} shrink-0`} onClick={onClose}>取消</button>
    </header>
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
      <p className="rounded-xl bg-[var(--control-bg)] p-3 text-xs leading-6 text-[var(--text-muted)]">这些设定用于本时间线今后的对话，并随存档恢复。“公开”表示所有人物知道。保存不会自动推进任务、改变属性，也不会改写其他时间线。</p>
      {error ? <div role="alert" className="space-y-2 rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] p-3 text-xs leading-5 text-[var(--text-primary)]">
        <p>{error}</p><p className="text-[var(--text-muted)]">修改仍留在此处。{saveFailed ? "保存结果尚未确认或版本已冲突，请先重新载入确认，不会重复发送保存。" : "若时间线或设定已变化，请明确重新载入。"}重新载入会放弃未保存修改。</p>
        <button type="button" className={buttonClass} disabled={saving || loading} onClick={() => setReload((current) => current + 1)}>重新载入（放弃草稿）</button>
      </div> : null}
      {loading ? <p role="status" className="text-sm text-[var(--text-muted)]">正在读取本时间线的世界知识…</p> : value ? <>
        {value.readOnly ? <p role="status" className="rounded-xl border border-[var(--glass-border)] p-3 text-xs leading-6 text-[var(--text-secondary)]">{value.readOnlyReason || "旧知识格式暂不支持编辑。"} 原内容将保留，不能用空列表覆盖。</p> : null}
        <div className="flex flex-wrap items-center gap-2">
          <input type="search" aria-label="搜索世界知识" className={`${inputClass} min-w-0 flex-1`} placeholder="搜索标题、内容或关键词" value={query}
            onChange={(event) => { setQuery(event.target.value); setSelectedId(null); }} />
          <button type="button" className={`${buttonClass} shrink-0`} disabled={disabled || draft.length >= 128} onClick={() => {
            const entry = newWorldKnowledgeEntry(`knowledge-${crypto.randomUUID()}`);
            setDraft((current) => [...current, entry]); setQuery(""); setSelectedId(entry.id);
          }}>新增知识</button>
        </div>
        <p className="text-[11px] text-[var(--text-faint)]">{draft.length} / 128 条 · 修改、启停和删除都在保存后生效</p>
        {visible.length ? <div aria-label="知识条目列表" className="grid max-h-48 grid-cols-1 gap-2 overflow-y-auto sm:grid-cols-2">
          {visible.map((entry) => <button type="button" key={entry.id} aria-pressed={selected?.id === entry.id} onClick={() => setSelectedId(entry.id)}
            className={`min-w-0 rounded-xl border px-3 py-2 text-left ${selected?.id === entry.id ? "border-indigo-400 bg-[var(--control-bg)]" : "border-[var(--glass-border)]"}`}>
            <span className="block truncate text-sm text-[var(--text-primary)]">{entry.title.trim() || "未命名知识"}</span>
            <span className="mt-1 block text-[11px] text-[var(--text-muted)]">{entry.enabled ? "已启用" : "已停用"} · {entry.audience === "PUBLIC" ? "公开" : `${entry.npcEntityKeys.length} 位角色知道`}</span>
          </button>)}
        </div> : <p className="rounded-xl border border-dashed border-[var(--glass-border)] p-4 text-sm text-[var(--text-muted)]">
          {query.trim() ? "没有匹配的知识，可清空搜索查看全部条目。" : value.readOnly ? "此处不展开不兼容的旧内容。" : "尚无世界知识。可添加公开背景，或仅指定人物知道的设定。"}</p>}
        {selected ? <WorldKnowledgeFieldsEditor entry={selected} npcOptions={value.npcOptions} disabled={disabled}
          onChange={(entry) => setDraft((current) => current.map((row) => row.id === selected.id ? entry : row))}
          onDelete={() => { setDraft((current) => current.filter((row) => row.id !== selected.id)); setSelectedId(null); }} /> : null}
      </> : null}
    </div>
    <footer className="flex shrink-0 items-center justify-between gap-3 border-t border-[var(--glass-border)] px-5 py-3">
      <p className="text-[11px] leading-5 text-[var(--text-faint)]">只保存本时间线 · 不调用模型</p>
      <button type="button" disabled={loading || disabled || saveFailed || !value || Boolean(unchanged)} onClick={() => void save()}
        className="shrink-0 rounded-xl bg-indigo-600 px-4 py-2.5 text-sm font-medium text-white disabled:cursor-not-allowed disabled:opacity-45">{saving ? "正在保存…" : "保存世界知识"}</button>
    </footer>
  </div>;
}
