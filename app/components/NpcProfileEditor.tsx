import { useEffect, useRef, useState } from "react";
import { desktopApi } from "../tauri/api";
import type { BranchNpcProfileDto } from "../tauri/types";
import { isLockedNpcFact, npcProfileDraft, npcProfileMatchesScope, prepareNpcProfileSave,
  type NpcProfileDraft, type NpcProfileScope } from "@core/state-machine/npc-profile-editor";

const inputClass = "w-full rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none focus:border-indigo-300 disabled:opacity-60 read-only:opacity-65";
const buttonClass = "rounded-xl border border-[var(--glass-border)] px-3 py-2 text-xs text-[var(--text-secondary)] disabled:cursor-not-allowed disabled:opacity-45";

export function NpcProfileFieldsEditor({ profile, draft, disabled, onChange, onAddFact }: {
  profile: BranchNpcProfileDto; draft: NpcProfileDraft; disabled: boolean;
  onChange: (draft: NpcProfileDraft) => void; onAddFact: () => void;
}) {
  const readOnly = (key: string) => profile.readOnlyFields.includes(key);
  return <div className="space-y-5">
    {profile.readOnlyReasons.length ? <div className="rounded-xl bg-amber-50 px-3 py-2 text-xs leading-5 text-amber-900">
      {profile.readOnlyReasons.map((reason, index) => <p key={index}>{reason}</p>)}
    </div> : null}
    {([{ key: "personality", label: "人格", placeholder: "例如：谨慎、讲信用，遇到熟人会放松一些。" },
      { key: "speechStyle", label: "说话风格", placeholder: "例如：短句、平实，不使用华丽修辞。" },
      { key: "agenda", label: "动机与意图", placeholder: "这个角色目前在意什么、想达成什么？" }] as const).map(({ key, label, placeholder }) => <label key={key} className="block space-y-1.5">
      <span className="text-xs font-medium text-[var(--text-secondary)]">{label}{readOnly(key) ? " · 保留原设定" : ""}</span>
      <textarea rows={3} aria-label={label} className={inputClass} value={draft[key]} disabled={disabled}
        readOnly={readOnly(key)} placeholder={readOnly(key) ? "当前字段使用复杂或超限结构，本编辑器保留原设定。" : placeholder}
        onChange={(event) => onChange({ ...draft, [key]: event.target.value })} />
      {!readOnly(key) ? <span className="block text-[10px] text-[var(--text-faint)]">可留空，最多 2,000 字。</span> : null}
    </label>)}
    <div className="grid grid-cols-2 gap-3">
      {([{ key: "reactivity", label: "反应性", helper: "越高，情绪对话语刺激的反应越明显。" },
        { key: "forgiveness", label: "宽容度", helper: "影响本地道歉缓和规则，不会直接重置信任。" }] as const).map(({ key, label, helper }) => <label key={key} className="block space-y-1.5">
        <span className="text-xs font-medium text-[var(--text-secondary)]">{label}（0–1）</span>
        <input type="number" aria-label={label} min={0} max={1} step="any" className={inputClass}
          value={Number.isFinite(draft[key]) ? draft[key] : ""} disabled={disabled || readOnly(key)}
          onChange={(event) => onChange({ ...draft, [key]: event.target.value === "" ? Number.NaN : Number(event.target.value) })} />
        <span className="block text-[10px] leading-5 text-[var(--text-faint)]">{helper}</span>
      </label>)}
    </div>
    <section aria-label="本人知识" className="space-y-3">
      <div><h4 className="text-sm font-medium text-[var(--text-primary)]">本人知识</h4>
        <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">创作视角：这些是角色知道的内容，不代表玩家已获知，也不自动成为世界事实。每条单行，最多 512 字。</p></div>
      {readOnly("knownFacts") ? <p className="text-xs leading-5 text-[var(--text-faint)]">当前知识使用复杂或超限结构，保留原内容；此处不展开隐藏结构。</p>
        : <>
          {draft.facts.length ? draft.facts.map((fact, index) => {
            const locked = isLockedNpcFact(profile, fact);
            return <div key={fact.id} className="space-y-1.5 rounded-xl border border-[var(--glass-border)] p-3">
              <div className="flex items-center justify-between gap-2"><label htmlFor={`npc-fact-${fact.id}`} className="text-xs text-[var(--text-secondary)]">知识 {index + 1}{locked ? " · 任务依赖，只读" : ""}</label>
                {!locked ? <button type="button" disabled={disabled} aria-label={`删除知识 ${index + 1}`} className="text-xs text-[var(--text-muted)] disabled:opacity-45"
                  onClick={() => onChange({ ...draft, facts: draft.facts.filter((item) => item.id !== fact.id) })}>删除</button> : null}</div>
              <textarea id={`npc-fact-${fact.id}`} rows={2} className={inputClass} value={fact.text} disabled={disabled} readOnly={locked}
                onChange={(event) => onChange({ ...draft, facts: draft.facts.map((item) => item.id === fact.id ? { ...item, text: event.target.value } : item) })} />
              {locked ? <p className="text-[10px] leading-5 text-[var(--text-faint)]">未完成任务依赖这条完整知识，当前不能修改或删除。</p> : null}
            </div>;
          }) : <p className="text-xs text-[var(--text-faint)]">尚无可编辑的本人知识。</p>}
          <button type="button" className={buttonClass} disabled={disabled || draft.facts.length >= 64} onClick={onAddFact}>添加一条知识</button>
          <p className="text-[10px] text-[var(--text-faint)]">{draft.facts.length} / 64 条；新增知识不会改写已经发生的剧情与回忆。</p>
        </>}
    </section>
  </div>;
}

export function NpcProfileEditor({ scope, onClose, onSaved }: {
  scope: NpcProfileScope; onClose: () => void; onSaved: (profile: BranchNpcProfileDto) => Promise<void>;
}) {
  const [profile, setProfile] = useState<BranchNpcProfileDto | null>(null);
  const [draft, setDraft] = useState<NpcProfileDraft | null>(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const mounted = useRef(true);
  const actionLock = useRef(false);
  const nextFact = useRef(0);
  const panelRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const callbacks = useRef({ onClose, onSaved });
  callbacks.current = { onClose, onSaved };
  useEffect(() => {
    mounted.current = true;
    const previous = document.activeElement as HTMLElement | null;
    closeRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (!actionLock.current) callbacks.current.onClose(); }
      if (event.key !== "Tab") return;
      const controls = panelRef.current?.querySelectorAll<HTMLElement>('button:not([disabled]),input:not([disabled]),textarea:not([disabled]),[tabindex="0"]');
      if (!controls?.length) return;
      const first = controls[0], last = controls[controls.length - 1];
      if (event.shiftKey && (document.activeElement === first || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && (document.activeElement === last || !panelRef.current?.contains(document.activeElement))) { event.preventDefault(); first.focus(); }
    };
    document.addEventListener("keydown", onKey, true);
    return () => { mounted.current = false; document.removeEventListener("keydown", onKey, true); previous?.focus(); };
  }, []);
  useEffect(() => {
    let active = true;
    setLoading(true); setError(null); setProfile(null); setDraft(null);
    desktopApi.getBranchNpcProfile(scope.worldbookId, scope.branchId, scope.entityKey).then((value) => {
      if (!active || !mounted.current) return;
      if (!npcProfileMatchesScope(value, scope)) throw new Error("返回的角色与当前时间线不一致，请关闭后重试。");
      setProfile(value); setDraft(npcProfileDraft(value));
    }).catch((failure: unknown) => {
      if (active && mounted.current) setError(failure instanceof Error ? failure.message : String(failure));
    }).finally(() => { if (active && mounted.current) setLoading(false); });
    return () => { active = false; };
  }, [scope.worldbookId, scope.branchId, scope.entityKey, reload]);

  async function save() {
    if (actionLock.current || !profile || !draft || loading || !npcProfileMatchesScope(profile, scope)) return;
    const prepared = prepareNpcProfileSave(profile, draft);
    if (!prepared.ok) { setError(prepared.error); return; }
    actionLock.current = true; setSaving(true); setError(null);
    try {
      const saved = await desktopApi.saveBranchNpcProfile(prepared.input);
      if (!mounted.current) return;
      if (!npcProfileMatchesScope(saved, scope)) throw new Error("保存返回的角色范围不一致，请重新载入确认。");
      setProfile(saved); setDraft(npcProfileDraft(saved));
      await callbacks.current.onSaved(saved);
    } catch (failure) {
      if (mounted.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      actionLock.current = false;
      if (mounted.current) setSaving(false);
    }
  }
  const prepared = profile && draft ? prepareNpcProfileSave(profile, draft) : null;
  const unchanged = prepared?.ok && JSON.stringify(prepared.input.fields) === JSON.stringify(profile?.fields);
  return <div ref={panelRef} role="dialog" aria-modal="true" aria-labelledby="npc-profile-title" className="relative flex h-full min-h-0 w-[min(540px,100%)] flex-col border-l border-[var(--glass-border)] bg-[var(--app-bg)] shadow-2xl">
    <header className="flex shrink-0 items-start justify-between gap-3 border-b border-[var(--glass-border)] px-5 py-4">
      <div><h3 id="npc-profile-title" className="font-semibold text-[var(--text-primary)]">编辑本时间线 NPC</h3>
        {profile ? <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">{profile.worldName} · {profile.branchName} · {profile.npcName}</p> : null}
      </div>
      <button ref={closeRef} type="button" disabled={saving} className={buttonClass} onClick={onClose}>取消</button>
    </header>
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
      <p className="rounded-xl bg-[var(--control-bg)] px-3 py-3 text-xs leading-6 text-[var(--text-muted)]">这是创作设定，不是游戏中的行动。保存只影响当前时间线此 NPC 今后的反应与对白，不重置情绪、关系或回忆，也不修改其他时间线。</p>
      {error ? <div role="alert" className="space-y-2 rounded-xl bg-rose-50 px-3 py-3 text-xs leading-5 text-rose-800"><p>{error}</p>
        <p>若剧情或设定已变化，可重新载入；重新载入会放弃这份未保存修改。</p>
        <button type="button" className={buttonClass} disabled={saving || loading} onClick={() => setReload((value) => value + 1)}>重新载入当前设定</button>
      </div> : null}
      {loading ? <p role="status" className="text-sm text-[var(--text-muted)]">正在读取此时间线的角色设定…</p> : profile && draft ? <NpcProfileFieldsEditor
        profile={profile} draft={draft} disabled={saving} onChange={setDraft}
        onAddFact={() => setDraft((current) => current ? { ...current, facts: [...current.facts, { id: `new-${nextFact.current++}`, originalIndex: null, text: "" }] } : current)} /> : null}
    </div>
    <footer className="flex shrink-0 items-center justify-between gap-3 border-t border-[var(--glass-border)] px-5 py-3">
      <p className="text-[11px] text-[var(--text-faint)]">保存前会核对剧情与设定版本。</p>
      <button type="button" disabled={loading || saving || !profile || !draft || Boolean(unchanged)} onClick={() => void save()}
        className="shrink-0 rounded-xl bg-indigo-600 px-4 py-2.5 text-sm font-medium text-white disabled:cursor-not-allowed disabled:opacity-45">{saving ? "正在保存…" : "保存本时间线设定"}</button>
    </footer>
  </div>;
}
