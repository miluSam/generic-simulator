import type { GenerateNarrativeTurnInput, NarrativeNodeSummary } from "../../app/tauri/types";

/** The opening never submits the player's draft or picks a target on their behalf. */
export function buildOpeningSubmission(openingMode: "AUTHOR" | "AI" = "AUTHOR"): Omit<GenerateNarrativeTurnInput, "worldbookId" | "branchId"> {
  return { mode: "DIALOGUE", openingMode, selectedChoice: null, customInput: null,
    actionId: null, targetEntityType: null, targetEntityKey: null, interactionMode: null };
}

export function isAuthorOpening(node: NarrativeNodeSummary): boolean {
  return node.nodeType === "START" && node.outcome === "COMPLETED"
    && !node.inputText && !node.selectedChoice
    && Boolean(node.progress?.changes.some(change => change.kind === "INITIAL_PUBLIC_SETUP_READY"));
}

/** A display affordance only; Rust rechecks the original state and version at commit. */
export function canExpandAuthorOpening(nodes: NarrativeNodeSummary[]): boolean {
  return nodes.length === 1 && isAuthorOpening(nodes[0]);
}
