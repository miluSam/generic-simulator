import { useEffect, useRef, useState, type ReactNode } from "react";
import type {
  BranchSummary,
  ModelPlayInventoryItem,
  ModelPlayLockTarget,
  ModelPlayNpcDetail,
  ModelPlaySlot,
  ModelPlayState,
  ModelPlayVitalItem,
  SnapshotSummary,
  WorldPackageFileFormat,
  WorldPackageKind,
} from "@app/tauri/types";
import { WORLD_THEMES, writeWorldThemeOverride, type ResolvedWorldTheme } from "@core/ui/world-theme";

export type ModelPlayDrawerTab = "inventory" | "chat" | "scene" | "archive";
export type ModelSceneSubTab = "scene" | "journal";

/** 根据心情词和负向数值推配色类别（复用 styles.css 中的 [data-tone] 颜色）。 */
export function modelNpcTone(mood: string, anger = 0, fear = 0): "warm" | "calm" | "tense" | "angry" | "afraid" | "cold" {
  if (anger >= 45 || /怒|恼|气|厌|烦/.test(mood)) return "angry";
  if (fear >= 45 || /怕|恐|慌|惧/.test(mood)) return "afraid";
  if (anger >= 20 || fear >= 20 || /警|紧张|不安|防备|警惕/.test(mood)) return "tense";
  if (/冷|疏离|漠/.test(mood)) return "cold";
  if (/欢|喜|热|笑|亲|暖|期待|温和|开心|高兴|信任/.test(mood)) return "warm";
  return "calm";
}

export function resolveModelInventory(view: ModelPlayState): ModelPlayInventoryItem[] {
  if (view.inventory) return view.inventory;
  return view.held.map((name) => ({ key: name, name, description: "", slots: [], actions: [] }));
}

export function resolveModelNpcs(view: ModelPlayState): ModelPlayNpcDetail[] {
  if (view.npcs) return view.npcs;
  return (view.people ?? []).map((person) => ({
    key: person.name,
    name: person.name,
    role: null,
    description: "",
    present: true,
    locationName: view.location.name ?? null,
    mood: person.mood,
    trust: 50,
    affinity: 50,
    warmth: 50,
    anger: 0,
    fear: 0,
    talked: false,
    talkActionId: null,
    canTalkNow: false,
    goActionId: null,
    goActionLabel: null,
    withheldHint: false,
    heardStatements: [],
    chatHistory: [],
  }));
}

function clampPercent(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(100, Math.round(value)));
}

function NpcMeter({ label, value, kind }: { label: string; value: number; kind: "trust" | "affinity" | "warmth" | "anger" | "fear" }) {
  const pct = clampPercent(value);
  return (
    <div className="rail-npc-meter" data-kind={kind}>
      <span>{label}</span>
      <div className="rail-meter" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct}>
        <span style={{ width: `${pct}%` }} />
      </div>
      <em>{pct}</em>
    </div>
  );
}

function SlotBadges({ slots }: { slots: ModelPlaySlot[] }) {
  if (!slots.length) return null;
  return (
    <div className="mt-2 flex flex-wrap gap-1.5">
      {slots.map((entry) => (
        <span key={`${entry.slot}:${entry.value}`} className="model-slot-badge">
          {entry.slot}：{entry.value}
        </span>
      ))}
    </div>
  );
}

function DrawerShell({
  label,
  title,
  subtitle,
  wide = false,
  onClose,
  children,
}: {
  label: string;
  title: string;
  subtitle?: string;
  wide?: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  return (
    <div className="model-drawer-backdrop" onClick={onClose}>
      <aside
        role="dialog"
        aria-modal="true"
        aria-label={label}
        className={`model-play-drawer ${wide ? "model-play-drawer-wide" : ""}`}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="model-drawer-header">
          <div className="min-w-0 flex-1">
            <h3 className="truncate text-base font-semibold text-[var(--text-primary)]">{title}</h3>
            {subtitle ? <p className="mt-0.5 truncate text-xs text-[var(--text-muted)]">{subtitle}</p> : null}
          </div>
          <button type="button" className="play-link rounded-lg px-2.5 py-1 text-xs" onClick={onClose}>关闭</button>
        </div>
        {children}
      </aside>
    </div>
  );
}

/** 宽屏右侧常驻实时状态栏：玩家与可点击随身物品芯片、本章进度、在场人物好感与私聊入口。 */
export function ModelPlayStatusRail({
  view,
  disabled,
  onOpenInventory,
  onOpenPrivateChat,
  onOpenJournal,
}: {
  view: ModelPlayState;
  disabled: boolean;
  onOpenInventory: (itemKey?: string) => void;
  onOpenPrivateChat: (npcKey?: string) => void;
  onOpenJournal: () => void;
}) {
  const inventory = resolveModelInventory(view);
  const npcs = resolveModelNpcs(view);
  const presentNpcs = npcs.filter((npc) => npc.present);
  const awayCount = npcs.length - presentNpcs.length;
  const totalSteps = view.chapter.steps.length;
  const doneSteps = view.chapter.steps.filter((step) => step.done).length;
  const currentStep = view.chapter.current !== null && view.chapter.current !== undefined
    ? view.chapter.steps[view.chapter.current]?.description
    : null;
  const stepRatio = totalSteps > 0 ? doneSteps / totalSteps : 0;
  const resourceEntries = Object.entries(view.resources);
  const modules = view.modules ?? null;
  const vitals = modules?.vitals?.items ?? [];
  const currencies = modules?.economy?.currencies ?? [];
  const statusTags = modules?.statusTags ?? [];

  return (
    <aside id="model-play-status-rail" className="play-status-rail" aria-label="实时状态">
      <section className="rail-section rail-player">
        <div className="rail-section-head">
          <h3>你与随身物品</h3>
          <button type="button" className="rail-more" onClick={() => onOpenInventory()}>背包 ({inventory.length})</button>
        </div>
        <p className="rail-player-name">{view.playerDetail?.name ?? view.player}</p>
        {view.playerDetail?.role ? <p className="rail-player-role">{view.playerDetail.role}</p> : null}
        {modules?.progression ? (
          <p className="rail-progression-row" aria-label={modules.progression.label}>
            <span className="rail-progression-badge">{modules.progression.currentName}</span>
          </p>
        ) : null}
        {vitals.length ? (
          <div className="rail-attrs rail-vitals" aria-label="角色状态条">
            {vitals.map((vital: ModelPlayVitalItem) => {
              const span = Math.max(1, vital.max - vital.min);
              const pct = clampPercent(((vital.value - vital.min) / span) * 100);
              const alertBand = vital.band && !vital.band.isDefault ? vital.band : null;
              return (
                <div
                  key={vital.key}
                  className="rail-attr rail-vital"
                  data-vital-style={vital.style}
                  data-low={alertBand ? "true" : undefined}
                >
                  <div className="rail-attr-head">
                    <span>
                      {vital.label}
                      {alertBand ? <em className="rail-vital-band">{alertBand.label}</em> : null}
                    </span>
                    <strong>{vital.value}<small>/{vital.max}</small></strong>
                  </div>
                  <div
                    className="rail-meter"
                    role="meter"
                    aria-label={vital.label}
                    aria-valuemin={vital.min}
                    aria-valuemax={vital.max}
                    aria-valuenow={vital.value}
                  >
                    <span style={{ width: `${pct}%` }} />
                  </div>
                </div>
              );
            })}
          </div>
        ) : null}
        {statusTags.length ? (
          <div className="rail-status-tags" aria-label="临时状态">
            {statusTags.map((tag) => (
              <span key={tag.key} className="rail-status-tag">
                {tag.label}
                {typeof tag.remainingTurns === "number" ? <small>{tag.remainingTurns}回合</small> : null}
              </span>
            ))}
          </div>
        ) : null}
        {currencies.length ? (
          <div className="rail-currencies" aria-label="货币">
            {currencies.map((currency) => (
              <div key={currency.key} className="rail-currency-row">
                <span>{currency.name}</span>
                <strong>{currency.formatted}</strong>
              </div>
            ))}
          </div>
        ) : null}
        {resourceEntries.length ? (
          <div className="rail-attrs">
            {resourceEntries.map(([name, amount]) => (
              <div key={name} className="rail-attr">
                <div className="rail-attr-head">
                  <span>{name}</span>
                  <strong>{amount}</strong>
                </div>
              </div>
            ))}
          </div>
        ) : null}
        {inventory.length ? (
          <div className="rail-items" role="list" aria-label="随身物品快捷栏">
            {inventory.map((item) => (
              <button
                key={item.key}
                type="button"
                role="listitem"
                className="rail-item rail-item-btn"
                title={item.description || "点击查看物品详情"}
                onClick={() => onOpenInventory(item.key)}
              >
                {item.name}
              </button>
            ))}
          </div>
        ) : (
          <p className="rail-empty mt-2">随身没有物品</p>
        )}
      </section>

      <section className="rail-section rail-goal">
        <div className="rail-section-head">
          <h3>本章目标</h3>
          {totalSteps > 0 ? <span className="rail-count">{doneSteps}/{totalSteps}</span> : null}
        </div>
        <button type="button" className="rail-goal-text" onClick={onOpenJournal}>
          {view.chapter.finished ? "本章已完成，可继续下一章" : currentStep ?? view.chapter.title}
        </button>
        {totalSteps > 0 ? (
          <div className="rail-meter rail-goal-meter" aria-hidden="true">
            <span style={{ width: `${Math.round(stepRatio * 100)}%` }} />
          </div>
        ) : null}
      </section>

      {view.directorClocks?.length ? (
        <section className="rail-section rail-director-clocks" aria-label="局势钟">
          <div className="rail-section-head">
            <h3>局势动向</h3>
            <span className="rail-count">{view.directorClocks.length}</span>
          </div>
          <ul className="space-y-2">
            {view.directorClocks.map((clock) => {
              const segCount = Math.max(1, clock.max);
              return (
                <li key={clock.id} className="rail-clock-item">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <span className="truncate font-medium text-[var(--text-primary)]">{clock.title}</span>
                    <span className="shrink-0 text-[11px] text-[var(--text-muted)]">
                      {clock.halted ? "已阻止" : `${clock.current}/${clock.max}`}
                    </span>
                  </div>
                  <div className="rail-clock-segments" aria-hidden="true">
                    {Array.from({ length: segCount }).map((_, idx) => (
                      <span
                        key={idx}
                        className="rail-clock-seg"
                        data-filled={idx < clock.current ? "true" : undefined}
                        data-halted={clock.halted ? "true" : undefined}
                      />
                    ))}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}

      <section className="rail-section rail-people">
        <div className="rail-section-head">
          <h3>在场人物</h3>
          <span className="rail-count">{presentNpcs.length}</span>
        </div>
        {presentNpcs.length ? (
          <ul className="rail-npcs">
            {presentNpcs.map((npc) => (
              <li key={npc.key} className="rail-npc" data-tone={modelNpcTone(npc.mood, npc.anger, npc.fear)}>
                <div className="rail-npc-head">
                  <span className="rail-npc-avatar" aria-hidden="true">{npc.name.slice(0, 1)}</span>
                  <div className="min-w-0 flex-1">
                    <p className="rail-npc-name">{npc.name}</p>
                    <p className="rail-npc-mood">
                      <span className="rail-mood-dot" aria-hidden="true" />
                      <span>{npc.mood}</span>
                      {npc.role ? <><span className="rail-sep">·</span><span>{npc.role}</span></> : null}
                    </p>
                  </div>
                  <button
                    type="button"
                    className="rail-talk"
                    disabled={disabled}
                    onClick={() => onOpenPrivateChat(npc.key)}
                  >
                    私聊
                  </button>
                </div>
                <div className="rail-npc-body">
                  <NpcMeter label="信任" value={npc.trust} kind="trust" />
                  <NpcMeter label="好感" value={npc.affinity} kind="affinity" />
                  {npc.withheldHint ? <p className="rail-npc-note">好像还有话没说</p> : null}
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <p className="rail-empty">这里暂时没有其他人。</p>
        )}
        {awayCount > 0 ? (
          <button
            type="button"
            className="mt-2 w-full rounded-lg px-2 py-1.5 text-left text-xs text-[var(--text-muted)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--play-accent)]"
            onClick={() => onOpenPrivateChat(npcs.find((npc) => !npc.present)?.key)}
          >
            其他已识人物（{awayCount}）· 查看私聊记录 →
          </button>
        ) : null}
      </section>
    </aside>
  );
}

/** 角色与背包 480px 抽屉：玩家描述/动机/已知状态槽 + 每件随身物品详情、已知槽与可执行动作。 */
export function ModelInventoryDrawer({
  view,
  selectedItemKey,
  disabled,
  onSelectItem,
  onExecuteAction,
  onPrefillInput,
  onToggleFieldLock,
  onClose,
}: {
  view: ModelPlayState;
  selectedItemKey: string | null;
  disabled: boolean;
  onSelectItem: (key: string) => void;
  onExecuteAction: (actionId: string) => void;
  onPrefillInput?: (text: string) => void;
  onToggleFieldLock?: (target: ModelPlayLockTarget, locked: boolean) => void;
  onClose: () => void;
}) {
  const inventory = resolveModelInventory(view);
  const player = view.playerDetail;
  const resourceEntries = Object.entries(view.resources);
  const modules = view.modules ?? null;
  const attributes = modules?.attributes?.items ?? [];
  const abilities = modules?.abilities?.items ?? [];
  const sheets = modules?.sheets?.items ?? [];
  const [activeSheetKey, setActiveSheetKey] = useState<string | null>(() => sheets[0]?.key ?? null);
  const currentSheet = sheets.find((sheet) => sheet.key === activeSheetKey) ?? sheets[0] ?? null;
  const itemRefs = useRef<Record<string, HTMLElement | null>>({});

  useEffect(() => {
    if (!selectedItemKey) return;
    const node = itemRefs.current[selectedItemKey];
    node?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [selectedItemKey]);

  return (
    <DrawerShell
      label="角色与背包"
      title="角色与背包"
      subtitle={`${player?.name ?? view.player} · 随身携带 ${inventory.length} 件物品`}
      onClose={onClose}
    >
      <div className="model-drawer-body">
        <section className="model-drawer-card" aria-label="角色档案">
          <div className="flex items-baseline justify-between gap-2">
            <h4 className="text-sm font-semibold text-[var(--text-primary)]">{player?.name ?? view.player}</h4>
            {player?.role ? <span className="text-xs text-[var(--text-muted)]">{player.role}</span> : null}
          </div>
          {modules?.progression ? (
            <p className="mt-1.5 text-xs text-[var(--text-secondary)]">
              <span className="text-[var(--text-muted)]">{modules.progression.label}：</span>
              <span className="rail-progression-badge">{modules.progression.currentName}</span>
              {modules.progression.nextTier ? (
                <span className="ml-2 text-[11px] text-[var(--text-faint)]">下一阶：{modules.progression.nextTier.name}</span>
              ) : null}
            </p>
          ) : null}
          {player?.description ? <p className="mt-2 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">{player.description}</p> : null}
          {player?.motivation ? (
            <p className="mt-2 text-xs leading-5 text-[var(--text-muted)]">
              <span className="font-medium text-[var(--text-secondary)]">此刻念头：</span>{player.motivation}
            </p>
          ) : null}
          {resourceEntries.length ? (
            <div className="mt-3 flex flex-wrap gap-2">
              {resourceEntries.map(([name, amount]) => (
                <span key={name} className="model-slot-badge">{name}：{amount}</span>
              ))}
            </div>
          ) : null}
          <SlotBadges slots={player?.slots ?? []} />
        </section>

        {attributes.length ? (
          <section aria-label="角色属性" className="mt-4">
            <div className="mb-2 flex items-center justify-between">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">角色属性</h4>
              <span className="rail-count">{attributes.length}</span>
            </div>
            <div className="model-module-attr-grid">
              {attributes.map((attr) => (
                <div key={attr.key} className="model-module-attr-card" data-locked={attr.locked ? "true" : undefined}>
                  <div className="flex items-center justify-between gap-1">
                    <span className="text-xs text-[var(--text-muted)]" title={attr.description || undefined}>{attr.name}</span>
                    {onToggleFieldLock ? (
                      <button
                        type="button"
                        className="model-lock-btn"
                        disabled={disabled}
                        aria-pressed={attr.locked}
                        aria-label={`${attr.locked ? "解锁" : "锁定"}属性${attr.name}`}
                        title={attr.locked ? "已锁定（拦截 AI 改写），点击解锁" : "点击锁定属性，防止自由行动与导演覆写"}
                        onClick={() => onToggleFieldLock({ type: "ATTRIBUTE", key: attr.key }, !attr.locked)}
                      >
                        {attr.locked ? "已锁" : "锁定"}
                      </button>
                    ) : null}
                  </div>
                  <div className="mt-1 flex items-baseline gap-1.5">
                    <strong className="text-base font-semibold text-[var(--text-primary)]">{attr.effective}</strong>
                    {attr.bonus !== 0 ? (
                      <span className="text-[11px] text-[var(--text-faint)]">
                        {attr.base}{attr.bonus > 0 ? `+${attr.bonus}` : attr.bonus}
                      </span>
                    ) : null}
                  </div>
                </div>
              ))}
            </div>
          </section>
        ) : null}

        {abilities.length ? (
          <section aria-label={modules?.abilities?.label ?? "功法与能力"} className="mt-4 space-y-2.5">
            <div className="flex items-center justify-between">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">{modules?.abilities?.label ?? "功法与能力"}</h4>
              <span className="rail-count">{abilities.length}</span>
            </div>
            {abilities.map((ability) => (
              <details key={ability.key} className="model-drawer-card model-ability-card">
                <summary className="flex cursor-pointer items-center justify-between gap-2 text-sm font-medium text-[var(--text-primary)]">
                  <span>
                    {ability.name}
                    {ability.category ? <span className="ml-1.5 text-[11px] font-normal text-[var(--text-muted)]">· {ability.category}</span> : null}
                  </span>
                  <span className="text-[11px] font-normal text-[var(--text-muted)]">{ability.level}/{ability.maxLevel} 级</span>
                </summary>
                <div className="mt-2 space-y-2">
                  {ability.description ? <p className="text-xs leading-6 text-[var(--text-secondary)]">{ability.description}</p> : null}
                  <div className="flex flex-wrap items-center gap-1.5">
                    {ability.cost.map((c) => (
                      <span key={c.key} className="model-slot-badge">消耗 {c.label} {c.amount}</span>
                    ))}
                    {ability.scalingAttributeName ? (
                      <span className="model-slot-badge">关联 {ability.scalingAttributeName}</span>
                    ) : null}
                    {ability.checkBonus !== 0 ? (
                      <span className="model-slot-badge">检定 {ability.checkBonus > 0 ? `+${ability.checkBonus}` : ability.checkBonus}</span>
                    ) : null}
                  </div>
                  {onPrefillInput ? (
                    <button
                      type="button"
                      className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1 text-xs disabled:opacity-50"
                      disabled={disabled}
                      onClick={() => {
                        onPrefillInput(`施展${ability.name}`);
                        onClose();
                      }}
                    >
                      施展 {ability.name}
                    </button>
                  ) : null}
                </div>
              </details>
            ))}
          </section>
        ) : null}

        {currentSheet ? (
          <section aria-label="扩展台账" className="mt-4 space-y-2.5">
            <div className="flex items-center justify-between gap-2">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">世界扩展表</h4>
              {sheets.length > 1 ? (
                <div className="flex flex-wrap gap-1">
                  {sheets.map((sheet) => (
                    <button
                      key={sheet.key}
                      type="button"
                      className="model-sheet-tab"
                      data-active={sheet.key === currentSheet.key ? "true" : undefined}
                      onClick={() => setActiveSheetKey(sheet.key)}
                    >
                      {sheet.title}
                    </button>
                  ))}
                </div>
              ) : (
                <span className="text-xs text-[var(--text-secondary)]">{currentSheet.title}</span>
              )}
            </div>
            <div className="model-drawer-card overflow-x-auto">
              {currentSheet.rows.length ? (
                <table className="model-sheet-table">
                  <thead>
                    <tr>
                      {currentSheet.columns.map((col) => (
                        <th key={col.key}>{col.label}</th>
                      ))}
                      {onToggleFieldLock ? <th>锁</th> : null}
                    </tr>
                  </thead>
                  <tbody>
                    {currentSheet.rows.map((row) => (
                      <tr key={row.id} data-locked={row.locked ? "true" : undefined}>
                        {currentSheet.columns.map((col) => {
                          const cellLocked = row.locked || row.lockedColumns.includes(col.key);
                          return (
                            <td key={col.key} data-locked={cellLocked ? "true" : undefined}>
                              <span>{row.cells[col.key] ?? ""}</span>
                              {onToggleFieldLock && !row.locked ? (
                                <button
                                  type="button"
                                  className="model-lock-btn ml-1"
                                  disabled={disabled}
                                  aria-pressed={row.lockedColumns.includes(col.key)}
                                  aria-label={`${row.lockedColumns.includes(col.key) ? "解锁" : "锁定"}${col.label}`}
                                  onClick={() => onToggleFieldLock(
                                    { type: "SHEET_CELL", sheet: currentSheet.key, rowId: row.id, column: col.key },
                                    !row.lockedColumns.includes(col.key),
                                  )}
                                >
                                  {row.lockedColumns.includes(col.key) ? "格锁" : "锁"}
                                </button>
                              ) : null}
                            </td>
                          );
                        })}
                        {onToggleFieldLock ? (
                          <td>
                            <button
                              type="button"
                              className="model-lock-btn"
                              disabled={disabled}
                              aria-pressed={row.locked}
                              aria-label={`${row.locked ? "解锁" : "锁定"}行${row.id}`}
                              onClick={() => onToggleFieldLock(
                                { type: "SHEET_ROW", sheet: currentSheet.key, rowId: row.id },
                                !row.locked,
                              )}
                            >
                              {row.locked ? "行锁" : "锁行"}
                            </button>
                          </td>
                        ) : null}
                      </tr>
                    ))}
                  </tbody>
                </table>
              ) : (
                <p className="text-xs text-[var(--text-faint)]">暂无记录。</p>
              )}
            </div>
          </section>
        ) : null}

        <section aria-label="随身物品列表" className="mt-4 space-y-3">
          <div className="flex items-center justify-between">
            <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">随身物品</h4>
            <span className="rail-count">{inventory.length}</span>
          </div>
          {inventory.length ? inventory.map((item) => {
            const highlighted = selectedItemKey === item.key;
            return (
              <article
                key={item.key}
                ref={(el) => { itemRefs.current[item.key] = el; }}
                data-highlighted={highlighted ? "true" : undefined}
                className="model-drawer-card model-inventory-card"
                onClick={() => onSelectItem(item.key)}
              >
                <div className="flex items-baseline justify-between gap-2">
                  <h5 className="text-sm font-semibold text-[var(--text-primary)]">{item.name}</h5>
                  {highlighted ? <span className="text-[11px] font-medium text-[var(--play-accent)]">当前查看</span> : null}
                </div>
                <p className="mt-1.5 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">
                  {item.description.trim() || "随身携带的物品"}
                </p>
                <SlotBadges slots={item.slots} />
                {item.actions.length ? (
                  <div className="mt-3 flex flex-wrap gap-2">
                    {item.actions.map((action) => (
                      <button
                        key={action.id}
                        type="button"
                        className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:cursor-not-allowed disabled:opacity-50"
                        disabled={disabled || !action.available}
                        title={action.reason ?? undefined}
                        onClick={(event) => {
                          event.stopPropagation();
                          onExecuteAction(action.id);
                        }}
                      >
                        {action.label}{!action.available && action.reason ? `（${action.reason}）` : ""}
                      </button>
                    ))}
                  </div>
                ) : null}
              </article>
            );
          }) : (
            <p className="text-xs text-[var(--text-muted)]">当前没有随身携带的物品。</p>
          )}
        </section>
      </div>
    </DrawerShell>
  );
}

/** 人物一对一私聊面板：人物切换、好感/信任/温和进度条、已获线索、跨章聊天气泡、直接发送或改道。 */
export function ModelPrivateChatDrawer({
  view,
  selectedNpcKey,
  busy,
  rerouting,
  initialDraft = "",
  onSelectNpc,
  onDirectTalk,
  onRerouteFromChat,
  onExecuteAction,
  onClose,
}: {
  view: ModelPlayState;
  selectedNpcKey: string | null;
  busy: boolean;
  rerouting: boolean;
  initialDraft?: string;
  onSelectNpc: (key: string) => void;
  onDirectTalk: (talkActionId: string, text: string) => Promise<boolean>;
  onRerouteFromChat: (intent: string) => void;
  onExecuteAction: (actionId: string) => void;
  onClose: () => void;
}) {
  const npcs = resolveModelNpcs(view);
  const activeNpc = npcs.find((npc) => npc.key === selectedNpcKey) ?? npcs[0] ?? null;
  const [draft, setDraft] = useState(initialDraft);
  const chatEndRef = useRef<HTMLDivElement>(null);
  const disabled = busy || rerouting;

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ block: "end" });
  }, [activeNpc?.key, activeNpc?.chatHistory.length, busy]);

  async function send() {
    const line = draft.trim();
    if (!activeNpc?.canTalkNow || !activeNpc.talkActionId || !line || disabled || view.chapter.finished) return;
    const ok = await onDirectTalk(activeNpc.talkActionId, line);
    if (ok) setDraft("");
  }

  const awayLocationLabel = (npc: ModelPlayNpcDetail) => {
    if (npc.intelCertainty === "MISSING") {
      return npc.locationName ? `已离开${npc.locationName}（去向待查）` : "去向待查";
    }
    if (npc.intelCertainty === "RUMORED") {
      return npc.locationName ? `听说在${npc.locationName}` : "传闻在别处";
    }
    return npc.locationName ? `位于${npc.locationName}` : "不在身边";
  };

  return (
    <DrawerShell
      label="人物私聊"
      title={activeNpc ? `与 ${activeNpc.name} 私聊` : "人物私聊"}
      subtitle={activeNpc
        ? activeNpc.present
          ? `在场 · ${activeNpc.mood}`
          : `${awayLocationLabel(activeNpc)} · ${activeNpc.mood}`
        : "还没有结识其他人物"}
      wide
      onClose={onClose}
    >
      {npcs.length ? (
        <div className="model-chat-layout">
          <div className="model-npc-tabs" role="tablist" aria-label="选择私聊对象">
            {npcs.map((npc) => {
              const selected = npc.key === activeNpc?.key;
              return (
                <button
                  key={npc.key}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  className="model-npc-tab"
                  data-present={npc.present ? "true" : undefined}
                  onClick={() => onSelectNpc(npc.key)}
                >
                  <span className="model-npc-tab-dot" aria-hidden="true" />
                  <span>{npc.name}</span>
                  <small>
                    {npc.present
                      ? "在场"
                      : npc.intelCertainty === "MISSING"
                        ? "去向待查"
                        : npc.intelCertainty === "RUMORED" && npc.locationName
                          ? `传闻·${npc.locationName}`
                          : npc.locationName ?? "别处"}
                  </small>
                </button>
              );
            })}
          </div>

          {activeNpc ? (
            <>
              <div className="model-chat-profile" data-tone={modelNpcTone(activeNpc.mood, activeNpc.anger, activeNpc.fear)}>
                <div className="flex items-start gap-3">
                  <span className="rail-npc-avatar" aria-hidden="true">{activeNpc.name.slice(0, 1)}</span>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <h4 className="text-sm font-semibold text-[var(--text-primary)]">{activeNpc.name}</h4>
                      {activeNpc.role ? <span className="text-xs text-[var(--text-muted)]">{activeNpc.role}</span> : null}
                      <span className="play-dialogue-mood">
                        <i aria-hidden="true" />
                        {activeNpc.mood}
                      </span>
                      {activeNpc.withheldHint ? (
                        <span className="model-slot-badge">好像还有话没说</span>
                      ) : null}
                    </div>
                    {activeNpc.description ? (
                      <p className="mt-1 text-xs leading-5 text-[var(--text-secondary)]">{activeNpc.description}</p>
                    ) : null}
                  </div>
                </div>
                <div className="mt-3 grid gap-x-5 gap-y-1.5 sm:grid-cols-2">
                  <NpcMeter label="信任" value={activeNpc.trust} kind="trust" />
                  <NpcMeter label="好感" value={activeNpc.affinity} kind="affinity" />
                  <NpcMeter label="温和" value={activeNpc.warmth} kind="warmth" />
                  {activeNpc.anger > 0 ? <NpcMeter label="怒意" value={activeNpc.anger} kind="anger" /> : null}
                  {activeNpc.fear > 0 ? <NpcMeter label="畏惧" value={activeNpc.fear} kind="fear" /> : null}
                </div>
                {activeNpc.heardStatements.length ? (
                  <details className="mt-2.5 text-xs text-[var(--text-muted)]">
                    <summary className="cursor-pointer py-1 font-medium text-[var(--text-secondary)]">
                      已获 {activeNpc.name} 的线索（{activeNpc.heardStatements.length}）
                    </summary>
                    <ul className="mt-1.5 space-y-1.5 pl-4 list-disc text-[var(--text-secondary)]">
                      {activeNpc.heardStatements.map((statement) => (
                        <li key={statement.id} className="leading-5">{statement.text}</li>
                      ))}
                    </ul>
                  </details>
                ) : null}
              </div>

              <div className="model-chat-stream" aria-label="私聊记录">
                {activeNpc.chatHistory.length ? activeNpc.chatHistory.map((entry, index) => {
                  const prevChapter = index > 0 ? activeNpc.chatHistory[index - 1].chapterSeq : null;
                  const showChapter = prevChapter !== entry.chapterSeq;
                  const said = entry.inputText ?? entry.actionLabel;
                  return (
                    <div key={entry.id} className="space-y-2">
                      {showChapter ? <p className="model-chat-chapter">第 {entry.chapterSeq} 章</p> : null}
                      {said ? (
                        <div className="model-chat-row model-chat-row-player">
                          <p className="model-chat-bubble model-chat-bubble-player">{said}</p>
                        </div>
                      ) : null}
                      {entry.narration || entry.statements.length ? (
                        <div className="model-chat-row model-chat-row-npc">
                          <div className="model-chat-bubble model-chat-bubble-npc">
                            {entry.narration ? <p className="whitespace-pre-wrap leading-6">{entry.narration}</p> : null}
                            {!entry.narration && entry.statements.length ? (
                              <p className="whitespace-pre-wrap leading-6">{entry.statements.join("\n")}</p>
                            ) : null}
                            {entry.moodChanges.length ? (
                              <p className="mt-1.5 text-[11px] text-[var(--play-accent)]">{entry.moodChanges.join(" · ")}</p>
                            ) : null}
                          </div>
                        </div>
                      ) : null}
                    </div>
                  );
                }) : (
                  <p className="py-8 text-center text-xs text-[var(--text-muted)]">
                    还没有和 {activeNpc.name} 聊过，直接发句话打个招呼吧。
                  </p>
                )}
                {busy && activeNpc.present ? (
                  <p role="status" className="text-xs text-[var(--text-muted)]">{activeNpc.name} 正在回应…</p>
                ) : null}
                <div ref={chatEndRef} />
              </div>

              <div className="model-chat-composer">
                {view.chapter.finished ? (
                  <p className="text-xs text-[var(--text-muted)]">本章已结束，请先在主界面继续下一章。</p>
                ) : activeNpc.canTalkNow && activeNpc.talkActionId ? (
                  <form className="space-y-2" onSubmit={(event) => { event.preventDefault(); void send(); }}>
                    <div className="play-input-shell flex items-center gap-2">
                      <input
                        aria-label={`对${activeNpc.name}说`}
                        className="min-w-0 flex-1 bg-transparent px-2 text-sm outline-none"
                        value={draft}
                        disabled={disabled}
                        placeholder={`直接对 ${activeNpc.name} 说点什么…`}
                        onChange={(event) => setDraft(event.target.value)}
                      />
                      <button
                        type="submit"
                        className="play-action play-primary rounded-xl px-4 py-2 text-xs font-medium disabled:opacity-50"
                        disabled={disabled || !draft.trim()}
                      >
                        {busy ? "发送中…" : "发送"}
                      </button>
                    </div>
                    {draft.trim() ? (
                      <div className="flex items-center justify-between gap-2 px-1">
                        <span className="text-[11px] text-[var(--text-faint)]">Enter 直接私聊；若想改变本章计划：</span>
                        <button
                          type="button"
                          className="play-link rounded-lg px-2 py-1 text-xs"
                          disabled={disabled}
                          onClick={() => onRerouteFromChat(draft.trim())}
                        >
                          按这句提议改写本章走向
                        </button>
                      </div>
                    ) : null}
                  </form>
                ) : (
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="space-y-1">
                      <p className="text-xs text-[var(--text-muted)]">
                        {activeNpc.intelCertainty === "MISSING"
                          ? `${activeNpc.name} ${awayLocationLabel(activeNpc)}。`
                          : activeNpc.intelCertainty === "RUMORED"
                            ? `${activeNpc.name} 不在身边（${awayLocationLabel(activeNpc)}${activeNpc.intelHint ? ` · ${activeNpc.intelHint}` : ""}）。`
                            : `${activeNpc.name} 不在身边${activeNpc.locationName ? `（位于${activeNpc.locationName}）` : ""}。`}
                      </p>
                      {activeNpc.missingTrace ? (
                        <p className="text-[11px] text-[var(--play-accent)]">现场痕迹：{activeNpc.missingTrace}</p>
                      ) : null}
                    </div>
                    {activeNpc.goActionId ? (
                      <button
                        type="button"
                        className="play-action play-primary rounded-lg px-3 py-1.5 text-xs font-medium disabled:opacity-50"
                        disabled={disabled}
                        onClick={() => onExecuteAction(activeNpc.goActionId!)}
                      >
                        {activeNpc.goActionLabel || `前往找 ${activeNpc.name}`}
                      </button>
                    ) : null}
                  </div>
                )}
              </div>
            </>
          ) : null}
        </div>
      ) : (
        <div className="model-drawer-body">
          <p className="py-8 text-center text-xs text-[var(--text-muted)]">目前还没有结识其他人物。</p>
        </div>
      )}
    </DrawerShell>
  );
}

/** 场景与线索抽屉：当前地点物件/地上物/出口 + 全分支已收集材料、人物证词与前情回顾。 */
export function ModelSceneJournalDrawer({
  view,
  subTab,
  disabled,
  onChangeSubTab,
  onExecuteAction,
  onClose,
}: {
  view: ModelPlayState;
  subTab: ModelSceneSubTab;
  disabled: boolean;
  onChangeSubTab: (tab: ModelSceneSubTab) => void;
  onExecuteAction: (actionId: string) => void;
  onClose: () => void;
}) {
  const scene = view.sceneDetail;
  const journal = view.journal;
  const materialCount = journal?.materials.length ?? 0;
  const statementCount = journal?.statements.length ?? 0;

  return (
    <DrawerShell
      label="场景与线索"
      title="场景与线索"
      subtitle={scene?.name ?? view.location.name ?? "当前地点"}
      onClose={onClose}
    >
      <div className="model-drawer-tabs" role="tablist" aria-label="场景与线索视图">
        <button type="button" role="tab" aria-selected={subTab === "scene"} onClick={() => onChangeSubTab("scene")}>
          当前场景
        </button>
        <button type="button" role="tab" aria-selected={subTab === "journal"} onClick={() => onChangeSubTab("journal")}>
          线索档案（{materialCount + statementCount}）
        </button>
      </div>
      <div className="model-drawer-body">
        {subTab === "scene" ? (
          <div className="space-y-4">
            <section className="model-drawer-card" aria-label="当前地点">
              <h4 className="text-sm font-semibold text-[var(--text-primary)]">{scene?.name ?? view.location.name ?? "未知之处"}</h4>
              <p className="mt-1.5 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">
                {scene?.description || view.location.description || "暂无地点细节描述。"}
              </p>
              {scene?.locationTraces?.length ? (
                <div className="model-trace-box mt-2.5" aria-label="现场痕迹">
                  <span className="text-[11px] font-medium text-[var(--play-accent)]">现场留痕</span>
                  <ul className="mt-1 space-y-1 text-xs leading-5 text-[var(--text-secondary)]">
                    {scene.locationTraces.map((trace, idx) => (
                      <li key={idx}>· {trace}</li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </section>

            <section aria-label="场景物件" className="space-y-2.5">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">场景物件</h4>
              {scene?.fixtures.length ? scene.fixtures.map((fixture) => (
                <article key={fixture.key} className="model-drawer-card">
                  <h5 className="text-sm font-semibold text-[var(--text-primary)]">{fixture.name}</h5>
                  {fixture.description ? <p className="mt-1 text-xs leading-5 text-[var(--text-secondary)]">{fixture.description}</p> : null}
                  <SlotBadges slots={fixture.slots} />
                  {fixture.containedItems.length ? (
                    <div className="mt-2 rounded-lg bg-[var(--play-soft)] px-2.5 py-2 text-xs text-[var(--text-secondary)]">
                      <span className="font-medium text-[var(--text-primary)]">可见物品：</span>
                      {fixture.containedItems.map((item) => item.name).join("、")}
                    </div>
                  ) : null}
                  {fixture.actions.length ? (
                    <div className="mt-2.5 flex flex-wrap gap-2">
                      {fixture.actions.map((action) => (
                        <button
                          key={action.id}
                          type="button"
                          className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                          disabled={disabled || !action.available}
                          title={action.reason ?? undefined}
                          onClick={() => onExecuteAction(action.id)}
                        >
                          {action.label}{!action.available && action.reason ? `（${action.reason}）` : ""}
                        </button>
                      ))}
                    </div>
                  ) : null}
                </article>
              )) : <p className="text-xs text-[var(--text-muted)]">此处没有特别标注的固定物件。</p>}
            </section>

            {scene?.groundItems.length ? (
              <section aria-label="此处可见物品" className="space-y-2.5">
                <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">此处可见物品</h4>
                {scene.groundItems.map((item) => (
                  <article key={item.key} className="model-drawer-card">
                    <h5 className="text-sm font-semibold text-[var(--text-primary)]">{item.name}</h5>
                    {item.description ? <p className="mt-1 text-xs leading-5 text-[var(--text-secondary)]">{item.description}</p> : null}
                    <SlotBadges slots={item.slots} />
                    {item.actions.length ? (
                      <div className="mt-2.5 flex flex-wrap gap-2">
                        {item.actions.map((action) => (
                          <button
                            key={action.id}
                            type="button"
                            className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                            disabled={disabled || !action.available}
                            title={action.reason ?? undefined}
                            onClick={() => onExecuteAction(action.id)}
                          >
                            {action.label}{!action.available && action.reason ? `（${action.reason}）` : ""}
                          </button>
                        ))}
                      </div>
                    ) : null}
                  </article>
                ))}
              </section>
            ) : null}

            <section aria-label="出口与路线" className="space-y-2.5">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">出口与通道</h4>
              {scene?.exits.length ? scene.exits.map((exit) => (
                <article key={exit.key} className="model-drawer-card flex items-start justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <h5 className="text-sm font-semibold text-[var(--text-primary)]">{exit.name}</h5>
                      {exit.locked ? <span className="model-slot-badge">已锁</span> : null}
                      {exit.visited ? <span className="model-slot-badge">去过</span> : null}
                    </div>
                    {exit.description ? <p className="mt-1 text-xs leading-5 text-[var(--text-secondary)]">{exit.description}</p> : null}
                    {!exit.available && exit.reason ? <p className="mt-1 text-xs text-[var(--play-warning)]">{exit.reason}</p> : null}
                  </div>
                  {exit.actionId ? (
                    <button
                      type="button"
                      className="play-action shrink-0 rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                      disabled={disabled || !exit.available}
                      onClick={() => onExecuteAction(exit.actionId!)}
                    >
                      {exit.actionLabel || `前往${exit.name}`}
                    </button>
                  ) : null}
                </article>
              )) : <p className="text-xs text-[var(--text-muted)]">暂无相连出口。</p>}
            </section>
          </div>
        ) : (
          <div className="space-y-4">
            {view.rumors?.length ? (
              <section aria-label="风声与传闻" className="space-y-2.5">
                <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">风声与传闻（{view.rumors.length}）</h4>
                {view.rumors.map((rumor, idx) => (
                  <article key={`${rumor.arc}-${rumor.atSegment}-${idx}`} className="model-drawer-card">
                    <div className="flex items-center justify-between gap-2">
                      <span className="model-slot-badge">{rumor.source}</span>
                      <span className="text-[11px] text-[var(--text-faint)]">阶段 {rumor.atSegment}</span>
                    </div>
                    <p className="mt-1.5 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">{rumor.text}</p>
                  </article>
                ))}
              </section>
            ) : null}

            <section aria-label="已收集材料" className="space-y-2.5">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">已收集材料（{materialCount}）</h4>
              {journal?.materials.length ? journal.materials.map((material) => (
                <article key={material.id} className="model-drawer-card">
                  <h5 className="text-sm font-semibold text-[var(--text-primary)]">{material.title}</h5>
                  <p className="mt-1.5 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">{material.text}</p>
                </article>
              )) : <p className="text-xs text-[var(--text-muted)]">还没有收集到现场材料。</p>}
            </section>

            <section aria-label="已获人物线索" className="space-y-2.5">
              <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">人物证词与线索（{statementCount}）</h4>
              {journal?.statements.length ? journal.statements.map((statement) => (
                <article key={statement.id} className="model-drawer-card">
                  <p className="text-xs font-medium text-[var(--play-accent)]">{statement.speakerName}</p>
                  <p className="mt-1 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">「{statement.text}」</p>
                </article>
              )) : <p className="text-xs text-[var(--text-muted)]">还没有听到人物线索。</p>}
            </section>

            {view.earlierChapters.length ? (
              <section aria-label="前情回顾" className="space-y-2.5">
                <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">前情回顾（{view.earlierChapters.length} 章）</h4>
                {view.earlierChapters.map((chapter, index) => (
                  <article key={index} className="model-drawer-card">
                    <h5 className="text-xs font-semibold text-[var(--text-primary)]">第 {index + 1} 章 · {chapter.title}</h5>
                    <p className="mt-1 whitespace-pre-wrap text-xs leading-6 text-[var(--text-secondary)]">{chapter.resolution}</p>
                  </article>
                ))}
              </section>
            ) : null}
          </div>
        )}
      </div>
    </DrawerShell>
  );
}

/** 存档、读档、时间线切换与世界风格抽屉。 */
export function ModelArchiveDrawer({
  view,
  worldBranches,
  worldSnapshots,
  submitting,
  worldTheme,
  themeOverride,
  onCreateSnapshot,
  onLoadSnapshot,
  onSwitchBranch,
  onExportPackage,
  onClose,
}: {
  view: ModelPlayState;
  worldBranches: BranchSummary[];
  worldSnapshots: SnapshotSummary[];
  submitting: boolean;
  worldTheme: ResolvedWorldTheme | null;
  themeOverride: string | null;
  onCreateSnapshot: (title: string, description: string) => Promise<void>;
  onLoadSnapshot: (snapshot: SnapshotSummary) => Promise<void>;
  onSwitchBranch: (branch: BranchSummary) => Promise<void>;
  onExportPackage?: (kind: WorldPackageKind, format: WorldPackageFileFormat) => Promise<void>;
  onClose: () => void;
}) {
  const [title, setTitle] = useState(`第 ${view.chapter.number} 章 · ${view.chapter.title}`);
  const [description, setDescription] = useState("");
  const [includeProgress, setIncludeProgress] = useState(false);

  return (
    <DrawerShell
      label="存档与读档"
      title="存档与时间线"
      subtitle={`${view.name} · 共 ${worldSnapshots.length} 个存档 / ${worldBranches.length} 条时间线`}
      onClose={onClose}
    >
      <div className="model-drawer-body space-y-5">
        <section className="model-drawer-card" aria-label="新建存档">
          <h4 className="text-sm font-semibold text-[var(--text-primary)]">保存当前进度</h4>
          <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">
            完整保存当前章节、随身物品、场景状态与人物好感；读档时会开启新时间线，不覆盖原进度。
          </p>
          <form
            className="mt-3 space-y-2.5"
            onSubmit={(event) => {
              event.preventDefault();
              void onCreateSnapshot(title.trim() || `第 ${view.chapter.number} 章 · ${view.chapter.title}`, description.trim());
            }}
          >
            <input
              aria-label="存档名称"
              className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--reading-bg)] px-3 py-2 text-xs outline-none focus:border-[var(--play-accent)]"
              value={title}
              disabled={submitting}
              placeholder="存档名称"
              onChange={(event) => setTitle(event.target.value)}
            />
            <input
              aria-label="存档备注"
              className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--reading-bg)] px-3 py-2 text-xs outline-none focus:border-[var(--play-accent)]"
              value={description}
              disabled={submitting}
              placeholder="备注（可选，例如：刚和王悦说完）"
              onChange={(event) => setDescription(event.target.value)}
            />
            <button
              type="submit"
              className="play-action play-primary rounded-lg px-4 py-2 text-xs font-medium disabled:opacity-50"
              disabled={submitting}
            >
              {submitting ? "正在保存…" : "保存存档"}
            </button>
          </form>
        </section>

        <section aria-label="已有存档" className="space-y-2.5">
          <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">读取存档（开启新时间线）</h4>
          {worldSnapshots.length ? worldSnapshots.map((snapshot) => (
            <article key={snapshot.id} className="model-drawer-card flex items-start justify-between gap-3">
              <div className="min-w-0 flex-1">
                <h5 className="text-sm font-medium text-[var(--text-primary)]">{snapshot.title}</h5>
                {snapshot.description ? <p className="mt-1 text-xs text-[var(--text-secondary)]">{snapshot.description}</p> : null}
                {snapshot.createdAt ? <p className="mt-1 text-[11px] text-[var(--text-faint)]">{snapshot.createdAt}</p> : null}
              </div>
              <button
                type="button"
                className="play-action shrink-0 rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                disabled={submitting}
                onClick={() => void onLoadSnapshot(snapshot)}
              >
                读取存档
              </button>
            </article>
          )) : <p className="text-xs text-[var(--text-muted)]">还没有存档，先在上方保存当前进度。</p>}
        </section>

        {worldBranches.length ? (
          <section aria-label="时间线分支" className="space-y-2.5">
            <h4 className="text-xs font-medium tracking-wider text-[var(--text-muted)]">已有时间线</h4>
            {worldBranches.map((branch) => {
              const current = branch.id === view.branchId;
              return (
                <article key={branch.id} className="model-drawer-card flex items-center justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <h5 className="truncate text-sm font-medium text-[var(--text-primary)]">{branch.name}</h5>
                      {current ? <span className="model-slot-badge">当前</span> : null}
                    </div>
                  </div>
                  {!current ? (
                    <button
                      type="button"
                      className="play-action shrink-0 rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                      disabled={submitting}
                      onClick={() => void onSwitchBranch(branch)}
                    >
                      切换
                    </button>
                  ) : null}
                </article>
              );
            })}
          </section>
        ) : null}

        {onExportPackage ? (
          <section className="model-drawer-card space-y-2.5" aria-label="分享与导出世界包">
            <h4 className="text-sm font-semibold text-[var(--text-primary)]">导出 .yidian 世界包</h4>
            <p className="text-xs leading-5 text-[var(--text-muted)]">
              纯净世界包不包含任何 API 密钥、模型配置或调用日志，可直接发给他人导入游玩。
            </p>
            <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
              <input
                type="checkbox"
                checked={includeProgress}
                disabled={submitting}
                onChange={(event) => setIncludeProgress(event.target.checked)}
              />
              连同当前时间线游玩进度一起导出（SAVE_ARCHIVE）
            </label>
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                disabled={submitting}
                className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                onClick={() => void onExportPackage(includeProgress ? "SAVE_ARCHIVE" : "WORLD_SEED", "JSON")}
              >
                导出 .yidian.json
              </button>
              <button
                type="button"
                disabled={submitting}
                className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                onClick={() => void onExportPackage(includeProgress ? "SAVE_ARCHIVE" : "WORLD_SEED", "ZIP")}
              >
                导出 .yidian.zip
              </button>
            </div>
          </section>
        ) : null}

        <div className="play-theme-picker" role="group" aria-label="世界风格">
          <p>世界风格<span>{worldTheme?.reason === "override" ? "已手动选择" : worldTheme?.reason === "declared" ? "来自世界设定" : "自动匹配"}</span></p>
          <div>
            <button type="button" aria-pressed={!themeOverride} onClick={() => writeWorldThemeOverride(view.worldbookId, null)} className="play-theme-auto">自动</button>
            {WORLD_THEMES.map((theme) => (
              <button
                key={theme.id}
                type="button"
                title={`${theme.name} · ${theme.description}`}
                aria-pressed={themeOverride === theme.id}
                data-current={worldTheme?.theme.id === theme.id ? "true" : undefined}
                style={{ ["--swatch" as string]: theme.light.accent, ["--swatch-bg" as string]: theme.light.bg }}
                onClick={() => writeWorldThemeOverride(view.worldbookId, theme.id)}
              >
                {theme.name}
              </button>
            ))}
          </div>
        </div>
      </div>
    </DrawerShell>
  );
}
