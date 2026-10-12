import { describe, expect, it, vi } from "vitest";
import type { WorldSkillModuleDetail, WorldSkillSummary } from "@app/tauri/types";
import { defaultWorldRuntimeModules, fillMissingWorldRuntime, inspectWorldRuntime, updateRuntimeBusyLease, type WorldRuntimeReadiness } from "@core/skill/world-runtime-bootstrap";

function detail(key: string, overrides: Partial<WorldSkillModuleDetail> = {}): WorldSkillModuleDetail {
  return { id: defaultWorldRuntimeModules.findIndex((module) => module.key === key) + 1, packId: 1,
    worldbookVersionId: 12, moduleKey: key, moduleStatus: "PUBLISHED", packStatus: "PUBLISHED", activeVersion: 1,
    worldbookName: "山岚书店", worldbookVersionName: "初版", worldbookVersionNumber: 1,
    versions: [{ id: 101, version: 1, systemPrompt: null, userPrompt: "prompt", inputParams: null, params: null,
      outputSchema: null, selectedModelId: null, selectedModelName: null, generatedFromMetaSkillKey: null,
      generatedFromMetaSkillVersion: null, generationError: null, isPublished: true, updatedAt: null }], ...overrides };
}
function summary(module: WorldSkillModuleDetail): WorldSkillSummary {
  const { versions: _versions, ...fields } = module;
  return { ...fields, selectedModelName: null, generatedFromMetaSkillKey: null, updatedAt: null };
}
function readyDetails() { return defaultWorldRuntimeModules.map((module) => detail(module.key)); }
function apiFixture(details: WorldSkillModuleDetail[]) {
  return {
    listWorldSkillModules: vi.fn(async () => details.map(summary)),
    getWorldSkillModuleDetail: vi.fn(async (id: number) => {
      const found = details.find((module) => module.id === id);
      if (!found) throw new Error("不存在");
      return found;
    }),
    generateWorldSkillModule: vi.fn(async (input: { worldbookVersionId: number; moduleKey: string; force: boolean }) =>
      detail(input.moduleKey, { worldbookVersionId: input.worldbookVersionId })),
  };
}

describe("world runtime preparation", () => {
  it("only releases the matching preparation lock, including after returning to the same version", () => {
    const oldRun = { scopeKey: "settings:12", worldbookVersionId: 12, owner: Symbol("old") };
    const newRun = { ...oldRun, owner: Symbol("new") };
    const otherScope = { ...oldRun, scopeKey: "settings:99", worldbookVersionId: 99 };
    const locked = updateRuntimeBusyLease(null, { ...newRun, busy: true }, "settings:12", 12);
    expect(locked).not.toBeNull();
    expect(updateRuntimeBusyLease(locked, { ...oldRun, busy: false }, "settings:12", 12)).toBe(locked);
    expect(updateRuntimeBusyLease(locked, { ...otherScope, busy: false }, "settings:12", 12)).toBe(locked);
    expect(updateRuntimeBusyLease(locked, { ...otherScope, busy: true }, "settings:12", 12)).toBe(locked);
    expect(updateRuntimeBusyLease(locked, { ...newRun, busy: false }, "settings:12", 12)).toBeNull();
    expect(updateRuntimeBusyLease(null, { ...oldRun, busy: false }, "settings:12", 12)).toBeNull();
  });

  it("keeps published versions even with a newer draft, and only fills required keys of the fixed version", async () => {
    const details = readyDetails();
    details[0].moduleStatus = "DRAFT";
    details[0].versions.unshift({ ...details[0].versions[0], id: 102, version: 2, isPublished: false });
    const missing = details.pop()!;
    details.push(detail(missing.moduleKey, { id: 80, worldbookVersionId: 99 }), detail("NPC_DIALOGUE", { id: 81, versions: [] }));
    const api = apiFixture(details);
    const report = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(api.generateWorldSkillModule.mock.calls).toEqual([[{ worldbookVersionId: 12, moduleKey: missing.moduleKey, force: false }]]);
    expect(report.modules.every((module) => module.state === "READY")).toBe(true);
    expect(api.getWorldSkillModuleDetail.mock.calls.flat()).not.toContain(80);
    expect(api.getWorldSkillModuleDetail.mock.calls.flat()).not.toContain(81);
  });

  it("does not pay to regenerate a published version whose pack is disabled", async () => {
    const details = readyDetails(); details[2].packStatus = "DRAFT";
    const api = apiFixture(details);
    const report = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(report.modules[2]).toMatchObject({ state: "UNAVAILABLE", error: expect.stringContaining("尚未启用") });
    expect(api.generateWorldSkillModule).not.toHaveBeenCalled();
  });

  it("distinguishes a failed publication read from a missing module", async () => {
    const api = apiFixture(readyDetails());
    api.getWorldSkillModuleDetail.mockRejectedValueOnce(new Error("读取失败"));
    const report = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(report.modules[0]).toMatchObject({ state: "UNAVAILABLE", error: "检查失败：读取失败" });
    expect(api.generateWorldSkillModule).not.toHaveBeenCalled();
    api.listWorldSkillModules.mockRejectedValueOnce(new Error("连接已关闭"));
    const unavailable = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(unavailable.modules.every((module) => module.state === "UNAVAILABLE")).toBe(true);
    expect(api.generateWorldSkillModule).not.toHaveBeenCalled();
  });

  it("never retries an ambiguous failure; a new manual run checks publication again", async () => {
    const details = readyDetails(); const missing = details.pop()!;
    const api = apiFixture(details);
    api.generateWorldSkillModule.mockImplementationOnce(async () => {
      details.push(missing); // Server committed, but the client did not receive confirmation.
      throw new Error("响应中断");
    });
    const first = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(first.modules.at(-1)).toMatchObject({ state: "FAILED", error: "响应中断" });
    expect(api.generateWorldSkillModule).toHaveBeenCalledTimes(1);
    const second = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(second.modules.every((module) => module.state === "READY")).toBe(true);
    expect(api.generateWorldSkillModule).toHaveBeenCalledTimes(1);
    expect(api.listWorldSkillModules).toHaveBeenCalledTimes(2);
  });

  it("stops queued work and late progress after leaving, keeping in-flight calls on their original version", async () => {
    const api = apiFixture([]);
    let current = true;
    let started!: () => void;
    const bothStarted = new Promise<void>((resolve) => { started = resolve; });
    const pending: Array<() => void> = [];
    api.generateWorldSkillModule.mockImplementation((input) => new Promise((resolve) => {
      pending.push(() => resolve(detail(input.moduleKey, { worldbookVersionId: input.worldbookVersionId })));
      if (pending.length === 2) started();
    }));
    const progress: WorldRuntimeReadiness[] = [];
    const result = fillMissingWorldRuntime(api, 12, { isCurrent: () => current, onProgress: (report) => progress.push(report) });
    await bothStarted;
    expect(api.generateWorldSkillModule).toHaveBeenCalledTimes(2);
    current = false;
    const lastProgressCount = progress.length;
    pending.forEach((finish) => finish());
    expect((await result).stopped).toBe(true);
    expect(progress).toHaveLength(lastProgressCount);
    expect(api.generateWorldSkillModule).toHaveBeenCalledTimes(2);
    expect(api.generateWorldSkillModule.mock.calls.every(([input]) => input.worldbookVersionId === 12 && input.force === false)).toBe(true);
    expect(progress[0].modules.every((module) => module.state === "MISSING")).toBe(true); // immutable progress snapshots
  });

  it("does not dispatch work after an outdated inventory read or with an unknown version", async () => {
    const api = apiFixture([]);
    let current = true;
    api.listWorldSkillModules.mockImplementationOnce(async () => { current = false; return []; });
    expect((await fillMissingWorldRuntime(api, 12, { isCurrent: () => current })).stopped).toBe(true);
    expect(api.generateWorldSkillModule).not.toHaveBeenCalled();
    expect(api.getWorldSkillModuleDetail).not.toHaveBeenCalled();
    api.listWorldSkillModules.mockClear();
    expect((await inspectWorldRuntime(api, 0)).modules.every((module) => module.state === "UNAVAILABLE")).toBe(true);
    expect(api.listWorldSkillModules).not.toHaveBeenCalled();
  });

  it("blocks duplicate modules and mismatched detail scope without treating them as missing", async () => {
    const details = readyDetails();
    details.push({ ...details[0], id: 70 });
    const api = apiFixture(details);
    api.getWorldSkillModuleDetail.mockImplementation(async (id) => {
      const found = details.find((module) => module.id === id)!;
      return id === 2 ? { ...found, worldbookVersionId: 99 } : found;
    });
    const report = await fillMissingWorldRuntime(api, 12, { isCurrent: () => true });
    expect(report.modules[0].state).toBe("UNAVAILABLE");
    expect(report.modules[1].state).toBe("UNAVAILABLE");
    expect(api.generateWorldSkillModule).not.toHaveBeenCalled();
  });

  it("requires the generation response to confirm publication in the requested scope", async () => {
    const details = readyDetails(); const missing = details.pop()!;
    const api = apiFixture(details);
    api.generateWorldSkillModule.mockResolvedValueOnce({ ...missing, versions: [] });
    expect((await fillMissingWorldRuntime(api, 12, { isCurrent: () => true })).modules.at(-1)?.state).toBe("FAILED");
    api.generateWorldSkillModule.mockResolvedValueOnce({ ...missing, worldbookVersionId: 99 });
    expect((await fillMissingWorldRuntime(api, 12, { isCurrent: () => true })).modules.at(-1)?.state).toBe("FAILED");
    expect(api.generateWorldSkillModule).toHaveBeenCalledTimes(2); // one per explicit run, no retries
  });
});
