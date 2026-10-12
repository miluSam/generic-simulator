import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { WorldKnowledgeFieldsEditor } from "@app/components/WorldKnowledgeEditor";
import { createWorldKnowledgeRequestGuard, newWorldKnowledgeEntry, prepareWorldKnowledgeSave,
  worldKnowledgeDraft, worldKnowledgeEntryMatchesSearch, worldKnowledgeMatchesScope,
  type WorldKnowledgeDraftEntry } from "@core/state-machine/world-knowledge-editor";
import type { BranchWorldKnowledgeDto } from "../../app/tauri/types";

const scope = { worldbookId: 13, branchId: 29 };
function knowledge(): BranchWorldKnowledgeDto {
  return { ...scope, worldName: "赤砂温室", branchName: "主时间线", revision: "opaque-revision", expectedHeadNodeId: 124,
    entries: [{ id: "ferry", title: "渡船班次", content: "晨间渡船在七点出发。", keywords: ["渡船", "班次"],
      enabled: true, activation: "KEYWORD", audience: "PUBLIC", npcEntityKeys: [], priority: 50 }],
    npcOptions: [{ entityKey: "actor-1", name: "安朵" }, { entityKey: "actor-2", name: "唐岑" }],
    readOnly: false, readOnlyReason: null };
}
const draft = () => worldKnowledgeDraft(knowledge());

describe("branch world knowledge authoring", () => {
  it("creates a disabled-until-complete keyword entry without inventing authored content", () => {
    const entry = newWorldKnowledgeEntry("new-id");
    expect(entry).toMatchObject({ id: "new-id", title: "", content: "", keywordsText: "", enabled: true,
      activation: "KEYWORD", audience: "PUBLIC", npcEntityKeys: [], priority: 50 });
    expect(prepareWorldKnowledgeSave(knowledge(), [entry], scope).ok).toBe(false);
  });

  it("serializes only the knowledge contract and preserves the exact scope and revision", () => {
    const value = { ...knowledge(), profile: { secret: "not submitted" }, state: { oxygen: 100 } };
    const rows = draft();
    rows[0] = { ...rows[0], title: "  渡船班次  ", content: "  晨间渡船在七点出发。  ", keywordsText: " 渡船，班次\n码头 ",
      enabled: false, priority: 0, secret: "not submitted" } as WorldKnowledgeDraftEntry;
    const result = prepareWorldKnowledgeSave(value, rows, scope);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(Object.keys(result.input).sort()).toEqual(["branchId", "entries", "expectedHeadNodeId", "revision", "worldbookId"]);
    expect(result.input).toMatchObject({ ...scope, revision: "opaque-revision", expectedHeadNodeId: 124 });
    expect(result.input.entries[0]).toEqual({ id: "ferry", title: "渡船班次", content: "晨间渡船在七点出发。",
      keywords: ["渡船", "班次", "码头"], enabled: false, priority: 0, activation: "KEYWORD", audience: "PUBLIC", npcEntityKeys: [] });
    expect(JSON.stringify(result.input)).not.toContain("not submitted");
    expect(value.entries[0].enabled).toBe(true);
  });

  it("does not flatten or replace a readonly legacy payload, including an empty display", () => {
    const value = { ...knowledge(), entries: [], readOnly: true, readOnlyReason: "旧知识结构不能编辑" };
    expect(prepareWorldKnowledgeSave(value, [], scope)).toEqual({ ok: false, error: "旧知识结构不能编辑" });
    expect(prepareWorldKnowledgeSave(value, draft(), scope).ok).toBe(false);
    expect(prepareWorldKnowledgeSave(knowledge(), [], scope).ok).toBe(true);
  });

  it("preserves an existing punctuated keyword when editing another field", () => {
    const value = knowledge();
    value.entries[0].keywords = ["风向，潮汐", "早班\n晚班"];
    const rows = worldKnowledgeDraft(value);
    rows[0].title = "新的标题";
    const result = prepareWorldKnowledgeSave(value, rows, scope);
    expect(result.ok).toBe(true);
    if (result.ok) expect(result.input.entries[0].keywords).toEqual(["风向，潮汐", "早班\n晚班"]);
  });

  it("rejects cross-world, cross-branch and missing revision/head baselines", () => {
    const value = knowledge();
    expect(worldKnowledgeMatchesScope(value, scope)).toBe(true);
    for (const wrong of [{ worldbookId: 14, branchId: 29 }, { worldbookId: 13, branchId: 30 }, { worldbookId: 13, branchId: 0 }]) {
      expect(worldKnowledgeMatchesScope(value, wrong)).toBe(false);
      expect(prepareWorldKnowledgeSave(value, draft(), wrong).ok).toBe(false);
    }
    for (const baseline of [{ revision: " " }, { expectedHeadNodeId: 0 }, { expectedHeadNodeId: Number.NaN }]) {
      expect(prepareWorldKnowledgeSave({ ...value, ...baseline }, draft(), scope).ok).toBe(false);
    }
    expect(prepareWorldKnowledgeSave({ ...value, expectedHeadNodeId: null }, draft(), scope).ok).toBe(true);
  });

  it("discards a late read or save when leaving, switching and returning to the same scope", () => {
    const gate = createWorldKnowledgeRequestGuard();
    const read = gate.begin(scope);
    expect(read.isCurrent(scope)).toBe(true);
    expect(read.isCurrent({ ...scope, branchId: 30 })).toBe(false);
    const save = gate.begin(scope);
    expect(read.isCurrent(scope)).toBe(false);
    expect(save.isCurrent(scope)).toBe(true);
    gate.invalidate();
    expect(save.isCurrent(scope)).toBe(false);
    const nextRead = gate.begin(scope);
    expect(save.isCurrent(scope)).toBe(false);
    expect(nextRead.isCurrent(scope)).toBe(true);
  });

  it("uses codepoint limits for id/title/content and never silently truncates", () => {
    const rows = draft();
    rows[0] = { ...rows[0], id: "界".repeat(80), title: "🌙".repeat(100), content: "🌙".repeat(2000) };
    expect(prepareWorldKnowledgeSave(knowledge(), rows, scope).ok).toBe(true);
    for (const patch of [{ id: "界".repeat(81) }, { title: "🌙".repeat(101) }, { content: "🌙".repeat(2001) },
      { id: " " }, { title: "\n" }, { content: " " }]) {
      expect(prepareWorldKnowledgeSave(knowledge(), [{ ...rows[0], ...patch }], scope).ok).toBe(false);
    }
  });

  it("rejects unknown enum/boolean values and noninteger priorities", () => {
    for (const patch of [{ activation: "AUTO" }, { audience: "SECRET" }, { enabled: "true" },
      { priority: -1 }, { priority: 101 }, { priority: 0.5 }, { priority: Number.NaN }, { priority: Infinity }]) {
      expect(prepareWorldKnowledgeSave(knowledge(), [{ ...draft()[0], ...patch } as WorldKnowledgeDraftEntry], scope).ok).toBe(false);
    }
  });

  it("checks keyword limits and requires one keyword even for a disabled keyword entry", () => {
    for (const keywordsText of ["", " ,，\n ", "词".repeat(65), Array.from({ length: 17 }, (_, i) => `词${i}`).join(","), "渡船,渡船", "Mars, mars"]) {
      expect(prepareWorldKnowledgeSave(knowledge(), [{ ...draft()[0], enabled: false, keywordsText }], scope).ok).toBe(false);
    }
    expect(prepareWorldKnowledgeSave(knowledge(), [{ ...draft()[0], keywordsText: "🌙".repeat(64) }], scope).ok).toBe(true);
    expect(prepareWorldKnowledgeSave(knowledge(), [{ ...draft()[0], activation: "ALWAYS", keywordsText: "" }], scope).ok).toBe(true);
  });

  it("rejects duplicate ids and oversized collections without mutating the draft", () => {
    const row = draft()[0];
    expect(prepareWorldKnowledgeSave(knowledge(), [row, { ...row, id: " ferry " }], scope).ok).toBe(false);
    const entries = Array.from({ length: 128 }, (_, i) => ({ ...row, id: `entry-${i}`, npcEntityKeys: [] }));
    expect(prepareWorldKnowledgeSave(knowledge(), entries, scope).ok).toBe(true);
    entries.push({ ...row, id: "extra", npcEntityKeys: [] });
    expect(prepareWorldKnowledgeSave(knowledge(), entries, scope).ok).toBe(false);
    expect(entries).toHaveLength(129);
  });

  it("keeps public knowledge untargeted and private knowledge limited to existing NPCs", () => {
    const row = draft()[0];
    expect(prepareWorldKnowledgeSave(knowledge(), [{ ...row, npcEntityKeys: ["actor-1"] }], scope).ok).toBe(false);
    for (const npcEntityKeys of [[], ["actor-other-branch"], ["actor-1", "actor-1"], [" actor-1 "]]) {
      expect(prepareWorldKnowledgeSave(knowledge(), [{ ...row, audience: "NPC", npcEntityKeys }], scope).ok).toBe(false);
    }
    const result = prepareWorldKnowledgeSave(knowledge(), [{ ...row, audience: "NPC", npcEntityKeys: ["actor-2"] }], scope);
    expect(result.ok).toBe(true);
    if (result.ok) expect(result.input.entries[0].npcEntityKeys).toEqual(["actor-2"]);
    const npcs = Array.from({ length: 17 }, (_, i) => ({ entityKey: `npc-${i}`, name: `角色${i}` }));
    expect(prepareWorldKnowledgeSave({ ...knowledge(), npcOptions: npcs }, [{ ...row, audience: "NPC", npcEntityKeys: npcs.map((npc) => npc.entityKey) }], scope).ok).toBe(false);
  });

  it("searches local titles, content and keywords while preserving disabled entries", () => {
    const row = { ...draft()[0], enabled: false, keywordsText: "Ferry,班次" };
    expect(worldKnowledgeEntryMatchesSearch(row, " 渡船班次 ")).toBe(true);
    expect(worldKnowledgeEntryMatchesSearch(row, "七点")).toBe(true);
    expect(worldKnowledgeEntryMatchesSearch(row, "ferry")).toBe(true);
    expect(worldKnowledgeEntryMatchesSearch(row, " 不存在 ")).toBe(false);
    expect(worldKnowledgeEntryMatchesSearch(row, " ")).toBe(true);
  });

  it("renders only the field contract with accessible labels and disabled readonly controls", () => {
    const entry = { ...draft()[0], audience: "NPC", npcEntityKeys: ["actor-1"], secret: "不要展示原始字段" } as WorldKnowledgeDraftEntry;
    const markup = renderToStaticMarkup(createElement(WorldKnowledgeFieldsEditor, {
      entry, npcOptions: knowledge().npcOptions, disabled: true, onChange: () => {}, onDelete: () => {},
    }));
    for (const label of ["知识标题", "知识内容", "知识关键词", "知识知情范围", "高级设置", "安朵", "唐岑"]) expect(markup).toContain(label);
    expect(markup).toContain("disabled");
    expect(markup).not.toContain("不要展示原始字段");
    expect(markup).not.toContain("<form");
  });
});
