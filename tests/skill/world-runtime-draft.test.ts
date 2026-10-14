import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { blueprintFields, confirmedRuntimeVersion, displayedWorldVersion, isEligibleStageDraft, parseBlueprintFields, prepareStageDesignInput, readEligibleStageDrafts, resolveStageSelection, type StageDraftReadSnapshot } from "@core/skill/world-runtime-draft";
import { prepareContinuationRevision } from "@core/state-machine/story-continuation-revision";
import { WorldRuntimeDraftEditor } from "@app/components/WorldRuntimeDraftEditor";
import { ContinuationStageChoice } from "@app/components/ContinuationStageChoice";
import { StoryContinuationRevisionCard } from "@app/components/StoryContinuationRevisionPanel";
import type { WorldRuntimeDraftDetail, WorldSkillBlueprint, WorldbookVersionSummary, StoryContinuationRevisionDto } from "@app/tauri/types";

const blueprint: WorldSkillBlueprint = {
  version: 1, name: "地下档案室", experience: "用有限照明比对旧档案",
  narrativeGuidance: ["保留材料原话"], npcGuidance: ["未知不等于不存在"], progressionGuidance: ["不重复已获线索"], stageDirections: ["下一段开放地下室"],
  actionTemplates: [{ id: "inspect", costs: [{ resource: "lamp", amount: 2 }] }],
  payloadSchema: { ACTOR: { attributes: [{ key: "lamp", type: "number", default: 20 }] } },
};
const draft: WorldRuntimeDraftDetail = { worldbookId: 3, worldbookVersionId: 13, versionNumber: 2,
  sourceVersionId: 12, isRuntimeDraft: true, isMutable: true, blueprint };
const version = (id: number, sourceType = "RUNTIME_DRAFT", worldbookId = 3): WorldbookVersionSummary => ({
  id, worldbookId, sourceType, worldbookName: "档案室", versionNumber: id - 11, versionName: "阶段",
  summary: null, playableActorName: null, moduleCount: 0, updatedAt: null,
});

describe("stage draft editing and adoption", () => {
  it("preserves mechanical rules when ordinary guidance changes and rejects invalid JSON without changing input", () => {
    const fields = blueprintFields(blueprint);
    fields.stageDirections = "先进入地下室\n再调查旧登记簿";
    expect(parseBlueprintFields(fields)).toMatchObject({ actionTemplates: blueprint.actionTemplates, payloadSchema: blueprint.payloadSchema,
      stageDirections: ["先进入地下室", "再调查旧登记簿"] });
    fields.actionTemplates = "{invalid";
    const captured = { ...fields };
    expect(() => parseBlueprintFields(fields)).toThrow("JSON");
    expect(fields).toEqual(captured);
    expect(() => parseBlueprintFields({ ...captured, actionTemplates: "{}" })).toThrow("数组");
    expect(() => parseBlueprintFields({ ...captured, actionTemplates: "[]", payloadSchema: "[]" })).toThrow("对象");
  });

  it("only offers unused direct children of the exact current world version", () => {
    expect(isEligibleStageDraft(draft, 3, 12)).toBe(true);
    for (const other of [{ ...draft, worldbookId: 7 }, { ...draft, sourceVersionId: 11 }, { ...draft, isMutable: false },
      { ...draft, isRuntimeDraft: false }, { ...draft, worldbookVersionId: 12 }]) expect(isEligibleStageDraft(other, 3, 12)).toBe(false);
    expect(isEligibleStageDraft(draft, 3, null)).toBe(false);
  });

  it("allows an optional bounded design direction and includes current unsaved edits without changing the fields", () => {
    const fields = { ...blueprintFields(blueprint), experience: "未保存的照明管理设想" };
    const before = { ...fields };
    expect(prepareStageDesignInput(fields, "  进入地下室  ")).toEqual({ direction: "进入地下室", currentBlueprint: {
      ...blueprint, experience: "未保存的照明管理设想",
    } });
    expect(prepareStageDesignInput(fields, "   ").direction).toBe("");
    expect(() => prepareStageDesignInput(fields, "字".repeat(1001))).toThrow("1000");
    expect(() => prepareStageDesignInput({ ...fields, actionTemplates: "invalid" }, "新地区")).toThrow("JSON");
    expect(fields).toEqual(before);
  });

  it("offers optional paid design separately from explicit zero-model save and never generates on render", () => {
    const onGenerate = vi.fn(), onSave = vi.fn();
    const html = renderToStaticMarkup(createElement(WorldRuntimeDraftEditor, { draft, disabled: false, onSave, onGenerate }));
    expect(html).toContain("让 AI 设计阶段玩法（可选）");
    expect(html).toContain("可能产生费用"); expect(html).toContain("未保存预案");
    expect(html).toContain("保存阶段玩法（不调用模型）");
    expect(html).not.toMatch(/<details[^>]*\sopen/u);
    expect(onGenerate).not.toHaveBeenCalled(); expect(onSave).not.toHaveBeenCalled();
    const frozen = renderToStaticMarkup(createElement(WorldRuntimeDraftEditor, { draft: { ...draft, isMutable: false }, disabled: false, onSave, onGenerate }));
    expect(frozen).not.toContain("AI 设计阶段玩法");
  });

  it("does not present the newest unused draft as the running world", () => {
    const versions = [version(14), version(13), version(12, "AUTHORED")];
    expect(displayedWorldVersion(versions, 3)?.id).toBe(12);
    expect(displayedWorldVersion(versions, 3, 13)?.id).toBe(13);
    expect(displayedWorldVersion(versions, 3, 99)).toBeNull();
    expect(displayedWorldVersion(versions, 7)).toBeNull();
  });

  it("reads only same-world draft candidates, rejects wrong results and reports partial read failures", async () => {
    const read = vi.fn(async ({ worldbookVersionId }: { worldbookVersionId: number }) => {
      if (worldbookVersionId === 14) throw new Error("offline");
      return worldbookVersionId === 15 ? { ...draft, worldbookVersionId: 999 } : draft;
    });
    const result = await readEligibleStageDrafts(read, [version(12, "AUTHORED"), version(13), version(14), version(15), version(16, "RUNTIME_DRAFT", 8)], 3, 12, () => true);
    expect(read.mock.calls.map(([input]) => input.worldbookVersionId)).toEqual([13, 14, 15]);
    expect(result).toEqual({ drafts: [draft], failed: true });
  });

  it("discards a delayed read after leaving its scope and never starts an invalidated read", async () => {
    let resolve!: (value: WorldRuntimeDraftDetail) => void;
    let current = true;
    const read = vi.fn(() => new Promise<WorldRuntimeDraftDetail>(done => { resolve = done; }));
    const result = readEligibleStageDrafts(read, [version(13)], 3, 12, () => current);
    current = false; resolve(draft);
    expect(await result).toBeNull();
    expect(await readEligibleStageDrafts(read, [version(13)], 3, 12, () => false)).toBeNull();
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("shows ordinary text fields, folded rules and explicit zero-model save without auto saving", () => {
    const onSave = vi.fn();
    const html = renderToStaticMarkup(createElement(WorldRuntimeDraftEditor, { draft, disabled: false, onSave }));
    expect(html).toContain("体验目标"); expect(html).toContain("写作与阶段指导");
    expect(html).toContain("保存阶段玩法（不调用模型）");
    expect(html).toContain("不会切换当前分支");
    expect(html).not.toMatch(/<details[^>]*\sopen/u);
    expect(onSave).not.toHaveBeenCalled();
    const frozen = renderToStaticMarkup(createElement(WorldRuntimeDraftEditor, { draft: { ...draft, isMutable: false }, disabled: false, onSave }));
    expect(frozen).not.toContain("保存阶段玩法（不调用模型）");
    expect(frozen).toContain("地下档案室"); expect(frozen).toContain('readonly=""');
  });

  it("defaults continuation to unchanged gameplay without selecting a stage or calling a model", () => {
    const onSelect = vi.fn();
    const html = renderToStaticMarkup(createElement(ContinuationStageChoice, {
      worldbookId: 3, currentVersionId: 12, scopeKey: "3:5:12:50", versions: [version(13)], disabled: false, selected: null, onSelect, onRead: vi.fn(),
    }));
    expect(html).toContain('value="" selected=""');
    expect(html).toContain("沿用当前玩法"); expect(html).not.toContain('value="13"');
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("blocks a selected stage immediately on a refreshed list and requires the exact freshly read draft", () => {
    const versions = [version(13)];
    const read: StageDraftReadSnapshot = { scopeKey: "3:5:12:50", versions, status: "ready", drafts: [draft] };
    const resolve = (snapshot: StageDraftReadSnapshot | null, list = versions) => resolveStageSelection(draft, snapshot, read.scopeKey, list, 3, 12);
    expect(resolve(read)).toEqual({ status: "ready", draft });
    expect(resolve(read, [...versions])).toEqual({ status: "checking", draft: null });
    expect(resolve(null)).toEqual({ status: "checking", draft: null });
    expect(resolve({ ...read, status: "loading" })).toEqual({ status: "checking", draft: null });
    expect(resolve({ ...read, drafts: [] })).toEqual({ status: "invalid", draft: null });
    expect(resolve({ ...read, drafts: [{ ...draft, isMutable: false }] })).toEqual({ status: "invalid", draft: null });
    expect(resolveStageSelection(draft, read, read.scopeKey, versions, 3, null)).toEqual({ status: "invalid", draft: null });
    expect(resolveStageSelection(draft, read, read.scopeKey, versions, 3, 99)).toEqual({ status: "invalid", draft: null });
    const edited = { ...draft, blueprint: { ...blueprint, experience: "新增照明玩法" } };
    expect(resolve({ ...read, drafts: [edited] })).toEqual({ status: "invalid", draft: null });
    expect(resolveStageSelection(edited, { ...read, drafts: [edited] }, read.scopeKey, versions, 3, 12)).toEqual({ status: "ready", draft: edited });
    expect(resolveStageSelection(null, null, read.scopeKey, versions, 3, 12)).toEqual({ status: "none", draft: null });
  });

  it("keeps an unconfirmed choice visibly distinct from default gameplay even when busy", () => {
    const onSelect = vi.fn(), onRead = vi.fn();
    const html = renderToStaticMarkup(createElement(ContinuationStageChoice, {
      worldbookId: 3, currentVersionId: 12, scopeKey: "3:5:12:50", versions: [version(13)], disabled: true,
      selected: draft, onSelect, onRead,
    }));
    expect(html).toContain('value="unconfirmed" disabled="" selected=""');
    expect(html).not.toContain('value="" selected=""');
    expect(html).toContain("正在重新确认所选阶段玩法");
    expect(onSelect).not.toHaveBeenCalled(); expect(onRead).not.toHaveBeenCalled();
  });

  it("takes the current version only from the confirmed branch actor projection", () => {
    const actor = { display: { worldbookId: 3, branchId: 5, worldbookVersionId: 12,
      name: "调查员", role: "", attributes: [], inventorySource: "CURRENT", items: [], warnings: [] } };
    expect(confirmedRuntimeVersion(actor, { worldbookId: 3, branchId: 5 })).toBe(12);
    expect(confirmedRuntimeVersion(actor, null)).toBeNull();
    expect(confirmedRuntimeVersion(actor, { worldbookId: 3, branchId: 6 })).toBeNull();
    expect(confirmedRuntimeVersion(actor, { worldbookId: 4, branchId: 5 })).toBeNull();
  });

  it("a failed stage revision uses its receipt target and does not silently adopt a different picker selection", () => {
    const view = { worldbookId: 3, branchId: 5, headNodeId: 50, sceneVersion: 2 };
    const candidate: StoryContinuationRevisionDto = { reviewCallId: 70, worldbookId: 3, branchId: 5,
      worldbookVersionId: 13, sourceNodeId: 50, canRevise: true, issueCodes: [], createdAt: "" };
    expect(prepareContinuationRevision(candidate, view, view, "保留方向", 12)).toMatchObject({
      mode: "CONTINUE_STORY", continuationRevisionCallId: 70, continuationWorldbookVersionId: 13,
    });
    expect(prepareContinuationRevision(candidate, view, view, "", 13)).not.toHaveProperty("continuationWorldbookVersionId");
    expect(prepareContinuationRevision(candidate, view, view, "", null)).toBeNull();
    const html = renderToStaticMarkup(createElement(StoryContinuationRevisionCard, { candidate, disabled: false,
      currentWorldbookVersionId: 12, onRevise: vi.fn() }));
    expect(html).not.toContain("版本 ID"); expect(html).toContain("成功保存后才切换");
  });
});
