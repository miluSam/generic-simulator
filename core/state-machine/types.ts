export type StateMachineEntity = {
  id: number;
  entityType: string;
  entityKey: string;
  name: string;
  summary?: string | null;
  status: string;
  payload: unknown;
};

export type StateMachineRelation = {
  id: number;
  fromEntityId: number;
  toEntityId: number;
  relationType: string;
  status: string;
  payload: unknown;
};

export type ActionMode = "CHOICE" | "DIALOGUE";

export type ActionPreconditionKind =
  | "PLAYER_FREE"
  | "PLAYER_STATUS_IS"
  | "PLAYER_STATUS_NOT"
  | "PLAYER_RESOURCE_GTE"
  | "PLAYER_ATTRIBUTE_IS"
  | "PLAYER_HAS_ITEM"
  | "TARGET_ITEM_IS"
  | "SAME_LOCATION"
  | "TARGET_VISIBLE"
  | "TARGET_STATUS_IS"
  | "TARGET_STATUS_NOT"
  | "TARGET_HAS_TAG"
  | "LOCATION_REACHABLE"
  | "LOCATION_STATUS_IS"
  | "LOCATION_STATUS_NOT"
  | "LOCATION_HAS_TAG";

export type ActionPrecondition = {
  kind: ActionPreconditionKind;
  targetKey?: string | null;
  detail: string;
};

export type ActionAvailability = {
  available: boolean;
  reasons: string[];
  failedPreconditions: ActionPrecondition[];
};

export type Action = {
  id: string;
  label: string;
  intent: string;
  difficulty: string;
  kind: "SELF" | "INTERACT" | "LOCATION" | "ITEM";
  isDialogueAction: boolean;
  targetLocationKey?: string | null;
  targetLocationName?: string | null;
  targetActorKey?: string | null;
  targetActorName?: string | null;
  targetItemKey?: string | null;
  targetItemName?: string | null;
};

export type ResolvedAction = Action & {
  availability: ActionAvailability;
};

export function asRecord(value: unknown): Record<string, unknown> {
  if (typeof value === "object" && value !== null && !Array.isArray(value)) {
    return value as Record<string, unknown>;
  }
  return {};
}

export function readStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) {
    return [];
  }
  return value
    .map((item) => {
      if (typeof item === "string") {
        return item.trim();
      }
      const record = asRecord(item);
      const name = record.name;
      return typeof name === "string" ? name.trim() : "";
    })
    .filter((item) => item.length > 0);
}
