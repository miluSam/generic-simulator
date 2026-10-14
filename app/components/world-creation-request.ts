import type { StreamProgress, StreamWorldbuildingDialogueTurnInput, WorldbuildingDialogueTurn } from "../tauri/types";
import { authoringReviewMessage } from "@core/state-machine/authoring-review";
import { readWorldSkillBlueprint, type WorldCreationSession, type WorldCreationSessionAction } from "./world-creation-session";

export const WORLD_REQUEST_DETACHED_NOTICE = "已离开原来的创建会话。原请求仍可能在后台完成，调用记录可在运行观测中查看；不会自动重新发送。";
const FAILED = "世界共创未完成，草案与输入已保留。请检查模型连接或稍后再发送，不会自动重试。";
const INVALID = "世界共创结果未能读取，草案与输入已保留。请稍后明确再发送一次，不会自动重试。";

type Dependencies = {
  read: () => WorldCreationSession;
  dispatch: (action: WorldCreationSessionAction) => void;
  databaseKey: () => string | null;
  requestId: () => string;
  listen: (eventName: string, receive: (payload: StreamProgress) => void) => Promise<() => void>;
  invoke: (input: StreamWorldbuildingDialogueTurnInput) => Promise<string>;
  decodeChunk: (raw: string) => string;
};

/** Owned by App, not the creation page. Navigation only changes the view; reset
 * stops receiving, never claims to cancel an already-dispatched provider call. */
export function createWorldCreationRequest(deps: Dependencies) {
  type Request = { epoch: number; database: string; id: string; closed: boolean; raw: string; blueprintReceived: boolean;
    release: (() => void) | null; timer: ReturnType<typeof setTimeout> | null };
  let active: Request | null = null;
  function close(request: Request) {
    if (request.closed) return;
    request.closed = true;
    if (request.timer !== null) clearTimeout(request.timer);
    request.timer = null;
    request.release?.(); request.release = null;
    if (active === request) active = null;
    request.raw = "";
  }
  function current(request: Request): boolean {
    const state = deps.read();
    return !request.closed && active === request && state.epoch === request.epoch
      && state.request?.id === request.id && state.request.status === "RUNNING"
      && deps.databaseKey() === request.database;
  }
  function fail(request: Request, message: string) {
    if (current(request)) deps.dispatch({ type: "request_error", epoch: request.epoch, requestId: request.id, message });
    close(request);
  }
  return {
    invalidate() { if (active) close(active); },
    async start(): Promise<boolean> {
      const state = deps.read(), database = deps.databaseKey(), submittedInput = state.input;
      if (active || state.request?.status === "RUNNING" || state.creation?.status === "RUNNING" || state.createdWorldId !== null || !database || !submittedInput.trim()) return false;
      const request: Request = { epoch: state.epoch, database, id: deps.requestId(), closed: false, raw: "", blueprintReceived: false, release: null, timer: null };
      active = request;
      deps.dispatch({ type: "request_start", epoch: request.epoch, requestId: request.id, submittedInput });
      const eventName = `world-chat-progress-${request.id}`;
      try {
        const release = await deps.listen(eventName, (payload) => {
          if (!current(request) || payload.requestId !== request.id) return;
          if (payload.stage === "blueprint_started" || payload.stage === "world_authoring" || payload.stage === "world_review") {
            deps.dispatch({ type: "request_phase", epoch: request.epoch, requestId: request.id,
              phase: payload.stage === "blueprint_started" ? "DESIGNING" : payload.stage === "world_authoring" ? "AUTHORING" : "REVIEWING" });
          } else if (payload.stage === "blueprint_ready") {
            try {
              const blueprint = readWorldSkillBlueprint(JSON.parse(payload.content ?? ""));
              if (!blueprint) throw Error("invalid blueprint");
              deps.dispatch({ type: "request_blueprint", epoch: request.epoch, requestId: request.id, blueprint });
              request.blueprintReceived = true;
            } catch { fail(request, INVALID); }
          } else if (payload.stage === "chunk" && payload.chunk) {
            request.raw += payload.chunk;
            if (request.timer === null) request.timer = setTimeout(() => {
              request.timer = null;
              if (current(request)) deps.dispatch({ type: "request_chunk", epoch: request.epoch,
                requestId: request.id, text: deps.decodeChunk(request.raw) });
            }, 40);
          } else if (payload.stage === "done") {
            try {
              const turn: WorldbuildingDialogueTurn = JSON.parse(payload.content ?? "");
              if (!turn || typeof turn.assistantReply !== "string" || typeof turn.readyToCreate !== "boolean"
                || !turn.worldDraft || typeof turn.worldDraft !== "object" || Array.isArray(turn.worldDraft)) throw Error("invalid turn");
              const draft = turn.worldDraft as Record<string, unknown>;
              if ((request.blueprintReceived || Object.hasOwn(draft, "worldSkillBlueprint")) && !readWorldSkillBlueprint(draft.worldSkillBlueprint)) throw Error("invalid blueprint");
              deps.dispatch({ type: "request_done", epoch: request.epoch, requestId: request.id, turn, submittedInput });
              close(request);
            } catch { fail(request, INVALID); }
          } else if (payload.stage === "error") {
            fail(request, authoringReviewMessage(payload.error) ?? FAILED);
          }
        });
        // reset/DB change can happen while listener registration is pending.
        if (!current(request)) { release(); close(request); return false; }
        request.release = release;
        const acceptedId = await deps.invoke({ history: state.messages, userMessage: submittedInput.trim(),
          currentDraftJson: state.draft, requestId: request.id, progressEventName: eventName });
        if (current(request) && acceptedId !== request.id) fail(request, FAILED);
        return true;
      } catch (error) {
        // A late IPC rejection after done cannot erase the accepted result or
        // a newer request. Neither an error nor a missing result retries it.
        fail(request, authoringReviewMessage(error) ?? FAILED);
        return false;
      }
    },
  };
}
