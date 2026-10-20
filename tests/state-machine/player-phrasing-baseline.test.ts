// 玩家说法语料的基线（架构重设计阶段 0）：用现行前端输入理解跑一遍语料，按新模型语义打分。
// 不是通过/失败的验收：逐条结果写成快照，任何改动都会在快照差异里看到；汇总数字写进设计文件。
import { describe, expect, it } from "vitest";
import { inferSceneInteraction } from "@core/state-machine/interaction-inference";
import { currentObjectiveActions, inspectionInputOptions, type StoryJournal } from "@core/state-machine/play-feedback";
import type { InteractionAction, InteractionActionGroup, InteractionEntity, InteractionTargetType, SceneInteractionModel } from "../../app/tauri/types";
import corpus from "../fixtures/player-phrasing-corpus.json";

type Legacy = { kind: string; intent: string; item?: string };
type WorldAction = { label: string; legacy: Legacy };
type World = { name: string; labels: { talk: string; look: string; go: string }; actions: WorldAction[] };
type Scene = { world: string; location: string; actors: string[]; items: string[]; exits: string[];
  step: { description: string; legacy: { kind: string; target: string; tool?: string } } };
// firstLeg：新模型一次走到（阶段 7 寻路），旧模型只能走第一段，基线按第一段算
type Case = { scene: string; text: string; expect: { kind: string; action?: string; firstLeg?: string }; source: string };

const worlds = corpus.worlds as Record<string, World>;
const scenes = corpus.scenes as Record<string, Scene>;
const cases = corpus.cases as Case[];
// 「检查/查看{地点}」在这两个世界是 inspect，其余是 inspect_location
const PLAIN_INSPECT = new Set(["books", "greenhouse", "tapes"]);

function entity(type: InteractionTargetType, name: string): InteractionEntity {
  return { entityType: type, entityKey: name, name, summary: null, status: "ACTIVE", payload: {} };
}

function action(id: string, label: string, intent: string, kind: string): InteractionAction {
  return { id, label, intent, kind, difficulty: "低", available: true, reasons: [] };
}

function group(type: InteractionTargetType, target: string, ...actions: InteractionAction[]): InteractionActionGroup {
  return { targetType: type, targetKey: target, targetName: target, actions };
}

function build(sceneId: string): { model: SceneInteractionModel; journal: StoryJournal } {
  const scene = scenes[sceneId];
  const world = worlds[scene.world];
  const fill = (template: string, target: string) => template.replace("{target}", target);
  const groups: InteractionActionGroup[] = [
    ...scene.actors.map((name) => group("ACTOR", name, action(`talk:${name}`, fill(world.labels.talk, name), "talk", "INTERACT"))),
    ...scene.exits.map((name) => group("LOCATION", name, action(`travel:${name}`, fill(world.labels.go, name), "travel", "LOCATION"))),
    group("LOCATION", scene.location, action(`inspect:${scene.location}`, fill(world.labels.look, scene.location),
      PLAIN_INSPECT.has(scene.world) ? "inspect" : "inspect_location", "INTERACT")),
    group("SELF", scene.location, ...world.actions.filter((item) => item.legacy.kind === "SELF")
      .map((item) => action(`${item.legacy.intent}`, item.label, item.legacy.intent, "SELF"))),
  ];
  for (const item of scene.items) {
    const own = world.actions.filter((entry) => entry.legacy.kind === "ITEM" && entry.legacy.item === item);
    if (own.length) groups.push(group("ITEM", item, ...own.map((entry) => action(`${entry.legacy.intent}:${item}`, entry.label, entry.legacy.intent, "ITEM"))));
  }
  const model: SceneInteractionModel = {
    worldbookId: 1, branchId: 1, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location: entity("LOCATION", scene.location),
    visibleActors: scene.actors.map((name) => entity("ACTOR", name)),
    activeEvents: [],
    exits: scene.exits.map((name) => entity("LOCATION", name)),
    usableItems: scene.items.map((name) => entity("ITEM", name)),
    actionGroups: groups,
  };
  const legacy = scene.step.legacy;
  const journal: StoryJournal = { completed: [], current: { key: sceneId, name: sceneId, completed: 0, total: 1, resolution: null,
    objectives: [{ id: "step", kind: legacy.kind, targetKey: legacy.target, description: scene.step.description, status: "next",
      heardClue: null, actionExcerpt: null, source: null, observedFinding: null,
      ...(legacy.tool ? { toolAction: { actionId: `use_item:${legacy.tool}`, itemKey: legacy.tool } } : {}) }] } } as StoryJournal;
  return { model, journal };
}

/** 现行逻辑对一句话的结果，按语料的四类归并 */
function current(item: Case): { kind: string; action?: string } {
  const { model, journal } = build(item.scene);
  if (inspectionInputOptions(item.text, journal, model).length) return { kind: "STEP" };
  const inferred = inferSceneInteraction(item.text, model);
  if (inferred.status === "matched") {
    const stepActions = currentObjectiveActions(journal, model).map((entry) => entry.action.id);
    return stepActions.includes(inferred.action.id) ? { kind: "STEP" } : { kind: "ACTION", action: inferred.action.label };
  }
  if (inferred.status === "blocked" || inferred.status === "ambiguous") return { kind: "BLOCK" };
  return { kind: "NARRATION" };
}

function hit(expected: Case["expect"], actual: { kind: string; action?: string }): boolean {
  return expected.kind === actual.kind && (expected.kind !== "ACTION" || (expected.firstLeg ?? expected.action) === actual.action);
}

describe("player phrasing corpus", () => {
  it("is well formed", () => {
    for (const item of cases) {
      const scene = scenes[item.scene];
      expect(scene, item.scene).toBeDefined();
      expect(worlds[scene.world], item.scene).toBeDefined();
      expect(["STEP", "ACTION", "NARRATION", "BLOCK"]).toContain(item.expect.kind);
      if (item.expect.kind === "ACTION") {
        const { model } = build(item.scene);
        const labels = model.actionGroups.flatMap((entry) => entry.actions.map((candidate) => candidate.label));
        expect(labels, `${item.scene}: ${item.text}`).toContain(item.expect.firstLeg ?? item.expect.action);
      }
    }
    expect(new Set(cases.map((item) => item.text + item.scene)).size).toBe(cases.length);
  });

  it("records the current front-end baseline", () => {
    const results = cases.map((item) => ({ scene: item.scene, text: item.text, expected: item.expect, actual: current(item) }));
    const kinds = ["STEP", "ACTION", "NARRATION", "BLOCK"];
    const byKind = Object.fromEntries(kinds.map((kind) => {
      const group = results.filter((entry) => entry.expected.kind === kind);
      return [kind, `${group.filter((entry) => hit(entry.expected, entry.actual)).length}/${group.length}`];
    }));
    const hits = results.filter((entry) => hit(entry.expected, entry.actual)).length;
    // 误触发：本不该执行（旁白、拦下）却执行了某个动作
    const falseTriggers = results.filter((entry) => ["NARRATION", "BLOCK"].includes(entry.expected.kind)
      && ["STEP", "ACTION"].includes(entry.actual.kind)).length;
    // 不该执行的（旁白、拦下）确实没执行：两类之间互相落错不影响玩家，只是提示不同
    const nonExecution = results.filter((entry) => ["NARRATION", "BLOCK"].includes(entry.expected.kind));
    const heldBack = nonExecution.filter((entry) => ["NARRATION", "BLOCK"].includes(entry.actual.kind)).length;
    const summary = { cases: results.length, hits, byKind, falseTriggers, nonExecutionHeld: `${heldBack}/${nonExecution.length}` };
    console.log("玩家说法语料基线", JSON.stringify(summary));
    expect({ summary, misses: results.filter((entry) => !hit(entry.expected, entry.actual)) }).toMatchSnapshot();
  });
});
