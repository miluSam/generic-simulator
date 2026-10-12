import type { BranchNpcProfileDto, BranchNpcProfileFields, InteractionEntity, SaveBranchNpcProfileInput } from "../../app/tauri/types";
import { asRecord } from "./types";

export type NpcProfileScope = { worldbookId: number; branchId: number; entityKey: string };
export type NpcFactDraft = { id: string; originalIndex: number | null; text: string };
export type NpcProfileDraft = Omit<BranchNpcProfileFields, "knownFacts"> & { facts: NpcFactDraft[] };

export function canEditVisibleNpc(entity: InteractionEntity): boolean {
  return entity.entityType === "ACTOR" && asRecord(entity.payload).isPlayable !== true;
}

export function npcProfileMatchesScope(profile: BranchNpcProfileDto, scope: NpcProfileScope): boolean {
  return profile.worldbookId === scope.worldbookId && profile.branchId === scope.branchId && profile.entityKey === scope.entityKey;
}

export function npcProfileDraft(profile: BranchNpcProfileDto): NpcProfileDraft {
  const { personality, speechStyle, agenda, reactivity, forgiveness, knownFacts } = profile.fields;
  return { personality, speechStyle, agenda, reactivity, forgiveness,
    facts: knownFacts.map((text, originalIndex) => ({ id: `original-${originalIndex}`, originalIndex, text })) };
}

export function isLockedNpcFact(profile: BranchNpcProfileDto, fact: NpcFactDraft): boolean {
  return profile.readOnlyFields.includes("knownFacts") || (fact.originalIndex !== null && profile.lockedFactIndices.includes(fact.originalIndex));
}

/** Build only the dedicated field contract; never forward a graph/profile payload. */
export function prepareNpcProfileSave(profile: BranchNpcProfileDto, draft: NpcProfileDraft):
  { ok: true; input: SaveBranchNpcProfileInput } | { ok: false; error: string } {
  const fields: BranchNpcProfileFields = {
    personality: draft.personality.trim(), speechStyle: draft.speechStyle.trim(), agenda: draft.agenda.trim(),
    reactivity: draft.reactivity, forgiveness: draft.forgiveness,
    knownFacts: draft.facts.map((fact) => isLockedNpcFact(profile, fact) ? fact.text : fact.text.trim()),
  };
  const labels = { personality: "人格", speechStyle: "说话风格", agenda: "动机与意图", reactivity: "反应性", forgiveness: "宽容度", knownFacts: "本人知识" };
  for (const key of Object.keys(labels) as (keyof BranchNpcProfileFields)[]) {
    if (profile.readOnlyFields.includes(key)) {
      const value = key === "knownFacts" ? draft.facts.map((fact) => fact.text) : draft[key];
      if (JSON.stringify(value) !== JSON.stringify(profile.fields[key])) return { ok: false, error: `${labels[key]}当前只读，请重新载入原设定。` };
      // Existing complex or oversized fields are placeholders; the backend preserves them.
      Object.assign(fields, { [key]: profile.fields[key] });
    }
  }
  for (const key of ["personality", "speechStyle", "agenda"] as const) {
    if (!profile.readOnlyFields.includes(key) && Array.from(fields[key]).length > 2000) return { ok: false, error: `${labels[key]}最多 2,000 字。` };
  }
  for (const key of ["reactivity", "forgiveness"] as const) {
    if (!profile.readOnlyFields.includes(key) && (!Number.isFinite(fields[key]) || fields[key] < 0 || fields[key] > 1)) return { ok: false, error: `${labels[key]}须为 0 到 1 之间的数值。` };
  }
  if (!profile.readOnlyFields.includes("knownFacts")) {
    if (fields.knownFacts.length > 64) return { ok: false, error: "本人知识最多 64 条。" };
    if (fields.knownFacts.some((fact) => !fact.trim() || /[\r\n]/u.test(fact) || Array.from(fact).length > 512)) return { ok: false, error: "每条知识须为非空单行文字，最多 512 字；空条目请补全或删除。" };
    if (new Set(fields.knownFacts.map((fact) => fact.trim())).size !== fields.knownFacts.length) return { ok: false, error: "本人知识存在重复条目，请合并后保存。" };
    if (profile.lockedFactIndices.some((index) => !fields.knownFacts.includes(profile.fields.knownFacts[index]))) return { ok: false, error: "未完成任务依赖的知识必须原样保留。" };
  }
  if (!profile.revision || profile.worldbookId <= 0 || profile.branchId <= 0 || !profile.entityKey) return { ok: false, error: "当前设定版本无效，请重新载入。" };
  return { ok: true, input: { worldbookId: profile.worldbookId, branchId: profile.branchId, entityKey: profile.entityKey,
    revision: profile.revision, expectedHeadNodeId: profile.expectedHeadNodeId, fields } };
}
