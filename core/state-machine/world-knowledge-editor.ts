import type { BranchWorldKnowledgeDto, SaveBranchWorldKnowledgeInput, WorldKnowledgeEntry } from "../../app/tauri/types";

export type WorldKnowledgeScope = { worldbookId: number; branchId: number };
export type WorldKnowledgeDraftEntry = Omit<WorldKnowledgeEntry, "keywords"> & { keywordsText: string };

const positiveId = (value: number) => Number.isSafeInteger(value) && value > 0;
const length = (text: string) => Array.from(text).length;

export function worldKnowledgeMatchesScope(value: WorldKnowledgeScope, scope: WorldKnowledgeScope): boolean {
  return positiveId(scope.worldbookId) && positiveId(scope.branchId)
    && value.worldbookId === scope.worldbookId && value.branchId === scope.branchId;
}

/** A departed scope cannot accept either a load or a save response, even after returning. */
export function createWorldKnowledgeRequestGuard() {
  let epoch = 0;
  return {
    invalidate() { epoch += 1; },
    begin(scope: WorldKnowledgeScope) {
      const current = ++epoch;
      const captured = { ...scope };
      return { isCurrent: (scopeNow: WorldKnowledgeScope) => current === epoch && worldKnowledgeMatchesScope(captured, scopeNow) };
    },
  };
}

export function worldKnowledgeDraft(value: BranchWorldKnowledgeDto): WorldKnowledgeDraftEntry[] {
  return value.entries.map((entry) => ({
    id: entry.id, title: entry.title, content: entry.content, keywordsText: entry.keywords.join("\n"),
    enabled: entry.enabled, activation: entry.activation, audience: entry.audience,
    npcEntityKeys: [...entry.npcEntityKeys], priority: entry.priority,
  }));
}

export function newWorldKnowledgeEntry(id: string): WorldKnowledgeDraftEntry {
  return { id, title: "", content: "", keywordsText: "", enabled: true, activation: "KEYWORD", audience: "PUBLIC", npcEntityKeys: [], priority: 50 };
}

export function worldKnowledgeEntryMatchesSearch(entry: WorldKnowledgeDraftEntry, query: string): boolean {
  const text = query.trim().toLocaleLowerCase();
  return !text || [entry.title, entry.content, entry.keywordsText].some((value) => value.toLocaleLowerCase().includes(text));
}

/** Only the authoring contract is submitted, never a graph, profile or model field. */
export function prepareWorldKnowledgeSave(value: BranchWorldKnowledgeDto, draft: WorldKnowledgeDraftEntry[], scope: WorldKnowledgeScope):
  { ok: true; input: SaveBranchWorldKnowledgeInput } | { ok: false; error: string } {
  const failure = (error: string) => ({ ok: false as const, error });
  if (!worldKnowledgeMatchesScope(value, scope) || typeof value.revision !== "string" || !value.revision.trim()
    || (value.expectedHeadNodeId !== null && !positiveId(value.expectedHeadNodeId))) return failure("当前时间线或设定版本无效，请重新载入。");
  if (value.readOnly !== false) return failure(value.readOnlyReason || "旧知识格式暂不支持编辑，原内容将保留。");
  if (!Array.isArray(draft) || draft.length > 128) return failure("世界知识最多 128 条。");
  if (!Array.isArray(value.npcOptions)) return failure("当前角色列表无效，请重新载入。");
  const npcKeys = new Set(value.npcOptions.map((npc) => npc.entityKey));
  const ids = new Set<string>();
  const entries: WorldKnowledgeEntry[] = [];
  for (const [index, row] of draft.entries()) {
    const label = `第 ${index + 1} 条知识`;
    if (!row || [row.id, row.title, row.content, row.keywordsText].some((text) => typeof text !== "string")) return failure(`${label}格式无效，请重新载入。`);
    const id = row.id.trim(), title = row.title.trim(), content = row.content.trim();
    if (!id || length(id) > 80 || ids.has(id)) return failure(`${label}的标识无效或重复，请删除重复条目后重建。`);
    ids.add(id);
    if (!title || length(title) > 100) return failure(`${label}的标题须为 1–100 字。`);
    if (!content || length(content) > 2000) return failure(`${label}的内容须为 1–2,000 字。`);
    if (typeof row.enabled !== "boolean" || !["ALWAYS", "KEYWORD"].includes(row.activation)
      || !["PUBLIC", "NPC"].includes(row.audience)) return failure(`${label}的启用方式或知情范围无效。`);
    if (!Number.isInteger(row.priority) || row.priority < 0 || row.priority > 100) return failure(`${label}的优先级须为 0–100 的整数。`);
    const original = value.entries.find((entry) => entry.id === id);
    // Existing keywords can contain punctuation. Editing another field must
    // not silently split them into new activation conditions.
    const keywords = original && row.keywordsText === original.keywords.join("\n") ? [...original.keywords]
      : row.keywordsText.split(/[,，\r\n]/u).map((word) => word.trim()).filter(Boolean);
    if (keywords.length > 16 || keywords.some((word) => !word.trim() || length(word) > 64)) return failure(`${label}最多 16 个非空关键词，每个最多 64 字。`);
    const keywordKeys = keywords.map((word) => word.trim().replace(/[A-Z]/gu, (letter) => letter.toLowerCase()));
    if (new Set(keywordKeys).size !== keywords.length) return failure(`${label}含重复关键词，请合并后保存。`);
    if (row.activation === "KEYWORD" && keywords.length === 0) return failure(`${label}至少需要一个关键词，或在高级设置中改为常驻。`);
    if (!Array.isArray(row.npcEntityKeys) || row.npcEntityKeys.some((key) => typeof key !== "string")) return failure(`${label}的知情角色无效。`);
    if (row.audience === "PUBLIC" && row.npcEntityKeys.length !== 0) return failure(`${label}设为公开时不能另指定角色。`);
    if (row.audience === "NPC" && (row.npcEntityKeys.length < 1 || row.npcEntityKeys.length > 16
      || new Set(row.npcEntityKeys).size !== row.npcEntityKeys.length || row.npcEntityKeys.some((key) => !npcKeys.has(key)))) return failure(`${label}须指定 1–16 位此时间线中的角色，且不能重复。`);
    entries.push({ id, title, content, keywords, enabled: row.enabled, activation: row.activation,
      audience: row.audience, npcEntityKeys: [...row.npcEntityKeys], priority: row.priority });
  }
  return { ok: true, input: { worldbookId: value.worldbookId, branchId: value.branchId,
    revision: value.revision, expectedHeadNodeId: value.expectedHeadNodeId, entries } };
}
