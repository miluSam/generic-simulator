import type { WorldbuildingDialogueMessage, WorldbuildingDialogueTurn } from "../tauri/types";

export type WorldCreationSession = {
  epoch: number;
  messages: WorldbuildingDialogueMessage[];
  input: string;
  draft: string | null;
  ready: boolean;
  missingFields: string[];
  authoringReviewId: number | null;
  createdWorldId: number | null;
};
export type WorldCreationSessionAction =
  | { type: "reset" }
  | { type: "input"; epoch: number; value: string }
  | { type: "append"; epoch: number; message: WorldbuildingDialogueMessage }
  | { type: "created"; epoch: number; worldbookId: number }
  | { type: "turn"; epoch: number; turn: WorldbuildingDialogueTurn; submittedInput?: string };

export function emptyWorldCreationSession(epoch = 0): WorldCreationSession {
  return { epoch, messages: [], input: "", draft: null, ready: false, missingFields: [], authoringReviewId: null, createdWorldId: null };
}

/** Navigation retains this state. Only an explicit new world or a successful
 * creation resets it; callbacks from the previous scope cannot revive it. */
export function worldCreationSessionReducer(state: WorldCreationSession, action: WorldCreationSessionAction): WorldCreationSession {
  if (action.type === "reset") return emptyWorldCreationSession(state.epoch + 1);
  if (action.epoch !== state.epoch) return state;
  if (action.type === "created") return { ...state, messages: [{ role: "assistant", content: "世界已创建，可从世界列表进入。" }], input: "", draft: null, ready: false, missingFields: [], authoringReviewId: null, createdWorldId: action.worldbookId };
  if (state.createdWorldId !== null) return state;
  if (action.type === "input") return { ...state, input: action.value };
  if (action.type === "append") return { ...state, messages: [...state.messages, action.message],
    ...(action.message.role === "user" ? { ready: false, authoringReviewId: null } : {}) };
  const next = { ...state, messages: [...state.messages, { role: "assistant", content: action.turn.assistantReply }],
    draft: JSON.stringify(action.turn.worldDraft, null, 2), ready: action.turn.readyToCreate,
    missingFields: Array.isArray(action.turn.missingFields) ? action.turn.missingFields.filter((field): field is string => typeof field === "string" && Boolean(field.trim())) : [],
    authoringReviewId: Number.isSafeInteger(action.turn.authoringReviewId) && action.turn.authoringReviewId! > 0 ? action.turn.authoringReviewId! : null };
  return { ...next, input: action.submittedInput === undefined ? state.input
    : worldInputAfterReview(state.input, next, action.submittedInput) };
}

/** Only the reviewed draft returned in this session may use the AI creation route. */
export function reviewedWorldCreation(session: WorldCreationSession): { mode: "AI_REVIEWED_JSON"; templateJson: string; authoringReviewId: number } | null {
  if (session.createdWorldId !== null || !session.ready || !session.draft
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
