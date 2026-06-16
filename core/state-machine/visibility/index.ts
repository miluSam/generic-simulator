import { StateMachineEntity, StateMachineRelation, asRecord } from "../types";

export type VisibilityState = {
  visibleActorKeys: Set<string>;
  visibleLocationKeys: Set<string>;
};

type VisibilityContext = {
  entities: StateMachineEntity[];
  relations: StateMachineRelation[];
  playerEntityKey: string;
  currentLocationKey?: string | null;
};

export function resolveVisibilityState(context: VisibilityContext): VisibilityState {
  const entityById = new Map(context.entities.map((entity) => [entity.id, entity]));
  const player = context.entities.find((entity) => entity.entityKey === context.playerEntityKey) ?? null;
  const visibleActorKeys = new Set<string>();
  const visibleLocationKeys = new Set<string>();

  if (context.currentLocationKey) {
    visibleLocationKeys.add(context.currentLocationKey);
  }

  for (const entity of context.entities) {
    if (entity.entityType === "LOCATION" && isLocationVisible(entity)) {
      visibleLocationKeys.add(entity.entityKey);
    }

    if (entity.entityType !== "ACTOR") {
      continue;
    }

    if (entity.entityKey === context.playerEntityKey) {
      visibleActorKeys.add(entity.entityKey);
      continue;
    }

    if (!isActorVisible(entity)) {
      continue;
    }

    const sameLocation = context.relations.some((relation) => {
      if (relation.relationType !== "ACTOR_AT" || relation.status !== "ACTIVE") {
        return false;
      }
      if (relation.fromEntityId !== entity.id) {
        return false;
      }
      const target = entityById.get(relation.toEntityId);
      return target?.entityKey === context.currentLocationKey;
    });

    if (sameLocation || player === null) {
      visibleActorKeys.add(entity.entityKey);
    }
  }

  return {
    visibleActorKeys,
    visibleLocationKeys,
  };
}

function isActorVisible(entity: StateMachineEntity) {
  if (entity.status === "HIDDEN" || entity.status === "DEAD" || entity.status === "ABSENT") {
    return false;
  }

  const payload = asRecord(entity.payload);
  if (payload.isVisible === false) {
    return false;
  }

  const visibility =
    typeof payload.visibility === "string" ? payload.visibility.trim().toUpperCase() : "VISIBLE";
  return visibility !== "HIDDEN" && visibility !== "SECRET";
}

function isLocationVisible(entity: StateMachineEntity) {
  if (entity.status === "HIDDEN") {
    return false;
  }
  const payload = asRecord(entity.payload);
  if (payload.isVisible === false) {
    return false;
  }
  const visibility =
    typeof payload.visibility === "string" ? payload.visibility.trim().toUpperCase() : "VISIBLE";
  return visibility !== "HIDDEN";
}

