import { useMemo } from "react";
import {
  actorAttributeOutsideRange, actorAttributeRange, actorItemStatusLabel, actorStatusDisplay,
  formatActorAttribute, formatActorNumber,
  type ActorStatusAttribute, type ActorStatusScope,
} from "@core/state-machine/actor-status-view";
import type { SceneInteraction } from "@core/state-machine/interaction-inference";

export type ItemRecordControls = { actions: SceneInteraction[]; disabled: boolean; onAction: (item: SceneInteraction) => void };

function AttributeValue({ attribute }: { attribute: ActorStatusAttribute }) {
  const range = actorAttributeRange(attribute);
  const outsideRange = actorAttributeOutsideRange(attribute);
  return (
    <div className="min-w-0 rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2">
      <dt className="text-xs text-[var(--text-muted)]">{attribute.name}</dt>
      <dd className="mt-1 break-words whitespace-pre-wrap text-sm font-semibold text-[var(--text-primary)]">
        {formatActorAttribute(attribute)}
      </dd>
      {range ? <div className="mt-1 text-[11px] text-[var(--text-faint)]">{range}</div> : null}
      {outsideRange ? <div className="mt-1 text-[11px] text-amber-700">超出设定范围</div> : null}
    </div>
  );
}

function AttributeList({ attributes }: { attributes: ActorStatusAttribute[] }) {
  return <dl className="grid gap-2 sm:grid-cols-2">{attributes.map((attribute) => <AttributeValue key={attribute.key} attribute={attribute} />)}</dl>;
}

const sourceLabels = { CURRENT: "当前记录", LEGACY: "旧版记录", UNRECORDED: "尚未记录" };

/** Read-only player view. It intentionally cannot display the raw runtime payload. */
export function ActorStatusView({ status, message, scope, itemRecords }: {
  status: unknown;
  message?: string;
  scope?: ActorStatusScope;
  itemRecords?: ItemRecordControls;
}) {
  const display = useMemo(() => actorStatusDisplay(status, scope), [status, scope?.worldbookId, scope?.branchId]);
  if (!display) {
    return <div role="status" className="rounded-xl border border-dashed border-[var(--glass-border)] px-4 py-5 text-sm text-[var(--text-muted)]">
      {message || "暂无可展示的角色状态。"}
    </div>;
  }
  const recordActions = display.inventorySource === "CURRENT" ? itemRecords?.actions ?? [] : [];
  const inventoryAction = recordActions.find((item) => item.group.targetType === "SELF");
  return (
    <div className="min-w-0 space-y-5">
      <div>
        <div className="break-words text-lg font-semibold text-[var(--text-primary)]">{display.name}</div>
        {display.role ? <p className="mt-1 break-words text-sm text-[var(--text-muted)]">{display.role}</p> : null}
      </div>
      <section aria-label="角色属性" className="space-y-2">
        <h3 className="text-sm font-semibold text-[var(--text-primary)]">属性</h3>
        {display.attributes.length > 0 ? <AttributeList attributes={display.attributes} />
          : <p className="text-sm text-[var(--text-muted)]">暂无可展示的属性。</p>}
      </section>
      <section aria-label={display.inventorySource === "LEGACY" ? "初始物品记录" : "随身物品"} className="space-y-2">
        <h3 className="text-sm font-semibold text-[var(--text-primary)]">{display.inventorySource === "LEGACY" ? "初始物品记录" : "随身物品"}</h3>
        {inventoryAction && itemRecords ? <div className="space-y-1.5">
          <button type="button" disabled={itemRecords.disabled} onClick={() => itemRecords.onAction(inventoryAction)}
            className="rounded-lg border border-indigo-200 bg-indigo-50 px-3 py-2 text-xs font-medium text-indigo-700 disabled:opacity-50">查看整个背包资料</button>
          <p className="text-xs leading-5 text-[var(--text-muted)]">将已有记录显示在对话中，不使用、检测或消耗物品；输入框草稿会保留。</p>
        </div> : null}
        {display.inventorySource === "LEGACY" ? <p className="text-xs leading-5 text-[var(--text-muted)]">以下为旧存档的初始记录，当前是否持有尚未确认。</p> : null}
        {display.items.length > 0 ? (
          <div className="grid gap-3 lg:grid-cols-2">
            {display.items.map((item) => {
              const statusLabel = actorItemStatusLabel(item.status);
              const recordAction = recordActions.find((action) => action.group.targetType === "ITEM" && action.group.targetKey === item.key);
              return <article key={item.key} className="min-w-0 space-y-3 rounded-2xl border border-[var(--glass-border)] p-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex min-w-0 flex-wrap items-center gap-2">
                    <h4 className="break-words text-sm font-semibold text-[var(--text-primary)]">{item.name}</h4>
                    {item.quantity != null ? <span className="text-xs text-[var(--text-muted)]">×{formatActorNumber(item.quantity)}</span> : null}
                  </div>
                  {statusLabel ? <span className="rounded-full bg-[var(--control-bg)] px-2 py-1 text-[11px] text-[var(--text-muted)]">{statusLabel}</span> : null}
                </div>
                {item.description ? <p className="break-words whitespace-pre-wrap text-xs leading-5 text-[var(--text-muted)]">{item.description}</p> : null}
                {item.attributes.length > 0 ? <AttributeList attributes={item.attributes} /> : null}
                {recordAction && itemRecords ? <button type="button" disabled={itemRecords.disabled} onClick={() => itemRecords.onAction(recordAction)}
                  className="rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-xs text-[var(--text-secondary)] disabled:opacity-50"
                  aria-label={`查看${item.name}的已有资料`}>查看资料</button> : null}
              </article>;
            })}
          </div>
        ) : <p className="text-sm text-[var(--text-muted)]">{display.inventorySource === "CURRENT" ? "目前没有随身物品。" : "暂无可展示的物品记录。"}</p>}
      </section>
      <details className="border-t border-[var(--glass-border)] pt-3 text-xs text-[var(--text-muted)]">
        <summary className="cursor-pointer select-none">查看记录说明</summary>
        <div className="mt-3 space-y-2 break-words leading-5">
          <p>属性名称、范围和物品特性以当前世界的设定为准；“未记录”不表示数值为零。</p>
          {display.attributes.map((attribute) => <p key={attribute.key}>{attribute.name}：{sourceLabels[attribute.source]}</p>)}
          <p>物品：{display.inventorySource === "CURRENT" ? "当前记录" : display.inventorySource === "LEGACY" ? "旧存档的初始物品" : "尚无记录"}</p>
          {display.items.flatMap((item) => item.attributes.map((attribute) => <p key={`${item.key}:${attribute.key}`}>{item.name} · {attribute.name}：{sourceLabels[attribute.source]}</p>))}
          {display.warnings.length > 0 ? <ul className="list-disc space-y-1 pl-4">{display.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul> : null}
        </div>
      </details>
    </div>
  );
}
