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
  | "PLAYER_AT_LOCATION"
  | "LOCATION_CONNECTED"
  | "LOCATION_UNLOCKED"
  | "EVENT_NOT_LOCKED"
  | "TARGET_VISIBLE";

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
  mode: ActionMode;
  kind: "OBSERVE" | "ENGAGE" | "TRAVEL" | "RISK" | "DIALOGUE";
  targetEntityKey?: string | null;
  targetLocationKey?: string | null;
  targetLocationName?: string | null;
  targetActorKey?: string | null;
  targetActorName?: string | null;
  metadata?: Record<string, unknown>;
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

