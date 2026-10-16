import { useMemo } from "react";
import {
  actorAttributeRange, actorStatusDisplay, formatActorAttribute,
  type ActorStatusAttribute, type ActorStatusScope,
} from "@core/state-machine/actor-status-view";
import { npcMoodView, type MoodGraph, type NpcMoodView } from "@core/state-machine/npc-mood-view";
import type { SceneInteractionModel } from "@app/tauri/types";

/** 有上下限的数值属性显示为进度条，其余显示原值。 */
function RailAttribute({ attribute }: { attribute: ActorStatusAttribute }) {
  const numeric = typeof attribute.value === "number" && Number.isFinite(attribute.value);
  const min = typeof attribute.min === "number" ? attribute.min : 0;
  const max = typeof attribute.max === "number" ? attribute.max : null;
  const ratio = numeric && max !== null && max > min ? Math.min(1, Math.max(0, ((attribute.value as number) - min) / (max - min))) : null;
  const range = actorAttributeRange(attribute);
  return (
    <div className="rail-attr" data-low={ratio !== null && ratio <= 0.25 ? "true" : undefined}>
      <div className="rail-attr-head">
        <span>{attribute.name}</span>
        <strong title={range ?? undefined}>{formatActorAttribute(attribute)}{max !== null && numeric ? <small>/{max}</small> : null}</strong>
      </div>
      {ratio !== null ? <div className="rail-meter" aria-hidden="true"><span style={{ width: `${Math.round(ratio * 100)}%` }} /></div> : null}
    </div>
  );
}

function Meter({ label, value, kind }: { label: string; value: number; kind: string }) {
  return (
    <div className="rail-npc-meter" data-kind={kind}>
      <span>{label}</span>
      <div className="rail-meter" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value)}>
        <span style={{ width: `${Math.round(value)}%` }} />
      </div>
      <em>{Math.round(value)}</em>
    </div>
  );
}

function NpcCard({ npc, talking, canTalk, onTalk, disabled }: {
  npc: NpcMoodView; talking: boolean; canTalk: boolean; onTalk: () => void; disabled: boolean;
}) {
  return (
    <li className="rail-npc" data-talking={talking ? "true" : undefined} data-tone={npc.tone}>
      <div className="rail-npc-head">
        <span className="rail-npc-avatar" aria-hidden="true">{npc.name.slice(0, 1)}</span>
        <div className="min-w-0 flex-1">
          <p className="rail-npc-name">{npc.name}{talking ? <span className="rail-talking">交谈中</span> : null}</p>
          <p className="rail-npc-mood">
            <span className="rail-mood-dot" aria-hidden="true" /><span>{npc.recorded ? npc.mood : "初次见面"}</span>
            <span className="rail-sep">·</span><span>{npc.trustLabel}</span>
          </p>
        </div>
        {canTalk && !talking ? <button type="button" className="rail-talk" disabled={disabled} onClick={onTalk}>交谈</button> : null}
      </div>
      {talking || npc.recorded ? (
        <div className="rail-npc-body">
          <Meter label="信任" value={npc.trust} kind="trust" />
          <Meter label="好感" value={npc.affinity} kind="affinity" />
          {talking ? <>
            <Meter label="温和" value={npc.warmth} kind="warmth" />
            {npc.anger > 0 ? <Meter label="怒意" value={npc.anger} kind="anger" /> : null}
            {npc.fear > 0 ? <Meter label="畏惧" value={npc.fear} kind="fear" /> : null}
          </> : null}
          {npc.lastStimulus && npc.recorded ? <p className="rail-npc-note">上次感受到：{npc.lastStimulus}{npc.interactions ? ` · 已交谈 ${npc.interactions} 次` : ""}</p> : null}
          {!npc.relationRecorded && talking ? <p className="rail-npc-note">尚未形成对你的看法，数值为初始状态。</p> : null}
        </div>
      ) : null}
    </li>
  );
}

export function PlayStatusRail({
  actorStatus, actorStatusMessage, statusScope, stateGraph, scene, objective, progress, dialogueTargetKey, talkableKeys, disabled, onTalk, onOpenRole, onOpenJournal,
}: {
  actorStatus: unknown;
  actorStatusMessage: string;
  statusScope: ActorStatusScope;
  stateGraph: MoodGraph | null;
  scene: SceneInteractionModel | null;
  objective: string;
  progress: { completed: number; total: number } | null;
  dialogueTargetKey: string | null;
  talkableKeys: string[];
  disabled: boolean;
  onTalk: (entityKey: string) => void;
  onOpenRole: () => void;
  onOpenJournal: () => void;
}) {
  const display = useMemo(() => actorStatusDisplay(actorStatus, statusScope), [actorStatus, statusScope.worldbookId, statusScope.branchId]);
  const npcs = useMemo(() => (scene?.visibleActors ?? [])
    .map((actor) => npcMoodView(stateGraph, actor.entityKey))
    .filter((npc): npc is NpcMoodView => npc !== null)
    // 交谈对象排在最前
    .sort((a, b) => Number(b.entityKey === dialogueTargetKey) - Number(a.entityKey === dialogueTargetKey)),
  [scene, stateGraph, dialogueTargetKey]);
  const ratio = progress && progress.total > 0 ? progress.completed / progress.total : null;

  return (
    <aside className="play-status-rail" aria-label="实时状态">
      <section className="rail-section rail-player">
        <div className="rail-section-head">
          <h3>你</h3>
          <button type="button" className="rail-more" onClick={onOpenRole}>详情</button>
        </div>
        {display ? <>
          <p className="rail-player-name">{display.name}</p>
          {display.role ? <p className="rail-player-role">{display.role}</p> : null}
          {display.attributes.length ? <div className="rail-attrs">{display.attributes.map((attribute) => <RailAttribute key={attribute.key} attribute={attribute} />)}</div> : null}
          {display.items.length ? <div className="rail-items">
            {display.items.slice(0, 6).map((item) => <span key={item.key} className="rail-item" title={item.description ?? undefined}>
              {item.name}{typeof item.quantity === "number" && item.quantity > 1 ? <small>×{item.quantity}</small> : null}
            </span>)}
            {display.items.length > 6 ? <button type="button" className="rail-item rail-item-more" onClick={onOpenRole}>+{display.items.length - 6}</button> : null}
          </div> : <p className="rail-empty">随身没有物品</p>}
        </> : <p className="rail-empty">{actorStatusMessage || "角色状态暂不可用"}</p>}
      </section>

      <section className="rail-section rail-goal">
        <div className="rail-section-head">
          <h3>当前目标</h3>
          {progress ? <span className="rail-count">{progress.completed}/{progress.total}</span> : null}
        </div>
        <button type="button" className="rail-goal-text" onClick={onOpenJournal}>{objective}</button>
        {ratio !== null ? <div className="rail-meter rail-goal-meter" aria-hidden="true"><span style={{ width: `${Math.round(ratio * 100)}%` }} /></div> : null}
      </section>

      <section className="rail-section rail-people">
        <div className="rail-section-head">
          <h3>在场人物</h3>
          {npcs.length ? <span className="rail-count">{npcs.length}</span> : null}
        </div>
        {npcs.length ? <ul className="rail-npcs">
          {npcs.map((npc) => <NpcCard key={npc.entityKey} npc={npc}
            talking={npc.entityKey === dialogueTargetKey}
            canTalk={talkableKeys.includes(npc.entityKey)}
            disabled={disabled}
            onTalk={() => onTalk(npc.entityKey)} />)}
        </ul> : <p className="rail-empty">这里暂时没有其他人。</p>}
      </section>
    </aside>
  );
}
