import type { ModelSummary, SaveModelInput } from "../tauri/types";
import { createModelDraft, modelInputFromSummary, type ModelPresetId } from "@core/skill/model-setup";

type EditorTarget = { draft: SaveModelInput; preset: ModelPresetId };
export type ModelEditorState = EditorTarget & {
  baseline: SaveModelInput;
  open: boolean | null;
  pendingTarget: EditorTarget | null;
};
export type ModelEditorAction =
  | { type: "update"; update: (draft: SaveModelInput) => SaveModelInput }
  | { type: "new"; preset?: ModelPresetId }
  | { type: "edit"; model: ModelSummary }
  | { type: "show" | "hide" | "keep" | "discard" }
  | { type: "saved"; model: ModelSummary };

export function createModelEditorState(): ModelEditorState {
  const draft = createModelDraft();
  return { draft, baseline: draft, preset: "custom", open: null, pendingTarget: null };
}

export function modelEditorDirty(state: ModelEditorState): boolean {
  return (Object.keys(state.draft) as (keyof SaveModelInput)[])
    .some((key) => state.draft[key] !== state.baseline[key]);
}

function replaceDraft(state: ModelEditorState, target: EditorTarget): ModelEditorState {
  return { ...state, ...target, baseline: target.draft, open: true, pendingTarget: null };
}

/** Collapsing preserves credentials in memory; changing targets never silently discards them. */
export function modelEditorReducer(state: ModelEditorState, action: ModelEditorAction): ModelEditorState {
  switch (action.type) {
    case "update": return state.pendingTarget ? state : { ...state, draft: action.update(state.draft) };
    case "show": return { ...state, open: true };
    case "hide": return { ...state, open: false, pendingTarget: null };
    case "keep": return { ...state, pendingTarget: null, open: true };
    case "discard": return state.pendingTarget ? replaceDraft(state, state.pendingTarget) : state;
    case "saved": return { ...replaceDraft(state, { draft: modelInputFromSummary(action.model), preset: "custom" }), open: false };
    case "edit":
      if (action.model.id === state.draft.id) return { ...state, open: true, pendingTarget: null };
      break;
    case "new":
      // The general Add button reopens an existing new draft. A preset change is explicit.
      if (action.preset === undefined && state.draft.id === null) return { ...state, open: true, pendingTarget: null };
      break;
  }
  const target: EditorTarget = action.type === "edit"
    ? { draft: modelInputFromSummary(action.model), preset: "custom" }
    : { draft: createModelDraft(action.preset ?? "custom"), preset: action.preset ?? "custom" };
  return modelEditorDirty(state)
    ? { ...state, open: true, pendingTarget: target }
    : replaceDraft(state, target);
}
