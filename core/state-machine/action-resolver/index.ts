import { deriveEventLifecycleState } from "../event-lifecycle";
import {
  Action,
  ActionAvailability,
  ActionPrecondition,
  ResolvedAction,
  StateMachineEntity,
  StateMachineRelation,
  asRecord,
  readStringArray,
} from "../types";
import { resolveVisibilityState } from "../visibility";

export type ActionResolverContext = {
  entities: StateMachineEntity[];
  relations: StateMachineRelation[];
  playerEntityKey: string;
  currentScene: string;
  currentTask: string;
  knownRegions?: string[];
};

type ResolvedLocation = {
  key: string;
  name: string;
  unlocked: boolean;
  connected: boolean;
};

export function resolveActions(context: ActionResolverContext): ResolvedAction[] {
  const entityById = new Map(context.entities.map((entity) => [entity.id, entity]));
  const entityByKey = new Map(context.entities.map((entity) => [entity.entityKey, entity]));
  const player = context.entities.find((entity) => entity.entityKey === context.playerEntityKey) ?? null;
  const currentLocation = resolveCurrentLocation(context, entityById, player);
  const visibility = resolveVisibilityState({
    entities: context.entities,
    relations: context.relations,
    playerEntityKey: context.playerEntityKey,
    currentLocationKey: currentLocation?.entityKey ?? null,
  });

  const taskEntity = resolveCurrentTaskEntity(context, entityById, player);
  const eventLifecycle = deriveEventLifecycleState(taskEntity?.payload);
  const connectedLocations = resolveConnectedLocations(context, currentLocation);
  const currentTaskLabel = context.currentTask.trim() || "当前冲突";
  const currentSceneLabel = currentLocation?.name ?? context.currentScene;

  const actions: Action[] = [
    {
      id: "observe",
      label: `留在${currentSceneLabel}继续观察，拆解“${truncateTask(currentTaskLabel)}”里的关键线索`,
      intent: "observe",
      difficulty: "低",
      mode: "CHOICE",
      kind: "OBSERVE",
      targetLocationKey: currentLocation?.entityKey ?? null,
      targetLocationName: currentSceneLabel,
    },
    {
      id: "dialogue.free-input",
      label: `围绕“${truncateTask(currentTaskLabel)}”自由试探、提问或施压`,
      intent: "dialogue",
      difficulty: "中",
      mode: "DIALOGUE",
      kind: "DIALOGUE",
      targetLocationKey: currentLocation?.entityKey ?? null,
      targetLocationName: currentSceneLabel,
    },
  ];

  for (const entity of context.entities) {
    if (entity.entityType !== "ACTOR" || entity.entityKey === context.playerEntityKey) {
      continue;
    }
    if (!visibility.visibleActorKeys.has(entity.entityKey)) {
      continue;
    }
    actions.push({
      id: `engage:${entity.entityKey}`,
      label: `主动接触${entity.name}，尝试为“${truncateTask(currentTaskLabel)}”打开突破口`,
      intent: "engage",
      difficulty: "中",
      mode: "CHOICE",
      kind: "ENGAGE",
      targetActorKey: entity.entityKey,
      targetActorName: entity.name,
    });
  }

  for (const location of connectedLocations) {
    if (location.key === currentLocation?.entityKey) {
      continue;
    }
    actions.push({
      id: `${location.unlocked ? "travel" : "risk"}:${location.key}`,
      label: location.unlocked
        ? `前往${location.name}推进，主动改变位置以逼近“${truncateTask(currentTaskLabel)}”`
        : `冒险前往${location.name}，顶着未知阻力逼近“${truncateTask(currentTaskLabel)}”`,
      intent: location.unlocked ? "travel" : "risk",
      difficulty: location.unlocked ? "中" : "高",
      mode: "CHOICE",
      kind: location.unlocked ? "TRAVEL" : "RISK",
      targetLocationKey: location.key,
      targetLocationName: location.name,
      metadata: {
        connected: location.connected,
        unlocked: location.unlocked,
      },
    });
  }

  if (!actions.some((action) => action.kind === "RISK")) {
    actions.push({
      id: "risk:frontier",
      label: `主动承担更高风险，强行逼近“${truncateTask(currentTaskLabel)}”的核心真相`,
      intent: "risk",
      difficulty: "高",
      mode: "CHOICE",
      kind: "RISK",
      targetLocationKey: currentLocation?.entityKey ?? null,
      targetLocationName: currentSceneLabel,
    });
  }

  return actions.map((action) => ({
    ...action,
    availability: resolveActionAvailability(action, {
      currentLocation,
      eventLifecycle,
      visibility,
      connectedLocations,
      entityByKey,
    }),
  }));
}

export function resolveAvailableActions(context: ActionResolverContext): ResolvedAction[] {
  return resolveActions(context).filter((action) => action.availability.available);
}

function resolveActionAvailability(
  action: Action,
  context: {
    currentLocation: StateMachineEntity | null;
    eventLifecycle: ReturnType<typeof deriveEventLifecycleState>;
    visibility: ReturnType<typeof resolveVisibilityState>;
    connectedLocations: ResolvedLocation[];
    entityByKey: Map<string, StateMachineEntity>;
  },
): ActionAvailability {
  const failedPreconditions: ActionPrecondition[] = [];
  const lockedActionIds = new Set(context.eventLifecycle.lockedActionIds);
  const normalizedId = action.id.toLowerCase();

  if (
    lockedActionIds.has(normalizedId) ||
    lockedActionIds.has(action.intent.toLowerCase()) ||
    lockedActionIds.has(action.kind.toLowerCase())
  ) {
    failedPreconditions.push({
      kind: "EVENT_NOT_LOCKED",
      detail: "当前事件暂时锁定了这类行动",
    });
  }

  if (action.kind === "ENGAGE" && action.targetActorKey && !context.visibility.visibleActorKeys.has(action.targetActorKey)) {
    failedPreconditions.push({
      kind: "TARGET_VISIBLE",
      targetKey: action.targetActorKey,
      detail: "目标角色当前不可见，无法直接接触",
    });
  }

  if ((action.kind === "TRAVEL" || action.kind === "RISK") && action.targetLocationKey) {
    const location = context.connectedLocations.find((item) => item.key === action.targetLocationKey);
    if (!location?.connected) {
      failedPreconditions.push({
        kind: "LOCATION_CONNECTED",
        targetKey: action.targetLocationKey,
        detail: "当前位置没有通往该地点的可用连接",
      });
    }
    if (action.kind === "TRAVEL" && location && !location.unlocked) {
      failedPreconditions.push({
        kind: "LOCATION_UNLOCKED",
        targetKey: action.targetLocationKey,
        detail: "该地点尚未解锁，只能以高风险方式接近",
      });
    }
  }

  if (!context.currentLocation) {
    failedPreconditions.push({
      kind: "PLAYER_AT_LOCATION",
      detail: "当前无法确认玩家所处地点",
    });
  }

  return {
    available: failedPreconditions.length === 0,
    reasons: failedPreconditions.map((item) => item.detail),
    failedPreconditions,
  };
}

function resolveCurrentLocation(
  context: ActionResolverContext,
  entityById: Map<number, StateMachineEntity>,
  player: StateMachineEntity | null,
) {
  if (player) {
    const relation = context.relations.find(
      (item) =>
        item.relationType === "ACTOR_AT" &&
        item.status === "ACTIVE" &&
        item.fromEntityId === player.id,
    );
    const target = relation ? entityById.get(relation.toEntityId) ?? null : null;
    if (target?.entityType === "LOCATION") {
      return target;
    }
  }

  return (
    context.entities.find(
      (entity) => entity.entityType === "LOCATION" && entity.name.trim() === context.currentScene.trim(),
    ) ?? null
  );
}

function resolveCurrentTaskEntity(
  context: ActionResolverContext,
  entityById: Map<number, StateMachineEntity>,
  player: StateMachineEntity | null,
) {
  if (player) {
    const relation = context.relations.find(
      (item) =>
        item.relationType === "ACTOR_FOCUS_ON" &&
        item.status === "ACTIVE" &&
        item.fromEntityId === player.id,
    );
    const target = relation ? entityById.get(relation.toEntityId) ?? null : null;
    if (target?.entityType === "TASK") {
      return target;
    }
  }

  return (
    context.entities.find(
      (entity) => entity.entityType === "TASK" && entity.name.trim() === context.currentTask.trim(),
    ) ?? null
  );
}

function resolveConnectedLocations(
  context: ActionResolverContext,
  currentLocation: StateMachineEntity | null,
): ResolvedLocation[] {
  const resolved = new Map<string, ResolvedLocation>();
  const currentPayload = asRecord(currentLocation?.payload);
  const locationEntities = context.entities.filter((entity) => entity.entityType === "LOCATION");
  const locationsById = new Map(locationEntities.map((entity) => [entity.id, entity]));

  if (currentLocation) {
    resolved.set(currentLocation.entityKey, {
      key: currentLocation.entityKey,
      name: currentLocation.name,
      unlocked: isLocationUnlocked(currentLocation),
      connected: true,
    });
  }

  for (const relation of context.relations) {
    if (
      relation.relationType !== "LOCATION_CONNECTS" ||
      relation.status !== "ACTIVE" ||
      relation.fromEntityId !== currentLocation?.id
    ) {
      continue;
    }
    const target = locationsById.get(relation.toEntityId);
    if (!target) {
      continue;
    }
    resolved.set(target.entityKey, {
      key: target.entityKey,
      name: target.name,
      unlocked: isLocationUnlocked(target),
      connected: true,
    });
  }

  for (const key of readStringArray(currentPayload.connectedLocationKeys)) {
    const target = locationEntities.find((entity) => entity.entityKey === key) ?? null;
    resolved.set(key, {
      key,
      name: target?.name ?? key,
      unlocked: target ? isLocationUnlocked(target) : true,
      connected: true,
    });
  }

  for (const name of readStringArray(currentPayload.connectedLocationNames ?? currentPayload.connections)) {
    const target = locationEntities.find((entity) => entity.name === name) ?? null;
    const key = target?.entityKey ?? buildStableTextKey("location", name);
    resolved.set(key, {
      key,
      name,
      unlocked: target ? isLocationUnlocked(target) : true,
      connected: true,
    });
  }

  if (resolved.size <= 1) {
    for (const region of context.knownRegions ?? []) {
      const trimmed = region.trim();
      if (!trimmed || trimmed === context.currentScene.trim()) {
        continue;
      }
      const target = locationEntities.find((entity) => entity.name === trimmed) ?? null;
      const key = target?.entityKey ?? buildStableTextKey("location", trimmed);
      resolved.set(key, {
        key,
        name: trimmed,
        unlocked: target ? isLocationUnlocked(target) : true,
        connected: true,
      });
    }
  }

  return [...resolved.values()];
}

function isLocationUnlocked(entity: StateMachineEntity) {
  if (entity.status === "LOCKED" || entity.status === "HIDDEN" || entity.status === "DESTROYED") {
    return false;
  }
  const payload = asRecord(entity.payload);
  if (payload.isUnlocked === false) {
    return false;
  }
  const visibility =
    typeof payload.visibility === "string" ? payload.visibility.trim().toUpperCase() : "VISIBLE";
  return visibility !== "HIDDEN";
}

function truncateTask(task: string) {
  return task.length > 28 ? `${task.slice(0, 28)}...` : task;
}

function buildStableTextKey(prefix: string, value: string) {
  let hash = 0;
  for (const char of value.trim().toLowerCase()) {
    hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  }
  return `${prefix}-${hash.toString(16)}`;
}

