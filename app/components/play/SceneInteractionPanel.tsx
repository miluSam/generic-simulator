import { useMemo } from "react";
import type { InteractionAction, InteractionActionGroup, InteractionEntity, SceneInteractionModel } from "@app/tauri/types";
import { distinctSceneEntities, interactionKey, taskObjectiveProgress } from "@core/state-machine/play-feedback";
import { canEditVisibleNpc } from "@core/state-machine/npc-profile-editor";

export function SceneInteractionPanel({
  model,
  message,
  disabled,
  expanded,
  onClose,
  onAction,
  editorDisabled,
  onEditNpc,
}: {
  model: SceneInteractionModel | null;
  message: string;
  disabled: boolean;
  expanded: boolean;
  onClose: () => void;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
  editorDisabled: boolean;
  onEditNpc: (entity: InteractionEntity) => void;
}) {
  const groupsByTarget = useMemo(() => {
    const map = new Map<string, InteractionActionGroup>();
    for (const group of model?.actionGroups ?? []) {
      map.set(`${group.targetType}:${group.targetKey ?? ""}`, group);
    }
    return map;
  }, [model?.actionGroups]);

  function groupFor(entity: InteractionEntity, fallbackType: InteractionActionGroup["targetType"]) {
    return groupsByTarget.get(`${fallbackType}:${entity.entityKey}`) ?? null;
  }
  const events = distinctSceneEntities(model?.activeEvents ?? []);
  // This only folds records whose supplied status is explicitly terminal.
  // Failed, unknown and legacy tasks stay in the main list with their actions.
  const pastEvents = events.filter((entity) => ["COMPLETED", "RESOLVED", "CANCELLED"].includes(entity.status));
  const currentEvents = events.filter((entity) => !pastEvents.includes(entity));

  return (
    <aside id="scene-interactions" aria-label="人物与地点" hidden={!expanded} className={`play-scene-panel ${expanded ? "absolute inset-y-0 right-0 z-30 flex" : "hidden"} h-full w-[min(360px,100%)] shrink-0 flex-col border-l border-[var(--glass-border)] bg-[var(--sidebar-bg)] shadow-[-12px_0_40px_rgba(0,0,0,0.08)]`}>
      <div className="play-scene-heading shrink-0 border-b border-[var(--glass-border)] px-4 py-4">
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-[11px] font-medium text-[var(--text-muted)]">人物与地点</div>
            <div className="mt-1 break-words text-base font-semibold text-[var(--text-primary)]">
              {model?.location?.name ?? "地点未同步"}
            </div>
          </div>
          <button type="button" onClick={onClose} className="play-link shrink-0" aria-label="关闭人物与地点">收起</button>
        </div>
        {model ? (
          <div className="mt-2 flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
            <span className="inline-flex items-center gap-1.5">
              <span aria-hidden="true" className="h-1 w-1 rounded-full bg-current" />
              {interactionModeLabel(model.mode)}
            </span>
            {!model.freeInputAllowed ? <span className="play-scene-warning-label">行动锁定</span> : null}
          </div>
        ) : null}
      </div>

      <div className="play-scene-scroll min-h-0 flex-1 overflow-y-auto px-4 py-4">
        {!model ? (
          <p role="status" className="play-scene-empty">{message || "正在查看当前地点…"}</p>
        ) : (
          <div className="space-y-5">
            {model.lockedReason ? <p role="status" className="play-scene-warning">{model.lockedReason}</p> : null}
            <InteractionEntitySection
              title="在场人物"
              emptyText="当前地点暂无可见人物"
              entities={distinctSceneEntities(model.visibleActors)}
              targetType="ACTOR"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
              editorDisabled={editorDisabled}
              onEditNpc={onEditNpc}
            />
            {currentEvents.length > 0 ? <InteractionEntitySection
              title="当前任务与事件"
              emptyText="当前地点暂无事件"
              entities={currentEvents}
              targetType="TASK"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            /> : null}
            {model.location ? (
              <InteractionSelfSection
                location={model.location}
                group={groupsByTarget.get(`SELF:${model.location.entityKey}`) ?? groupsByTarget.get("SELF:") ?? null}
                locationGroup={groupFor(model.location, "LOCATION")}
                disabled={disabled}
                onAction={onAction}
              />
            ) : null}
            <InteractionEntitySection
              title="相邻地点"
              emptyText="暂无可前往地点"
              entities={distinctSceneEntities(model.exits, model.location?.entityKey)}
              targetType="LOCATION"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            <InteractionEntitySection
              title="随身物品"
              emptyText="暂无可用物品"
              entities={distinctSceneEntities(model.usableItems)}
              targetType="ITEM"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            {pastEvents.length > 0 ? <details className="play-scene-past">
              <summary>已结束的任务与事件 <span>{pastEvents.length}</span></summary>
              <div className="mt-3"><InteractionEntitySection title="历史记录" emptyText="" entities={pastEvents}
                targetType="TASK" disabled={disabled} groupFor={groupFor} onAction={onAction} /></div>
            </details> : null}
          </div>
        )}
      </div>
    </aside>
  );
}

function InteractionEntitySection({
  title,
  emptyText,
  entities,
  targetType,
  disabled,
  groupFor,
  onAction,
  editorDisabled,
  onEditNpc,
}: {
  title: string;
  emptyText: string;
  entities: InteractionEntity[];
  targetType: InteractionActionGroup["targetType"];
  disabled: boolean;
  groupFor: (entity: InteractionEntity, fallbackType: InteractionActionGroup["targetType"]) => InteractionActionGroup | null;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
  editorDisabled?: boolean;
  onEditNpc?: (entity: InteractionEntity) => void;
}) {
  return (
    <section aria-label={title}>
      <h3 className="play-scene-section-title">{title}<span>{entities.length}</span></h3>
      <div className="space-y-2">
        {entities.length === 0 ? (
          <div className="play-scene-empty">
            {emptyText}
          </div>
        ) : entities.map((entity) => (
          <InteractionTargetCard
            key={`${targetType}-${entity.entityKey}`}
            entity={entity}
            group={groupFor(entity, targetType)}
            disabled={disabled}
            onAction={onAction}
            editorDisabled={editorDisabled}
            onEditNpc={onEditNpc}
          />
        ))}
      </div>
    </section>
  );
}

function InteractionSelfSection({
  location,
  group,
  locationGroup,
  disabled,
  onAction,
}: {
  location: InteractionEntity;
  group: InteractionActionGroup | null;
  locationGroup: InteractionActionGroup | null;
  disabled: boolean;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
}) {
  if (!group?.actions.length && !locationGroup?.actions.length) return null;
  return (
    <section aria-label="当前地点行动">
      <h3 className="play-scene-section-title">在这里做什么</h3>
      <InteractionTargetCard entity={location} group={group} additionalGroup={locationGroup} disabled={disabled} onAction={onAction} />
    </section>
  );
}

function InteractionTargetCard({
  entity,
  group,
  additionalGroup,
  disabled,
  onAction,
  editorDisabled,
  onEditNpc,
}: {
  entity: InteractionEntity;
  group: InteractionActionGroup | null;
  additionalGroup?: InteractionActionGroup | null;
  disabled: boolean;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
  editorDisabled?: boolean;
  onEditNpc?: (entity: InteractionEntity) => void;
}) {
  const activeStatusLabels: Record<string, string> = {
    ACTOR: "可交互", LOCATION: "开放中", EVENT: "进行中", TASK: "进行中", ITEM: "可用", FACTION: "活跃",
  };
  const taskStatusLabels: Record<string, string> = { OPEN: "待开启", ACTIVE: "进行中", IN_PROGRESS: "进行中", COMPLETED: "已完成", FAILED: "未完成", CANCELLED: "已结束" };
  const statusLabel = entity.entityType === "TASK" ? taskStatusLabels[entity.status] ?? entity.status : entity.status === "ACTIVE"
    ? activeStatusLabels[entity.entityType] ?? entity.status
    : entity.status;
  const taskProgress = taskObjectiveProgress(entity);
  const actions = [group, additionalGroup].flatMap((actionGroup) => actionGroup
    ? actionGroup.actions.map((action) => ({ group: actionGroup, action })) : []);
  return (
    <div className="play-scene-card">
      <div className="flex items-start gap-2">
        <span className="play-scene-avatar" aria-hidden="true">
          <SceneEntityIcon entityType={entity.entityType} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="break-words text-sm font-semibold text-[var(--text-primary)]">{entity.name}</div>
          <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
            <span>{statusLabel}</span>
          </div>
          {entity.summary && !taskProgress ? (
            <details className="play-scene-description"><summary>查看简介</summary><p>{entity.summary}</p></details>
          ) : null}
          {taskProgress ? <details className="play-scene-task-details">
            <summary>进度与详情 · {taskProgress.completed} / {taskProgress.total}</summary>
            {entity.summary ? <p>{entity.summary}</p> : null}
            <p>已完成 {taskProgress.completed} / {taskProgress.total} 个目标</p>
            {taskProgress.currentObjective ? <p>当前：{taskProgress.currentObjective}</p> : null}
          </details> : null}
        </div>
      </div>
      {actions.length > 0 || entity.entityType !== "TASK" ? <div className="mt-3 grid gap-1.5">
        {actions.length === 0 ? (
          <span className="text-[11px] text-[var(--text-faint)]">暂无行动</span>
        ) : actions.map(({ group: actionGroup, action }) => <div key={interactionKey({ group: actionGroup, action })} className="play-scene-action-row">
          <button
            type="button"
            disabled={disabled || !action.available}
            title={!action.available && action.reasons.length > 0 ? action.reasons.join("；") : undefined}
            onClick={() => onAction(actionGroup, action)}
            className="play-scene-action"
          >
            <span className="min-w-0 break-words">{action.label}</span>
            {action.difficulty ? <span className="play-scene-difficulty">{action.difficulty}</span> : null}
          </button>
          {!action.available ? <p className="play-scene-action-reason">{action.reasons.join("；") || "当前条件尚未满足"}</p> : null}
        </div>)}
      </div> : null}
      {onEditNpc && canEditVisibleNpc(entity) ? <details className="mt-3 border-t border-[var(--glass-border)] pt-2 text-[11px] text-[var(--text-muted)]">
        <summary className="cursor-pointer">创作设置</summary>
        <p className="mt-2 leading-5">调整本时间线的角色设定，不是对角色采取行动。</p>
        <button type="button" disabled={editorDisabled} onClick={() => onEditNpc(entity)} className="mt-2 rounded-lg border border-[var(--glass-border)] px-3 py-2 text-[var(--text-secondary)] disabled:opacity-45">编辑本时间线 NPC</button>
      </details> : null}
    </div>
  );
}

function SceneEntityIcon({ entityType }: { entityType: string }) {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    {entityType === "ACTOR" ? <><circle cx="12" cy="8" r="3" /><path d="M5 20v-2a7 7 0 0 1 14 0v2" /></>
      : entityType === "LOCATION" ? <><path d="M19 10c0 5-7 11-7 11S5 15 5 10a7 7 0 0 1 14 0Z" /><circle cx="12" cy="10" r="2" /></>
      : entityType === "ITEM" ? <><path d="m4 7 8-4 8 4-8 4-8-4Zm0 0v10l8 4 8-4V7M12 11v10" /></>
      : <><rect x="5" y="3" width="14" height="18" rx="2" /><path d="M9 8h6M9 12h6M9 16h3" /></>}
  </svg>;
}

function interactionModeLabel(mode: string) {
  switch (mode) {
    case "EVENT_LOCKED":
      return "事件锁定";
    case "STORY_LOCKED":
      return "剧情锁定";
    case "DIALOGUE":
      return "对话中";
    case "FREE_ROAM":
    default:
      return "自由活动";
  }
}
