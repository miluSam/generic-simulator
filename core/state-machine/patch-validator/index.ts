import { deriveEventLifecycleState } from "../event-lifecycle";
import { Action, StateMachineEntity, StateMachineRelation, asRecord } from "../types";

export type PatchValidatorContext = {
  entities: StateMachineEntity[];
  relations: StateMachineRelation[];
  playerEntityKey: string;
  currentScene: string;
  playableActorIdentity?: unknown;
  selectedAction?: Action | null;
  allowedActions: Action[];
};

export type PatchValidationResult = {
  accepted: boolean;
  errors: string[];
};

const VALID_EVENT_STATUS = new Set(["IDLE", "ACTIVE", "RESOLVED", "FAILED", "COOLDOWN"]);
const VALID_VISIBILITY = new Set(["VISIBLE", "PUBLIC", "LOCAL_HIDDEN", "HIDDEN", "SECRET"]);
const VALID_TASK_STATUS = new Set([
  "OPEN",
  "ACTIVE",
  "FOCUSED",
  "BLOCKED",
  "IN_PROGRESS",
  "SUSPENDED",
  "RESOLVED",
  "COMPLETED",
  "FAILED",
]);

const LOCATION_CHANGE_INTENTS = new Set(["travel", "force_travel", "risk"]);

function allowsLocationChange(action: Action): boolean {
  return LOCATION_CHANGE_INTENTS.has(action.intent);
}

export function validatePatch(context: PatchValidatorContext, patch: unknown): PatchValidationResult {
  const root = asRecord(patch);
  const errors: string[] = [];
  const entities = Array.isArray(root.entities) ? root.entities : [];
  const relations = Array.isArray(root.relations) ? root.relations : [];
  const proposedEntities = new Map<string, { entityType: string; status: string }>();
  const knownEntities = new Set(
    context.entities.map((entity) => `${entity.entityType.trim().toUpperCase()}:${entity.entityKey.trim()}`),
  );
  const entityById = new Map(context.entities.map((entity) => [entity.id, entity]));
  const currentPlayerLocationKey = resolveCurrentPlayerLocationKey(context, entityById);

  for (const entity of entities) {
    const record = asRecord(entity);
    const entityType =
      typeof record.entityType === "string" ? record.entityType.trim().toUpperCase() : "";
    const entityKey = typeof record.entityKey === "string" ? record.entityKey.trim() : "";
    const status = typeof record.status === "string" ? record.status.trim().toUpperCase() : "ACTIVE";
    if (entityType && entityKey) {
      proposedEntities.set(`${entityType}:${entityKey}`, { entityType, status });
    }

    const payload = asRecord(record.payload);
    const lifecycle = deriveEventLifecycleState(payload);
    if (!VALID_EVENT_STATUS.has(lifecycle.status)) {
      errors.push(`事件生命周期状态不合法：${String(lifecycle.status)}`);
    }

    const visibility = typeof payload.visibility === "string" ? payload.visibility.trim().toUpperCase() : null;
    if (visibility && !VALID_VISIBILITY.has(visibility)) {
      errors.push(`可见性状态不合法：${visibility}`);
    }

    if (entityType === "TASK" && !VALID_TASK_STATUS.has(status)) {
      errors.push(`任务状态不合法：${entityKey}.${status}`);
    }

    if (entityType === "ACTOR" && entityKey === context.playerEntityKey) {
      errors.push(...validatePlayableActorIdentityPatch(context.playableActorIdentity, payload));
    }
  }

  for (const relation of relations) {
    const record = asRecord(relation);
    const relationType =
      typeof record.relationType === "string" ? record.relationType.trim().toUpperCase() : "";
    const fromEntityType =
      typeof record.fromEntityType === "string" ? record.fromEntityType.trim().toUpperCase() : "";
    const fromEntityKey = typeof record.fromEntityKey === "string" ? record.fromEntityKey.trim() : "";
    const toEntityType =
      typeof record.toEntityType === "string" ? record.toEntityType.trim().toUpperCase() : "";
    const toEntityKey = typeof record.toEntityKey === "string" ? record.toEntityKey.trim() : "";

    if (!entityReferenceExists(knownEntities, proposedEntities, fromEntityType, fromEntityKey)) {
      errors.push(`状态 patch 引用了不存在的关系起点：${fromEntityType}:${fromEntityKey}`);
    }
    if (!entityReferenceExists(knownEntities, proposedEntities, toEntityType, toEntityKey)) {
      errors.push(`状态 patch 引用了不存在的关系终点：${toEntityType}:${toEntityKey}`);
    }

    if (
      relationType === "ACTOR_AT" &&
      fromEntityType === "ACTOR" &&
      fromEntityKey === context.playerEntityKey &&
      toEntityType === "LOCATION"
    ) {
      const allowedTargets = new Set(
        context.allowedActions
          .filter((action) => allowsLocationChange(action))
          .map((action) => action.targetLocationKey)
          .filter((value): value is string => Boolean(value)),
      );

      if (context.selectedAction && !allowsLocationChange(context.selectedAction)) {
        if (currentPlayerLocationKey !== toEntityKey) {
          errors.push(`当前行动不允许把玩家移动到 ${toEntityKey}`);
        }
      } else if (allowedTargets.size > 0 && !allowedTargets.has(toEntityKey)) {
        errors.push(`状态 patch 试图把玩家移动到未授权地点：${toEntityKey}`);
      }

      const destination =
        proposedEntities.get(`LOCATION:${toEntityKey}`) ??
        context.entities.find((entity) => entity.entityType === "LOCATION" && entity.entityKey === toEntityKey);
      const destinationStatus = typeof destination === "object" && destination !== null && "status" in destination
        ? String(destination.status).toUpperCase()
        : "ACTIVE";
      if (destinationStatus === "LOCKED" && context.selectedAction && !["risk", "force_travel"].includes(context.selectedAction.intent)) {
        errors.push(`未以高风险行动进入锁定地点：${toEntityKey}`);
      }
    }
  }

  return {
    accepted: errors.length === 0,
    errors,
  };
}

function entityReferenceExists(
  knownEntities: Set<string>,
  proposedEntities: Map<string, { entityType: string; status: string }>,
  entityType: string,
  entityKey: string,
): boolean {
  if (!entityType || !entityKey) {
    return false;
  }
  const key = `${entityType.trim().toUpperCase()}:${entityKey.trim()}`;
  return knownEntities.has(key) || proposedEntities.has(key);
}

function resolveCurrentPlayerLocationKey(
  context: PatchValidatorContext,
  entityById: Map<number, StateMachineEntity>,
): string | null {
  const player = context.entities.find((entity) => entity.entityKey === context.playerEntityKey);
  if (!player) {
    return null;
  }
  const relation = context.relations.find(
    (item) => item.relationType === "ACTOR_AT" && item.status === "ACTIVE" && item.fromEntityId === player.id,
  );
  const location = relation ? entityById.get(relation.toEntityId) : null;
  return location?.entityType === "LOCATION" ? location.entityKey : null;
}

function validatePlayableActorIdentityPatch(identityValue: unknown, payload: Record<string, unknown>): string[] {
  const identity = asRecord(identityValue);
  const errors: string[] = [];
  for (const field of ["species", "bodyForm", "currentForm", "desiredForm", "selfConcept", "identity"]) {
    if (!(field in payload) || !(field in identity)) {
      continue;
    }
    const original = identity[field];
    const incoming = payload[field];
    if (JSON.stringify(original) === JSON.stringify(incoming)) {
      continue;
    }
    if (typeof original === "string" && typeof incoming === "string") {
      if (!original.trim() || original.toLowerCase() === incoming.toLowerCase()) {
        continue;
      }
    }
    errors.push(`状态 patch 试图改写主控角色身份字段 ${field}，必须通过明确剧情事件和专门状态转换处理`);
  }

  const tags = Array.isArray(identity.tags) ? identity.tags.filter((tag): tag is string => typeof tag === "string") : [];
  const hasNonHumanHint = tags.some((tag) => /非人|动物|dog|pet|妖|ai/i.test(tag));
  const incomingSpecies = typeof payload.species === "string" ? payload.species.toLowerCase() : "";
  if (hasNonHumanHint && ["human", "人", "人类", "普通人类"].includes(incomingSpecies)) {
    errors.push("状态 patch 不能把非人类/拟态主控角色重置为普通人类");
  }
  return errors;
}
