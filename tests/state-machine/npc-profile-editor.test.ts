import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { NpcProfileFieldsEditor } from "@app/components/NpcProfileEditor";
import { canEditVisibleNpc, isLockedNpcFact, npcProfileDraft, npcProfileMatchesScope, prepareNpcProfileSave } from "@core/state-machine/npc-profile-editor";
import type { BranchNpcProfileDto, InteractionEntity } from "../../app/tauri/types";

function profile(): BranchNpcProfileDto {
  return { worldbookId: 3, branchId: 14, worldName: "雾港", branchName: "新的时间线", entityKey: "actor-2", npcName: "叶岚",
    revision: "opaque-revision", expectedHeadNodeId: 66,
    fields: { personality: "谨慎", speechStyle: "短句", agenda: "保护茶馆", reactivity: 0.5, forgiveness: 0.6,
      knownFacts: ["喜欢下雨天", "交接记录在堤岸仓库", "见过早班船"] },
    lockedFactIndices: [1], readOnlyFields: [], readOnlyReasons: [] };
}

describe("branch NPC authoring editor", () => {
  it("keeps an entire required fact when an earlier unrelated row is removed", () => {
    const value = profile(), draft = npcProfileDraft(value);
    expect(isLockedNpcFact(value, draft.facts[1])).toBe(true);
    draft.facts.shift();
    draft.facts.push({ id: "new-0", originalIndex: null, text: "  知道旧邮局的位置  " });
    expect(isLockedNpcFact(value, draft.facts[0])).toBe(true);
    const result = prepareNpcProfileSave(value, draft);
    expect(result.ok).toBe(true);
    if (result.ok) expect(result.input.fields.knownFacts).toEqual(["交接记录在堤岸仓库", "见过早班船", "知道旧邮局的位置"]);
    draft.facts[0].text = "交接记录不在堤岸仓库";
    expect(prepareNpcProfileSave(value, draft)).toMatchObject({ ok: false, error: "未完成任务依赖的知识必须原样保留。" });
    draft.facts.shift();
    expect(prepareNpcProfileSave(value, draft).ok).toBe(false);
  });

  it("submits only authorized fields with the exact branch and revision baseline", () => {
    const value = { ...profile(), hiddenProfile: { secret: "不可泄漏的嵌套秘密" }, npcState: { anger: 90 } };
    const draft = { ...npcProfileDraft(value), personality: "  温和谨慎  ", npcState: { anger: 0 }, secret: "不允许的提案" };
    const result = prepareNpcProfileSave(value, draft);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.input).toEqual({ worldbookId: 3, branchId: 14, entityKey: "actor-2", revision: "opaque-revision", expectedHeadNodeId: 66,
      fields: { ...value.fields, personality: "温和谨慎" } });
    expect(JSON.stringify(result.input)).not.toMatch(/npcState|secret|hiddenProfile|name|anger/);
    expect(value.fields.personality).toBe("谨慎");
  });

  it("preserves whitespace in an existing locked fact but rejects a duplicate after trimming", () => {
    const value = profile(); value.fields.knownFacts[1] = " 交接记录在堤岸仓库 ";
    const draft = npcProfileDraft(value);
    draft.personality = "温和";
    const saved = prepareNpcProfileSave(value, draft);
    expect(saved.ok && saved.input.fields.knownFacts[1]).toBe(" 交接记录在堤岸仓库 ");
    draft.facts.push({ id: "new-0", originalIndex: null, text: "交接记录在堤岸仓库" });
    expect(prepareNpcProfileSave(value, draft)).toMatchObject({ ok: false, error: "本人知识存在重复条目，请合并后保存。" });
  });

  it("preserves read-only complex placeholders and never renders nested secrets", () => {
    const value = { ...profile(), hiddenProfile: { agenda: { secret: "不可泄漏的嵌套秘密" } } };
    value.fields.agenda = ""; value.fields.knownFacts = [];
    value.readOnlyFields = ["agenda", "knownFacts"]; value.lockedFactIndices = [];
    value.readOnlyReasons = ["当前知识为复杂结构，仅保留不可编辑。"];
    const draft = npcProfileDraft(value);
    draft.personality = "细心";
    expect(prepareNpcProfileSave(value, draft).ok).toBe(true);
    const html = renderToStaticMarkup(createElement(NpcProfileFieldsEditor, { profile: value, draft, disabled: false, onChange: () => {}, onAddFact: () => {} }));
    expect(html).toContain("保留原设定");
    expect(html).toContain("当前知识为复杂结构");
    expect(html).not.toContain("添加一条知识");
    expect(html).not.toContain("不可泄漏的嵌套秘密");
    draft.agenda = "覆盖复杂议程";
    expect(prepareNpcProfileSave(value, draft).ok).toBe(false);
    draft.agenda = "";
    draft.facts.push({ id: "new-0", originalIndex: null, text: "覆盖知识结构" });
    expect(prepareNpcProfileSave(value, draft).ok).toBe(false);
  });

  it("shows required facts as read-only without offering a delete action", () => {
    const value = profile();
    const html = renderToStaticMarkup(createElement(NpcProfileFieldsEditor, { profile: value, draft: npcProfileDraft(value), disabled: false,
      onChange: () => {}, onAddFact: () => {} }));
    expect(html).toContain("交接记录在堤岸仓库");
    expect(html).toContain("未完成任务依赖这条完整知识");
    expect(html).toContain('aria-label="删除知识 1"');
    expect(html).not.toContain('aria-label="删除知识 2"');
    expect(html).toMatch(/<textarea id="npc-fact-original-1"[^>]*readonly=""/u);
  });

  it("rejects blank, multiline, duplicate or oversized knowledge and non-finite traits", () => {
    const value = profile();
    for (const invalid of [" ", "上下\n两行", "  见过早班船  ", "𠮷".repeat(513)]) {
      const draft = npcProfileDraft(value);
      draft.facts[0].text = invalid;
      expect(prepareNpcProfileSave(value, draft).ok).toBe(false);
    }
    const unicode = npcProfileDraft(value);
    unicode.facts[0].text = "𠮷".repeat(512);
    expect(prepareNpcProfileSave(value, unicode).ok).toBe(true);
    for (const invalid of [Number.NaN, Number.POSITIVE_INFINITY, -0.1, 1.1]) {
      const draft = npcProfileDraft(value); draft.reactivity = invalid;
      expect(prepareNpcProfileSave(value, draft).ok).toBe(false);
    }
    const oversized = npcProfileDraft(value); oversized.personality = "人".repeat(2001);
    expect(prepareNpcProfileSave(value, oversized).ok).toBe(false);
    const tooMany = npcProfileDraft(value);
    while (tooMany.facts.length < 65) tooMany.facts.push({ id: `new-${tooMany.facts.length}`, originalIndex: null, text: `第${tooMany.facts.length}条` });
    expect(prepareNpcProfileSave(value, tooMany).ok).toBe(false);
  });

  it("rejects cross-world, cross-branch and different-NPC responses and omits players", () => {
    const value = profile(), scope = { worldbookId: 3, branchId: 14, entityKey: "actor-2" };
    expect(npcProfileMatchesScope(value, scope)).toBe(true);
    expect(npcProfileMatchesScope(value, { ...scope, worldbookId: 4 })).toBe(false);
    expect(npcProfileMatchesScope(value, { ...scope, branchId: 15 })).toBe(false);
    expect(npcProfileMatchesScope(value, { ...scope, entityKey: "actor-3" })).toBe(false);
    const npc: InteractionEntity = { entityType: "ACTOR", entityKey: "actor-2", name: "叶岚", status: "ACTIVE", summary: null, payload: { isPlayable: false } };
    expect(canEditVisibleNpc(npc)).toBe(true);
    expect(canEditVisibleNpc({ ...npc, payload: { isPlayable: true } })).toBe(false);
    expect(canEditVisibleNpc({ ...npc, entityType: "LOCATION" })).toBe(false);
    expect(prepareNpcProfileSave({ ...value, revision: "" }, npcProfileDraft(value)).ok).toBe(false);
  });
});
