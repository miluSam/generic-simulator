import type { WorldbuildingDialogueMessage, WorldbuildingDialogueTurn, WorldSkillBlueprint } from "../tauri/types";

export type WorldCreationPhase = "WAITING" | "DESIGNING" | "BLUEPRINT_READY" | "AUTHORING" | "REVIEWING";
export const WORLD_CREATION_PHASE_LABEL: Record<WorldCreationPhase, string> = {
  WAITING: "准备共创", DESIGNING: "设计玩法", BLUEPRINT_READY: "玩法蓝图已保留", AUTHORING: "构建世界", REVIEWING: "审核世界草案",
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
    if (action.type === "request_error") return { ...state, notice: action.message, request: { ...state.request, status: "FAILED", streamingText: "" } };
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
export async function enterCreatedWorld({ worldbookId, retire, isCurrent, reload, enter }: {
  worldbookId: number; retire: () => void; isCurrent: () => boolean;
  reload: () => Promise<void>; enter: (worldbookId: number, notice: string) => void;
}): Promise<void> {
  retire();
  let notice = "世界已创建，可直接使用默认文字模型游玩。自定义世界技能可在高级设置中按需生成。";
  try { await reload(); } catch { notice = "世界已创建；列表刷新失败，可稍后重新载入。默认文字运行无需生成自定义模块。"; }
  if (isCurrent()) enter(worldbookId, notice);
}
