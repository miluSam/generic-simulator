import { asRecord, readStringArray } from "../types";

export type EventLifecycleStatus = "IDLE" | "ACTIVE" | "RESOLVED" | "FAILED" | "COOLDOWN";

export type EventLifecycleState = {
  status: EventLifecycleStatus;
  activeEventKey: string | null;
  phase: string | null;
  lockedActionIds: string[];
  cooldownUntil: string | null;
};

const VALID_EVENT_STATUS = new Set<EventLifecycleStatus>([
  "IDLE",
  "ACTIVE",
  "RESOLVED",
  "FAILED",
  "COOLDOWN",
]);

export function deriveEventLifecycleState(payload: unknown): EventLifecycleState {
  const record = asRecord(payload);
  const eventLifecycle = asRecord(record.eventLifecycle);
  const rawStatus =
    typeof eventLifecycle.status === "string"
      ? eventLifecycle.status.trim().toUpperCase()
      : typeof record.eventStatus === "string"
        ? record.eventStatus.trim().toUpperCase()
        : "IDLE";
  const status = VALID_EVENT_STATUS.has(rawStatus as EventLifecycleStatus)
    ? (rawStatus as EventLifecycleStatus)
    : "IDLE";

  const activeEventKey =
    typeof eventLifecycle.activeEventKey === "string" && eventLifecycle.activeEventKey.trim()
      ? eventLifecycle.activeEventKey.trim()
      : typeof record.activeEventKey === "string" && record.activeEventKey.trim()
        ? record.activeEventKey.trim()
        : null;

  const phase =
    typeof eventLifecycle.phase === "string" && eventLifecycle.phase.trim()
      ? eventLifecycle.phase.trim()
      : null;

  const cooldownUntil =
    typeof eventLifecycle.cooldownUntil === "string" && eventLifecycle.cooldownUntil.trim()
      ? eventLifecycle.cooldownUntil.trim()
      : null;

  const lockedActionIds = [
    ...readStringArray(eventLifecycle.lockedActionIds),
    ...readStringArray(record.lockedActionIds),
  ].map((item) => item.toLowerCase());

  return {
    status,
    activeEventKey,
    phase,
    lockedActionIds: Array.from(new Set(lockedActionIds)),
    cooldownUntil,
  };
}

