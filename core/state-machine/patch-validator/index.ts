import { deriveEventLifecycleState } from "../event-lifecycle";
import { Action, StateMachineEntity, StateMachineRelation, asRecord } from "../types";

export type PatchValidatorContext = {
  entities: StateMachineEntity[];
  relations: StateMachineRelation[];
  playerEntityKey: string;
  currentScene: string;
  selectedAction?: Action | null;
  allowedActions: Action[];
};

export type PatchValidationResult = {
  accepted: boolean;
  errors: string[];
};

const VALID_EVENT_STATUS = new Set(["IDLE", "ACTIVE", "RESOLVED", "FAILED", "COOLDOWN"]);
const VALID_VISIBILITY = new Set(["VISIBLE", "PUBLIC", "LOCAL_HIDDEN", "HIDDEN", "SECRET"]);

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
        errors.push(`当前行动不允许把玩家移动到 ${toEntityKey}`);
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
