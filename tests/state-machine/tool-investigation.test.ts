import { describe, expect, it } from "vitest";
import { currentObjectiveActions, inspectionInputOptions, prepareInspectionSubmission, storyJournal } from "@core/state-machine/play-feedback";
import { prepareSceneSubmission } from "@core/state-machine/interaction-inference";
import type { InteractionAction, InteractiveEntitySummary, SceneInteractionModel, SimulationStateGraph } from "../../app/tauri/types";

function fixture(binding: unknown = { actionId: "scan_probe", itemKey: "probe" }) {
  const entity = (id: number, entityType: string, entityKey: string, name: string): InteractiveEntitySummary => ({
    id, worldbookId: 1, branchId: 2, entityType, entityKey, name, status: "ACTIVE", summary: null, payload: {},
    lastStateKind: null, lastStateLabel: null, updatedAt: null,
  });
  const locations = [entity(1, "LOCATION", "hall", "大厅"), entity(2, "LOCATION", "passage", "连廊"), entity(3, "LOCATION", "archive", "档案室")];
  const item = entity(4, "ITEM", "probe", "手持检测仪"); item.payload = { aliases: ["检测仪"], quantity: 1 };
  const task = entity(5, "TASK", "test-valve", "检测阀组");
  const finding = { id: "test-result", title: "检测记录", content: "PRIVATE_FUTURE_RESULT" };
  const objective: Record<string, unknown> = { id: "scan", kind: "INSPECT", targetKey: "hall", description: "使用检测仪检查阀组", authoredFinding: finding, toolAction: binding };
  const progression = { version: 1, objectives: [objective], completedObjectiveIds: [] as string[],
    objectiveEvidence: {} as Record<string, unknown>, confirmedFindings: [] as unknown[],
    chapter: { question: "记录是什么？", resolution: "PRIVATE_FUTURE_RESOLUTION", nextHook: "尚未核实的线索" } };
  task.payload = { progression };
  const action = (id: string, label: string, kind: string, intent: string): InteractionAction => ({ id, label, kind, intent, available: true, difficulty: "低", reasons: [] });
  const model: SceneInteractionModel = { worldbookId: 1, branchId: 2, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location: locations[0], visibleActors: [], activeEvents: [], exits: [locations[1]], usableItems: [item], actionGroups: [
      { targetType: "LOCATION", targetKey: "hall", targetName: "大厅", actions: [action("inspect_hall", "调查大厅", "INTERACT", "inspect_location")] },
      { targetType: "ITEM", targetKey: "probe", targetName: item.name, actions: [action("scan_probe", "用检测仪检测（体力 −1）", "ITEM", "use_item"),
        action("host:view_item_record:probe", "查看检测仪的已有资料", "ITEM", "view_item_record")] },
      { targetType: "LOCATION", targetKey: "passage", targetName: "连廊", actions: [action("travel_passage", "前往连廊", "LOCATION", "travel")] },
    ] };
  const graph: SimulationStateGraph = { worldbookId: 1, branchId: 2, entities: [...locations, item, task], relations: [
    { id: 1, fromEntityId: 1, toEntityId: 2, relationType: "LOCATION_CONNECTS", status: "ACTIVE", payload: {}, updatedAt: null },
    { id: 2, fromEntityId: 2, toEntityId: 3, relationType: "LOCATION_CONNECTS", status: "ACTIVE", payload: {}, updatedAt: null },
  ] };
  const journal = () => storyJournal({ graph, worldbookId: 1, branchId: 2, currentTaskName: task.name });
  return { graph, model, objective, progression, task, finding, journal };
}

describe("authored tool investigation guidance", () => {
  it("exposes only the exact current tool binding and recommends its actual item action", () => {
    const value = fixture();
    expect(value.journal().current?.objectives[0].toolAction).toEqual({ actionId: "scan_probe", itemKey: "probe" });
    expect(JSON.stringify(value.journal())).not.toContain("PRIVATE");
    const matches = currentObjectiveActions(value.journal(), value.model, value.graph);
    expect(matches.map(item => item.action.id)).toEqual(["scan_probe"]);
    expect(prepareSceneSubmission({ input: "旧草稿", model: value.model, interaction: matches[0] })).toMatchObject({ status: "ready",
      submission: { actionId: "scan_probe", targetEntityType: "ITEM", targetEntityKey: "probe", customInput: null } });
  });

  it("preserves native unavailability and does not substitute generic observation or item data", () => {
    const value = fixture(), unavailable = value.model.actionGroups[1].actions[0];
    unavailable.available = false; unavailable.reasons = ["体力不足，需要1点体力"];
    const matches = currentObjectiveActions(value.journal(), value.model);
    expect(matches).toHaveLength(1); expect(matches[0].action).toBe(unavailable);
    expect(matches[0].action.available).toBe(false); expect(matches[0].action.reasons).toEqual(["体力不足，需要1点体力"]);
    expect(prepareSceneSubmission({ input: "", model: value.model, interaction: matches[0] }).status).toBe("blocked");
    expect(inspectionInputOptions("用检测仪测量阀组", value.journal(), value.model)).toEqual([]);
    value.model.actionGroups[1].actions.shift();
    expect(currentObjectiveActions(value.journal(), value.model)).toEqual([]);
  });

  it("routes to the tool's required location using an authorized first hop, then switches to the tool", () => {
    const value = fixture(); value.objective.targetKey = "archive";
    const [first] = currentObjectiveActions(value.journal(), value.model, value.graph);
    expect(first.action.id).toBe("travel_passage"); expect(first.guidance).toBe("先前往连廊");
    expect(inspectionInputOptions("用检测仪测量阀组", value.journal(), value.model)).toEqual([]);
    expect(currentObjectiveActions(value.journal(), value.model, { ...value.graph, branchId: 3 })).toEqual([]);
    value.model.actionGroups[2].actions[0].available = false;
    expect(currentObjectiveActions(value.journal(), value.model, value.graph)).toEqual([]);
    value.model.location = value.graph.entities[2];
    expect(currentObjectiveActions(value.journal(), value.model, value.graph).map(item => item.action.id)).toEqual(["scan_probe"]);
  });

  it.each([null, {}, { actionId: "scan_{itemKey}", itemKey: "probe" }, { actionId: "scan_probe ", itemKey: "probe" },
    { actionId: "scan_probe", itemKey: "probe", extra: true }])("fails closed on malformed tool binding %j", (binding) => {
    const value = fixture(binding);
    expect(value.journal().current?.objectives[0].toolAction).toBeNull();
    expect(currentObjectiveActions(value.journal(), value.model)).toEqual([]);
    expect(inspectionInputOptions("观察四周", value.journal(), value.model)).toEqual([]);
  });

  it("does not expand IDs or select a same-name, wrong item or duplicate candidate", () => {
    for (const mutate of [
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].targetKey = "other-probe"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].id = "scan_other"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups[1].actions[0].intent = "view_item_record"; },
      (value: ReturnType<typeof fixture>) => { value.model.actionGroups.push(value.model.actionGroups[1]); },
      (value: ReturnType<typeof fixture>) => { value.model.mode = "STORY_LOCKED"; },
    ]) {
      const value = fixture(); mutate(value); expect(currentObjectiveActions(value.journal(), value.model)).toEqual([]);
    }
  });

  it("keeps already resolved explicit item use on the normal send path", () => {
    const value = fixture(), input = "使用检测仪";
    expect(inspectionInputOptions(input, value.journal(), value.model)).toEqual([]);
    expect(prepareSceneSubmission({ input, model: value.model })).toMatchObject({ status: "ready", submission: {
      actionId: "scan_probe", targetEntityType: "ITEM", targetEntityKey: "probe", customInput: input,
    } });
  });

  it("confirms one explicit tool investigation with the original text and revalidates the current binding", () => {
    const value = fixture(), input = "用检测仪测量阀组，不要取走物品";
    const [option] = inspectionInputOptions(input, value.journal(), value.model);
    expect(option?.action.id).toBe("scan_probe");
    expect(prepareInspectionSubmission({ input, journal: value.journal(), model: value.model, option })).toMatchObject({ status: "ready",
      submission: { actionId: "scan_probe", targetEntityType: "ITEM", targetEntityKey: "probe", customInput: input } });
    value.objective.toolAction = { actionId: "other_scan", itemKey: "probe" };
    expect(prepareInspectionSubmission({ input, journal: value.journal(), model: value.model, option }).status).toBe("blocked");
  });

  it("does not resolve an ambiguous tool alias merely because the current goal names one item", () => {
    const value = fixture();
    value.model.usableItems.push({ ...value.model.usableItems[0], entityKey: "other-probe", name: "备用检测仪" });
    expect(inspectionInputOptions("用检测仪测量阀组", value.journal(), value.model)).toEqual([]);
    expect(prepareSceneSubmission({ input: "使用手持检测仪", model: value.model })).toMatchObject({ status: "ready",
      submission: { actionId: "scan_probe", targetEntityKey: "probe" } });
  });

  it.each(["观察大厅", "检查阀组", "查看检测仪的已有资料", "不要使用检测仪", "用检测仪吗", "如果用检测仪测量阀组", "用检测仪测量阀组，然后修理阀门",
    "用检测仪测量阀组，不消耗资源", "用检测仪测量阀组，不操作工具", "用另一个检测仪测量阀组", "用检测仪和扳手检查阀组"]) (
    "does not promote observation, data, negation or multiple operations to a costed tool request: %s", (input) => {
      const value = fixture(); expect(inspectionInputOptions(input, value.journal(), value.model)).toEqual([]);
    });

  it("requires the recorded tool action before showing a finding, source link or earned conclusion", () => {
    const value = fixture(); value.task.status = "COMPLETED"; value.progression.completedObjectiveIds = ["scan"];
    const source: Record<string, unknown> = { source: "ACTION", actionId: "scan_probe", text: "已保存的调查正文", toolAction: { actionId: "scan_probe", itemKey: "probe" } };
    value.progression.objectiveEvidence.scan = { objectiveId: "scan", kind: "INSPECT", targetKey: "hall", sourceNodeId: 8, evidence: source };
    value.progression.confirmedFindings = [{ ...value.finding, taskKey: value.task.entityKey, objectiveId: "scan", locationKey: "hall", sourceNodeId: 8, claimScope: "OBSERVED_ARTIFACT" }];
    expect(value.journal().completed[0].objectives[0].observedFinding?.content).toBe(value.finding.content);
    expect(value.journal().completed[0].objectives[0].source?.sourceNodeId).toBe(8);
    delete source.toolAction;
    expect(value.journal().completed[0].objectives[0].observedFinding).toBeNull();
    expect(value.journal().completed[0].objectives[0].source).toBeNull();
    expect(value.journal().completed[0].objectives[0].actionExcerpt).toBeNull();
    source.toolAction = { actionId: "scan_probe", itemKey: "other-probe" };
    expect(value.journal().completed[0].objectives[0].source).toBeNull();
  });
});
