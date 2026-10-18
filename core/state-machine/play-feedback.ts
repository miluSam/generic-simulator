import type { GenerateNarrativeTurnInput, InteractionEntity, NarrativeChoice, NarrativeGenerationFailureKind, NarrativeProgress, NarrativeTurnOutcome, SceneInteractionModel, SimulationStateGraph } from "../../app/tauri/types";
import { canConfirmInspectionInput, inferSceneInteraction, interactionEntityNames, isCurrentSceneObservation, isNpcDialogueInteraction, prepareSceneSubmission, sceneFreeInputBlockReason, type InteractionInference, type PreparedSceneSubmission, type SceneInteraction } from "./interaction-inference";
import { asRecord, readStringArray } from "./types";
import type { TaskSourceReference } from "./task-source";
import { authoringReviewFeedback, authoringReviewMessage } from "./authoring-review";

/** Match only host-authored error envelopes; never infer a verdict from model text. */
export function narrativeFailureKind(error: unknown): NarrativeGenerationFailureKind {
  const message = error instanceof Error ? error.message : error;
  if (message === "CONTINUATION_STRUCTURE_REJECTED") return "CONTINUATION_STRUCTURE_REJECTED";
  const authoring = authoringReviewFeedback(error);
  if (authoring) return authoring.kind === "revision" ? "AUTHORING_REVIEW_REJECTED" : "AUTHORING_REVIEW_UNAVAILABLE";
  if (typeof message === "string" && /^世界技能(?:流式)?返回无效 JSON(?:[：:，。]|$)/u.test(message)) return "MODEL_OUTPUT_INVALID";
  if (message === "AI 旁白未通过事实验收，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型") return "FACT_REVIEW_REJECTED";
  if (message === "AI 旁白的事实核验信心不足，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型") return "FACT_REVIEW_LOW_CONFIDENCE";
  if (message === "AI 旁白的事实验收未能完成，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型") return "FACT_REVIEW_UNAVAILABLE";
  return "UNKNOWN";
}

/** A Noul probability does not identify a particular false claim or its cause. */
export function narrativeFailureMessage(kind: NarrativeGenerationFailureKind | null | undefined): string {
  switch (kind) {
    case "CONTINUATION_STRUCTURE_REJECTED":
      return "作者预案未通过本地玩法检查，尚未进入内容审核，剧情没有推进。方向输入已保留；完整原稿可用时，可在续章区域明确修订，不会自动重试。";
    case "AUTHORING_REVIEW_REJECTED":
      return "作者预案尚未通过审核，原进度没有变化，方向输入已保留。可查看续章区域的修订入口，明确修订后重新审核；不会自动重试。";
    case "AUTHORING_REVIEW_UNAVAILABLE":
      return "作者预案审核未能完成，并不表示你的方向有问题。原进度没有变化，方向输入已保留；不会自动重试。";
    case "MODEL_OUTPUT_INVALID":
      return "模型返回的结果格式不完整，本轮未保存，剧情与任务没有推进。输入已保留，可重新发送或选择其他可用行动；不会自动重试。";
    case "FACT_REVIEW_REJECTED":
      return "本轮正文未通过事实核验，无法确认它符合当前行动规则，因此未保存。输入已保留，可重新发送或选择其他可用行动；不会自动重试。";
    case "FACT_REVIEW_LOW_CONFIDENCE":
      return "本轮核验信心不足，未达到确认门槛，因此未保存；这不表示已发现具体违规。输入已保留，可重新发送或选择其他可用行动；不会自动重试。";
    case "FACT_REVIEW_UNAVAILABLE":
      return "本轮事实核验未能完成，结果未保存。输入已保留，可稍后重新发送或选择其他可用行动；不会自动重试。";
    default:
      return "本轮生成未完成，输入已保留。请先核对当前进度，再决定是否重新发送或选择其他可用行动；不会自动重试。";
  }
}

/** Live events and rejected IPC calls must not display raw candidate prose or
 * provider errors. Recovery uses the same safe presenter with a stored kind. */
export function narrativeErrorMessage(error: unknown): string {
  return authoringReviewMessage(error) ?? narrativeFailureMessage(narrativeFailureKind(error));
}

/** A committed record is not necessarily an executed action. Warnings about
 * NPC classification or unchanged numbers do not determine this outcome. */
export function narrativeOutcomeMessage(outcome: NarrativeTurnOutcome | null | undefined, background = false, progress?: NarrativeProgress | null): string | null {
  if (outcome === "NOT_EXECUTED") {
    const detail = narrativeNoExecutionFeedback(outcome, progress)!;
    return `${detail.initialPublicSetup ? "开场旁白未采用" : "本轮未执行"}：${detail.explanation}${detail.initialPublicSetup ? " 已显示作者设定的起始处境，可从当前可用行动继续。" : " 可使用下方输入或当前目标的可用行动继续。"} 不会自动重试。`;
  }
  if (outcome === "COMPLETED") return background ? "后台生成已完成，已载入最新进度。" : null;
  return "已载入本轮记录，但暂时无法确认行动是否完成。输入已保留，请先查看记录，再决定是否重新发送；不会自动重试。";
}

export type NoExecutionFeedback = { reason: "FACT_REVIEW_REJECTED" | "FACT_REVIEW_LOW_CONFIDENCE" | "FACT_REVIEW_UNAVAILABLE" | "UNKNOWN"; label: string; explanation: string; initialPublicSetup: boolean;
  /** 宿主写入的违规类别说明（只有类别，没有被拒正文）；旧记录为空。 */
  issues: string[] };
/** Only recognize the host's complete notice on a host-confirmed no-op. A model
 * probability or words in prose do not establish why a turn was not executed. */
export function narrativeNoExecutionFeedback(outcome: NarrativeTurnOutcome | null | undefined, progress?: NarrativeProgress | null): NoExecutionFeedback | null {
  if (outcome !== "NOT_EXECUTED") return null;
  const initialPublicSetup = progress?.changes.some(change => change.kind === "INITIAL_PUBLIC_SETUP"
    && change.label === "以下为作者设定的起始处境；AI 开场未获确认，任务尚未推进。") ?? false;
  const notices = progress?.changes.filter(change => change.kind === "MECHANICAL_REVIEW").map(change => change.label) ?? [];
  const issues = progress?.changes.filter(change => change.kind === "REVIEW_ISSUE").map(change => change.label) ?? [];
  if (notices.includes("AI 旁白的事实核验信心不足，已采用本地结果；没有执行未确认的行动，也未推进任务。"))
    return { initialPublicSetup, issues, reason: "FACT_REVIEW_LOW_CONFIDENCE", label: "核验信心不足", explanation: "核验结果未达到确认门槛，已保留未执行记录，任务没有推进。这不表示已发现具体违规，也不表示你的目标不可行。" };
  if (notices.includes("AI 旁白未通过事实验收，已采用本地结果；没有执行未确认的行动，也未推进任务。"))
    return { initialPublicSetup, issues, reason: "FACT_REVIEW_REJECTED", label: "正文核验未通过", explanation: "生成的正文未通过事实核验，已保留未执行记录，任务没有推进。这不表示你的目标一定不可行。" };
  if (notices.includes("AI 旁白的事实验收未能完成，已采用本地结果；没有执行未确认的行动，也未推进任务。"))
    return { initialPublicSetup, issues, reason: "FACT_REVIEW_UNAVAILABLE", label: "正文核验未完成", explanation: "本轮事实核验未能完成，已保留未执行记录，任务没有推进；这不是行动规则已拒绝的结论。" };
  return { initialPublicSetup, issues, reason: "UNKNOWN", label: "原因未记录", explanation: "这条记录没有确认新的行动结果，也没有可核对的具体原因，不能据此判断行动是否可行。" };
}

export function currentInputActionFeedback(inference: InteractionInference | null): { label: string; explanation: string } {
  if (inference?.status === "matched") return { label: "当前输入已绑定行动", explanation: `${inference.group.targetName} · ${inference.action.label}。请核对目标和行动条件。` };
  if (inference?.status === "blocked" && inference.reasonCode) return { label: "当前行动条件未满足", explanation: inference.message };
  if (inference?.status === "ambiguous") return { label: "当前输入需要明确选择", explanation: inference.message };
  if (inference?.status === "blocked") return { label: "当前输入尚未明确绑定行动", explanation: inference.message };
  return { label: "当前输入按自由描述处理", explanation: "你可以保留自由观察或表达的原意，不必改成别的行动。若希望实际移动、调查或使用物品，可选择对应的已有行动，或主动匹配一次。" };
}

/** Compact only text already visible in this node's prose; keep the persisted
 * summary and journal unchanged, including any additional summary information. */
// 「与老周交谈」「从营地前往矮丘」「原话复核确认…」这类只复述本轮行动的摘要，正文或提示已经写了，不再挂「叙述摘要」重复一遍
const ACTION_ECHO = /^(?:与.{1,12}(?:交谈|说话)|从.{1,12}(?:前往|来到|回到).{1,12}|原话复核确认，目标进度已更新)。?$/u;

export function turnProgressPresentation(progress: NarrativeProgress, prose = "") {
  const normalize = (text: string) => text.replace(/\s+/gu, " ").trim();
  const visibleProse = normalize(prose);
  const alreadyVisible = (text: string) => Boolean(normalize(text)) && visibleProse.includes(normalize(text));
  const summary = alreadyVisible(progress.summary) ? "" : progress.summary.split(/\r?\n/u)
    .map((paragraph) => paragraph.trim()).filter((paragraph) => paragraph && !alreadyVisible(paragraph) && !ACTION_ECHO.test(paragraph)).join("\n");
  const chapterCompleted = progress.changes.some((change) => ["TASK_COMPLETED", "CHAPTER_RESOLVED"].includes(change.kind));
  const title = progress.changes.some((change) => change.kind === "CHAPTER_STARTED") ? "新一段剧情已开启"
    : chapterCompleted ? "本章步骤已完成" : "本轮结果";
  let stepShown = false;
  return {
    title,
    summary,
    hasStepResults: progress.changes.some((change) => ["OBJECTIVE_COMPLETED", "TASK_COMPLETED", "CHAPTER_RESOLVED"].includes(change.kind)),
    // Completing an authored goal is not proof of every claim in its wording.
    // Its full description remains in the journal; preserve the stored receipt.
    changes: progress.changes.flatMap((change) => {
      if (change.kind === "OBJECTIVE_COMPLETED") {
        if (chapterCompleted || stepShown) return [];
        stepShown = true;
        return [{ ...change, label: "目标步骤已完成" }];
      }
      if (change.kind === "TASK_COMPLETED") return title === "本章步骤已完成" ? [] : [{ ...change, label: "本章步骤已完成" }];
      return [change.kind === "CHAPTER_RESOLVED" && alreadyVisible(change.label)
        ? { ...change, label: "阶段归纳已记入剧情与任务。" } : change];
    }),
  };
}

export function interactionKey({ group, action }: SceneInteraction): string {
  return JSON.stringify([group.targetType, group.targetKey, action.id]);
}

export function distinctSceneEntities(entities: InteractionEntity[], excludedKey?: string): InteractionEntity[] {
  return [...new Map(entities.filter((entity) => entity.entityKey !== excludedKey)
    .map((entity) => [`${entity.entityType}:${entity.entityKey}`, entity])).values()];
}

export function npcDialogueTargets(model: SceneInteractionModel | null): SceneInteraction[] {
  const visible = new Set(model?.visibleActors.map((actor) => actor.entityKey));
  return (model?.actionGroups ?? []).flatMap((group) => group.actions.map((action) => ({ group, action })))
    .filter((item) => item.action.available && visible.has(item.group.targetKey ?? "") && isNpcDialogueInteraction(item));
}

/** These are explicit host capabilities, never model-authored inspect/use labels. */
export function itemRecordActions(model: SceneInteractionModel | null): SceneInteraction[] {
  if (!model || model.mode !== "FREE_ROAM" || sceneFreeInputBlockReason(model) || model.lockedReason) return [];
  const candidates = model.actionGroups.flatMap((group) => group.actions.map((action) => ({ group, action })))
    .filter(({ group, action }) => action.available && (
      group.targetType === "ITEM" && Boolean(group.targetKey) && action.kind === "ITEM"
        && action.intent === "view_item_record" && action.id === `host:view_item_record:${group.targetKey}`
      || group.targetType === "SELF" && action.kind === "SELF"
        && action.intent === "view_inventory_records" && action.id === "host:view_inventory_records"));
  // Duplicate capabilities are not a reliable confirmation target.
  return candidates.filter((item) => candidates.filter((other) => other.action.id === item.action.id).length === 1);
}

export type ItemRecordInputOption = SceneInteraction & {
  worldbookId: number; branchId: number; input: string; itemKeys: string[]; itemNames: string[]; wholeInventory: boolean;
};

function staysAtCurrentLocation(name: string, model: SceneInteractionModel): boolean {
  if (!model.location) return false;
  if (["原地", "这里", "此处"].includes(name)) return true;
  const names = new Map<string, Set<string>>();
  for (const entity of [model.location, ...model.exits]) names.set(entity.entityKey, new Set(interactionEntityNames(entity)));
  for (const group of model.actionGroups.filter((group) => group.targetType === "LOCATION" && group.targetKey)) {
    if (!names.has(group.targetKey!)) names.set(group.targetKey!, new Set());
    names.get(group.targetKey!)!.add(group.targetName.replace(/\s+/gu, "").toLowerCase());
  }
  // A local place-name suffix (温室值班台 → 值班台) is accepted only when
  // every other currently exposed location/alias remains distinguishable.
  const matches = [...names].filter(([, aliases]) => [...aliases].some((alias) => alias === name || name.length >= 2 && alias.endsWith(name)));
  return matches.length === 1 && matches[0][0] === model.location.entityKey;
}

/** A deliberately small confirmation grammar. Unknown nouns, mixed actions,
 * questions and quoted speech remain editable input rather than partial success. */
export function itemRecordInputOption(input: string, model: SceneInteractionModel | null): ItemRecordInputOption | null {
  const actions = itemRecordActions(model);
  if (!model || !actions.length || /[?？“”‘’「」『』"']/u.test(input)) return null;
  const clauses = input.replace(/\s+/gu, "").toLowerCase().split(/[，,。；;\n]/u).filter(Boolean);
  if (!clauses.length) return null;
  const staying = clauses[0].match(/^我(?:仍|继续)?(?:留在|待在|站在)(.+)$/u);
  if (staying) {
    if (!staysAtCurrentLocation(staying[1], model)) return null;
    clauses.shift();
    if (!clauses.length) return null;
  }
  // Preserve explicit restrictions without pretending to perform a second act.
  // The noun may be an unmodelled object (e.g. 阀门); action/sequence tails do not pass.
  if (clauses.slice(1).some((clause) => {
    const restriction = clause.match(/^(?:也|先)?(?:不|不要|无需)(?:消耗或补充|操作|使用|消耗|补充|检测|测试|修理|拆卸|取走|拿取|打开|移动)([\p{L}\p{N}]{0,24})$/u);
    return !restriction || /然后|之后|接着|再|并|但|而|和|与|及|用|修|开|拿|取|走|去|问|说|检测|测试|操作|消耗/u.test(restriction[1]);
  })) return null;
  const command = clauses[0].match(/^(?:我(?:想|要)?|请)?(?:现在)?(?:只|仅)?(?:核对|查看|查阅|看看|检查)(?:一下)?(.+)$/u);
  if (!command) return null;
  const names = command[1].split(/以及|和|与|及|、/u);
  if (names.some((name) => !name)) return null;
  const items = actions.filter((item) => item.group.targetType === "ITEM");
  const matched = new Map<string, SceneInteraction>();
  let collection = false;
  for (const raw of names) {
    const name = raw.replace(/^(?:我的|我随身的|背包里的|随身的)/u, "")
      .replace(/(?:的)?(?:已有)?(?:资料|记录|信息|规格|参数|说明)$/u, "");
    if (["工具", "物品", "背包", "整个背包", "随身物品", "所有物品", "全部物品", "已有物品"].includes(name)) {
      collection = true; continue;
    }
    const found = items.filter((item) => {
      const entity = model.usableItems.find((entity) => entity.entityKey === item.group.targetKey);
      const aliases = [...(entity ? interactionEntityNames(entity) : []), item.group.targetName.replace(/\s+/gu, "").toLowerCase()];
      // Only a unique name suffix, never an arbitrary substring or a property
      // inferred from the description. Ambiguity across owned items fails below.
      return aliases.some((alias) => alias === name || name.length >= 2 && alias.endsWith(name));
    });
    if (found.length !== 1) return null;
    matched.set(found[0].group.targetKey!, found[0]);
  }
  const wholeInventory = collection || matched.size > 1;
  const selected = wholeInventory ? actions.find((item) => item.group.targetType === "SELF") : [...matched.values()][0];
  if (!selected) return null;
  return { ...selected, worldbookId: model.worldbookId, branchId: model.branchId, input, wholeInventory,
    itemKeys: [...matched.keys()], itemNames: [...matched.values()].map((item) => item.group.targetName) };
}

export function prepareItemRecordSubmission({ input, model, option }: {
  input: string; model: SceneInteractionModel | null; option: ItemRecordInputOption;
}): PreparedSceneSubmission {
  const current = itemRecordInputOption(input, model);
  if (!current || current.worldbookId !== option.worldbookId || current.branchId !== option.branchId
    || current.input !== option.input || interactionKey(current) !== interactionKey(option)
    || current.action.label !== option.action.label || current.wholeInventory !== option.wholeInventory
    || JSON.stringify(current.itemKeys) !== JSON.stringify(option.itemKeys)) {
    return { status: "blocked", message: "输入、物品或可用资料查看已改变，请重新确认。" };
  }
  const prepared = prepareSceneSubmission({ input, model, interaction: current });
  return prepared.status === "ready" ? { ...prepared, submission: { ...prepared.submission, customInput: input } } : prepared;
}

export type NarrativeHistoryLoad = {
  worldbookId: number;
  branchId: number | null;
  status: "loading" | "ready" | "error";
  error?: string;
};

/** An empty list is an opening only after history and both scene reads agree. */
export function narrativeReadiness({ worldbookId, activeWorldbookId, branchId, history, scene, graph, refreshing }: {
  worldbookId: number; activeWorldbookId: number; branchId: number | null;
  history: NarrativeHistoryLoad | null; scene: SceneInteractionModel | null;
  graph: SimulationStateGraph | null; refreshing: boolean;
}): "loading" | "error" | "ready" {
  if (!worldbookId || worldbookId !== activeWorldbookId || refreshing || !history
    || history.worldbookId !== worldbookId || history.branchId !== branchId || history.status === "loading") return "loading";
  if (history.status === "error" || !scene || !graph) return "error";
  if (scene.worldbookId !== worldbookId || graph.worldbookId !== worldbookId
    || scene.branchId !== graph.branchId || (branchId !== null && graph.branchId !== branchId)
    || graph.entities.some((entity) => entity.worldbookId !== worldbookId || entity.branchId !== graph.branchId)) return "error";
  return "ready";
}

export type PublicTaskObjective = {
  id: string;
  description: string;
  status: "completed" | "next" | "pending";
  kind: string;
  targetKey: string | null;
  heardClue: string | null;
  actionExcerpt: string | null;
  source: TaskSourceReference | null;
  observedFinding: { title: string; content: string } | null;
  /** Missing is legacy; null means a declared but invalid binding, never a generic inspection. */
  toolAction?: { actionId: string; itemKey: string } | null;
};
export type PublicTaskRecord = {
  key: string; name: string; completed: number; total: number; objectives: PublicTaskObjective[];
  resolution: { question: string; summary: string; nextHook: string } | null;
};
export type StoryJournal = { current: PublicTaskRecord | null; completed: PublicTaskRecord[] };

/** Presentation of the public, validated journal projection only. This neither
 * changes completion nor upgrades an utterance or narrative record to truth. */
export function objectiveStepPresentation(objective: PublicTaskObjective): { statusLabel: string } {
  if (objective.status !== "completed") return { statusLabel: objective.status === "next" ? "下一步" : "待进行" };
  const source = objective.source;
  const hasSource = source?.kind === objective.kind && Boolean(objective.targetKey) && source.targetKey === objective.targetKey
    && Number.isSafeInteger(source.sourceNodeId) && source.sourceNodeId > 0;
  if (objective.kind === "TALK") return { statusLabel: hasSource && objective.heardClue?.trim()
    ? "已取得人物说法" : "步骤已完成 · 来源记录不完整" };
  if (objective.kind === "INSPECT") return { statusLabel: !hasSource ? "步骤已完成 · 来源记录不完整"
    : objective.observedFinding ? "已记录现场材料"
    : objective.actionExcerpt?.trim() ? "已保存调查记录" : "步骤已完成 · 来源记录不完整" };
  return { statusLabel: "步骤已完成" };
}

function readToolAction(value: unknown): NonNullable<PublicTaskObjective["toolAction"]> | null {
  const record = asRecord(value);
  const exactId = (value: unknown): value is string => typeof value === "string" && value.length > 0
    && value === value.trim() && !/[{}]/u.test(value);
  return Object.keys(record).length === 2 && exactId(record.actionId) && exactId(record.itemKey)
    ? { actionId: record.actionId, itemKey: record.itemKey } : null;
}

function matchesToolEvidence(objective: Record<string, unknown>, source: Record<string, unknown>): boolean {
  if (!Object.prototype.hasOwnProperty.call(objective, "toolAction")) return true;
  const binding = readToolAction(objective.toolAction), actual = readToolAction(source.toolAction);
  return Boolean(binding && actual && source.actionId === binding.actionId
    && actual.actionId === binding.actionId && actual.itemKey === binding.itemKey);
}

/** A whitelist view of this branch's public task history. Never return payloads,
 * reply gates, semantic receipts, unopened tasks or NPC-private state. */
export function storyJournal({ graph, worldbookId, branchId, currentTaskName }: {
  graph: SimulationStateGraph | null; worldbookId: number; branchId: number | null; currentTaskName?: string | null;
}): StoryJournal {
  const empty = { current: null, completed: [] };
  if (!storyChapterFeedback({ graph, worldbookId, branchId }).ready || !graph) return empty;
  const tasks = graph.entities.filter((entity) => entity.entityType === "TASK" && taskObjectiveProgress(entity));
  const active = tasks.filter((task) => ["ACTIVE", "IN_PROGRESS"].includes(task.status));
  const namedCurrent = graph.entities.find((task) => task.entityType === "TASK"
    && ["ACTIVE", "IN_PROGRESS"].includes(task.status) && task.name === currentTaskName?.trim());
  const current = namedCurrent ? active.find((task) => task === namedCurrent) : active[0];
  function publicTask(task: typeof tasks[number]): PublicTaskRecord {
    const progression = asRecord(asRecord(task.payload).progression);
    const completedIds = new Set(Array.isArray(progression.completedObjectiveIds) ? progression.completedObjectiveIds.filter((id): id is string => typeof id === "string") : []);
    const evidenceById = asRecord(progression.objectiveEvidence);
    const rawObjectives = (progression.objectives as unknown[]).map(asRecord);
    const positiveNode = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value > 0;
    const nonempty = (value: unknown): value is string => typeof value === "string" && Boolean(value.trim());
    const findings = (Array.isArray(progression.confirmedFindings) ? progression.confirmedFindings : []).map(asRecord).filter((finding) => {
      const objective = rawObjectives.find((item) => item.id === finding.objectiveId);
      if (!objective || !completedIds.has(objective.id as string)) return false;
      const evidence = asRecord(evidenceById[objective.id as string]);
      const authored = asRecord(objective.authoredFinding);
      return finding.taskKey === task.entityKey && finding.claimScope === "OBSERVED_ARTIFACT" && objective.kind === "INSPECT"
        && nonempty(objective.targetKey) && finding.locationKey === objective.targetKey
        && evidence.kind === "INSPECT" && evidence.targetKey === objective.targetKey && asRecord(evidence.evidence).source === "ACTION"
        && matchesToolEvidence(objective, asRecord(evidence.evidence))
        && nonempty(asRecord(evidence.evidence).actionId)
        && positiveNode(finding.sourceNodeId) && evidence.sourceNodeId === finding.sourceNodeId
        && ["id", "title", "content"].every((key) => nonempty(finding[key]) && finding[key] === authored[key]);
    });
    let nextFound = false;
    const objectives = rawObjectives.map((objective): PublicTaskObjective => {
      const id = objective.id as string;
      const done = completedIds.has(id);
      const status = done ? "completed" : !nextFound && task.status !== "COMPLETED" ? "next" : "pending";
      if (!done) nextFound = true;
      const evidence = asRecord(evidenceById[id]);
      const source = asRecord(evidence.evidence);
      const matchingEvidence = evidence.objectiveId === undefined || evidence.objectiveId === id;
      const heard = done && matchingEvidence && objective.kind === "TALK" && typeof objective.targetKey === "string" && objective.targetKey.trim()
        && evidence.kind === "TALK" && evidence.targetKey === objective.targetKey
        && source.source === "NPC_REPLY" && source.claimScope === "NPC_SAID" && typeof source.text === "string" ? source.text.trim() : "";
      const quote = Array.from(heard);
      const inspection = done && matchingEvidence && objective.kind === "INSPECT" && nonempty(objective.targetKey)
        && evidence.kind === "INSPECT" && evidence.targetKey === objective.targetKey
        && source.source === "ACTION" && nonempty(source.actionId) && matchesToolEvidence(objective, source);
      // The server validates the committed node/snapshot again. A completion
      // flag alone must never open an arbitrary narrative source.
      const canReadSource = (Boolean(heard) || inspection) && evidence.objectiveId === id
        && positiveNode(evidence.sourceNodeId);
      const actionText = inspection && nonempty(source.text) ? Array.from(source.text.trim()) : [];
      const finding = findings.find((item) => item.objectiveId === id);
      return {
        id, description: typeof objective.description === "string" && objective.description.trim() ? objective.description.trim() : "未命名目标",
        status, kind: typeof objective.kind === "string" ? objective.kind : "",
        targetKey: typeof objective.targetKey === "string" ? objective.targetKey : null,
        heardClue: heard ? quote.slice(0, 240).join("") + (quote.length > 240 ? "…" : "") : null,
        actionExcerpt: actionText.length ? actionText.slice(0, 240).join("") + (actionText.length > 240 ? "…" : "") : null,
        source: canReadSource ? { kind: objective.kind as "INSPECT" | "TALK", targetKey: objective.targetKey as string, sourceNodeId: evidence.sourceNodeId as number } : null,
        observedFinding: finding ? { title: finding.title as string, content: finding.content as string } : null,
        ...(status === "next" && Object.prototype.hasOwnProperty.call(objective, "toolAction")
          ? { toolAction: objective.kind === "INSPECT" ? readToolAction(objective.toolAction) : null } : {}),
      };
    });
    const completed = objectives.filter((objective) => objective.status === "completed").length;
    const resolution = asRecord(progression.chapterResolution);
    const authoredChapter = asRecord(progression.chapter);
    const nextHook = asRecord(resolution.nextHook);
    const findingIds = findings.map((finding) => finding.id);
    const resolutionIds = Array.isArray(resolution.findingIds) ? resolution.findingIds : [];
    const finalObjective = rawObjectives[rawObjectives.length - 1];
    const finalEvidence = asRecord(evidenceById[finalObjective.id as string]);
    const finalReply = asRecord(finalEvidence.evidence), recheck = asRecord(finalEvidence.recheck);
    // Rechecking closes the chapter now but preserves the earlier utterance as
    // its source. This is a host receipt, not permission to relabel any source.
    const recheckedCompletion = finalObjective.kind === "TALK" && finalEvidence.objectiveId === finalObjective.id
      && finalEvidence.kind === "TALK" && nonempty(finalObjective.targetKey) && finalEvidence.targetKey === finalObjective.targetKey
      && finalReply.source === "NPC_REPLY" && finalReply.claimScope === "NPC_SAID" && nonempty(finalReply.text)
      && positiveNode(finalEvidence.sourceNodeId) && recheck.version === 1
      && recheck.originalDialogueNodeId === finalEvidence.sourceNodeId
      && positiveNode(recheck.verificationNodeId) && recheck.verificationNodeId === resolution.sourceNodeId
      && recheck.verificationNodeId > finalEvidence.sourceNodeId
      && positiveNode(recheck.reviewCallId);
    const validResolution = task.status === "COMPLETED" && completed === objectives.length && findingIds.length > 0
      && resolution.taskKey === task.entityKey && ["AUTHORED_RESOLUTION", "EVIDENCE_SUMMARY"].includes(resolution.claimScope as string)
      && positiveNode(resolution.sourceNodeId) && (finalEvidence.sourceNodeId === resolution.sourceNodeId || recheckedCompletion)
      && resolutionIds.length === findingIds.length && new Set(resolutionIds).size === resolutionIds.length && resolutionIds.every((id) => findingIds.includes(id))
      && nonempty(resolution.question) && resolution.question === authoredChapter.question
      && nonempty(resolution.summary) && resolution.summary === authoredChapter.resolution
      && nextHook.status === "UNVERIFIED_LEAD" && nonempty(nextHook.text) && nextHook.text === authoredChapter.nextHook;
    return { key: task.entityKey, name: task.name, completed, total: objectives.length, objectives,
      resolution: validResolution ? { question: resolution.question as string, summary: resolution.summary as string, nextHook: nextHook.text as string } : null };
  }
  return { current: current ? publicTask(current) : null, completed: tasks.filter((task) => task.status === "COMPLETED").map(publicTask).reverse() };
}

export type ObjectiveInteraction = SceneInteraction & { guidance?: string };

/** 只依据已加载的同一时间线图谱：人物的 ACTOR_AT 位置，或调查目标本身就是另一个地点。 */
function objectiveElsewhere(objective: { kind?: string; targetKey?: string | null }, model: SceneInteractionModel,
  graph: SimulationStateGraph | null | undefined, visible: Set<string>): { locationKey: string; note: string | null } | null {
  if (!graph || !model.location || graph.worldbookId !== model.worldbookId || graph.branchId !== model.branchId) return null;
  const here = model.location.entityKey;
  if (objective.kind === "TALK" && objective.targetKey && !visible.has(objective.targetKey)) {
    const actor = graph.entities.find((entity) => entity.entityType === "ACTOR" && entity.entityKey === objective.targetKey);
    const at = actor && graph.relations.find((relation) => relation.relationType === "ACTOR_AT" && relation.status === "ACTIVE"
      && relation.fromEntityId === actor.id);
    const location = at && graph.entities.find((entity) => entity.id === at.toEntityId && entity.entityType === "LOCATION");
    if (!actor || !location || location.entityKey === here) return null;
    return { locationKey: location.entityKey, note: `${actor.name}在${location.name}` };
  }
  if (objective.kind === "INSPECT" && objective.targetKey && objective.targetKey !== here) {
    const location = graph.entities.find((entity) => entity.entityType === "LOCATION" && entity.entityKey === objective.targetKey);
    return location ? { locationKey: location.entityKey, note: null } : null;
  }
  return null;
}

function openRoutePayload(payload: unknown): boolean {
  const value = asRecord(payload);
  const visibility = typeof value.visibility === "string" ? value.visibility.trim().toUpperCase() : "VISIBLE";
  return value.unlocked !== false && value.isUnlocked !== false && value.isVisible !== false
    && !["HIDDEN", "SECRET"].includes(visibility);
}

function openRouteLocation(entity: InteractionEntity): boolean {
  return entity.entityType === "LOCATION"
    && !["LOCKED", "HIDDEN", "DESTROYED", "DISABLED", "INACTIVE"].includes(entity.status.trim().toUpperCase())
    && openRoutePayload(entity.payload);
}

/** Only the first action is authorized now. The remaining path is an open,
 * directed map connection, not a promise about future resources or event gates. */
function travelFirstHops(model: SceneInteractionModel, graph: SimulationStateGraph | null | undefined,
  targetKey: string, candidates: SceneInteraction[]): ObjectiveInteraction[] {
  if (!graph || !model.location || graph.worldbookId !== model.worldbookId || graph.branchId !== model.branchId
    || graph.entities.some((entity) => entity.worldbookId !== model.worldbookId || entity.branchId !== model.branchId)) return [];
  const allLocations = graph.entities.filter((entity) => entity.entityType === "LOCATION");
  const locations = allLocations.filter(openRouteLocation);
  const byId = new Map(locations.map((entity) => [entity.id, entity]));
  const byKey = new Map(locations.map((entity) => [entity.entityKey, entity]));
  if (byId.size !== locations.length || byKey.size !== locations.length) return [];
  const start = byKey.get(model.location.entityKey);
  const target = byKey.get(targetKey);
  if (!start || !target || start.id === target.id || !openRouteLocation(model.location)) return [];

  const outgoing = new Map<number, Set<number>>();
  const incoming = new Map<number, Set<number>>();
  const routes = graph.relations.filter((relation) => relation.relationType === "LOCATION_CONNECTS");
  // A legacy payload must not revive an explicitly closed/hidden relation.
  const closed = new Set(routes.filter((relation) => relation.status !== "ACTIVE" || !openRoutePayload(relation.payload))
    .map((relation) => `${relation.fromEntityId}:${relation.toEntityId}`));
  function connect(from: number, to: number) {
    if (from === to || !byId.has(from) || !byId.has(to) || closed.has(`${from}:${to}`)) return;
    if (!outgoing.has(from)) outgoing.set(from, new Set());
    if (!incoming.has(to)) incoming.set(to, new Set());
    outgoing.get(from)!.add(to);
    incoming.get(to)!.add(from);
  }
  for (const relation of routes) {
    if (relation.status === "ACTIVE") connect(relation.fromEntityId, relation.toEntityId);
  }
  // Match native legacy declarations only to actual, unambiguous locations.
  const byName = new Map<string, typeof locations>();
  for (const location of allLocations) byName.set(location.name, [...(byName.get(location.name) ?? []), location]);
  for (const location of locations) {
    const payload = asRecord(location.payload);
    for (const key of readStringArray(payload.connectedLocationKeys)) {
      const to = byKey.get(key);
      if (to) connect(location.id, to.id);
    }
    const namedConnections = Object.prototype.hasOwnProperty.call(payload, "connectedLocationNames")
      ? payload.connectedLocationNames : payload.connections;
    for (const name of readStringArray(namedConnections)) {
      const matches = byName.get(name);
      if (matches?.length === 1) connect(location.id, matches[0].id);
    }
  }

  // Exclude the current place from the remaining route: a dead-end detour that
  // only returns here must not mask an unavailable first step on the real route.
  const distance = new Map([[target.id, 0]]);
  const pending = [target.id];
  for (let index = 0; index < pending.length; index += 1) {
    const to = pending[index];
    for (const from of incoming.get(to) ?? []) {
      if (from === start.id || distance.has(from)) continue;
      distance.set(from, distance.get(to)! + 1);
      pending.push(from);
    }
  }
  const reachable = candidates.flatMap((interaction) => {
    const next = byKey.get(interaction.group.targetKey ?? "");
    const remaining = next ? distance.get(next.id) : undefined;
    return next && outgoing.get(start.id)?.has(next.id) && remaining !== undefined
      ? [{ interaction, next, remaining }] : [];
  });
  const shortest = Math.min(...reachable.map((item) => item.remaining));
  return reachable.filter((item) => item.remaining === shortest)
    .map(({ interaction, next }) => next.id === target.id ? interaction : { ...interaction, guidance: `先前往${next.name}` });
}

/** Keep the complete target with each recommendation: template IDs repeat across NPCs. */
export function currentObjectiveActions(journal: StoryJournal, model: SceneInteractionModel | null,
  graph?: SimulationStateGraph | null): ObjectiveInteraction[] {
  const objective = journal.current?.objectives.find((item) => item.status === "next");
  if (!objective?.targetKey || !model || model.mode === "STORY_LOCKED") return [];
  const visible = new Set(model.visibleActors.map((actor) => actor.entityKey));
  const interactions = model.actionGroups.flatMap((group) => group.actions.map((action) => ({ group, action })));
  const needsTool = Object.prototype.hasOwnProperty.call(objective, "toolAction");
  if (needsTool && (objective.kind !== "INSPECT" || !objective.toolAction)) return [];
  if (objective.kind === "TRAVEL" || needsTool && objective.targetKey !== model.location?.entityKey) {
    if (objective.targetKey === model.location?.entityKey) return [];
    const candidates = interactions.filter(({ group, action }) => action.available && action.kind === "LOCATION"
      && group.targetType === "LOCATION" && group.targetKey && group.targetKey !== model.location?.entityKey
      && ["travel", "force_travel", "risk"].includes(action.intent.toLowerCase()));
    const direct = candidates.filter((item) => item.group.targetKey === objective.targetKey);
    // Native risk/force_travel may explicitly authorize a locked destination.
    // The map only constrains inferred detours, never revokes a direct action.
    return direct.length ? direct : travelFirstHops(model, graph, objective.targetKey, candidates);
  }
  if (needsTool) {
    // Do not drop an unavailable action: the player needs its actual reason.
    // IDs are authored concrete IDs, not templates for the client to expand.
    const matches = interactions.filter(({ group, action }) => group.targetType === "ITEM"
      && group.targetKey === objective.toolAction!.itemKey && action.id === objective.toolAction!.actionId
      && action.kind === "ITEM" && action.intent === "use_item");
    return matches.length === 1 ? matches : [];
  }
  // 目标人物不在当前地点、或普通调查在别处时，给出前往路线，而不是让「下一步」整块消失。
  const elsewhere = objectiveElsewhere(objective, model, graph, visible);
  if (elsewhere) {
    const candidates = interactions.filter(({ group, action }) => action.available && action.kind === "LOCATION"
      && group.targetType === "LOCATION" && group.targetKey && group.targetKey !== model.location?.entityKey
      && ["travel", "force_travel", "risk"].includes(action.intent.toLowerCase()));
    const direct = candidates.filter((item) => item.group.targetKey === elsewhere.locationKey);
    const routes = direct.length ? direct : travelFirstHops(model, graph, elsewhere.locationKey, candidates);
    return routes.map((route) => elsewhere.note && !("guidance" in route && route.guidance) ? { ...route, guidance: elsewhere.note } : route);
  }
  return interactions.filter((item) => {
    const { group, action } = item;
    if (!action.available) return false;
    const intent = action.intent.toLowerCase();
    if (objective.kind === "TALK") return group.targetKey === objective.targetKey && visible.has(objective.targetKey!) && isNpcDialogueInteraction(item);
    if (objective.kind === "INSPECT") return (objective.targetKey === model.location?.entityKey && isCurrentSceneObservation(item, model))
      || (group.targetKey === objective.targetKey && group.targetKey === journal.current?.key && group.targetType === "TASK" && intent === "inspect_task");
    return false;
  });
}

export type InspectionView = { headNodeId: number | null; sceneVersion: number };
export type InspectionInputOption = SceneInteraction & {
  worldbookId: number; branchId: number; taskKey: string; objectiveId: string; input: string;
  /** Optional for pure/API callers; the play UI binds confirmations to its loaded view. */
  view?: InspectionView;
};

/** The main button may confirm one unambiguous offer, never a filtered subset. */
export function singleInspectionInputOption(options: InspectionInputOption[]): InspectionInputOption | null {
  return options.length === 1 && options[0].action.available ? options[0] : null;
}

/** Offers an explicit site/goal binding, not semantic permission for an unknown
 * object. Only current available targeted investigations can be confirmed. */
export function inspectionInputOptions(input: string, journal: StoryJournal, model: SceneInteractionModel | null, view?: InspectionView): InspectionInputOption[] {
  // The play UI must finish its formal opening before confirming another turn.
  // Existing API callers without a UI view retain their explicit-action path.
  if (view && view.headNodeId === null) return [];
  const objective = journal.current?.objectives.find((item) => item.status === "next");
  if (objective && Object.prototype.hasOwnProperty.call(objective, "toolAction")) {
    if (!model || !journal.current || !objective.toolAction || objective.kind !== "INSPECT"
      || objective.targetKey !== model.location?.entityKey || sceneFreeInputBlockReason(model)) return [];
    const candidates = currentObjectiveActions(journal, model).filter((item) => item.action.available);
    if (candidates.length !== 1) return [];
    const candidate = candidates[0];
    // An already resolved explicit item command uses the normal send path.
    // Never reinterpret a different matched action as the task's tool.
    if (inferSceneInteraction(input, model).status === "matched") return [];
    const item = model.usableItems.find((entity) => entity.entityKey === objective.toolAction!.itemKey);
    if (!item) return [];
    const text = input.replace(/\s+/gu, "").toLowerCase();
    if (/(?:不要|不用|无需|不|别|勿)(?:再|继续)?(?:消耗|耗费|耗|扣|使用|操作|检测|测试|扫描|测量|花费)/u.test(text)) return [];
    const prefix = /^(?:我(?:想|要)?|请)?(?:现在)?(?:只|仅)?(?:使用|用)/u.exec(text);
    if (!prefix) return [];
    const remainder = text.slice(prefix[0].length);
    const names = interactionEntityNames(item).sort((a, b) => b.length - a.length);
    const name = names.find((name) => remainder.startsWith(name));
    if (!name) return [];
    const namedItems = new Set([
      ...model.usableItems.filter((entity) => interactionEntityNames(entity).includes(name)).map((entity) => entity.entityKey),
      ...model.actionGroups.filter((group) => group.targetType === "ITEM"
        && group.targetName.replace(/\s+/gu, "").toLowerCase() === name).map((group) => group.targetKey),
    ]);
    if (namedItems.size !== 1 || !namedItems.has(objective.toolAction.itemKey)) return [];
    // This narrow confirmation treats using the named tool to inspect as one
    // operation. It cannot turn looking at a place or reading tool data into use.
    const operation = remainder.slice(name.length).replace(/^来/u, "")
      .replace(/^(?:测量|检测|扫描)/u, "检查");
    if (!canConfirmInspectionInput(operation, model, objective.targetKey)) return [];
    return [{ ...candidate, worldbookId: model.worldbookId, branchId: model.branchId,
      taskKey: journal.current.key, objectiveId: objective.id, input, ...(view ? { view: { ...view } } : {}) }];
  }
  if (!model || !journal.current || objective?.kind !== "INSPECT" || !objective.targetKey
    || !canConfirmInspectionInput(input, model, objective.targetKey, objective.description)) return [];
  // 说的明明是本章后面那一步要看的东西（夜航渡：当前要翻票根，玩家写「看看皮箱的锁扣」），
  // 不拿它去完成眼前这一步、给出另一份材料
  const overlap = (description: string) => {
    const pairs = (text: string) => { const chars = [...text.replace(/[s，。、；：！？“”‘’（）]/gu, "")]; return new Set(chars.slice(1).map((char, index) => chars[index] + char)); };
    const wanted = pairs(input);
    return [...pairs(description)].filter((pair) => wanted.has(pair)).length;
  };
  const later = journal.current.objectives.filter((item) => item !== objective && item.status !== "completed" && item.kind === "INSPECT");
  if (overlap(objective.description) === 0 && later.some((item) => overlap(item.description) > 0)) return [];
  const inferred = inferSceneInteraction(input, model);
  if (inferred.status === "matched" && (inferred.group.targetType !== "SELF"
    || !["inspect", "observe", "investigate", "inspect_location"].includes(inferred.action.intent.toLowerCase()))) return [];
  return currentObjectiveActions(journal, model).map((item) => ({ ...item,
    worldbookId: model.worldbookId, branchId: model.branchId, taskKey: journal.current!.key,
    objectiveId: objective.id, input, ...(view ? { view: { ...view } } : {}),
  }));
}

export function prepareInspectionSubmission({ input, journal, model, option, view }: {
  input: string; journal: StoryJournal; model: SceneInteractionModel | null; option: InspectionInputOption; view?: InspectionView;
}): PreparedSceneSubmission {
  if (option.view && (!view || option.view.headNodeId !== view.headNodeId || option.view.sceneVersion !== view.sceneVersion)) {
    return { status: "blocked", message: "当前进度已刷新，请按新目标重新确认调查。" };
  }
  const current = inspectionInputOptions(input, journal, model).find((item) => item.worldbookId === option.worldbookId
    && item.branchId === option.branchId && item.taskKey === option.taskKey && item.objectiveId === option.objectiveId
    && item.input === option.input && interactionKey(item) === interactionKey(option)
    && item.action.intent === option.action.intent && item.action.kind === option.action.kind && item.action.label === option.action.label);
  if (!current) return { status: "blocked", message: "输入、任务或可用调查已改变，请按当前目标重新确认。" };
  const prepared = prepareSceneSubmission({ input, model, interaction: current });
  return prepared.status === "ready" ? { ...prepared, submission: { ...prepared.submission, customInput: input } } : prepared;
}

export function taskObjectiveProgress(entity: InteractionEntity): { completed: number; total: number; currentObjective: string | null } | null {
  if (entity.entityType !== "TASK") return null;
  const progression = asRecord(asRecord(entity.payload).progression);
  if (progression.version !== 1 || !Array.isArray(progression.objectives)) return null;
  const objectives = progression.objectives.map(asRecord);
  if (!objectives.length || objectives.some((objective) => typeof objective.id !== "string" || !objective.id.trim())
    || new Set(objectives.map((objective) => objective.id)).size !== objectives.length) return null;
  const completedIds = new Set(Array.isArray(progression.completedObjectiveIds) ? progression.completedObjectiveIds.filter((id): id is string => typeof id === "string") : []);
  const completed = objectives.filter((objective) => completedIds.has(objective.id as string)).length;
  const pending = objectives.find((objective) => !completedIds.has(objective.id as string));
  // Only the current public description is shown. Reply gates, evidence and
  // future objectives may contain information the player has not learned.
  const description = ["ACTIVE", "IN_PROGRESS"].includes(entity.status) && typeof pending?.description === "string" ? pending.description.trim() : null;
  return { completed, total: objectives.length, currentObjective: description || null };
}

/** Completion belongs to the entire managed chain in the confirmed graph,
 * never to the last narrative node's (possibly already completed) task. */
export function storyChapterFeedback({ graph, worldbookId, branchId, currentTaskName }: {
  graph: SimulationStateGraph | null;
  worldbookId: number;
  branchId: number | null;
  currentTaskName?: string | null;
}): {
  ready: boolean;
  chainCompleted: boolean;
  managedTaskCount: number;
  currentObjective: string | null;
  activeProgress: ReturnType<typeof taskObjectiveProgress>;
} {
  const unavailable = { ready: false, chainCompleted: false, managedTaskCount: 0, currentObjective: null, activeProgress: null };
  if (!graph || graph.worldbookId !== worldbookId || (branchId !== null && graph.branchId !== branchId)) return unavailable;
  if (graph.entities.some((entity) => entity.worldbookId !== worldbookId || entity.branchId !== graph.branchId)) return unavailable;
  const tasks = graph.entities.filter((entity) => entity.entityType === "TASK");
  // A malformed contract must not disappear and make the remaining chain look complete.
  const managed = tasks.filter((task) => Object.prototype.hasOwnProperty.call(asRecord(task.payload), "progression"));
  const chainCompleted = managed.length > 0 && tasks.every((task) => task.status === "COMPLETED")
    && managed.every((task) => { const progress = taskObjectiveProgress(task); return progress !== null && progress.completed === progress.total; });
  const active = tasks.filter((task) => ["ACTIVE", "IN_PROGRESS"].includes(task.status));
  const taskName = currentTaskName?.trim();
  const current = active.find((task) => task.name === taskName) ?? active.find((task) => managed.includes(task)) ?? active[0];
  const activeProgress = current ? taskObjectiveProgress(current) : null;
  // Legacy nodes may have a textual objective without a managed contract. A known
  // inactive task must still never be resurrected by that old node text.
  const legacyObjective = managed.length === 0 && !tasks.some((task) => task.name === taskName) ? taskName || null : null;
  return {
    ready: true,
    chainCompleted,
    managedTaskCount: managed.length,
    currentObjective: chainCompleted ? null : activeProgress?.currentObjective || current?.name || legacyObjective,
    activeProgress: chainCompleted ? null : activeProgress,
  };
}

export function buildStoryContinuationSubmission(direction = ""): Omit<GenerateNarrativeTurnInput, "worldbookId" | "branchId"> {
  return {
    mode: "CONTINUE_STORY",
    selectedChoice: null,
    customInput: direction.trim() || null,
    actionId: null,
    targetEntityType: null,
    targetEntityKey: null,
    interactionMode: null,
  };
}

export function choiceHasAmbiguousTarget(choice: NarrativeChoice, model: SceneInteractionModel | null): boolean {
  return model?.mode !== "STORY_LOCKED" && (model?.actionGroups.flatMap((group) => group.actions)
    .filter((action) => action.id === choice.id && action.label === choice.label && action.intent === choice.intent).length ?? 0) > 1;
}

/** Choice IDs can be shared by an action template's targets. Never pick by ID alone. */
export function resolveChoiceInteraction(choice: NarrativeChoice, model: SceneInteractionModel | null): SceneInteraction | null {
  if (!model || model.mode === "STORY_LOCKED") return null;
  const matches = model.actionGroups.flatMap((group) => group.actions
    .filter((action) => action.id === choice.id && action.label === choice.label && action.intent === choice.intent)
    .map((action) => ({ group, action })));
  return matches.length === 1 ? matches[0] : null;
}

export function visibleNarrativeChoices(choices: NarrativeChoice[], model: SceneInteractionModel | null): NarrativeChoice[] {
  if (!model) return [];
  const interactions = model.actionGroups.flatMap((group) => group.actions.map((action) => ({ group, action })));
  const seen = new Set<string>();
  return choices.flatMap((choice) => {
    const key = JSON.stringify([choice.id, choice.label, choice.intent]);
    if (seen.has(key)) return [];
    seen.add(key);
    // Stored model intentions are not executable recommendations. Match the
    // current target as well as the template ID, including while story-locked.
    const matches = interactions.filter(({ action }) => action.id === choice.id && action.label === choice.label && action.intent === choice.intent);
    if (matches.length !== 1) return [];
    const { group, action } = matches[0];
    if (group.targetType === "LOCATION" && group.targetKey === model.location?.entityKey
      && ["travel", "move"].includes(action.intent.toLowerCase())) return [];
    return [{ ...choice, difficulty: action.difficulty, available: action.available, reasons: [...action.reasons] }];
  });
}

/** 新章节开启时，输入框里上一章留下、已经对不上任何行动的草稿要清掉（白鸥角灯塔：第二章开头还显示
 *  第一章的「当前没有与“灯塔日志”及这次意图匹配的行动」）。还能匹配或没判断过的草稿照常保留。 */
export function clearsDraftOnNewChapter(previousChapterKey: string | null, chapterKey: string | null,
  inference: InteractionInference | null): boolean {
  return Boolean(previousChapterKey && chapterKey && previousChapterKey !== chapterKey)
    && (inference?.status === "blocked" || inference?.status === "ambiguous");
}
