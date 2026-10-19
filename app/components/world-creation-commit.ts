import type { CreateWorldbookInput } from "../tauri/types";
import { authoringReviewMessage } from "@core/state-machine/authoring-review";
import { enterCreatedWorld, reviewedWorldCreation, type WorldCreationSession, type WorldCreationSessionAction } from "./world-creation-session";

type Dependencies = {
  read: () => WorldCreationSession;
  dispatch: (action: WorldCreationSessionAction) => void;
  databaseKey: () => string | null;
  requestId: () => string;
  invoke: (input: CreateWorldbookInput) => Promise<{ worldbookId: number; sourceType?: string }>;
  reload: () => Promise<void>;
  isViewingCreation: () => boolean;
  enter: (worldbookId: number, notice: string) => void;
};

/** App owns the commit, just like the coauthor stream. A page remount cannot
 * send the same pending creation twice or lose its durable result. */
export function createWorldCreationCommit(deps: Dependencies) {
  type Request = { epoch: number; database: string; id: string };
  let active: Request | null = null;
  const sameSession = (request: Request) => active === request
    && deps.read().epoch === request.epoch && deps.databaseKey() === request.database;
  return {
    invalidate() { active = null; },
    async start(): Promise<boolean> {
      const state = deps.read(), database = deps.databaseKey(), creation = reviewedWorldCreation(state);
      if (active || !database || !creation) return false;
      const request: Request = { epoch: state.epoch, database, id: deps.requestId() };
      active = request;
      deps.dispatch({ type: "create_start", epoch: request.epoch, requestId: request.id });
      try {
        const result = await deps.invoke({ ...creation, worldName: null, worldSummary: null, worldTone: null,
          worldBackground: null, currentLocation: null, currentTask: null, playableActorName: null,
          playableActorRole: null, playableActorBiography: null,
          sourceBrief: state.messages.filter(message => message.role === "user").map(message => message.content).join("\n"),
          genre: null, timeScale: null, geographyText: null, factionsText: null, rulesText: null, actorTagsText: null });
        if (!sameSession(request)) return false;
        await enterCreatedWorld({ worldbookId: result.worldbookId, modelWorld: result.sourceType === "WORLD_MODEL",
          retire: () => deps.dispatch({ type: "created", epoch: request.epoch, worldbookId: result.worldbookId }),
          reload: deps.reload, enter: deps.enter,
          isCurrent: () => sameSession(request) && deps.read().createdWorldId === result.worldbookId && deps.isViewingCreation() });
        return true;
      } catch (error) {
        if (sameSession(request)) deps.dispatch({ type: "create_error", epoch: request.epoch, requestId: request.id,
          message: authoringReviewMessage(error) ?? "创建请求未确认完成，草案与审核凭据已保留。请先核对世界列表；确认尚未创建后，可再次点击创建。不会自动重试。" });
        return false;
      } finally { if (active === request) active = null; }
    },
  };
}
