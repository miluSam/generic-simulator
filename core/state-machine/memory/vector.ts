import type { JsonValue } from "@core/state-machine/core/json";

export type SharedMemoryType =
  | "RECENT_CONTEXT"
  | "STORY_STATE"
  | "TASK"
  | "RELATION"
  | "LOCATION"
  | "ITEM"
  | "SUMMARY_MEMORY"
  | "PERMANENT_MEMORY";

export type SharedMemoryEntry = {
  id: number;
  projectId: number;
  type: SharedMemoryType;
  content: JsonValue | null;
  actorId?: number | null;
  nodeId?: number | null;
  importance?: number;
  isCompressed?: boolean;
  isPermanent?: boolean;
  compressionGeneration?: number;
  memoryKey?: string;
  createdAt?: Date;
  updatedAt?: Date;
};

export function extractMemoryText(entry: SharedMemoryEntry): string {
  const content = entry.content as Record<string, unknown>;
  if (!content || typeof content !== "object") {
    return "";
  }

  switch (entry.type) {
    case "PERMANENT_MEMORY":
      return [content.title, content.content].filter(Boolean).join("：");
    case "SUMMARY_MEMORY":
      return String(content.summary ?? JSON.stringify(content));
    case "RECENT_CONTEXT":
      return String(content.summary ?? JSON.stringify(content));
    case "STORY_STATE":
      return [content.currentScene, content.currentTask].filter(Boolean).join(" ");
    case "TASK":
      return String(content.currentTask ?? "");
    case "LOCATION":
      return String(content.currentScene ?? "");
    default:
      return JSON.stringify(content);
  }
}
