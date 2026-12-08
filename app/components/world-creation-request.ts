import type { EnabledModulesMask, StreamProgress, StreamWorldbuildingDialogueTurnInput, WorldbuildingDialogueTurn } from "../tauri/types";
import { worldCreationErrorMessage } from "@core/state-machine/world-creation-feedback";
import { readWorldSkillBlueprint, type WorldCreationSession, type WorldCreationSessionAction } from "./world-creation-session";

export const WORLD_REQUEST_DETACHED_NOTICE = "已离开原来的创建会话。原请求仍可能在后台完成，调用记录可在运行观测中查看；不会自动重新发送。";
const FAILED = worldCreationErrorMessage(null);
const INVALID = "世界共创结果未能读取，草案与输入已保留。请稍后明确再发送一次，不会自动重试。";

type Dependencies = {
  read: () => WorldCreationSession;
  dispatch: (action: WorldCreationSessionAction) => void;
  databaseKey: () => string | null;
  requestId: () => string;
  listen: (eventName: string, receive: (payload: StreamProgress) => void) => Promise<() => void>;
  invoke: (input: StreamWorldbuildingDialogueTurnInput) => Promise<string>;
  decodeChunk: (raw: string) => string;
  /** 是否用新模型建世界（开发中的开关） */
  worldModel?: () => boolean;
  /** 本次共创启用的可插拔玩法模块掩码（全关时返回 undefined，保持零提示词膨胀） */
  enabledModules?: () => EnabledModulesMask | undefined;
  /** 本次共创选中的题材预设（如 XIANXIA_CULTIVATION），未选或日常简洁时返回 undefined */
  genrePreset?: () => string | undefined;
  /** 只重新核验原草案；缺省时不提供该操作 */
  reviewAgain?: (draftJson: string) => Promise<WorldbuildingDialogueTurn>;
};

export const WORLD_REVIEW_RETRY_INPUT = "重新检查这份草案";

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
    /** 核验没能完成时只重新核验原草案：与普通发送共用同一请求生命周期（阶段、失败、迟到结果、离开会话）。 */
    async retryReview(): Promise<boolean> {
      const state = deps.read(), database = deps.databaseKey(), draft = state.draft;
      if (!deps.reviewAgain || active || state.request?.status === "RUNNING" || state.creation?.status === "RUNNING"
        || state.createdWorldId !== null || !database || !draft) return false;
      const request: Request = { epoch: state.epoch, database, id: deps.requestId(), closed: false, raw: "", blueprintReceived: false, release: null, timer: null };
      active = request;
      const submittedInput = WORLD_REVIEW_RETRY_INPUT;
      deps.dispatch({ type: "request_start", epoch: request.epoch, requestId: request.id, submittedInput });
      deps.dispatch({ type: "request_phase", epoch: request.epoch, requestId: request.id, phase: "REVIEWING" });
      try {
        const turn = await deps.reviewAgain(draft);
        if (!current(request)) { close(request); return false; }
        if (!turn || typeof turn.assistantReply !== "string" || typeof turn.readyToCreate !== "boolean"
          || !turn.worldDraft || typeof turn.worldDraft !== "object" || Array.isArray(turn.worldDraft)) { fail(request, INVALID); return false; }
        deps.dispatch({ type: "request_done", epoch: request.epoch, requestId: request.id, turn, submittedInput });
        close(request);
        return true;
      } catch (error) {
        fail(request, worldCreationErrorMessage(error));
        return false;
      }
    },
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
          if (payload.stage === "blueprint_started" || payload.stage === "world_authoring" || payload.stage === "world_review" || payload.stage === "world_repair") {
            deps.dispatch({ type: "request_phase", epoch: request.epoch, requestId: request.id,
              phase: payload.stage === "blueprint_started" ? "DESIGNING" : payload.stage === "world_authoring" ? "AUTHORING"
                : payload.stage === "world_repair" ? "REPAIRING" : "REVIEWING" });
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
            fail(request, worldCreationErrorMessage(payload.error));
          }
        });
        // reset/DB change can happen while listener registration is pending.
        if (!current(request)) { release(); close(request); return false; }
        request.release = release;
        const enabledModules = deps.enabledModules?.();
        const genrePreset = deps.genrePreset?.();
        const acceptedId = await deps.invoke({
          history: state.messages,
          userMessage: submittedInput.trim(),
          currentDraftJson: state.draft,
          requestId: request.id,
          progressEventName: eventName,
          worldModel: deps.worldModel?.() ?? false,
          ...(enabledModules ? { enabledModules } : {}),
          ...(genrePreset ? { genrePreset } : {}),
        });
        if (current(request) && acceptedId !== request.id) fail(request, FAILED);
        return true;
      } catch (error) {
        // A late IPC rejection after done cannot erase the accepted result or
        // a newer request. Neither an error nor a missing result retries it.
        fail(request, worldCreationErrorMessage(error));
        return false;
      }
    },
  };
}
