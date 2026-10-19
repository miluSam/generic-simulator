import type { WorldbuildingDialogueMessage, WorldbuildingDialogueTurn, WorldSkillBlueprint } from "../tauri/types";

export type WorldCreationPhase = "WAITING" | "DESIGNING" | "BLUEPRINT_READY" | "AUTHORING" | "REVIEWING" | "REPAIRING";
export const WORLD_CREATION_PHASE_LABEL: Record<WorldCreationPhase, string> = {
  WAITING: "准备共创", DESIGNING: "设计玩法", BLUEPRINT_READY: "玩法蓝图已保留", AUTHORING: "构建世界", REVIEWING: "审核世界草案", REPAIRING: "按审核意见调整措辞",
};

/** Shape validation is for checkpoint display, never an action or creation grant. */
export function readWorldSkillBlueprint(value: unknown): WorldSkillBlueprint | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const data = value as Record<string, unknown>;
  if (data.version !== 1 || typeof data.name !== "string" || typeof data.experience !== "string"
    || !["narrativeGuidance", "npcGuidance", "progressionGuidance", "stageDirections"].every(key =>
      Array.isArray(data[key]) && data[key].every((entry: unknown) => typeof entry === "string"))
    || !Array.isArray(data.actionTemplates) || !data.payloadSchema || typeof data.payloadSchema !== "object" || Array.isArray(data.payloadSchema)) return null;
  return value as WorldSkillBlueprint;
}

function draftBlueprint(value: unknown): WorldSkillBlueprint | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? readWorldSkillBlueprint((value as Record<string, unknown>).worldSkillBlueprint) : null;
}

export type WorldCreationSession = {
  epoch: number;
  messages: WorldbuildingDialogueMessage[];
  input: string;
  draft: string | null;
  blueprint: WorldSkillBlueprint | null;
  ready: boolean;
  missingFields: string[];
  authoringReviewId: number | null;
  createdWorldId: number | null;
  request: { id: string; status: "RUNNING" | "SUCCEEDED" | "FAILED"; streamingText: string; phase: WorldCreationPhase } | null;
  creation: { id: string; status: "RUNNING" | "FAILED" } | null;
  notice: string | null;
};
export type WorldCreationSessionAction =
  | { type: "reset"; notice?: string }
  | { type: "input"; epoch: number; value: string }
  | { type: "append"; epoch: number; message: WorldbuildingDialogueMessage }
  | { type: "created"; epoch: number; worldbookId: number }
  | { type: "create_start"; epoch: number; requestId: string }
  | { type: "create_error"; epoch: number; requestId: string; message: string }
  | { type: "turn"; epoch: number; turn: WorldbuildingDialogueTurn; submittedInput?: string }
  | { type: "request_start"; epoch: number; requestId: string; submittedInput: string }
  | { type: "request_chunk"; epoch: number; requestId: string; text: string }
  | { type: "request_phase"; epoch: number; requestId: string; phase: WorldCreationPhase }
  | { type: "request_blueprint"; epoch: number; requestId: string; blueprint: WorldSkillBlueprint }
  | { type: "request_done"; epoch: number; requestId: string; turn: WorldbuildingDialogueTurn; submittedInput: string }
  | { type: "request_error"; epoch: number; requestId: string; message: string };

export function emptyWorldCreationSession(epoch = 0): WorldCreationSession {
  return { epoch, messages: [], input: "", draft: null, blueprint: null, ready: false, missingFields: [], authoringReviewId: null, createdWorldId: null, request: null, creation: null, notice: null };
}

/** Navigation retains this state. Only an explicit new world or a successful
 * creation resets it; callbacks from the previous scope cannot revive it. */
export function worldCreationSessionReducer(state: WorldCreationSession, action: WorldCreationSessionAction): WorldCreationSession {
  if (action.type === "reset") return { ...emptyWorldCreationSession(state.epoch + 1), notice: action.notice ?? null };
  if (action.epoch !== state.epoch) return state;
  if (action.type === "created") return { ...state, messages: [{ role: "assistant", content: "世界已创建，可从世界列表进入。" }], input: "", draft: null, blueprint: null, ready: false, missingFields: [], authoringReviewId: null, createdWorldId: action.worldbookId, request: null, creation: null, notice: null };
  if (state.createdWorldId !== null) return state;
  if (action.type === "create_error") return state.creation?.id === action.requestId && state.creation.status === "RUNNING"
    ? { ...state, creation: { ...state.creation, status: "FAILED" }, notice: action.message } : state;
  if (state.creation?.status === "RUNNING") return state;
  if (action.type === "create_start") return reviewedWorldCreation(state)
    ? { ...state, creation: { id: action.requestId, status: "RUNNING" }, notice: null } : state;
  if (action.type === "input") return { ...state, input: action.value };
  if (action.type === "request_start") {
    if (state.request?.status === "RUNNING") return state;
    return { ...state, ready: false, authoringReviewId: null, creation: null, notice: null,
      messages: [...state.messages, { role: "user", content: action.submittedInput.trim() }],
      request: { id: action.requestId, status: "RUNNING", streamingText: "", phase: "WAITING" } };
  }
  if (action.type === "request_chunk" || action.type === "request_phase" || action.type === "request_blueprint" || action.type === "request_done" || action.type === "request_error") {
    if (state.request?.id !== action.requestId || state.request.status !== "RUNNING") return state;
    if (action.type === "request_chunk") return { ...state, request: { ...state.request, streamingText: action.text } };
    if (action.type === "request_phase") return { ...state, request: { ...state.request, phase: action.phase } };
    if (action.type === "request_blueprint") {
      const blueprint = readWorldSkillBlueprint(action.blueprint);
      if (!blueprint) return state;
      let draft: Record<string, unknown> = {};
      if (state.draft !== null) {
        try {
          const parsed: unknown = JSON.parse(state.draft);
          if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return state;
          draft = parsed as Record<string, unknown>;
        } catch { return state; }
      }
      return { ...state, blueprint, draft: JSON.stringify({ ...draft, worldSkillBlueprint: blueprint }, null, 2),
        ready: false, authoringReviewId: null, request: { ...state.request, phase: "BLUEPRINT_READY" } };
    }
    // 失败的这一轮没有回复：撤回刚加入的发言（原文仍在输入框），免得再次发送后对话里出现两遍
    if (action.type === "request_error") return { ...state, notice: action.message,
      messages: state.messages.at(-1)?.role === "user" ? state.messages.slice(0, -1) : state.messages,
      request: { ...state.request, status: "FAILED", streamingText: "" } };
    const reviewed = worldCreationSessionReducer({ ...state, request: { ...state.request, status: "SUCCEEDED", streamingText: "" } }, { type: "turn", epoch: action.epoch,
      turn: action.turn, submittedInput: action.submittedInput });
    return { ...reviewed, notice: null, request: { ...state.request, status: "SUCCEEDED", streamingText: "" } };
  }
  if (action.type === "append") return { ...state, messages: [...state.messages, action.message],
    ...(action.message.role === "user" ? { ready: false, authoringReviewId: null } : {}) };
  const next = { ...state, messages: [...state.messages, { role: "assistant", content: action.turn.assistantReply }],
    draft: JSON.stringify(action.turn.worldDraft, null, 2), blueprint: draftBlueprint(action.turn.worldDraft), ready: action.turn.readyToCreate,
    missingFields: Array.isArray(action.turn.missingFields) ? action.turn.missingFields.filter((field): field is string => typeof field === "string" && Boolean(field.trim())) : [],
    authoringReviewId: Number.isSafeInteger(action.turn.authoringReviewId) && action.turn.authoringReviewId! > 0 ? action.turn.authoringReviewId! : null };
  return { ...next, input: action.submittedInput === undefined ? state.input
    : worldInputAfterReview(state.input, next, action.submittedInput) };
}

/** 共创中途关闭应用会丢掉整段对话与草案（每轮都调用过模型）。只保存已落定的部分；
 * 进行中的请求无法续上，不保存。审核凭据可以保留：创建时后端仍按原草案逐字核对凭据。 */
export const WORLD_CREATION_STORAGE_KEY = "eden.world-creation.v1";

export function serializeWorldCreation(session: WorldCreationSession): string | null {
  if (session.createdWorldId !== null || (!session.messages.length && !session.draft && !session.input.trim())) return null;
  const running = session.request?.status === "RUNNING";
  return JSON.stringify({ version: 1, messages: session.messages, input: session.input, draft: session.draft,
    ready: running ? false : session.ready, missingFields: session.missingFields,
    authoringReviewId: running ? null : session.authoringReviewId, interrupted: running });
}

export function restoreWorldCreation(raw: string | null): WorldCreationSession {
  const empty = emptyWorldCreationSession();
  if (!raw) return empty;
  try {
    const data = JSON.parse(raw) as Record<string, unknown>;
    const messages = Array.isArray(data.messages) ? data.messages.filter((message): message is WorldbuildingDialogueMessage =>
      Boolean(message) && typeof message === "object" && ["user", "assistant"].includes((message as WorldbuildingDialogueMessage).role)
      && typeof (message as WorldbuildingDialogueMessage).content === "string") : [];
    if (data.version !== 1 || (data.draft !== null && typeof data.draft !== "string")) return empty;
    let draft = data.draft as string | null;
    let blueprint: WorldSkillBlueprint | null = null;
    if (draft !== null) {
      try { blueprint = draftBlueprint(JSON.parse(draft)); } catch { draft = null; }
    }
    let input = typeof data.input === "string" ? data.input : "";
    let notice: string | null = null;
    // 关闭时请求还在进行：那一轮没有结果，撤回它的发言并放回输入框，由玩家决定是否再发
    if (data.interrupted === true && messages.at(-1)?.role === "user") {
      const unsent = messages.pop()!.content;
      if (!input.trim()) input = unsent;
      notice = "上次发送时应用已关闭，那一轮没有完成；草案保持发送前的样子，原输入已放回输入框，可再次发送。";
    }
    const review = Number(data.authoringReviewId);
    return { ...empty, messages, input, draft, blueprint, notice,
      ready: data.ready === true && draft !== null,
      missingFields: Array.isArray(data.missingFields) ? data.missingFields.filter((field): field is string => typeof field === "string") : [],
      authoringReviewId: Number.isSafeInteger(review) && review > 0 && draft !== null ? review : null };
  } catch { return empty; }
}

/** Only the reviewed draft returned in this session may use the AI creation route. */
export function reviewedWorldCreation(session: WorldCreationSession): { mode: "AI_REVIEWED_JSON"; templateJson: string; authoringReviewId: number } | null {
  if (session.createdWorldId !== null || session.request?.status === "RUNNING" || session.creation?.status === "RUNNING" || !session.ready || !session.draft
    || (session.missingFields ?? []).length > 0 || !Number.isSafeInteger(session.authoringReviewId) || session.authoringReviewId! <= 0) return null;
  return { mode: "AI_REVIEWED_JSON", templateJson: session.draft, authoringReviewId: session.authoringReviewId! };
}

export function worldInputAfterReview(input: string, session: WorldCreationSession, submittedInput = input): string {
  return input === submittedInput && reviewedWorldCreation(session) ? "" : input;
}

/** Creation is durable before navigation. Optional module generation is never
 * part of entering a world, and a late list refresh cannot revive its draft. */
export async function enterCreatedWorld({ worldbookId, modelWorld = false, retire, isCurrent, reload, enter }: {
  worldbookId: number; modelWorld?: boolean; retire: () => void; isCurrent: () => boolean;
  reload: () => Promise<void>; enter: (worldbookId: number, notice: string) => void;
}): Promise<void> {
  retire();
  let notice = modelWorld ? "世界已用新的世界模型创建。游玩将在下一阶段接入，现在可以先看开场与第一章。"
    : "世界已创建，可直接使用默认文字模型游玩。自定义世界技能可在高级设置中按需生成。";
  try { await reload(); } catch { notice = "世界已创建；列表刷新失败，可稍后重新载入。默认文字运行无需生成自定义模块。"; }
  if (isCurrent()) enter(worldbookId, notice);
}
