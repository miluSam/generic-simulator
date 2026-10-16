/**
 * NPC 实时状态的只读展示。
 *
 * 数据来源与后端 services/npc_state.rs 保持一致：
 * - NPC 自身：ACTOR.payload.npcState { anger, fear, warmth, lastStimulus, successfulInteractions }
 *   （旧数据可能存放在 payload.emotion）。
 * - NPC 对玩家的定向关系：ACTOR_RELATION（from = NPC，to = 玩家）的
 *   payload.npcRelationship { trust, affinity }（旧数据直接放在 payload 根部）。
 * 缺省值与后端相同（愤怒 0、恐惧 0、温和 50、信任 50、好感 50），并标记为“尚未记录”。
 * 这里只做展示，不推断也不改写任何状态。
 */

type GraphEntity = { id: number; entityType: string; entityKey: string; name: string; summary?: string | null; payload: unknown };
type GraphRelation = { fromEntityId: number; toEntityId: number; relationType: string; payload: unknown };
export type MoodGraph = { entities: GraphEntity[]; relations: GraphRelation[] };

export type NpcMoodTone = "calm" | "warm" | "tense" | "angry" | "afraid" | "cold";

export type NpcMoodView = {
  entityKey: string;
  name: string;
  summary: string | null;
  anger: number;
  fear: number;
  warmth: number;
  trust: number;
  affinity: number;
  /** 后端已写入 npcState 时为 true；false 表示尚未发生过交谈，显示的是缺省值。 */
  recorded: boolean;
  relationRecorded: boolean;
  interactions: number;
  mood: string;
  tone: NpcMoodTone;
  trustLabel: string;
  lastStimulus: string | null;
};

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

function bounded(source: Record<string, unknown> | null, key: string, fallback: number): number {
  const value = source?.[key];
  return typeof value === "number" && Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : fallback;
}

const stimulusLabels: Record<string, string> = {
  NEUTRAL: "平常交谈",
  APOLOGY: "道歉",
  COMFORT: "安慰",
  PRAISE: "称赞",
  INSULT: "冒犯",
  THREAT: "威胁",
};

export function npcStimulusLabel(kind: unknown): string | null {
  return typeof kind === "string" ? stimulusLabels[kind] ?? null : null;
}

/** 情绪标签：强烈的负面情绪优先，其次是温和程度。 */
export function npcMood(anger: number, fear: number, warmth: number): { mood: string; tone: NpcMoodTone } {
  if (anger >= 60) return { mood: "愤怒", tone: "angry" };
  if (fear >= 60) return { mood: "惊惧", tone: "afraid" };
  if (anger >= 30) return { mood: "不悦", tone: "tense" };
  if (fear >= 30) return { mood: "不安", tone: "tense" };
  if (warmth >= 72) return { mood: "亲近", tone: "warm" };
  if (warmth >= 58) return { mood: "友善", tone: "warm" };
  if (warmth <= 25) return { mood: "冷淡", tone: "cold" };
  return { mood: "平静", tone: "calm" };
}

export function npcTrustLabel(trust: number): string {
  if (trust >= 80) return "对你深信不疑";
  if (trust >= 62) return "信任你";
  if (trust >= 40) return "态度一般";
  if (trust >= 20) return "有些疏远";
  return "对你戒备";
}

function isPlayer(entity: GraphEntity): boolean {
  const payload = record(entity.payload);
  return payload?.isPlayable === true || payload?.isPlayer === true;
}

export function npcMoodView(graph: MoodGraph | null | undefined, entityKey: string): NpcMoodView | null {
  if (!graph) return null;
  const npc = graph.entities.find((entity) => entity.entityType === "ACTOR" && entity.entityKey === entityKey);
  if (!npc || isPlayer(npc)) return null;
  const payload = record(npc.payload);
  const stateNamespace = record(payload?.npcState);
  const state = stateNamespace ?? record(payload?.emotion);
  const player = graph.entities.find((entity) => entity.entityType === "ACTOR" && isPlayer(entity));
  const relation = player
    ? graph.relations.find((item) => item.relationType === "ACTOR_RELATION" && item.fromEntityId === npc.id && item.toEntityId === player.id)
    : undefined;
  const relationPayload = record(relation?.payload);
  const relationship = record(relationPayload?.npcRelationship) ?? relationPayload;
  const anger = bounded(state, "anger", 0);
  const fear = bounded(state, "fear", 0);
  const warmth = bounded(state, "warmth", 50);
  const trust = bounded(relationship, "trust", 50);
  const affinity = bounded(relationship, "affinity", 50);
  const counter = stateNamespace?.successfulInteractions;
  return {
    entityKey,
    name: npc.name,
    summary: typeof npc.summary === "string" && npc.summary.trim() ? npc.summary.trim() : null,
    anger, fear, warmth, trust, affinity,
    recorded: Boolean(state),
    relationRecorded: Boolean(relation),
    interactions: typeof counter === "number" && Number.isFinite(counter) ? Math.max(0, Math.floor(counter)) : 0,
    ...npcMood(anger, fear, warmth),
    trustLabel: npcTrustLabel(trust),
    lastStimulus: npcStimulusLabel(stateNamespace?.lastStimulus),
  };
}
