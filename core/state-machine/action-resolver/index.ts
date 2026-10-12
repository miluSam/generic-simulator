import { deriveEventLifecycleState } from "../event-lifecycle";
import {
  Action,
  ActionAvailability,
  ResolvedAction,
  StateMachineEntity,
  StateMachineRelation,
  asRecord,
  readStringArray,
} from "../types";
import { resolveVisibilityState } from "../visibility";
import type { ActionTemplate, Precondition, TransitionRules } from "../../../app/tauri/types";

export type ActionResolverContext = {
  entities: StateMachineEntity[];
  relations: StateMachineRelation[];
  playerEntityKey: string;
  currentScene: string;
  currentTask: string;
  knownRegions?: string[];
  transitionRules: TransitionRules;
};

type ResolvedLocation = {
  key: string;
  name: string;
  unlocked: boolean;
  connected: boolean;
};

export function resolveActions(context: ActionResolverContext): ResolvedAction[] {
  const entityById = new Map(context.entities.map((entity) => [entity.id, entity]));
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

  const templates = context.transitionRules.actionTemplates;
  const actions: ResolvedAction[] = [];

  for (const template of templates) {
    switch (template.kind) {
      case "SELF": {
        const availability = evaluatePreconditions(
          template,
          player,
          null,
          currentLocation,
          context.relations,
          entityById,
          visibility.visibleActorKeys,
          connectedLocations,
        );
        actions.push(buildDynamicAction(template, null, availability));
        break;
      }
      case "INTERACT": {
        const targetType = template.targetEntityType ?? "ACTOR";
        for (const entity of context.entities) {
          if (entity.entityType !== targetType) continue;
          if (entity.entityKey === context.playerEntityKey) continue;
          const availability = evaluatePreconditions(
            template,
            player,
            entity,
            currentLocation,
            context.relations,
            entityById,
            visibility.visibleActorKeys,
            connectedLocations,
          );
          actions.push(buildDynamicAction(template, entity, availability));
        }
        break;
      }
      case "LOCATION": {
        for (const location of connectedLocations) {
          const locationEntity = context.entities.find((e) => e.entityKey === location.key) ?? null;
          const availability = evaluatePreconditions(
            template,
            player,
            locationEntity,
            currentLocation,
            context.relations,
            entityById,
            visibility.visibleActorKeys,
            connectedLocations,
          );
          const action = buildDynamicAction(template, locationEntity, availability);
          action.targetLocationKey = location.key;
          action.targetLocationName = location.name;
          actions.push(action);
        }
        break;
      }
      case "ITEM": {
        const playerItems = findPlayerItems(context, player);
        for (const item of playerItems) {
          const availability = evaluatePreconditions(
            template,
            player,
            item,
            currentLocation,
            context.relations,
            entityById,
            visibility.visibleActorKeys,
            connectedLocations,
          );
          actions.push(buildDynamicAction(template, item, availability));
        }
        break;
      }
    }
  }

  // Apply event lifecycle locks
  const lockedIds = new Set(eventLifecycle.lockedActionIds.map((id) => id.toLowerCase()));
  for (const action of actions) {
    if (
      lockedIds.has(action.id.toLowerCase()) ||
      lockedIds.has(action.intent.toLowerCase()) ||
      lockedIds.has(action.kind.toLowerCase())
    ) {
      action.availability.available = false;
      action.availability.reasons.push("当前事件暂时锁定了这类行动");
    }
  }

  return actions;
}

export function resolveAvailableActions(context: ActionResolverContext): ResolvedAction[] {
  return resolveActions(context).filter((action) => action.availability.available);
}

// ─── 前置条件评估 ───

function evaluatePreconditions(
  template: ActionTemplate,
  player: StateMachineEntity | null,
  target: StateMachineEntity | null,
  currentLocation: StateMachineEntity | null,
  relations: StateMachineRelation[],
  entityById: Map<number, StateMachineEntity>,
  visibleActorKeys: Set<string>,
  connectedLocations: ResolvedLocation[],
): ActionAvailability {
  const reasons: string[] = [];

  for (const precondition of template.preconditions) {
    const playerPayload = asRecord(player?.payload);
    let failed = false;

    switch (precondition.type) {
      case "PLAYER_FREE": {
        const status = player?.status ?? "ACTIVE";
        failed = ["CAPTURED", "DEAD", "ABSENT"].includes(status);
        break;
      }
      case "PLAYER_STATUS_IS": {
        const required = precondition.status ?? "";
        failed = (player?.status ?? "").toUpperCase() !== required.toUpperCase();
        break;
      }
      case "PLAYER_STATUS_NOT": {
        const forbidden = precondition.status ?? "";
        failed = (player?.status ?? "").toUpperCase() === forbidden.toUpperCase();
        break;
      }
      case "PLAYER_RESOURCE_GTE": {
        const resourceKey = precondition.resource ?? "";
        const requiredValue = precondition.value ?? 0;
        const actual = typeof playerPayload[resourceKey] === "number" ? (playerPayload[resourceKey] as number) : 0;
        failed = actual < requiredValue;
        break;
      }
      case "PLAYER_ATTRIBUTE_IS": {
        const attrKey = precondition.attribute ?? "";
        const requiredVal = precondition.status ?? "";
        const actual = typeof playerPayload[attrKey] === "string" ? (playerPayload[attrKey] as string) : "";
        failed = actual.toUpperCase() !== requiredVal.toUpperCase();
        break;
      }
      case "PLAYER_HAS_ITEM": {
        if (precondition.itemKey) {
          const has = player
            ? relations.some(
                (r) =>
                  r.relationType === "ACTOR_OWNS_ITEM" &&
                  r.status === "ACTIVE" &&
                  r.fromEntityId === player.id &&
                  entityById.get(r.toEntityId)?.entityKey === precondition.itemKey,
              )
            : false;
          failed = !has;
        }
        break;
      }
      case "TARGET_ITEM_IS": {
        failed = !precondition.itemKey?.trim() || target?.entityType !== "ITEM"
          || target.entityKey !== precondition.itemKey;
        break;
      }
      case "SAME_LOCATION": {
        if (target && currentLocation) {
          if (target.entityType === "LOCATION") {
            failed = target.entityKey !== currentLocation.entityKey;
          } else {
            failed = !relations.some(
              (r) =>
                r.relationType === "ACTOR_AT" &&
                r.status === "ACTIVE" &&
                r.fromEntityId === target.id &&
                r.toEntityId === currentLocation.id,
            );
          }
        } else {
          failed = true;
        }
        break;
      }
      case "TARGET_VISIBLE": {
        failed = target ? !visibleActorKeys.has(target.entityKey) : true;
        break;
      }
      case "TARGET_STATUS_IS": {
        const required = precondition.status ?? "";
        failed = target ? target.status.toUpperCase() !== required.toUpperCase() : true;
        break;
      }
      case "TARGET_STATUS_NOT": {
        const forbidden = precondition.status ?? "";
        failed = target ? target.status.toUpperCase() === forbidden.toUpperCase() : false;
        break;
      }
      case "TARGET_HAS_TAG": {
        const requiredTag = precondition.tag ?? "";
        if (target) {
          const targetPayload = asRecord(target.payload);
          const tags = Array.isArray(targetPayload.tags)
            ? (targetPayload.tags as string[]).map((t) => (typeof t === "string" ? t.toLowerCase() : ""))
            : [];
          failed = !tags.includes(requiredTag.toLowerCase());
        } else {
          failed = true;
        }
        break;
      }
      case "LOCATION_REACHABLE": {
        failed = target ? !connectedLocations.some((loc) => loc.key === target.entityKey) : true;
        break;
      }
      case "LOCATION_STATUS_IS": {
        const required = precondition.status ?? "";
        const loc = target ?? currentLocation;
        failed = loc ? loc.status.toUpperCase() !== required.toUpperCase() : true;
        break;
      }
      case "LOCATION_STATUS_NOT": {
        const forbidden = precondition.status ?? "";
        const loc = target ?? currentLocation;
        failed = loc ? loc.status.toUpperCase() === forbidden.toUpperCase() : false;
        break;
      }
      case "LOCATION_HAS_TAG": {
        const requiredTag = precondition.tag ?? "";
        const loc = currentLocation;
        if (loc) {
          const locPayload = asRecord(loc.payload);
          const tags = Array.isArray(locPayload.tags)
            ? (locPayload.tags as string[]).map((t) => (typeof t === "string" ? t.toLowerCase() : ""))
            : [];
          failed = !tags.includes(requiredTag.toLowerCase());
        } else {
          failed = true;
        }
        break;
      }
      default:
        // Unknown conditions from imported/older data must not silently allow an action.
        failed = true;
    }

    if (failed) {
      reasons.push(precondition.desc ?? (precondition.type === "TARGET_ITEM_IS"
        ? "此行动只适用于指定物品" : `${precondition.type} 条件不满足`));
    }
  }

  return {
    available: reasons.length === 0,
    reasons,
    failedPreconditions: reasons.map((r) => ({ kind: template.preconditions[0]?.type ?? "PLAYER_FREE", detail: r })),
  };
}

function buildDynamicAction(
  template: ActionTemplate,
  target: StateMachineEntity | null,
  availability: ActionAvailability,
): ResolvedAction {
  const targetName = target?.name ?? "";
  const targetKey = target?.entityKey ?? "";

  const label = template.labelTemplate
    .replace("{targetName}", targetName)
    .replace("{targetKey}", targetKey)
    .replace("{itemName}", targetName)
    .replace("{itemKey}", targetKey);

  const id = template.id
    .replace("{targetKey}", targetKey)
    .replace("{itemKey}", targetKey);

  return {
    id,
    label,
    intent: template.intent,
    difficulty: template.difficulty,
    kind: template.kind,
    isDialogueAction: template.isDialogueAction,
    targetLocationKey: template.kind === "LOCATION" ? targetKey : null,
    targetLocationName: template.kind === "LOCATION" ? targetName : null,
    targetActorKey: template.kind === "INTERACT" && template.targetEntityType !== "ITEM" ? targetKey : null,
    targetActorName: template.kind === "INTERACT" && template.targetEntityType !== "ITEM" ? targetName : null,
    targetItemKey: template.kind === "ITEM" ? targetKey : null,
    targetItemName: template.kind === "ITEM" ? targetName : null,
    availability,
  };
}

function findPlayerItems(
  context: ActionResolverContext,
  player: StateMachineEntity | null,
): StateMachineEntity[] {
  if (!player) return [];
  const itemIds = new Set(
    context.relations
      .filter(
        (r) => r.relationType === "ACTOR_OWNS_ITEM" && r.status === "ACTIVE" && r.fromEntityId === player.id,
      )
      .map((r) => r.toEntityId),
  );
  return context.entities.filter((e) => e.entityType === "ITEM" && itemIds.has(e.id));
}

// ─── 辅助函数 ───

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
    if (!target) continue;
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
      if (!trimmed || trimmed === context.currentScene.trim()) continue;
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

function buildStableTextKey(prefix: string, value: string) {
  let hash = 0;
  for (const char of value.trim().toLowerCase()) {
    hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  }
  return `${prefix}-${hash.toString(16)}`;
}
