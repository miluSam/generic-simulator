import type { MatchCurrentActionResult, SceneInteractionModel } from "../../app/tauri/types";
import { prepareSceneSubmission, sceneFreeInputBlockReason, type InteractionInference, type PreparedSceneSubmission } from "./interaction-inference";

export type ActionMatchView = { worldbookId: number; branchId: number; headNodeId: number; sceneVersion: number; inputText: string };
export type ActionMatchPreview = { view: ActionMatchView; result: MatchCurrentActionResult };

export function sameActionMatchView(captured: ActionMatchView | null, current: ActionMatchView | null): boolean {
  return Boolean(captured && current && captured.worldbookId === current.worldbookId && captured.branchId === current.branchId
    && captured.headNodeId === current.headNodeId && captured.sceneVersion === current.sceneVersion && captured.inputText === current.inputText);
}

/** Matching may clarify an unbound request; it cannot remove a known local gate. */
export function canOfferActionMatching(inference: InteractionInference | null): boolean {
  return inference?.status !== "matched" && !(inference?.status === "blocked" && inference.reasonCode);
}

export function ordinarySendNeedsActionOptions(inference: InteractionInference | null, canMatch: boolean): boolean {
  return canMatch && canOfferActionMatching(inference)
    && (inference?.status === "blocked" || inference?.status === "ambiguous");
}

/** Shared by the primary button and committed Enter. Opening options makes no
 * submission and invokes no matcher; its separate AI button remains explicit. */
export function routeUnboundInputSend(inference: InteractionInference | null, canMatch: boolean, showOptions: () => void): boolean {
  if (!ordinarySendNeedsActionOptions(inference, canMatch)) return false;
  showOptions();
  return true;
}

export function actionMatchPreviewCurrent(preview: ActionMatchPreview | null, current: ActionMatchView | null): boolean {
  if (!preview || !current) return false;
  const { view, result } = preview;
  return sameActionMatchView(view, current)
    && result.worldbookId === current.worldbookId && result.branchId === current.branchId
    && result.expectedHeadNodeId === current.headNodeId && result.inputText === current.inputText;
}

/** An AI suggestion grants nothing. Confirm only its exact, still-current local
 * action; the native receipt also binds source graph, rules and costs. */
export function prepareMatchedActionSubmission({ preview, view, model }: {
  preview: ActionMatchPreview; view: ActionMatchView | null; model: SceneInteractionModel | null;
}): PreparedSceneSubmission {
  const blocked = (message: string): PreparedSceneSubmission => ({ status: "blocked", message });
  if (!actionMatchPreviewCurrent(preview, view)) return blocked("输入或当前进度已改变，请重新匹配后再确认。");
  if (!model || !view || model.worldbookId !== view.worldbookId || model.branchId !== view.branchId || view.headNodeId <= 0)
    return blocked("当前时间线尚未就绪，请加载后重新匹配。");
  const gate = sceneFreeInputBlockReason(model);
  if (gate) return blocked(gate);
  if (model.mode !== "FREE_ROAM") return blocked("当前事件中请直接选择已开放的行动，不能使用 AI 匹配。");
  const { result } = preview, candidate = result.candidate;
  if (result.status !== "MATCHED" || !candidate || !result.revision.trim() || !view.inputText.trim())
    return blocked("还没有一个可确认的行动；请明确本次要做的一件事。");
  const matches = model.actionGroups.flatMap(group => group.actions.map(action => ({ group, action })))
    .filter(({ group, action }) => group.targetType === candidate.targetEntityType
      && (group.targetType === "SELF" ? null : group.targetKey) === candidate.targetEntityKey
      && action.id === candidate.actionId && action.kind === candidate.kind && action.intent === candidate.intent
      && action.label === candidate.label);
  if (matches.length !== 1 || !matches[0].action.available) return blocked("候选行动或其条件已改变，请刷新后重新匹配。");
  const prepared = prepareSceneSubmission({ input: view.inputText, model, interaction: matches[0] });
  return prepared.status === "ready" ? { status: "ready", submission: { ...prepared.submission,
    customInput: view.inputText, intentMatchConfirmation: { revision: result.revision } } } : prepared;
}
