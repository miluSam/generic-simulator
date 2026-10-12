import type { WorldbuildingDialogueMessage, WorldbuildingDialogueTurn } from "../tauri/types";

export type WorldCreationSession = {
  epoch: number;
  messages: WorldbuildingDialogueMessage[];
  draft: string | null;
  ready: boolean;
  createdWorldId: number | null;
};
export type WorldCreationSessionAction =
  | { type: "reset" }
  | { type: "append"; epoch: number; message: WorldbuildingDialogueMessage }
  | { type: "created"; epoch: number; worldbookId: number }
  | { type: "turn"; epoch: number; turn: WorldbuildingDialogueTurn };

export function emptyWorldCreationSession(epoch = 0): WorldCreationSession {
  return { epoch, messages: [], draft: null, ready: false, createdWorldId: null };
}

/** Navigation retains this state. Only an explicit new world or a successful
 * creation resets it; callbacks from the previous scope cannot revive it. */
export function worldCreationSessionReducer(state: WorldCreationSession, action: WorldCreationSessionAction): WorldCreationSession {
  if (action.type === "reset") return emptyWorldCreationSession(state.epoch + 1);
  if (action.epoch !== state.epoch) return state;
  if (action.type === "created") return { ...state, messages: [{ role: "assistant", content: "世界已创建，可从世界列表进入。" }], draft: null, ready: false, createdWorldId: action.worldbookId };
  if (state.createdWorldId !== null) return state;
  if (action.type === "append") return { ...state, messages: [...state.messages, action.message] };
  return { ...state, messages: [...state.messages, { role: "assistant", content: action.turn.assistantReply }],
    draft: JSON.stringify(action.turn.worldDraft, null, 2), ready: action.turn.readyToCreate };
}
