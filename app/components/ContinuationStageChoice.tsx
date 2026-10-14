import { useEffect, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { WorldbookVersionSummary, WorldRuntimeDraftDetail } from "@app/tauri/types";
import { readEligibleStageDrafts, resolveStageSelection, type StageDraftReadSnapshot } from "@core/skill/world-runtime-draft";

export function ContinuationStageChoice({ worldbookId, currentVersionId, scopeKey, versions, disabled, selected, onSelect, onRead }: {
  worldbookId: number;
  currentVersionId: number | null;
  scopeKey: string;
  versions: WorldbookVersionSummary[];
  disabled: boolean;
  selected: WorldRuntimeDraftDetail | null;
  onSelect: (draft: WorldRuntimeDraftDetail | null) => void;
  onRead: (snapshot: StageDraftReadSnapshot) => void;
}) {
  const [read, setRead] = useState<StageDraftReadSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    const publish = (status: StageDraftReadSnapshot["status"], drafts: WorldRuntimeDraftDetail[]) => {
      const snapshot = { scopeKey, versions, status, drafts };
      setRead(snapshot); onRead(snapshot);
    };
    setError(null);
    if (currentVersionId === null) { publish("ready", []); return; }
    publish("loading", []);
    void readEligibleStageDrafts(desktopApi.getWorldRuntimeDraft, versions, worldbookId, currentVersionId, () => current).then(result => {
      if (!current || !result) return;
      publish("ready", result.drafts);
      if (result.failed) setError("部分阶段草稿未能读取。可继续沿用当前玩法，或重新进入后检查。");
    });
    return () => { current = false; };
  }, [worldbookId, currentVersionId, scopeKey, versions, onRead]);
  const checking = read?.scopeKey !== scopeKey || read?.versions !== versions || read.status !== "ready";
  const drafts = checking ? [] : read.drafts;
  const selection = resolveStageSelection(selected, read, scopeKey, versions, worldbookId, currentVersionId);
  const selectedEligible = selection.draft;
  const invalidSelection = selection.status === "invalid" || selection.status === "checking";
  return <details className="mt-2 text-xs text-[var(--text-muted)]">
    <summary className="cursor-pointer">{selectedEligible ? `下一章采用此阶段玩法：v${selectedEligible.versionNumber}`
      : selection.status === "invalid" ? "原阶段选择已变化，请重新选择" : selection.status === "checking" ? "正在重新确认所选阶段玩法…" : "下一阶段玩法（可选）"}</summary>
    <p className="mt-2 leading-5">默认沿用当前玩法。需要变化时，可到「世界技能」复制并编辑阶段草稿，再在这里选择；选择和保存草稿均不调用模型。</p>
    <label className="mt-2 block">下一章采用此阶段玩法
      <select aria-label="下一章采用此阶段玩法" disabled={disabled || checking || currentVersionId === null}
        value={invalidSelection ? "unconfirmed" : selectedEligible?.worldbookVersionId ?? ""}
        onChange={event => onSelect(drafts.find(draft => draft.worldbookVersionId === Number(event.target.value)) ?? null)}
        className="mt-1 w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-[var(--text-primary)]">
        <option value="">沿用当前玩法</option>
        {invalidSelection ? <option value="unconfirmed" disabled>{checking ? "所选阶段正在重新确认" : "原阶段选择已变化，请重新选择"}</option> : null}
        {drafts.map(draft => <option key={draft.worldbookVersionId} value={draft.worldbookVersionId}>
          v{draft.versionNumber} · {draft.blueprint?.name ?? "阶段草稿"}
        </option>)}
      </select>
    </label>
    <p role="status" className="mt-2 leading-5">{checking ? "正在读取阶段草稿…" : selection.status === "invalid"
      ? "原草稿已修改、不可采用或未能读取。请重新选择阶段，或明确选择沿用当前玩法；尚未发送续章。" : error ?? (currentVersionId === null
      ? "当前进度的玩法版本尚未确认，暂不能选择阶段。" : selectedEligible
        ? `下一章采用此阶段玩法：v${selectedEligible.versionNumber}。仅在本次续章成功保存后切换；已有剧情和存档保留原版本。`
        : drafts.length ? "尚未选择阶段草稿。" : "暂无从当前玩法复制的可用阶段草稿。")}</p>
  </details>;
}
