import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { buildStoryContinuationSubmission, choiceHasAmbiguousTarget, currentObjectiveActions, distinctSceneEntities, inspectionInputOptions, interactionKey, narrativeErrorMessage, narrativeFailureKind, narrativeFailureMessage, narrativeOutcomeMessage, narrativeReadiness, npcDialogueTargets, objectiveStepPresentation, prepareInspectionSubmission, resolveChoiceInteraction, storyChapterFeedback, storyJournal, taskObjectiveProgress, turnProgressPresentation, visibleNarrativeChoices } from "@core/state-machine/play-feedback";
import { createPlaySessionStore, reconcilePlayReceipt } from "@core/state-machine/play-session";
import { TurnProgressCard } from "@app/components/TurnProgressCard";
import { TurnOutcomeBadge } from "@app/components/TurnOutcomeBadge";
import { StoryJournalPanel } from "@app/components/StoryJournalPanel";
import { prepareSceneSubmission } from "@core/state-machine/interaction-inference";
import type { InteractionAction, InteractionEntity, InteractiveEntitySummary, NarrativeChoice, NarrativeTurnResult, SceneInteractionModel, SimulationStateGraph } from "../../app/tauri/types";

const actor = (key: string): InteractionEntity => ({ entityType: "ACTOR", entityKey: key, name: key, payload: {}, status: "ACTIVE", summary: null });
const action = (label: string, intent = "talk"): InteractionAction => ({ id: "shared-template", label, intent, kind: "INTERACT", difficulty: "低", available: true, reasons: [] });
function scene(): SceneInteractionModel {
  return { worldbookId: 1, branchId: 2, mode: "FREE_ROAM", location: { ...actor("hall"), entityType: "LOCATION" },
    visibleActors: [actor("甲"), actor("乙")], activeEvents: [], exits: [], usableItems: [], freeInputAllowed: true, lockedReason: null,
    actionGroups: ["甲", "乙"].map((name) => ({ targetType: "ACTOR", targetKey: name, targetName: name, actions: [action(`问${name}`)] })) };
}

function task(key: string, status: string): InteractiveEntitySummary {
  return { ...actor(key), id: 1, worldbookId: 1, branchId: 2, entityType: "TASK", status,
    lastStateKind: null, lastStateLabel: null, updatedAt: null,
    payload: { progression: { version: 1, completedObjectiveIds: status === "COMPLETED" ? ["first", "next"] : ["first"],
      objectives: [{ id: "first", description: "已完成目标" }, { id: "next", description: `${key}的公开目标`, requiredReplyText: "秘密线索" }],
      objectiveEvidence: { first: { text: "私有证据" } } } } };
}
const graph = (...entities: InteractiveEntitySummary[]): SimulationStateGraph => ({ worldbookId: 1, branchId: 2, entities, relations: [] });
const chapter = (stateGraph: SimulationStateGraph | null, currentTaskName = "末段") => storyChapterFeedback({ graph: stateGraph, worldbookId: 1, branchId: 2, currentTaskName });
const journalFor = (stateGraph: SimulationStateGraph | null) => storyJournal({ graph: stateGraph, worldbookId: 1, branchId: 2 });

function travelFixture() {
  const locations = ["hall", "passage", "harbor", "dead-end"].map((key, index): InteractiveEntitySummary => ({
    ...actor(key), id: index + 1, worldbookId: 1, branchId: 2, entityType: "LOCATION",
    name: ({ hall: "大厅", passage: "连廊", harbor: "码头", "dead-end": "后巷" })[key]!,
    lastStateKind: null, lastStateLabel: null, updatedAt: null,
  }));
  const current = task("前往码头", "ACTIVE");
  current.id = 100;
  current.payload = { progression: { version: 1, objectives: [{ id: "travel", kind: "TRAVEL", targetKey: "harbor", description: "前往码头" }] } };
  const stateGraph = graph(...locations, current);
  const connect = (from: number, to: number) => stateGraph.relations.push({ id: stateGraph.relations.length + 1,
    fromEntityId: from, toEntityId: to, relationType: "LOCATION_CONNECTS", status: "ACTIVE", payload: {}, updatedAt: null });
  connect(1, 2); connect(2, 3); connect(1, 4); connect(4, 1);
  const model = scene();
  model.location = locations[0];
  model.exits = [locations[1], locations[3]];
  model.actionGroups = model.exits.map((location) => ({ targetType: "LOCATION", targetKey: location.entityKey, targetName: location.name,
    actions: [{ ...action(`前往${location.name}（体力 −1）`, "travel"), id: "travel", kind: "LOCATION" }] }));
  const journal = journalFor(stateGraph);
  const recommend = () => currentObjectiveActions(journal, model, stateGraph);
  return { locations, stateGraph, model, journal, connect, recommend };
}

describe("play feedback", () => {
  it("uses the same no-execution explanation for live results and recovered committed records", () => {
    const live = narrativeOutcomeMessage("NOT_EXECUTED");
    expect(narrativeOutcomeMessage("NOT_EXECUTED", true)).toBe(live);
    expect(live).toContain("本轮未执行");
    expect(live).toContain("可使用下方输入");
    expect(live).toContain("当前目标的可用行动");
    expect(live).toContain("不会自动重试");
    expect(live).not.toMatch(/生成已完成|未保存|余额|概率|NPC.*失败/);
    expect(narrativeOutcomeMessage("COMPLETED")).toBeNull();
    expect(narrativeOutcomeMessage("COMPLETED", true)).toContain("后台生成已完成");
    for (const outcome of [undefined, null]) {
      expect(narrativeOutcomeMessage(outcome)).toContain("暂时无法确认");
      expect(narrativeOutcomeMessage(outcome)).toContain("输入已保留");
      expect(narrativeOutcomeMessage(outcome, true)).not.toContain("生成已完成");
    }
  });

  it("renders only explicit no-execution history labels without presenting a saved record as an error", () => {
    const html = renderToStaticMarkup(createElement(TurnOutcomeBadge, { outcome: "NOT_EXECUTED" }));
    expect(html).toContain("本轮未执行");
    expect(html).toContain('data-turn-outcome="NOT_EXECUTED"');
    expect(html).not.toMatch(/role="alert"|错误|未保存/);
    for (const outcome of ["COMPLETED", undefined, null] as const) {
      expect(renderToStaticMarkup(createElement(TurnOutcomeBadge, { outcome }))).toBe("");
    }
  });

  it("uses the same safe factual-review explanation for immediate errors and recovered receipts", () => {
    const rejected = "AI 旁白未通过事实验收，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型";
    const unavailable = "AI 旁白的事实验收未能完成，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型";
    const lowConfidence = "AI 旁白的事实核验信心不足，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型";
    expect(narrativeFailureKind(rejected)).toBe("FACT_REVIEW_REJECTED");
    expect(narrativeFailureKind(new Error(unavailable))).toBe("FACT_REVIEW_UNAVAILABLE");
    expect(narrativeFailureKind(new Error(lowConfidence))).toBe("FACT_REVIEW_LOW_CONFIDENCE");
    expect(narrativeErrorMessage(lowConfidence)).toBe(narrativeFailureMessage("FACT_REVIEW_LOW_CONFIDENCE"));
    expect(narrativeErrorMessage(lowConfidence)).toContain("不表示已发现具体违规");
    expect(narrativeFailureMessage(narrativeFailureKind(rejected))).toBe(narrativeFailureMessage("FACT_REVIEW_REJECTED"));
    expect(narrativeFailureMessage("FACT_REVIEW_REJECTED")).toContain("无法确认");
    expect(narrativeFailureMessage("FACT_REVIEW_UNAVAILABLE")).toContain("未能完成");
    for (const kind of ["FACT_REVIEW_REJECTED", "FACT_REVIEW_LOW_CONFIDENCE", "FACT_REVIEW_UNAVAILABLE"] as const) {
      const message = narrativeFailureMessage(kind);
      expect(message).toContain("输入已保留");
      expect(message).toContain("其他可用行动");
      expect(message).toContain("不会自动重试");
      expect(message).not.toMatch(/检查模型|余额|错误的物品|资源已扣除/);
    }
  });

  it("never treats embedded verdict words or unrecognized failure data as a factual explanation", () => {
    const raw = "provider body: AI 旁白未通过事实验收 secret-token";
    expect(narrativeFailureKind(raw)).toBe("UNKNOWN");
    expect(narrativeFailureKind({ message: raw })).toBe("UNKNOWN");
    expect(narrativeFailureKind(null)).toBe("UNKNOWN");
    for (const kind of ["UNKNOWN", null, undefined] as const) {
      expect(narrativeFailureMessage(kind)).not.toContain("secret-token");
      expect(narrativeFailureMessage(kind)).not.toContain("检查模型");
      expect(narrativeFailureMessage(kind)).toContain("输入已保留");
    }
  });

  it.each([
    "世界技能返回无效 JSON，本轮未保存。",
    '世界技能返回无效 JSON：模型输出中没有可解析的 JSON（原始输出前 500 字符：{"prose":"未获核验的候选原话 secret-token"}）',
    '世界技能流式返回无效 JSON：{"prose":"未获核验的候选原话 secret-token"}',
  ])("presents invalid model output safely for a live event, IPC rejection and recovered receipt: %s", (error) => {
    const kind = narrativeFailureKind(error);
    expect(kind).toBe("MODEL_OUTPUT_INVALID");
    // These are the production presenters used by the event/catch branches and
    // the initial-load/background-poll receipt branches in App.
    const displays = [narrativeErrorMessage(error), narrativeErrorMessage(new Error(error)),
      narrativeFailureMessage(kind)];
    expect(new Set(displays).size).toBe(1);
    for (const text of displays) {
      expect(text).toContain("格式不完整");
      expect(text).toContain("本轮未保存");
      expect(text).toContain("剧情与任务没有推进");
      expect(text).toContain("输入已保留");
      expect(text).toContain("不会自动重试");
      expect(text).not.toMatch(/secret-token|候选原话|原始输出|prose|已通过|事实核验/);
    }
  });

  it.each([
    "provider body: 未获核验的候选原话 secret-token",
    "provider body: 世界技能返回无效 JSON：secret-token",
    "世界技能返回无效 JSONP：secret-token",
    new Error('arbitrary transport failure {"prose":"secret-token"}'),
    { message: "世界技能返回无效 JSON：secret-token" },
    null,
    undefined,
  ])("never exposes an unknown failure through the live presenter: %s", (error) => {
    expect(narrativeFailureKind(error)).toBe("UNKNOWN");
    expect(narrativeErrorMessage(error)).toBe(narrativeFailureMessage("UNKNOWN"));
    expect(narrativeErrorMessage(error)).toContain("核对当前进度");
    expect(narrativeErrorMessage(error)).toContain("输入已保留");
    expect(narrativeErrorMessage(error)).toContain("不会自动重试");
    expect(narrativeErrorMessage(error)).not.toMatch(/secret-token|provider|transport|prose|候选原话|未保存|已保存|事实核验/);
  });

  it("waits for this world's and branch's history even when an old world was empty", () => {
    const ready = { worldbookId: 1, activeWorldbookId: 1, branchId: 2, history: { worldbookId: 1, branchId: 2, status: "ready" as const }, scene: scene(), graph: graph(), refreshing: false };
    expect(narrativeReadiness(ready)).toBe("ready");
    expect(narrativeReadiness({ ...ready, history: null })).toBe("loading");
    expect(narrativeReadiness({ ...ready, activeWorldbookId: 3 })).toBe("loading");
    expect(narrativeReadiness({ ...ready, branchId: 3 })).toBe("loading");
    expect(narrativeReadiness({ ...ready, history: { ...ready.history, status: "loading" } })).toBe("loading");
    expect(narrativeReadiness({ ...ready, refreshing: true })).toBe("loading");
    expect(narrativeReadiness({ ...ready, history: { ...ready.history, status: "error" } })).toBe("error");
    expect(narrativeReadiness({ ...ready, graph: null })).toBe("error");
    expect(narrativeReadiness({ ...ready, scene: { ...scene(), branchId: 3 } })).toBe("error");
    expect(narrativeReadiness({ ...ready, graph: graph({ ...task("other", "ACTIVE"), branchId: 3 }) })).toBe("error");
    // An unspecified branch may resolve, but the two reads must still agree.
    expect(narrativeReadiness({ ...ready, branchId: null, history: { ...ready.history, branchId: null } })).toBe("ready");
  });
  it("shows all public current goals and completed chapters without unopened tasks or private fields", () => {
    const active = task("当前章节", "IN_PROGRESS");
    active.payload = { profile: { secret: "私有档案" }, progression: { version: 1, completedObjectiveIds: ["talk"],
      objectives: [{ id: "talk", kind: "TALK", targetKey: "甲", description: "向甲打听线索", requiredReplyText: "答案门槛" },
        { id: "inspect", kind: "INSPECT", targetKey: "hall", description: "调查大厅", authoredFinding: { content: "尚未发现的答案" } },
        { id: "travel", kind: "TRAVEL", targetKey: "harbor", description: "前往码头" }],
      chapter: { resolution: "尚未解开的真相" },
      objectiveEvidence: { talk: { kind: "TALK", targetKey: "甲", evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: "收据在大厅。", semanticReceipt: { requiredInformation: "私有已知事实" } } } } } };
    const journal = journalFor(graph(task("未来隐藏章节", "OPEN"), task("已完成的章节", "COMPLETED"), active));
    expect(journal.current?.objectives.map((objective) => objective.status)).toEqual(["completed", "next", "pending"]);
    expect(journal.current?.objectives.map((objective) => objective.description)).toEqual(["向甲打听线索", "调查大厅", "前往码头"]);
    expect(journal.current?.objectives[0].heardClue).toBe("收据在大厅。");
    expect(journal.completed.map((record) => record.name)).toEqual(["已完成的章节"]);
    expect(JSON.stringify(journal)).not.toMatch(/私有|答案|尚未|未来隐藏|semanticReceipt|profile|authoredFinding/);
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true, onClose: () => {} }));
    expect(html).toContain("收据在大厅。");
    expect(html).toContain("下一步");
    expect(html).toContain("不代表已查证为真");
  });
  it("does not show unfinished, mismatched, non-speech or cross-branch evidence", () => {
    const current = task("当前章节", "ACTIVE");
    const data = { version: 1, completedObjectiveIds: [] as string[], objectives: [{ id: "talk", kind: "TALK", targetKey: "甲", description: "交谈" }],
      objectiveEvidence: { talk: { kind: "TALK", targetKey: "甲", evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: "一条说法" } } } };
    current.payload = { progression: data };
    expect(journalFor(graph(current)).current?.objectives[0].heardClue).toBeNull();
    data.completedObjectiveIds.push("talk");
    data.objectiveEvidence.talk.targetKey = "乙";
    expect(journalFor(graph(current)).current?.objectives[0].heardClue).toBeNull();
    data.objectiveEvidence.talk.targetKey = "甲";
    data.objectiveEvidence.talk.evidence.claimScope = "WORLD_TRUTH";
    expect(journalFor(graph(current)).current?.objectives[0].heardClue).toBeNull();
    expect(journalFor({ ...graph(current), branchId: 3 })).toEqual({ current: null, completed: [] });
    current.payload = { progression: { ...data, completedObjectiveIds: {} } };
    expect(() => journalFor(graph(current))).not.toThrow();
  });
  it("keeps an overpromising authored goal separate from the actual NPC statement and completion receipt", () => {
    const completed = task("核对登记", "COMPLETED");
    const description = "确认页片数量这类信息记在哪里。", reply = "接收记录按日期登记，每册书都有编号。";
    completed.payload = { progression: { version: 1, completedObjectiveIds: ["talk"],
      objectives: [{ id: "talk", kind: "TALK", targetKey: "甲", description }],
      objectiveEvidence: { talk: { objectiveId: "talk", kind: "TALK", targetKey: "甲", sourceNodeId: 35,
        evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: reply } } } } };
    const original = JSON.stringify(completed), journal = journalFor(graph(completed));
    const objective = journal.completed[0].objectives[0];
    expect(objectiveStepPresentation(objective).statusLabel).toBe("已取得人物说法");
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true,
      scope: { worldbookId: 1, branchId: 2 }, onClose: () => {} }));
    expect(html).toContain("原定步骤"); expect(html).toContain(description); expect(html).toContain(reply);
    expect(html).toContain("已取得人物说法"); expect(html).toContain("查看原话记录");
    expect(html).not.toContain(`完成目标：${description}`);
    const progress = { summary: "对方说明了登记方法。", changes: [{ kind: "OBJECTIVE_COMPLETED", label: `完成目标：${description}` }] };
    const card = renderToStaticMarkup(createElement(TurnProgressCard, { progress, onOpenJournal: () => {} }));
    expect(card).toContain("目标步骤已完成"); expect(card).toContain("查看步骤与材料"); expect(card).toContain("叙述摘要");
    expect(card).not.toContain(description);
    expect(progress.changes[0].label).toBe(`完成目标：${description}`);
    expect(JSON.stringify(completed)).toBe(original); expect(objective.status).toBe("completed");
  });
  it("distinguishes committed observed material, ordinary narration and missing source without changing progress", () => {
    const current = task("检查材料", "IN_PROGRESS"), finding = { id: "paper", title: "纸面字迹", content: "字迹可能是三，尚不清晰。" };
    current.payload = { progression: { version: 1, completedObjectiveIds: ["material", "ordinary", "missing"], objectives: [
      { id: "material", kind: "INSPECT", targetKey: "hall", description: "检查纸面", authoredFinding: finding },
      { id: "ordinary", kind: "INSPECT", targetKey: "hall", description: "看看桌面" },
      { id: "missing", kind: "TALK", targetKey: "甲", description: "询问甲" },
      { id: "next", kind: "TRAVEL", targetKey: "harbor", description: "前往码头" },
    ], objectiveEvidence: {
      material: { objectiveId: "material", kind: "INSPECT", targetKey: "hall", sourceNodeId: 10, evidence: { source: "ACTION", actionId: "inspect-hall", text: "调查正文。" } },
      ordinary: { objectiveId: "ordinary", kind: "INSPECT", targetKey: "hall", sourceNodeId: 11, evidence: { source: "ACTION", actionId: "inspect-hall", text: "你看了看桌面。" } },
      missing: { kind: "TALK", targetKey: "甲", evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: "旧存档只留了这段原话。" } },
    }, confirmedFindings: [{ ...finding, taskKey: current.entityKey, objectiveId: "material", locationKey: "hall", sourceNodeId: 10, claimScope: "OBSERVED_ARTIFACT" }] } };
    const before = JSON.stringify(current), journal = journalFor(graph(current));
    expect(journal.current?.objectives.map(objective => objectiveStepPresentation(objective).statusLabel)).toEqual([
      "已记录现场材料", "已保存调查记录", "步骤已完成 · 来源记录不完整", "下一步",
    ]);
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true, onClose: () => {} }));
    expect(html).toContain("字迹可能是三，尚不清晰。"); expect(html).toContain("现场材料 · 纸面字迹");
    expect(html).toContain("调查记录 · 旁白摘录"); expect(html).toContain("旧存档只留了这段原话。");
    expect(html).not.toContain("已取得人物说法");
    expect(journal.current?.completed).toBe(3); expect(JSON.stringify(current)).toBe(before);
    const missing = journal.current!.objectives[2];
    for (const source of [null, { kind: "TALK" as const, targetKey: "乙", sourceNodeId: 12 },
      { kind: "TALK" as const, targetKey: "甲", sourceNodeId: 0 }, { kind: "INSPECT" as const, targetKey: "甲", sourceNodeId: 12 }]) {
      expect(objectiveStepPresentation({ ...missing, source }).statusLabel).toBe("步骤已完成 · 来源记录不完整");
    }
    expect(objectiveStepPresentation({ ...missing, status: "next", source: { kind: "TALK", targetKey: "甲", sourceNodeId: 12 } }).statusLabel).toBe("下一步");
  });
  it.each(["EVIDENCE_SUMMARY", "AUTHORED_RESOLUTION"])("opens %s chapter summaries only after matching committed evidence", (claimScope) => {
    const makeTask = () => {
      const completed = task("章节", "COMPLETED");
      const finding = { id: "receipt", title: "一张收据", content: "收据写着周二送货。" };
      completed.payload = { progression: { version: 1, completedObjectiveIds: ["inspect"],
        objectives: [{ id: "inspect", kind: "INSPECT", targetKey: "hall", description: "检查大厅", authoredFinding: finding }],
        objectiveEvidence: { inspect: { kind: "INSPECT", targetKey: "hall", sourceNodeId: 8, evidence: { source: "ACTION", actionId: "look-hall" } } },
        confirmedFindings: [{ ...finding, taskKey: "章节", objectiveId: "inspect", locationKey: "hall", sourceNodeId: 8, claimScope: "OBSERVED_ARTIFACT" }],
        chapter: { question: "货物何时到？", resolution: "收据记载周二到货，尚未核对实物。", nextHook: "向码头核对签收人" },
        chapterResolution: { taskKey: "章节", question: "货物何时到？", summary: "收据记载周二到货，尚未核对实物。", findingIds: ["receipt"],
          claimScope, sourceNodeId: 8, nextHook: { text: "向码头核对签收人", status: "UNVERIFIED_LEAD" } } } };
      return completed;
    };
    const completed = makeTask();
    const journal = journalFor(graph(completed));
    expect(journal.completed[0].objectives[0].observedFinding).toEqual({ title: "一张收据", content: "收据写着周二送货。" });
    expect(journal.completed[0].resolution?.nextHook).toBe("向码头核对签收人");
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true, onClose: () => {} }));
    expect(html).toContain("后续线索（待查证）");
    expect(html).toContain("现场观察到的材料");
    expect(html).toContain("阶段归纳");
    expect(html).toContain("作者依据本章材料作的归纳，并非对世界事实的独立证明");
    const progression = () => (completed.payload as { progression: Record<string, unknown> }).progression;
    completed.status = "IN_PROGRESS";
    expect(journalFor(graph(completed)).current?.resolution).toBeNull();
    progression().completedObjectiveIds = [];
    expect(journalFor(graph(completed)).current?.objectives[0].observedFinding).toBeNull();
    completed.status = "COMPLETED";
    completed.payload = makeTask().payload;
    const corruptions: Array<(value: Record<string, unknown>) => void> = [
      (value) => { (value.confirmedFindings as Record<string, unknown>[])[0].taskKey = "其他章节"; },
      (value) => { (value.confirmedFindings as Record<string, unknown>[])[0].sourceNodeId = 9; },
      (value) => { (value.confirmedFindings as Record<string, unknown>[])[0].content = "捏造的答案"; },
      (value) => { (value.confirmedFindings as Record<string, unknown>[])[0].claimScope = "WORLD_FACT"; },
    ];
    for (const corrupt of corruptions) {
      completed.payload = makeTask().payload;
      corrupt(progression());
      const result = journalFor(graph(completed)).completed[0];
      expect(result.objectives[0].observedFinding).toBeNull();
      expect(result.resolution).toBeNull();
    }
    completed.payload = makeTask().payload;
    (progression().chapterResolution as Record<string, unknown>).findingIds = ["unknown"];
    expect(journalFor(graph(completed)).completed[0].resolution).toBeNull();
    completed.payload = makeTask().payload;
    (progression().chapterResolution as Record<string, unknown>).sourceNodeId = 9;
    expect(journalFor(graph(completed)).completed[0].resolution).toBeNull();
    completed.payload = makeTask().payload;
    (progression().chapterResolution as Record<string, unknown>).claimScope = "WORLD_TRUTH";
    const invalid = journalFor(graph(completed)).completed[0];
    expect(invalid.resolution).toBeNull();
    expect(invalid.objectives[0].status).toBe("completed");
    expect(invalid.objectives[0].observedFinding?.content).toBe("收据写着周二送货。");
  });
  it("shows a chapter completed by rechecking an older utterance while keeping its original source", () => {
    const completed = task("章节", "COMPLETED");
    const finding = { id: "receipt", title: "一张收据", content: "收据写着周二送货。" };
    const data = { version: 1, completedObjectiveIds: ["inspect", "talk"],
      objectives: [{ id: "inspect", kind: "INSPECT", targetKey: "hall", description: "检查大厅", authoredFinding: finding },
        { id: "talk", kind: "TALK", targetKey: "甲", description: "询问甲" }],
      objectiveEvidence: {
        inspect: { objectiveId: "inspect", kind: "INSPECT", targetKey: "hall", sourceNodeId: 8, evidence: { source: "ACTION", actionId: "look-hall" } },
        talk: { objectiveId: "talk", kind: "TALK", targetKey: "甲", sourceNodeId: 9,
          evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: "我可能把日期记错了。" },
          recheck: { version: 1, originalDialogueNodeId: 9, verificationNodeId: 12, reviewCallId: 31 } },
      },
      confirmedFindings: [{ ...finding, taskKey: "章节", objectiveId: "inspect", locationKey: "hall", sourceNodeId: 8, claimScope: "OBSERVED_ARTIFACT" }],
      chapter: { question: "货物何时到？", resolution: "收据与当事人回忆仍需核对。", nextHook: "核对码头记录" },
      chapterResolution: { taskKey: "章节", question: "货物何时到？", summary: "收据与当事人回忆仍需核对。", findingIds: ["receipt"],
        claimScope: "AUTHORED_RESOLUTION", sourceNodeId: 12, nextHook: { text: "核对码头记录", status: "UNVERIFIED_LEAD" } },
    };
    completed.payload = { progression: data };
    const journal = journalFor(graph(completed));
    expect(journal.completed[0].resolution?.summary).toBe("收据与当事人回忆仍需核对。");
    expect(journal.completed[0].objectives[1].source).toEqual({ kind: "TALK", targetKey: "甲", sourceNodeId: 9 });
    expect(journal.completed[0].objectives[1].heardClue).toBe("我可能把日期记错了。");
    expect(journal.completed[0].objectives[0].observedFinding?.content).toBe(finding.content);
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true, onClose: () => {} }));
    expect(html).toContain("阶段归纳"); expect(html).toContain("收据与当事人回忆仍需核对。");
    const mutations: Array<(value: typeof data) => void> = [
      value => { value.objectiveEvidence.talk.recheck.version = 2; },
      value => { value.objectiveEvidence.talk.recheck.originalDialogueNodeId = 10; },
      value => { value.objectiveEvidence.talk.recheck.verificationNodeId = 13; },
      value => { value.objectiveEvidence.talk.recheck.verificationNodeId = 7; value.chapterResolution.sourceNodeId = 7; },
      value => { value.objectiveEvidence.talk.recheck.reviewCallId = 0; },
      value => { value.objectiveEvidence.talk.recheck.reviewCallId = 0.5; },
      value => { value.objectiveEvidence.talk.sourceNodeId = 0; },
      value => { value.objectiveEvidence.talk.objectiveId = "inspect"; },
      value => { value.objectiveEvidence.talk.targetKey = "乙"; },
      value => { value.objectiveEvidence.talk.kind = "INSPECT"; },
      value => { value.objectiveEvidence.talk.evidence.source = "ACTION"; },
      value => { value.objectiveEvidence.talk.evidence.claimScope = "WORLD_TRUTH"; },
      value => { value.objectiveEvidence.talk.evidence.text = ""; },
      value => { value.objectives[1].kind = "INSPECT"; },
    ];
    for (const mutate of mutations) {
      const changed = structuredClone(data); mutate(changed); completed.payload = { progression: changed };
      const record = journalFor(graph(completed)).completed[0];
      expect(record.resolution).toBeNull(); expect(record.completed).toBe(2);
      expect(record.objectives[0].observedFinding?.content).toBe(finding.content);
    }
  });
  it("makes an ordinary completed investigation readable without inventing a confirmed finding", () => {
    const completed = task("仓库调查", "COMPLETED");
    const prose = "柜中保存的交接单。\n" + "仍需核对。".repeat(70);
    completed.payload = { progression: { version: 1, completedObjectiveIds: ["inspect"],
      objectives: [{ id: "inspect", kind: "INSPECT", targetKey: "warehouse", description: "查阅仓库交接单" }],
      objectiveEvidence: { inspect: { objectiveId: "inspect", kind: "INSPECT", targetKey: "warehouse", sourceNodeId: 267,
        evidence: { source: "ACTION", actionId: "inspect-warehouse", text: prose } } } } };
    const journal = journalFor(graph(completed));
    const objective = journal.completed[0].objectives[0];
    expect(objective.source).toEqual({ kind: "INSPECT", targetKey: "warehouse", sourceNodeId: 267 });
    expect(objective.actionExcerpt).toContain("\n");
    expect(Array.from(objective.actionExcerpt!)).toHaveLength(241);
    expect(objective.observedFinding).toBeNull();
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true,
      scope: { worldbookId: 1, branchId: 2 }, onClose: () => {} }));
    expect(html).toContain("查看调查记录");
    expect(html).toContain("旁白摘录");
    expect(html).toContain("未经独立核实");
  });
  it.each(["live", "recovered"] as const)("shows a committed local inspection's next action and source while clearing only its submitted draft (%s)", (delivery) => {
    const scope = { worldbookId: 1, branchId: 2 };
    const input = "检查交接记录，不要取走物品";
    const current = task("仓库调查", "ACTIVE");
    const objective = { id: "inspect", kind: "INSPECT", targetKey: "warehouse", description: "检查交接记录" };
    current.payload = { progression: { version: 1, objectives: [objective], completedObjectiveIds: [] } };
    const next = task("前往码头", "OPEN");
    next.payload = { progression: { version: 1, completedObjectiveIds: [],
      objectives: [{ id: "travel", kind: "TRAVEL", targetKey: "harbor", description: "前往码头" }] } };
    const model = scene();
    model.location = { ...actor("warehouse"), entityType: "LOCATION", name: "堤岸仓库" };
    model.actionGroups = [{ targetType: "LOCATION", targetKey: "warehouse", targetName: "堤岸仓库",
      actions: [{ ...action("检查堤岸仓库", "inspect"), id: "inspect-warehouse", kind: "LOCATION" }] }];
    const before = journalFor(graph(current, next));
    const option = inspectionInputOptions(input, before, model)[0];
    expect(option).toBeDefined();
    expect(prepareInspectionSubmission({ input, journal: before, model, option })).toMatchObject({ status: "ready",
      submission: { customInput: input, actionId: "inspect-warehouse", targetEntityType: "LOCATION", targetEntityKey: "warehouse" } });
    expect(before.current?.objectives[0].source).toBeNull();

    // A previous saved no-op must preserve this input until a new explicit
    // request commits. LOCAL_INSPECTION_RESULT uses the normal outcome DTO;
    // neither its provider name nor a zero token count grants completion.
    const session = createPlaySessionStore();
    session.update(scope, "chatInput", input);
    session.update(scope, "chapterDirection", "尚未提交的续章方向");
    session.begin(scope, "old-noop", "chatInput");
    session.finish(scope, "old-noop", "NOT_EXECUTED");
    expect(session.read(scope).chatInput).toBe(input);
    session.begin(scope, "inspection", "chatInput");
    const result: NarrativeTurnResult = {
      nodeId: 31, branchId: 2, outcome: "COMPLETED", modelName: "local-inspection-result", providerName: "local",
      prose: "你在堤岸仓库仔细查看了一番。\n\n铁皮柜第二层放着一叠交接单，纸边发潮、字迹发淡。",
      summary: "调查堤岸仓库，完成当前调查目标。", currentScene: "堤岸仓库", currentTask: "前往码头", currentTime: "午后",
      choiceSet: [], taskIds: [], errorType: null, errorMessage: null,
      progress: { summary: "调查堤岸仓库，完成当前调查目标。", currentObjective: "前往码头",
        changes: [{ kind: "OBJECTIVE_COMPLETED", label: "完成目标：检查交接记录" },
          { kind: "TASK_COMPLETED", label: "完成任务：仓库调查" }, { kind: "TASK_ACTIVATED", label: "开始任务：前往码头" }] },
    };
    if (delivery === "live") expect(session.finish(scope, "inspection", result.outcome)).toBe(true);
    else expect(reconcilePlayReceipt(session, scope, { ...scope, running: false, requestId: "inspection", startedAtMs: 1,
      stage: "SUCCEEDED", resultNodeId: result.nodeId, outcome: result.outcome, failureKind: null })).toBe(true);
    expect(session.read(scope)).toEqual({ chatInput: "", chapterDirection: "尚未提交的续章方向" });
    expect(session.pending(scope)).toBeNull();
    expect(narrativeOutcomeMessage(result.outcome)).toBeNull();
    expect(renderToStaticMarkup(createElement(TurnOutcomeBadge, { outcome: result.outcome }))).toBe("");

    // Refresh reads committed task evidence, rather than deriving progress from
    // the local model label or from the returned prose.
    current.status = "COMPLETED";
    current.payload = { progression: { version: 1, objectives: [objective], completedObjectiveIds: ["inspect"],
      objectiveEvidence: { inspect: { objectiveId: "inspect", kind: "INSPECT", targetKey: "warehouse", sourceNodeId: result.nodeId,
        evidence: { source: "ACTION", actionId: "inspect-warehouse", text: result.prose } } } } };
    next.status = "ACTIVE";
    const after = journalFor(graph(current, next));
    model.exits = [{ ...actor("harbor"), entityType: "LOCATION", name: "码头" }];
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "harbor", targetName: "码头",
      actions: [{ ...action("前往码头", "travel"), id: "travel", kind: "LOCATION" }] });
    expect(currentObjectiveActions(after, model).map(({ group, action }) => [group.targetKey, action.id])).toEqual([["harbor", "travel"]]);
    expect(after.completed[0].objectives[0].source).toEqual({ kind: "INSPECT", targetKey: "warehouse", sourceNodeId: result.nodeId });
    expect(after.completed[0].objectives[0].observedFinding).toBeNull();
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal: after, ready: true, scope, onClose: () => {} }));
    expect(html).toContain("查看调查记录");
    expect(html).toContain("前往码头");
    expect(html).toContain("下一步");
    const feedback = renderToStaticMarkup(createElement(TurnProgressCard, { progress: result.progress!, prose: result.prose }));
    expect(feedback).toContain("本章步骤已完成");
    expect(feedback).toContain("开始任务：前往码头");
    expect(feedback).not.toContain("完成目标：检查交接记录");
    expect(feedback).not.toContain("本轮未记录状态变化");
    expect(result.progress!.changes[0].label).toBe("完成目标：检查交接记录");
    expect(feedback).not.toContain("本轮未执行");
  });
  it("opens full NPC speech by a verified completion reference without returning private receipt fields", () => {
    const completed = task("问话", "COMPLETED");
    completed.payload = { progression: { version: 1, completedObjectiveIds: ["talk"],
      objectives: [{ id: "talk", kind: "TALK", targetKey: "npc", description: "向叶岚询问", requiredReplyText: "PRIVATE_ANCHOR" }],
      objectiveEvidence: { talk: { objectiveId: "talk", kind: "TALK", targetKey: "npc", sourceNodeId: 266,
        evidence: { source: "NPC_REPLY", claimScope: "NPC_SAID", text: "原话。".repeat(120),
          anchorMatch: { request: { requiredInformation: "PRIVATE_FACT", npcReply: "PRIVATE_RECEIPT" } } } } } } };
    const journal = journalFor(graph(completed));
    expect(journal.completed[0].objectives[0].source).toEqual({ kind: "TALK", targetKey: "npc", sourceNodeId: 266 });
    expect(Array.from(journal.completed[0].objectives[0].heardClue!)).toHaveLength(241);
    expect(JSON.stringify(journal)).not.toContain("PRIVATE");
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true,
      scope: { worldbookId: 1, branchId: 2 }, onClose: () => {} }));
    expect(html).toContain("查看原话记录");
  });
  it("does not offer source lookup for unfinished, forged or unscoped completion evidence", () => {
    function fixture() {
      const current = task("调查", "ACTIVE");
      const progression = { version: 1, completedObjectiveIds: ["inspect"],
        objectives: [{ id: "inspect", kind: "INSPECT", targetKey: "hall", description: "检查大厅" }],
        objectiveEvidence: { inspect: { objectiveId: "inspect", kind: "INSPECT", targetKey: "hall", sourceNodeId: 267,
          evidence: { source: "ACTION", actionId: "inspect", text: "旧叙述" } } } };
      current.payload = { progression }; return { current, progression, evidence: progression.objectiveEvidence.inspect };
    }
    for (const corrupt of [
      (value: ReturnType<typeof fixture>) => { value.progression.completedObjectiveIds = []; },
      (value: ReturnType<typeof fixture>) => { value.evidence.objectiveId = "other"; },
      (value: ReturnType<typeof fixture>) => { value.evidence.targetKey = "other-location"; },
      (value: ReturnType<typeof fixture>) => { value.evidence.kind = "TRAVEL"; },
      (value: ReturnType<typeof fixture>) => { value.evidence.sourceNodeId = 0; },
      (value: ReturnType<typeof fixture>) => { value.evidence.evidence.source = "MODEL_CLAIM"; },
      (value: ReturnType<typeof fixture>) => { value.evidence.evidence.actionId = ""; },
    ]) {
      const value = fixture(); corrupt(value);
      expect(journalFor(graph(value.current)).current?.objectives[0].source).toBeNull();
    }
    const value = fixture(); value.current.branchId = 3;
    expect(journalFor(graph(value.current))).toEqual({ current: null, completed: [] });
  });
  it("keeps a legacy excerpt honest when it lacks a recoverable source node", () => {
    const completed = task("旧调查", "COMPLETED");
    completed.payload = { progression: { version: 1, completedObjectiveIds: ["inspect"],
      objectives: [{ id: "inspect", kind: "INSPECT", targetKey: "hall", description: "检查大厅" }],
      objectiveEvidence: { inspect: { kind: "INSPECT", targetKey: "hall", evidence: { source: "ACTION", actionId: "inspect", text: "只有这段旧摘录。" } } } } };
    const journal = journalFor(graph(completed));
    expect(journal.completed[0].objectives[0].source).toBeNull();
    const html = renderToStaticMarkup(createElement(StoryJournalPanel, { journal, ready: true,
      scope: { worldbookId: 1, branchId: 2 }, onClose: () => {} }));
    expect(html).toContain("只有这段旧摘录");
    expect(html).toContain("仅有已保存摘录");
    expect(html).not.toContain("查看调查记录");
  });
  it("recommends the exact current goal target despite shared action IDs and labels", () => {
    const model = scene();
    model.actionGroups.forEach((group) => { group.actions = [action("交谈")]; });
    const current = task("当前章节", "ACTIVE");
    current.payload = { progression: { version: 1, objectives: [{ id: "talk", kind: "TALK", targetKey: "乙", description: "与乙交谈" }] } };
    const journal = journalFor(graph(current));
    const matches = currentObjectiveActions(journal, model);
    expect(matches).toHaveLength(1);
    expect(matches[0].group.targetKey).toBe("乙");
    expect(interactionKey(matches[0])).not.toBe(interactionKey({ group: model.actionGroups[0], action: model.actionGroups[0].actions[0] }));
    const submission = prepareSceneSubmission({ input: "你好", model, dialogueTarget: matches[0], isFirstTurn: false });
    expect(submission).toMatchObject({ status: "ready", submission: { targetEntityType: "ACTOR", targetEntityKey: "乙", customInput: "你好" } });
    model.actionGroups[1].actions[0].available = false;
    expect(currentObjectiveActions(journal, model)).toEqual([]);
    model.actionGroups[1].actions[0].available = true;
    model.visibleActors = [actor("甲")];
    expect(currentObjectiveActions(journal, model)).toEqual([]);
    model.visibleActors.push(actor("乙"));
    model.mode = "STORY_LOCKED";
    expect(currentObjectiveActions(journal, model)).toEqual([]);
  });
  it("highlights current-place investigation and travel only to another target", () => {
    const model = scene();
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "hall", targetName: "大厅", actions: [action("调查大厅", "observe"), { ...action("前往大厅", "travel"), kind: "LOCATION" }] });
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "harbor", targetName: "码头", actions: [action("调查码头", "inspect"), { ...action("前往码头", "travel"), kind: "LOCATION" }] });
    const current = task("调查", "ACTIVE");
    const objective = { id: "goal", kind: "INSPECT", targetKey: "hall", description: "调查大厅" };
    current.payload = { progression: { version: 1, objectives: [objective] } };
    const matches = () => currentObjectiveActions(journalFor(graph(current)), model).map((item) => item.action.label);
    expect(matches()).toEqual(["调查大厅"]);
    objective.targetKey = "harbor";
    expect(matches()).toEqual([]);
    objective.kind = "TRAVEL";
    expect(matches()).toEqual(["前往码头"]);
    objective.targetKey = "hall";
    expect(matches()).toEqual([]);
  });

  it("guides an indirect travel goal using the exact authorized first action, then the destination action after arrival", () => {
    const fixture = travelFixture();
    const [next] = fixture.recommend();
    expect(fixture.recommend()).toHaveLength(1);
    expect(next.guidance).toBe("先前往连廊");
    expect(next.group).toBe(fixture.model.actionGroups[0]);
    expect(next.action).toBe(fixture.model.actionGroups[0].actions[0]);
    expect(next.action.label).toContain("体力 −1");
    expect(prepareSceneSubmission({ input: "", model: fixture.model, interaction: next })).toMatchObject({
      status: "ready", submission: { actionId: "travel", targetEntityType: "LOCATION", targetEntityKey: "passage", customInput: null },
    });
    fixture.model.location = fixture.locations[1];
    fixture.model.exits = [fixture.locations[2]];
    fixture.model.actionGroups = [{ targetType: "LOCATION", targetKey: "harbor", targetName: "码头",
      actions: [{ ...action("前往码头", "travel"), kind: "LOCATION" }] }];
    expect(fixture.recommend()).toEqual([{ group: fixture.model.actionGroups[0], action: fixture.model.actionGroups[0].actions[0] }]);
    fixture.model.location = fixture.locations[2];
    expect(fixture.recommend()).toEqual([]);
  });

  it("does not route through closed or hidden intermediate places or a closed destination", () => {
    for (const index of [1, 2]) {
      for (const patch of [{ status: "LOCKED" }, { status: "HIDDEN" }, { status: "DESTROYED" }, { status: "DISABLED" },
        { payload: { unlocked: false } }, { payload: { isUnlocked: false } }, { payload: { isVisible: false } },
        { payload: { visibility: " hidden " } }, { payload: { visibility: "SECRET" } }]) {
        const fixture = travelFixture();
        Object.assign(fixture.locations[index], patch);
        expect(fixture.recommend(), `${index}: ${JSON.stringify(patch)}`).toEqual([]);
      }
    }
  });

  it("preserves a native available direct risk or forced journey even when the destination is locked", () => {
    for (const intent of ["risk", "force_travel"]) {
      const fixture = travelFixture();
      fixture.locations[2].status = "LOCKED";
      fixture.locations[2].payload = { unlocked: false };
      const direct = { targetType: "LOCATION" as const, targetKey: "harbor", targetName: "码头",
        actions: [{ ...action("冒险前往码头（体力 −2）", intent), kind: "LOCATION" }] };
      fixture.model.actionGroups.push(direct);
      expect(fixture.recommend()).toEqual([{ group: direct, action: direct.actions[0] }]);
      direct.actions[0].available = false;
      expect(fixture.recommend()).toEqual([]);
    }
  });

  it("honors directed, active routes and does not resurrect a closed edge from legacy declarations", () => {
    const fixture = travelFixture();
    const onward = fixture.stateGraph.relations[1];
    onward.status = "LOCKED";
    fixture.locations[1].payload = { connectedLocationKeys: ["harbor"] };
    expect(fixture.recommend()).toEqual([]);
    fixture.locations[1].payload = {};
    onward.status = "ACTIVE";
    onward.payload = { visibility: "HIDDEN" };
    expect(fixture.recommend()).toEqual([]);
    onward.payload = {};
    [onward.fromEntityId, onward.toEntityId] = [onward.toEntityId, onward.fromEntityId];
    expect(fixture.recommend()).toEqual([]);
    onward.relationType = "ACTOR_AT";
    expect(fixture.recommend()).toEqual([]);
  });

  it("avoids a detour back to the current place when the useful first step is disabled, and can choose an open longer route", () => {
    const fixture = travelFixture();
    fixture.model.actionGroups[0].actions[0].available = false;
    expect(fixture.recommend()).toEqual([]); // The back alley only returns to the blocked first step.
    const garden = { ...fixture.locations[1], id: 5, entityKey: "garden", name: "花园" };
    const bridge = { ...fixture.locations[1], id: 6, entityKey: "bridge", name: "石桥" };
    fixture.stateGraph.entities.push(garden, bridge);
    fixture.connect(1, 5); fixture.connect(5, 6); fixture.connect(6, 3);
    fixture.model.actionGroups.push({ targetType: "LOCATION", targetKey: "garden", targetName: "花园",
      actions: [{ ...action("前往花园", "travel"), kind: "LOCATION" }] });
    expect(fixture.recommend().map((item) => item.guidance)).toEqual(["先前往花园"]);
    fixture.model.actionGroups[0].actions[0].available = true;
    expect(fixture.recommend().map((item) => item.guidance)).toEqual(["先前往连廊"]);
  });

  it("does not invent an action or bypass story locks and only permits the native movement capability", () => {
    for (const patch of [{ available: false }, { kind: "INTERACT" }, { intent: "inspect" }, { intent: "move" }]) {
      const fixture = travelFixture();
      Object.assign(fixture.model.actionGroups[0].actions[0], patch);
      expect(fixture.recommend()).toEqual([]);
    }
    const fixture = travelFixture();
    fixture.model.mode = "STORY_LOCKED";
    expect(fixture.recommend()).toEqual([]);
    fixture.model.mode = "EVENT_LOCKED";
    fixture.model.actionGroups[0].actions[0].available = false;
    expect(fixture.recommend()).toEqual([]);
    fixture.model.mode = "FREE_ROAM";
    fixture.model.actionGroups = [];
    expect(fixture.recommend()).toEqual([]);
  });

  it("rejects missing or foreign map scope without borrowing another branch's route", () => {
    const fixture = travelFixture();
    expect(currentObjectiveActions(fixture.journal, fixture.model)).toEqual([]);
    expect(currentObjectiveActions(fixture.journal, fixture.model, { ...fixture.stateGraph, branchId: 3 })).toEqual([]);
    expect(currentObjectiveActions(fixture.journal, fixture.model, { ...fixture.stateGraph, worldbookId: 2 })).toEqual([]);
    fixture.locations[1].branchId = 3;
    expect(fixture.recommend()).toEqual([]);
  });

  it("supports explicit legacy links only to real unambiguous places, without treating names as implicit two-way roads", () => {
    const fixture = travelFixture();
    fixture.stateGraph.relations = [];
    fixture.locations[0].payload = { connectedLocationKeys: ["passage", "unknown"] };
    fixture.locations[1].payload = { connections: ["码头"] };
    expect(fixture.recommend().map((item) => item.guidance)).toEqual(["先前往连廊"]);
    fixture.locations[1].payload = { connectedLocationNames: null, connections: ["码头"] };
    expect(fixture.recommend()).toEqual([]); // Native lookup does not fall back when the first field exists as null.
    fixture.locations[1].payload = { connections: ["码头"] };
    fixture.stateGraph.entities.push({ ...fixture.locations[2], id: 9, entityKey: "other-harbor" });
    expect(fixture.recommend()).toEqual([]);
    fixture.stateGraph.entities.at(-1)!.status = "HIDDEN";
    expect(fixture.recommend()).toEqual([]); // A duplicated name is not a reliable legacy reference.
    fixture.stateGraph.entities.pop();
    fixture.locations[1].payload = {};
    fixture.locations[2].payload = { connectedLocationNames: ["连廊"] };
    expect(fixture.recommend()).toEqual([]);
  });
  it("recommends only explicitly targeted location inspection, never a SELF observation", () => {
    const model = scene();
    const observe = action("观察当前地点", "observe");
    const self = { targetType: "SELF" as const, targetKey: null, targetName: "自身", actions: [observe, action("整理背包", "organize")] };
    model.actionGroups.push(self);
    const current = task("调查", "ACTIVE");
    const objective = { id: "goal", kind: "INSPECT", targetKey: "hall", description: "调查大厅" };
    current.payload = { progression: { version: 1, objectives: [objective] } };
    const matches = () => currentObjectiveActions(journalFor(graph(current)), model);
    expect(matches()).toEqual([]);
    const site = { targetType: "LOCATION" as const, targetKey: "hall", targetName: "大厅", actions: [observe] };
    model.actionGroups.push(site);
    expect(matches()).toEqual([{ group: site, action: observe }]);
    expect(prepareSceneSubmission({ input: "", model, interaction: matches()[0] })).toMatchObject({ status: "ready", submission: { actionId: observe.id, targetEntityType: "LOCATION", targetEntityKey: "hall" } });
    objective.targetKey = "harbor";
    expect(matches()).toEqual([]);
    objective.targetKey = "hall";
    observe.available = false;
    expect(matches()).toEqual([]);
    observe.available = true;
    model.location = null;
    expect(matches()).toEqual([]);
  });
  it("recommends only the native current-task inspection gate", () => {
    const model = scene();
    const current = task("current-task", "ACTIVE");
    const objective = { id: "goal", kind: "INSPECT", targetKey: "current-task", description: "核对当前任务" };
    current.payload = { progression: { version: 1, objectives: [objective] } };
    const group = { targetType: "TASK" as const, targetKey: "current-task", targetName: "当前任务", actions: [action("核对任务", "inspect_task"), action("查看任务", "inspect"), action("调查任务", "investigate")] };
    model.actionGroups.push(group);
    expect(currentObjectiveActions(journalFor(graph(current)), model).map((item) => item.action.intent)).toEqual(["inspect_task"]);
    objective.targetKey = "another-task";
    group.targetKey = "another-task";
    expect(currentObjectiveActions(journalFor(graph(current)), model)).toEqual([]);
  });
  it("resolves a shared template choice only when target label and intent identify one action", () => {
    const model = scene();
    const choice: NarrativeChoice = action("问乙");
    expect(resolveChoiceInteraction(choice, model)?.group.targetKey).toBe("乙");
    model.actionGroups[0].actions = [action("问乙")];
    expect(resolveChoiceInteraction(choice, model)).toBeNull();
    expect(choiceHasAmbiguousTarget(choice, model)).toBe(true);
    model.mode = "STORY_LOCKED";
    expect(resolveChoiceInteraction(choice, model)).toBeNull();
    expect(choiceHasAmbiguousTarget(choice, model)).toBe(false);
  });
  it("lists only visible available NPC speech actions for explicit dialogue", () => {
    const model = scene();
    model.actionGroups[1].actions[0].available = false;
    model.actionGroups[0].actions.push(action("攻击甲", "attack"));
    model.actionGroups.push({ targetType: "ACTOR", targetKey: "秘密NPC", targetName: "秘密NPC", actions: [action("问秘密NPC")] });
    expect(npcDialogueTargets(model).map((item) => item.action.label)).toEqual(["问甲"]);
  });
  it("lists the normalized generated ask action and keeps physical engage actions out", () => {
    const model = scene();
    const question = { ...action("追问甲"), id: "ask" };
    model.actionGroups[0].actions = [question, action("接近甲", "engage")];
    model.actionGroups[1].actions = [action("攻击乙", "attack")];
    expect(npcDialogueTargets(model).map((item) => item.action)).toEqual([question]);
    expect(resolveChoiceInteraction(question, model)?.group.targetKey).toBe("甲");
  });
  it("hides current-location travel and exact duplicate choices without removing distinct NPC targets", () => {
    const model = scene();
    const travel = action("前往大厅", "travel");
    const inspect = { ...action("检查大厅", "observe"), id: "inspect", kind: "LOCATION" };
    model.actionGroups.push({ targetType: "LOCATION", targetKey: "hall", targetName: "大厅", actions: [travel, inspect] });
    const first = action("问甲");
    expect(visibleNarrativeChoices([first, first, action("问乙"), travel, inspect], model).map((choice) => choice.label)).toEqual(["问甲", "问乙", "检查大厅"]);
    expect(resolveChoiceInteraction(inspect, model)?.group).toMatchObject({ targetType: "LOCATION", targetKey: "hall" });
    expect(distinctSceneEntities([actor("甲"), actor("甲"), actor("乙")], "乙")).toEqual([actor("甲")]);
  });
  it("publishes only current bound recommendations and keeps current disabled reasons", () => {
    const model = scene();
    const stored = action("问甲");
    const unknownTravel = { ...action("去维修间找38专用头", "travel"), id: "find_38head" };
    const unknownResource = { ...action("恢复全部电量", "rest"), id: "free_recharge" };
    const staleLabel = { ...stored, label: "问旧名字" };
    const staleIntent = { ...stored, intent: "attack" };
    const raw = [unknownTravel, unknownResource, staleLabel, staleIntent, stored];
    const before = JSON.stringify(raw);
    const current = model.actionGroups[0].actions[0];
    current.available = false;
    current.reasons = ["需要先到达目标所在地点"];
    expect(visibleNarrativeChoices(raw, model)).toEqual([{ ...stored, available: false, reasons: current.reasons }]);
    expect(JSON.stringify(raw)).toBe(before);
    expect(visibleNarrativeChoices(raw, null)).toEqual([]);
    // Canonical IDs already emitted by the resolver remain usable after a
    // legacy model alias has been reconciled on the server.
    current.id = "talk:甲";
    expect(visibleNarrativeChoices([{ ...stored, id: current.id }], model)).toHaveLength(1);
    expect(visibleNarrativeChoices([stored], model)).toEqual([]);
  });
  it("matches locked-scene recommendations without selecting an ambiguous target", () => {
    const model = scene();
    const stored = action("问乙");
    model.mode = "STORY_LOCKED";
    model.actionGroups[1].actions[0].available = false;
    model.actionGroups[1].actions[0].reasons = ["当前剧情暂时锁定了这类行动"];
    expect(visibleNarrativeChoices([stored], model)).toEqual([{ ...stored, available: false, reasons: model.actionGroups[1].actions[0].reasons }]);
    model.actionGroups[0].actions = [action("问乙")];
    expect(visibleNarrativeChoices([stored], model)).toEqual([]);
  });
  it("renders only committed progress labels and does not invent progress for empty changes", () => {
    const html = renderToStaticMarkup(createElement(TurnProgressCard, { progress: {
      summary: "找到收据", changes: [{ kind: "EVIDENCE", label: "线索：盖章收据" }], currentObjective: "找到仓库",
    } }));
    expect(html).toContain("线索：盖章收据");
    expect(html).not.toContain("100%");
    expect(html).not.toContain("任务已完成");
    const unchanged = renderToStaticMarkup(createElement(TurnProgressCard, { progress: { summary: "普通交谈", changes: [] }, onOpenJournal: () => {} }));
    expect(unchanged).toContain("本轮未记录状态变化");
    expect(unchanged).not.toMatch(/步骤已完成|查看步骤与材料|已取得/);
  });
  it("names a committed chapter start without exposing its protocol kind", () => {
    const html = renderToStaticMarkup(createElement(TurnProgressCard, { progress: {
      summary: "故事延续到清晨", changes: [{ kind: "CHAPTER_STARTED", label: "新的任务：寻找灯塔" }],
    } }));
    expect(html).toContain("新一段剧情已开启");
    expect(html).toContain("新的任务：寻找灯塔");
    expect(html).not.toContain("CHAPTER_STARTED");
  });
  it("does not repeat a local finding summary already visible in this node's prose", () => {
    const summary = "调查发现：盖章收据\n收据写着周二送货。";
    const progress = { summary, changes: [{ kind: "DISCOVERY_CONFIRMED", label: "取得线索：盖章收据" },
      { kind: "OBJECTIVE_COMPLETED", label: "完成目标：检查大厅" }] };
    const prose = `你仔细查看眼前的痕迹。\n\n${summary}`;
    const html = renderToStaticMarkup(createElement(TurnProgressCard, { progress, prose }));
    expect(html).not.toContain("收据写着周二送货。");
    expect(html).toContain("取得线索：盖章收据");
    expect(html).toContain("目标步骤已完成");
    expect(html).not.toContain("完成目标：检查大厅");
    expect(progress.summary).toBe(summary);
  });
  it("keeps additional summary information but compacts a chapter result already in prose", () => {
    const resolution = "阶段结局：收据记载周二到货，尚未核对实物。";
    const hook = "后续线索（待验证）：向码头核对签收人。";
    const progress = { summary: `对方同意下次再谈。\n${resolution}\n${hook}`, changes: [
      { kind: "CHAPTER_RESOLVED", label: resolution }, { kind: "TASK_COMPLETED", label: "完成任务：追查收据" },
      { kind: "MEMORY", label: "甲记住了这次交谈" }] };
    const prose = `“我还有事，明天再来。”\n\n${resolution}\n${hook}`;
    const shown = turnProgressPresentation(progress, prose);
    expect(shown.summary).toBe("对方同意下次再谈。");
    expect(shown.title).toBe("本章步骤已完成");
    expect(shown.changes[0].label).toBe("阶段归纳已记入剧情与任务。");
    expect(shown.changes).toHaveLength(2);
    expect(shown.changes[1]).toEqual(progress.changes[2]);
    expect(progress.changes[0].label).toBe(resolution);
    const html = renderToStaticMarkup(createElement(TurnProgressCard, { progress, prose }));
    expect(html).toContain("对方同意下次再谈。");
    expect(html).not.toContain("收据记载周二到货");
    expect(html).not.toContain("下一段剧情");
  });
  it("combines step and chapter completion while retaining material, resource and journal access", () => {
    const progress = { summary: "", changes: [
      { kind: "OBJECTIVE_COMPLETED", label: "完成目标：确认所有数量正确" },
      { kind: "TASK_COMPLETED", label: "完成任务：确认真相" },
      { kind: "CHAPTER_RESOLVED", label: "材料尚未解释页片归属。" },
      { kind: "DISCOVERY_CONFIRMED", label: "取得线索：纸面字迹" },
      { kind: "LOCAL_ACTION_EFFECT", label: "电量：5 → 3" },
    ] };
    const original = JSON.stringify(progress);
    const html = renderToStaticMarkup(createElement(TurnProgressCard, { progress, prose: "材料尚未解释页片归属。", onOpenJournal: () => {} }));
    expect(html.match(/本章步骤已完成/g)).toHaveLength(1);
    expect(html).toContain("阶段归纳已记入"); expect(html).toContain("纸面字迹"); expect(html).toContain("电量：5 → 3");
    expect(html).toContain("查看步骤与材料"); expect(html).not.toMatch(/确认所有数量正确|确认真相|本轮未记录状态变化/);
    expect(JSON.stringify(progress)).toBe(original);
    const chapterOnly = renderToStaticMarkup(createElement(TurnProgressCard, { progress: { summary: "", changes: [progress.changes[1]] } }));
    expect(chapterOnly).toContain("本章步骤已完成"); expect(chapterOnly).not.toContain("本轮未记录状态变化");
  });
  it("preserves unseen results and does not infer chapter completion from an ordinary goal", () => {
    const progress = { summary: "这不能证明货物已经到达。", changes: [{ kind: "CHAPTER_RESOLVED", label: "阶段结局：只有一份未核实的收据。" }] };
    expect(turnProgressPresentation(progress).summary).toBe(progress.summary);
    expect(turnProgressPresentation(progress, "货物已经到达。").changes).toEqual(progress.changes);
    expect(turnProgressPresentation(progress, "货物已经到达。").summary).toBe(progress.summary);
    expect(turnProgressPresentation({ summary: "与老周交谈", changes: [{ kind: "OBJECTIVE_COMPLETED", label: "完成目标：问老周" }] }).summary).toBe("");
    expect(turnProgressPresentation({ summary: "从营地前往矮丘。", changes: [{ kind: "OBJECTIVE_COMPLETED", label: "完成目标：前往矮丘" }] }).summary).toBe("");
    expect(turnProgressPresentation({ summary: "原话复核确认，目标进度已更新", changes: [{ kind: "OBJECTIVE_COMPLETED", label: "完成目标：问师傅" }] }).summary).toBe("");
    expect(turnProgressPresentation({ summary: "完成调查", changes: [{ kind: "OBJECTIVE_COMPLETED", label: "完成目标：调查大厅" }] }).title).toBe("本轮结果");
  });
  it("shows only actual completed objectives and the first pending public description", () => {
    const task = { ...actor("线索"), entityType: "TASK", payload: { progression: {
      version: 1, completedObjectiveIds: ["first", "first", "unknown"],
      objectives: [
        { id: "first", description: "已完成目标" },
        { id: "second", description: "当前公开目标", requiredReplyText: "NPC秘密条件" },
        { id: "third", description: "未来剧情秘密" },
      ], objectiveEvidence: { first: { text: "私有证据原文" } },
    } } };
    const visible = taskObjectiveProgress(task);
    expect(visible).toEqual({ completed: 1, total: 3, currentObjective: "当前公开目标" });
    expect(JSON.stringify(visible)).not.toMatch(/秘密|证据/);
    expect(taskObjectiveProgress({ ...task, payload: { progression: { version: 2, objectives: [] } } })).toBeNull();
    expect(taskObjectiveProgress({ ...task, payload: { progression: { version: 1, objectives: [{ id: "same" }, { id: "same" }] } } })).toBeNull();
    expect(taskObjectiveProgress({ ...task, payload: {} })).toBeNull();
    expect(taskObjectiveProgress({ ...task, status: "COMPLETED" })?.currentObjective).toBeNull();
    expect(taskObjectiveProgress({ ...task, status: "OPEN" })?.currentObjective).toBeNull();
  });
  it.each(["OPEN", "ACTIVE", "IN_PROGRESS", "FAILED", "CANCELLED"])("does not offer continuation when another managed task is %s", (status) => {
    const feedback = chapter(graph(task("未结束的前段", status), task("末段", "COMPLETED")));
    expect(feedback.chainCompleted).toBe(false);
    expect(feedback.managedTaskCount).toBe(2);
    expect(feedback.currentObjective).not.toBe("末段");
  });
  it("offers continuation only for the completed whole chain and clears the old current objective", () => {
    const feedback = chapter(graph(task("前段", "COMPLETED"), task("末段", "COMPLETED")));
    expect(feedback).toMatchObject({ ready: true, chainCompleted: true, managedTaskCount: 2, currentObjective: null, activeProgress: null });
    const started = chapter(graph(task("前段", "COMPLETED"), task("末段", "COMPLETED"), task("新篇", "ACTIVE")));
    expect(started.chainCompleted).toBe(false);
    expect(started.currentObjective).toBe("新篇的公开目标");
    expect(started.activeProgress).toEqual({ completed: 1, total: 2, currentObjective: "新篇的公开目标" });
    expect(JSON.stringify(started)).not.toMatch(/秘密|私有|证据/);
  });
  it("requires a confirmed graph for this world and branch, with at least one managed task", () => {
    expect(chapter(null).ready).toBe(false);
    expect(chapter({ ...graph(task("末段", "COMPLETED")), branchId: 3 }).ready).toBe(false);
    expect(chapter({ ...graph(task("末段", "COMPLETED")), worldbookId: 4 }).ready).toBe(false);
    expect(chapter(graph({ ...task("末段", "COMPLETED"), branchId: 3 })).ready).toBe(false);
    expect(chapter(graph()).chainCompleted).toBe(false);
    const legacy = chapter(graph({ ...task("末段", "COMPLETED"), payload: {} }));
    expect(legacy.chainCompleted).toBe(false);
    expect(legacy.currentObjective).toBeNull();
    expect(chapter(graph(), "旧世界的文字目标").currentObjective).toBe("旧世界的文字目标");
  });
  it("does not ignore a malformed unfinished contract or infer task completion from objective counts", () => {
    const malformed = { ...task("有问题的任务", "OPEN"), payload: { progression: null } };
    expect(chapter(graph(task("末段", "COMPLETED"), malformed)).chainCompleted).toBe(false);
    expect(chapter(graph({ ...task("末段", "COMPLETED"), status: "IN_PROGRESS" })).chainCompleted).toBe(false);
  });
  it("uses the active task's first public goal when the node still points to a finished task", () => {
    const feedback = chapter(graph(task("末段", "COMPLETED"), task("进行中的任务", "IN_PROGRESS")));
    expect(feedback.currentObjective).toBe("进行中的任务的公开目标");
    expect(chapter(graph(task("第一任务", "ACTIVE"), task("第二任务", "IN_PROGRESS")), "第二任务").currentObjective).toBe("第二任务的公开目标");
  });
  it("builds zero-configuration continuation without carrying a dialogue target or action", () => {
    const submission = buildStoryContinuationSubmission();
    expect(submission).toEqual({ mode: "CONTINUE_STORY", selectedChoice: null, customInput: null,
      actionId: null, targetEntityType: null, targetEntityKey: null, interactionMode: null });
    expect(buildStoryContinuationSubmission("  ").customInput).toBeNull();
    expect(buildStoryContinuationSubmission("  想探索灯塔  ")).toEqual({ ...submission, customInput: "想探索灯塔" });
  });
});
