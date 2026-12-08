import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type {
  BranchSummary,
  ModelInputReading,
  ModelPlayDiceDetail,
  ModelPlayLockTarget,
  ModelPlayResultLine,
  ModelPlayState,
  ModelPlayTurn,
  SnapshotSummary,
  WorldPackageFileFormat,
  WorldPackageKind,
} from "@app/tauri/types";
import {
  modelContinuationSteps,
  modelContinuationWaitHint,
  startModelContinuation,
  type ActiveModelContinuation,
  type ModelContinuationProgressState,
} from "@core/state-machine/model-continuation-progress";
import { readWorldThemeOverride, resolveWorldTheme, WORLD_THEME_EVENT } from "@core/ui/world-theme";
import { useApplyWorldTheme } from "./play/useWorldTheme";
import { base64ToBlob } from "./WorldPackageImportModal";
import {
  ModelArchiveDrawer,
  ModelInventoryDrawer,
  ModelPlayStatusRail,
  ModelPrivateChatDrawer,
  ModelSceneJournalDrawer,
  modelNpcTone,
  resolveModelInventory,
  resolveModelNpcs,
  type ModelPlayDrawerTab,
  type ModelSceneSubTab,
} from "./model-play-drawers";

export type ModelContinuationProblems = { note: string; list: string[]; forAuthor: string[] };
export type ModelRerouteProblems = ModelContinuationProblems & { intent: string };

export function ModelContinuationProgressView({ progress, elapsedSeconds }: {
  progress: ModelContinuationProgressState;
  elapsedSeconds: number;
}) {
  const safeSeconds = Math.max(0, Math.floor(elapsedSeconds));
  const steps = modelContinuationSteps(progress);
  const waitHint = modelContinuationWaitHint(progress, safeSeconds);
  return (
    <div className="turn-phase mt-3 border-t border-[var(--glass-border)] pt-3" role="status" aria-live="polite"
      aria-label={progress.mode === "reroute" ? "章节改道进度" : "续章进度"}>
      <ol className="turn-phase-steps" aria-hidden="true">
        {steps.map((step) => (
          <li key={step.key} data-state={step.state}>
            <span className="turn-phase-dot" />
            {step.label}
          </li>
        ))}
      </ol>
      <p className="turn-phase-text gap-1.5">
        <span>{progress.label}{progress.round ? `（第 ${progress.round} 轮）` : ""}</span>
        <span className="turn-phase-time">· {safeSeconds}s</span>
      </p>
      <p className="turn-phase-hint">{waitHint}</p>
    </div>
  );
}

/** 新模型世界的完整伊甸工作区：顶栏工具 + 右侧实时状态栏 + 随身背包抽屉 + 一对一人物私聊 + 场景与线索档案 + 存读档 + 章节改道与续章。 */
export function ModelPlayPanel({
  worldbookId,
  branches = [],
  snapshots = [],
  reloadDashboard,
  initialView = null,
  initialContinuationProgress = null,
  initialElapsedSeconds = 0,
  initialProblems = null,
  initialDirection = "",
  initialText = "",
  initialHint = null,
  initialChoices = null,
  initialRerouteProgress = null,
  initialRerouteElapsedSeconds = 0,
  initialRerouteProblems = null,
  initialDrawer = null,
  initialSelectedItemKey = null,
  initialSelectedNpcKey = null,
  initialSceneSubTab = "scene",
  initialTalkTargetKey = null,
  initialRailOpen = true,
}: {
  worldbookId: number;
  branches?: BranchSummary[];
  snapshots?: SnapshotSummary[];
  reloadDashboard?: () => Promise<void>;
  initialView?: ModelPlayState | null;
  initialContinuationProgress?: ModelContinuationProgressState | null;
  initialElapsedSeconds?: number;
  initialProblems?: ModelContinuationProblems | null;
  initialDirection?: string;
  initialText?: string;
  initialHint?: { text: string; reading: ModelInputReading } | null;
  initialChoices?: { text: string; reading: ModelInputReading } | null;
  initialRerouteProgress?: ModelContinuationProgressState | null;
  initialRerouteElapsedSeconds?: number;
  initialRerouteProblems?: ModelRerouteProblems | null;
  initialDrawer?: ModelPlayDrawerTab | null;
  initialSelectedItemKey?: string | null;
  initialSelectedNpcKey?: string | null;
  initialSceneSubTab?: ModelSceneSubTab;
  initialTalkTargetKey?: string | null;
  initialRailOpen?: boolean;
}) {
  const [view, setView] = useState<ModelPlayState | null>(initialView);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [archiveBusy, setArchiveBusy] = useState(false);
  const [text, setText] = useState(initialText);
  const [choices, setChoices] = useState<{ text: string; reading: ModelInputReading } | null>(initialChoices);
  /** 输入停顿后读出来的意思（只是提示，确认后才执行） */
  const [hint, setHint] = useState<{ text: string; reading: ModelInputReading } | null>(initialHint);
  const [direction, setDirection] = useState(initialDirection);
  const [continuing, setContinuing] = useState(Boolean(initialContinuationProgress));
  const [continuationProgress, setContinuationProgress] = useState<ModelContinuationProgressState | null>(initialContinuationProgress);
  const [elapsedSeconds, setElapsedSeconds] = useState(initialElapsedSeconds);
  const [problems, setProblems] = useState<ModelContinuationProblems | null>(initialProblems);
  const [rerouting, setRerouting] = useState(Boolean(initialRerouteProgress));
  const [rerouteProgress, setRerouteProgress] = useState<ModelContinuationProgressState | null>(initialRerouteProgress);
  const [rerouteElapsedSeconds, setRerouteElapsedSeconds] = useState(initialRerouteElapsedSeconds);
  const [rerouteProblems, setRerouteProblems] = useState<ModelRerouteProblems | null>(initialRerouteProblems);
  const [adjudicating, setAdjudicating] = useState(false);
  const [liveDice, setLiveDice] = useState<ModelPlayDiceDetail | null>(null);
  const [freeActionFeedback, setFreeActionFeedback] = useState<{ verdict: string; reason: string; text: string } | null>(null);
  const [railOpen, setRailOpen] = useState(initialRailOpen);
  const [activeDrawer, setActiveDrawer] = useState<ModelPlayDrawerTab | null>(initialDrawer);
  const [selectedItemKey, setSelectedItemKey] = useState<string | null>(initialSelectedItemKey);
  const [selectedNpcKey, setSelectedNpcKey] = useState<string | null>(initialSelectedNpcKey);
  const [sceneSubTab, setSceneSubTab] = useState<ModelSceneSubTab>(initialSceneSubTab);
  const [talkTargetKey, setTalkTargetKey] = useState<string | null>(initialTalkTargetKey);

  const scrollRef = useRef<HTMLDivElement>(null);
  const mountedRef = useRef(true);
  const activeWorldRef = useRef(worldbookId);
  const activeContinuationRef = useRef<ActiveModelContinuation | null>(null);
  const activeRerouteRef = useRef<ActiveModelContinuation | null>(null);

  const [themeOverride, setThemeOverride] = useState<string | null>(() => (typeof window === "undefined" ? null : readWorldThemeOverride(worldbookId)));
  useEffect(() => {
    const sync = () => setThemeOverride(readWorldThemeOverride(worldbookId));
    sync();
    window.addEventListener(WORLD_THEME_EVENT, sync);
    window.addEventListener("storage", sync);
    return () => {
      window.removeEventListener(WORLD_THEME_EVENT, sync);
      window.removeEventListener("storage", sync);
    };
  }, [worldbookId]);
  const worldTheme = useMemo(
    () => (view ? resolveWorldTheme({ worldbookId, name: view.name, summary: view.summary, override: themeOverride }) : null),
    [themeOverride, view?.name, view?.summary, worldbookId],
  );
  useApplyWorldTheme(worldTheme);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      activeContinuationRef.current?.cancel();
      activeContinuationRef.current = null;
      activeRerouteRef.current?.cancel();
      activeRerouteRef.current = null;
    };
  }, []);

  useEffect(() => {
    const switchedWorld = activeWorldRef.current !== worldbookId;
    activeWorldRef.current = worldbookId;
    if (switchedWorld) {
      activeContinuationRef.current?.cancel();
      activeContinuationRef.current = null;
      activeRerouteRef.current?.cancel();
      activeRerouteRef.current = null;
      setView(null);
      setError(null);
      setNotice(null);
      setBusy(false);
      setArchiveBusy(false);
      setText("");
      setChoices(null);
      setHint(null);
      setDirection("");
      setContinuing(false);
      setContinuationProgress(null);
      setElapsedSeconds(0);
      setProblems(null);
      setRerouting(false);
      setRerouteProgress(null);
      setRerouteElapsedSeconds(0);
      setRerouteProblems(null);
      setAdjudicating(false);
      setLiveDice(null);
      setFreeActionFeedback(null);
      setActiveDrawer(null);
      setSelectedItemKey(null);
      setSelectedNpcKey(null);
      setTalkTargetKey(null);
    }
    let alive = true;
    desktopApi.getModelPlayState(worldbookId)
      .then((value) => { if (alive && activeWorldRef.current === worldbookId) setView(value); })
      .catch((reason) => { if (alive && activeWorldRef.current === worldbookId) setError(String(reason)); });
    return () => {
      alive = false;
      activeContinuationRef.current?.cancel();
      activeContinuationRef.current = null;
      activeRerouteRef.current?.cancel();
      activeRerouteRef.current = null;
    };
  }, [worldbookId]);

  useEffect(() => {
    const container = scrollRef.current;
    if (!container) return;
    container.scrollTop = container.scrollHeight;
  }, [view?.turns.length, busy]);

  const submit = useCallback(async (actionId: string | null, line: string | null): Promise<boolean> => {
    if (!view || busy || rerouting || archiveBusy) return false;
    const targetWorldId = worldbookId;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await desktopApi.modelPlayTurn({ worldbookId: targetWorldId, actionId, text: line, expectedEvents: view.eventCount });
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return false;
      setView(next);
      setChoices(null);
      setRerouteProblems(null);
      if (line) setText("");
      return true;
    } catch (reason) {
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return false;
      setError(String(reason));
      // 状态可能已被别处改动，取最新画面
      desktopApi.getModelPlayState(targetWorldId)
        .then((latest) => { if (mountedRef.current && activeWorldRef.current === targetWorldId) setView(latest); })
        .catch(() => undefined);
      return false;
    } finally {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setBusy(false);
    }
  }, [archiveBusy, busy, rerouting, view, worldbookId]);

  const rerouteStory = useCallback(async (intent: string, previousProblems: string[] = []) => {
    const playerIntent = intent.trim();
    if (!view || !playerIntent || busy || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setRerouting(true);
    setError(null);
    setNotice(null);
    setChoices(null);
    setActiveDrawer(null);
    const active = startModelContinuation({
      worldId: targetWorldId,
      mode: "reroute",
      listen: desktopApi.listenModelContinuationProgress,
      invoke: () => desktopApi.modelRerouteChapter({
        worldbookId: targetWorldId,
        playerIntent,
        previousProblems,
        expectedEvents: view.eventCount,
      }),
      onProgress: (progress, seconds) => {
        if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
        setRerouteProgress(progress);
        setRerouteElapsedSeconds(seconds);
      },
    });
    activeRerouteRef.current = active;
    try {
      const result = await active.promise;
      if (!result || !mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      if (result.continued) {
        setView(result.state);
        setRerouteProblems(null);
        setText("");
        setHint(null);
        setChoices(null);
      } else {
        setText((current) => current.trim() ? current : playerIntent);
        setRerouteProblems({ intent: playerIntent, note: result.note, list: result.problems, forAuthor: result.forAuthor });
      }
    } catch (reason) {
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setError(String(reason));
      desktopApi.getModelPlayState(targetWorldId)
        .then((latest) => { if (mountedRef.current && activeWorldRef.current === targetWorldId) setView(latest); })
        .catch(() => undefined);
    } finally {
      if (activeRerouteRef.current === active) {
        activeRerouteRef.current = null;
      }
      if (mountedRef.current && activeWorldRef.current === targetWorldId) {
        setRerouting(false);
        setRerouteProgress(null);
        setRerouteElapsedSeconds(0);
      }
    }
  }, [archiveBusy, busy, rerouting, view, worldbookId]);

  const continueStory = useCallback(async () => {
    if (!view || continuing || archiveBusy) return;
    const targetWorldId = worldbookId;
    setContinuing(true);
    setError(null);
    setNotice(null);
    const active = startModelContinuation({
      worldId: targetWorldId,
      listen: desktopApi.listenModelContinuationProgress,
      invoke: () => desktopApi.modelContinueChapter({
        worldbookId: targetWorldId,
        direction: direction.trim() || null,
        previousProblems: problems?.forAuthor ?? [],
        expectedEvents: view.eventCount,
      }),
      onProgress: (progress, seconds) => {
        if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
        setContinuationProgress(progress);
        setElapsedSeconds(seconds);
      },
    });
    activeContinuationRef.current = active;
    try {
      const result = await active.promise;
      if (!result || !mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      if (result.continued) {
        setView(result.state);
        setProblems(null);
        setDirection("");
      } else {
        setProblems({ note: result.note, list: result.problems, forAuthor: result.forAuthor });
      }
    } catch (reason) {
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setError(String(reason));
      desktopApi.getModelPlayState(targetWorldId)
        .then((latest) => { if (mountedRef.current && activeWorldRef.current === targetWorldId) setView(latest); })
        .catch(() => undefined);
    } finally {
      if (activeContinuationRef.current === active) {
        activeContinuationRef.current = null;
      }
      if (mountedRef.current && activeWorldRef.current === targetWorldId) {
        setContinuing(false);
        setContinuationProgress(null);
        setElapsedSeconds(0);
      }
    }
  }, [archiveBusy, continuing, direction, problems, view, worldbookId]);

  const npcs = useMemo(() => (view ? resolveModelNpcs(view) : []), [view]);
  const inventory = useMemo(() => (view ? resolveModelInventory(view) : []), [view]);
  const presentTalkableNpcs = useMemo(
    () => npcs.filter((npc) => npc.present && npc.canTalkNow && npc.talkActionId),
    [npcs],
  );
  const activeTalkTarget = useMemo(
    () => presentTalkableNpcs.find((npc) => npc.key === talkTargetKey) ?? null,
    [presentTalkableNpcs, talkTargetKey],
  );

  // 如果选中的对话对象已经离开当前地点，自动回到自由行动模式
  useEffect(() => {
    if (talkTargetKey && !activeTalkTarget) setTalkTargetKey(null);
  }, [activeTalkTarget, talkTargetKey]);

  // 停顿约 200 毫秒后读一次，提示这句话会被怎么理解（直接对某人说话时不需要）
  useEffect(() => {
    const line = text.trim();
    if (!line || busy || rerouting || view?.chapter.finished || activeTalkTarget) {
      setHint(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      desktopApi.interpretPlayerInput(worldbookId, line)
        .then((reading) => { if (alive) setHint({ text: line, reading }); })
        .catch(() => undefined);
    }, 200);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [activeTalkTarget, busy, rerouting, text, view?.chapter.finished, view?.eventCount, worldbookId]);

  const understand = useCallback(async () => {
    const line = text.trim();
    if (!line || busy || rerouting || archiveBusy) return;
    if (activeTalkTarget?.talkActionId) {
      await submit(activeTalkTarget.talkActionId, line);
      return;
    }
    const targetWorldId = worldbookId;
    setError(null);
    try {
      const reading = hint?.text === line ? hint.reading : await desktopApi.interpretPlayerInput(targetWorldId, line);
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setChoices({ text: line, reading });
    } catch (reason) {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setError(String(reason));
    }
  }, [activeTalkTarget, archiveBusy, busy, hint, rerouting, submit, text, worldbookId]);

  const handleCreateSnapshot = useCallback(async (title: string, description: string) => {
    if (!view || busy || continuing || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setArchiveBusy(true);
    setError(null);
    setNotice(null);
    try {
      await desktopApi.createSnapshot({
        worldbookId: targetWorldId,
        branchId: view.branchId,
        title,
        description: description || null,
      });
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setNotice("存档已保存。");
      await reloadDashboard?.();
    } catch (reason) {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setError(String(reason));
    } finally {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setArchiveBusy(false);
    }
  }, [archiveBusy, busy, continuing, reloadDashboard, rerouting, view, worldbookId]);

  const handleLoadSnapshot = useCallback(async (snapshot: SnapshotSummary) => {
    if (!view || busy || continuing || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setArchiveBusy(true);
    setError(null);
    setNotice(null);
    try {
      const branch = await desktopApi.createBranchFromSnapshot({
        snapshotId: snapshot.id,
        key: `save-${snapshot.id}-${Date.now().toString(36)}`,
        name: `${snapshot.title} 的新时间线`,
      });
      await desktopApi.switchActiveBranch(snapshot.worldbookId, branch.id);
      const next = await desktopApi.getModelPlayState(targetWorldId);
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setView(next);
      setChoices(null);
      setHint(null);
      setProblems(null);
      setRerouteProblems(null);
      setTalkTargetKey(null);
      setActiveDrawer(null);
      setNotice(`已从「${snapshot.title}」开启新时间线。`);
      await reloadDashboard?.();
    } catch (reason) {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setError(String(reason));
    } finally {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setArchiveBusy(false);
    }
  }, [archiveBusy, busy, continuing, reloadDashboard, rerouting, view, worldbookId]);

  const handleSwitchBranch = useCallback(async (branch: BranchSummary) => {
    if (!view || busy || continuing || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setArchiveBusy(true);
    setError(null);
    setNotice(null);
    try {
      await desktopApi.switchActiveBranch(branch.worldbookId, branch.id);
      const next = await desktopApi.getModelPlayState(targetWorldId);
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setView(next);
      setChoices(null);
      setHint(null);
      setProblems(null);
      setRerouteProblems(null);
      setTalkTargetKey(null);
      setActiveDrawer(null);
      setNotice(`已切换到「${branch.name}」。`);
      await reloadDashboard?.();
    } catch (reason) {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setError(String(reason));
    } finally {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setArchiveBusy(false);
    }
  }, [archiveBusy, busy, continuing, reloadDashboard, rerouting, view, worldbookId]);

  const runFreeAction = useCallback(async (line: string, abilityHint?: string | null) => {
    const trimmed = line.trim();
    if (!view || !trimmed || busy || rerouting || archiveBusy || adjudicating) return;
    const targetWorldId = worldbookId;
    setAdjudicating(true);
    setLiveDice(null);
    setFreeActionFeedback(null);
    setError(null);
    setNotice(null);
    setChoices(null);
    let unlisten: (() => void) | undefined;
    try {
      const maybeUnlisten = await desktopApi.listenModelFreeActionDiceRolled?.((payload) => {
        if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
        if (payload.worldId !== targetWorldId) return;
        setLiveDice(payload.dice);
      });
      if (typeof maybeUnlisten === "function") unlisten = maybeUnlisten;
      const result = await desktopApi.modelAdjudicateFreeAction({
        worldbookId: targetWorldId,
        text: trimmed,
        expectedEvents: view.eventCount,
        abilityHint: abilityHint ?? null,
      });
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      if (result.settled) {
        setView(result.state);
        setText("");
        setHint(null);
        setChoices(null);
        setRerouteProblems(null);
      } else {
        setFreeActionFeedback({ verdict: result.verdict, reason: result.reason, text: trimmed });
      }
    } catch (reason) {
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setError(String(reason));
      desktopApi.getModelPlayState(targetWorldId)
        .then((latest) => { if (mountedRef.current && activeWorldRef.current === targetWorldId) setView(latest); })
        .catch(() => undefined);
    } finally {
      unlisten?.();
      if (mountedRef.current && activeWorldRef.current === targetWorldId) {
        setAdjudicating(false);
        setLiveDice(null);
      }
    }
  }, [adjudicating, archiveBusy, busy, rerouting, view, worldbookId]);

  const handleExportPackage = useCallback(async (packageKind: WorldPackageKind, fileFormat: WorldPackageFileFormat) => {
    if (!view || busy || continuing || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setArchiveBusy(true);
    setError(null);
    setNotice(null);
    try {
      const exported = await desktopApi.exportWorldPackage({ worldbookId: targetWorldId, packageKind, fileFormat });
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      const mime = fileFormat === "ZIP" ? "application/zip" : "application/json;charset=utf-8";
      const blob = base64ToBlob(exported.contentBase64, mime);
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = exported.fileName;
      document.body.appendChild(anchor);
      anchor.click();
      anchor.remove();
      URL.revokeObjectURL(url);
      setNotice(`已导出「${exported.fileName}」（${packageKind === "SAVE_ARCHIVE" ? "含当前时间线存档" : "纯净世界种子"} · 零密钥安全校验通过）。`);
    } catch (reason) {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setError(String(reason));
    } finally {
      if (mountedRef.current && activeWorldRef.current === targetWorldId) setArchiveBusy(false);
    }
  }, [archiveBusy, busy, continuing, rerouting, view, worldbookId]);

  const handleToggleFieldLock = useCallback(async (target: ModelPlayLockTarget, locked: boolean) => {
    if (!view || busy || rerouting || archiveBusy) return;
    const targetWorldId = worldbookId;
    setError(null);
    try {
      const next = await desktopApi.modelToggleFieldLock({ worldbookId: targetWorldId, target, locked });
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setView(next);
    } catch (reason) {
      if (!mountedRef.current || activeWorldRef.current !== targetWorldId) return;
      setError(String(reason));
    }
  }, [archiveBusy, busy, rerouting, view, worldbookId]);

  const openInventory = useCallback((itemKey?: string) => {
    setSelectedItemKey(itemKey ?? null);
    setActiveDrawer("inventory");
  }, []);

  const openPrivateChat = useCallback((npcKey?: string) => {
    if (npcKey) setSelectedNpcKey(npcKey);
    else if (!selectedNpcKey && npcs[0]) setSelectedNpcKey(npcs[0].key);
    setActiveDrawer("chat");
  }, [npcs, selectedNpcKey]);

  const openSceneJournal = useCallback((subTab: ModelSceneSubTab = "scene") => {
    setSceneSubTab(subTab);
    setActiveDrawer("scene");
  }, []);

  if (!view) {
    return <div role={error ? "alert" : undefined} className="model-play px-6 py-6 text-sm text-[var(--text-muted)]">{error ?? "正在读取世界……"}</div>;
  }

  const { chapter } = view;
  const worldBranches = branches.filter((branch) => branch.worldbookId === worldbookId);
  const worldSnapshots = snapshots.filter((snapshot) => snapshot.worldbookId === worldbookId);
  const currentBranch = worldBranches.find((branch) => branch.id === view.branchId) ?? null;
  const interactionLocked = busy || rerouting || archiveBusy || adjudicating;

  return (
    <div className="play-page model-play-workspace relative flex h-full min-h-0 flex-col">
      {/* 顶部工作栏 */}
      <header className="play-header shrink-0 border-b border-[var(--glass-border)] px-4 py-2.5 sm:px-7">
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
          <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
            <h2 className="max-w-full truncate text-lg font-semibold tracking-tight text-[var(--text-primary)]" title={view.name}>
              {view.name}
            </h2>
            <span className="world-creation-kicker whitespace-nowrap">第 {chapter.number} 章 · {chapter.title}</span>
            {currentBranch ? (
              <span className="play-branch max-w-full truncate text-[11px] text-[var(--text-muted)]" title={currentBranch.name}>
                {currentBranch.name}
              </span>
            ) : null}
          </div>
          <div className="play-header-tools flex max-w-full flex-wrap items-center gap-1">
            <button
              type="button"
              aria-controls="model-play-status-rail"
              aria-pressed={railOpen}
              className="play-link play-rail-toggle rounded-lg px-2.5 py-1.5 text-xs"
              onClick={() => setRailOpen((open) => !open)}
            >
              状态栏
            </button>
            <button
              type="button"
              aria-expanded={activeDrawer === "inventory"}
              className="play-link rounded-lg px-2.5 py-1.5 text-xs font-medium"
              onClick={() => activeDrawer === "inventory" ? setActiveDrawer(null) : openInventory()}
            >
              背包 ({inventory.length})
            </button>
            <button
              type="button"
              aria-expanded={activeDrawer === "chat"}
              className="play-link rounded-lg px-2.5 py-1.5 text-xs font-medium"
              onClick={() => activeDrawer === "chat" ? setActiveDrawer(null) : openPrivateChat()}
            >
              私聊 ({npcs.length})
            </button>
            <button
              type="button"
              aria-expanded={activeDrawer === "scene"}
              className="play-link rounded-lg px-2.5 py-1.5 text-xs"
              onClick={() => activeDrawer === "scene" ? setActiveDrawer(null) : openSceneJournal("scene")}
            >
              场景与线索
            </button>
            <button
              type="button"
              aria-expanded={activeDrawer === "archive"}
              className="play-link rounded-lg px-2.5 py-1.5 text-xs"
              onClick={() => setActiveDrawer((current) => current === "archive" ? null : "archive")}
            >
              存档 / 读档
            </button>
          </div>
        </div>
        <div className="play-context mt-1.5 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-[var(--text-muted)]">
          <span>
            <span className="mr-1.5 text-[var(--text-faint)]">地点</span>
            <span className="play-location-name font-medium text-[var(--text-primary)]">{view.location.name ?? "未知之处"}</span>
          </span>
          {view.time ? (
            <span>
              <span className="mr-1.5 text-[var(--text-faint)]">时间</span>
              <span className="font-medium text-[var(--text-secondary)]">{view.time}</span>
            </span>
          ) : null}
          <span>
            <span className="mr-1.5 text-[var(--text-faint)]">你</span>
            <span className="text-[var(--text-secondary)]">{view.player}</span>
          </span>
          {view.people?.length ? (
            <span>
              <span className="mr-1.5 text-[var(--text-faint)]">在场</span>
              <span className="text-[var(--text-secondary)]">
                {view.people.map((person) => `${person.name}（${person.mood}）`).join("、")}
              </span>
            </span>
          ) : null}
        </div>
      </header>

      {/* 主体：左中阅读与操作列 + 右侧实时状态栏 */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <div className="model-play flex min-h-0 min-w-0 flex-1 flex-col">
          <div ref={scrollRef} className="play-reading-scroll flex-1 overflow-y-auto px-4 py-5 sm:px-7">
            <div className="play-reading-column mx-auto flex w-full flex-col gap-4">
              {notice ? <div role="status" className="play-notice" data-tone="info">{notice}</div> : null}
              {error ? <div role="alert" className="play-notice">{error}</div> : null}

              <section aria-label="本章进度" className="rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-4 py-3">
                {chapter.question ? <p className="text-sm font-medium text-[var(--text-primary)]">本章要弄清：{chapter.question}</p> : null}
                <ol className={`${chapter.question ? "mt-1.5" : ""} space-y-1 text-sm`}>
                  {chapter.steps.map((step, index) => (
                    <li key={index} aria-current={chapter.current === index ? "step" : undefined}
                      className={step.done ? "text-[var(--text-muted)]" : chapter.current === index ? "font-medium text-[var(--text-primary)]" : "text-[var(--text-secondary)]"}>
                      {step.done ? "✓ " : chapter.current === index ? "→ " : "· "}{step.description}
                    </li>
                  ))}
                </ol>
              </section>

              <section aria-label="剧情" className="flex flex-col gap-4">
                {view.earlierChapters.length ? (
                  <details className="text-sm text-[var(--text-muted)]">
                    <summary className="cursor-pointer py-1">前情（{view.earlierChapters.length} 章）</summary>
                    <div className="mt-1.5 space-y-1.5 border-l-2 border-[var(--glass-border)] pl-3">
                      {view.earlierChapters.map((earlier, index) => (
                        <p key={index} className="leading-6"><strong>第 {index + 1} 章 {earlier.title}</strong>：{earlier.resolution}</p>
                      ))}
                    </div>
                  </details>
                ) : null}
                <p className="play-prose whitespace-pre-wrap leading-7">{chapter.opening}</p>
                {view.turns.map((turn) => <TurnView key={turn.id} turn={turn} />)}
                {busy ? <p role="status" className="text-sm text-[var(--text-muted)]">正在结算、描写这一轮……</p> : null}
              </section>

              {chapter.finished && chapter.closing ? (
                <section aria-label="本章结束" className="rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-4 py-4">
                  <h3 className="text-sm font-semibold text-[var(--text-primary)]">本章结束</h3>
                  <p className="play-prose mt-1.5 whitespace-pre-wrap leading-7">{chapter.closing.resolution}</p>
                  {chapter.closing.answer?.values.length ? (
                    <ul className="mt-2.5 space-y-1 rounded-lg bg-[var(--play-soft)] px-3 py-2 text-sm">
                      {chapter.closing.answer.values.map((value) => <li key={value.label}><strong>{value.label}</strong>：{value.value}</li>)}
                    </ul>
                  ) : null}
                  {chapter.closing.nextHook ? <p className="play-hook">{chapter.closing.nextHook}</p> : null}
                  <form className="mt-3 flex flex-col gap-2" onSubmit={(event) => { event.preventDefault(); void continueStory(); }}>
                    <input className="play-input-shell min-w-0 bg-transparent px-3 py-2 text-sm outline-none" value={direction} disabled={continuing || archiveBusy}
                      placeholder="想让下一章往哪里走？（可以不填）" onChange={(event) => setDirection(event.target.value)} />
                    <button type="submit" className="play-action play-primary self-start rounded-xl px-4 py-2 text-sm font-medium disabled:opacity-50" disabled={continuing || archiveBusy}>
                      {continuing ? "正在续写…" : problems ? "再试一次" : "继续下一章"}
                    </button>
                  </form>
                  {continuing && continuationProgress ? (
                    <ModelContinuationProgressView progress={continuationProgress} elapsedSeconds={elapsedSeconds} />
                  ) : null}
                  {problems && !continuing ? (
                    <div role="alert" className="play-notice mt-3">
                      <p className="font-medium">{problems.note}</p>
                      {problems.list.length ? <ul className="mt-1 list-disc pl-5">{problems.list.map((line, index) => <li key={index}>{line}</li>)}</ul> : null}
                      <p className="mt-1.5 text-xs opacity-85">
                        {problems.forAuthor.length
                          ? "点「再试一次」会自动带上以上问题让作者避开；也可以先在上方补一句方向，不会自动重试。"
                          : "可以在上方补一句方向后再试，不会自动重试。"}
                      </p>
                    </div>
                  ) : null}
                </section>
              ) : null}
            </div>
          </div>

          {!chapter.finished ? (
            <section aria-label="行动" className="play-composer shrink-0 border-t border-[var(--hairline)] px-4 sm:px-7">
              <div className="mx-auto flex w-full flex-col gap-2.5">
                {view.actions.length ? (
                  <div className="flex flex-wrap gap-1.5">
                    {view.actions.map((action) => (
                      <button key={action.id} type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:cursor-not-allowed disabled:opacity-50" disabled={interactionLocked || !action.available}
                        title={action.reason ?? undefined} onClick={() => void submit(action.id, null)}>
                        {action.label}{!action.available && action.reason ? `（${action.reason}）` : ""}
                      </button>
                    ))}
                  </div>
                ) : null}

                {/* 轻量对话对象切换条：自由行动 / 对 某某 说话 */}
                {presentTalkableNpcs.length ? (
                  <div className="model-target-bar" role="group" aria-label="输入对象切换">
                    <button
                      type="button"
                      className="model-target-pill"
                      aria-pressed={!activeTalkTarget}
                      disabled={interactionLocked}
                      onClick={() => { setTalkTargetKey(null); setChoices(null); }}
                    >
                      自由行动
                    </button>
                    {presentTalkableNpcs.map((npc) => (
                      <button
                        key={npc.key}
                        type="button"
                        className="model-target-pill"
                        aria-pressed={activeTalkTarget?.key === npc.key}
                        disabled={interactionLocked}
                        onClick={() => { setTalkTargetKey(npc.key); setChoices(null); }}
                      >
                        对 {npc.name} 说话
                      </button>
                    ))}
                  </div>
                ) : null}

                {activeTalkTarget ? (
                  <div className="play-dialogue-strip" data-tone={modelNpcTone(activeTalkTarget.mood, activeTalkTarget.anger, activeTalkTarget.fear)}>
                    <span className="play-dialogue-avatar" aria-hidden="true">{activeTalkTarget.name.slice(0, 1)}</span>
                    <div className="min-w-0 flex-1">
                      <strong>正在对 {activeTalkTarget.name} 说话</strong>
                      <span className="play-dialogue-mood"><i aria-hidden="true" />{activeTalkTarget.mood}</span>
                      <small>直接发送即可对话并更新好感；无需二次确认。</small>
                    </div>
                    <button type="button" className="play-link rounded-lg px-2 py-1 text-xs" onClick={() => openPrivateChat(activeTalkTarget.key)}>
                      私聊窗口
                    </button>
                    <button type="button" className="play-link rounded-lg px-2 py-1 text-xs" onClick={() => setTalkTargetKey(null)}>
                      退出
                    </button>
                  </div>
                ) : null}

                <form className="play-input-shell flex items-center gap-2" onSubmit={(event) => { event.preventDefault(); void understand(); }}>
                  <input
                    className="min-w-0 flex-1 bg-transparent px-2 text-sm outline-none"
                    value={text}
                    disabled={interactionLocked}
                    placeholder={activeTalkTarget ? `直接对 ${activeTalkTarget.name} 说……` : "也可以写你想做或想说的"}
                    onChange={(event) => { setText(event.target.value); setChoices(null); }}
                  />
                  <button type="submit" className="play-action play-primary rounded-xl px-4 py-2 text-sm font-medium disabled:opacity-50" disabled={interactionLocked || !text.trim()}>
                    {rerouting ? "正在改写…" : adjudicating ? "裁定中…" : activeTalkTarget ? "发送" : "写下"}
                  </button>
                </form>

                {adjudicating ? (
                  <div className="mt-2 space-y-2" role="status" aria-live="polite">
                    {liveDice ? <DiceCheckCard dice={liveDice} /> : (
                      <p className="text-xs text-[var(--text-muted)]">正在评估自由行动难度并准备掷骰…</p>
                    )}
                  </div>
                ) : null}

                {freeActionFeedback && !adjudicating ? (
                  <div role="status" className="play-notice mt-2" data-tone="info">
                    <p className="text-xs leading-5">{freeActionFeedback.reason}</p>
                    <div className="mt-2 flex flex-wrap gap-2">
                      {freeActionFeedback.verdict === "NEEDS_REROUTE" ? (
                        <button
                          type="button"
                          className="play-action play-primary rounded-lg px-3 py-1 text-xs"
                          disabled={interactionLocked}
                          onClick={() => {
                            const intent = freeActionFeedback.text;
                            setFreeActionFeedback(null);
                            void rerouteStory(intent, rerouteProblems?.forAuthor ?? []);
                          }}
                        >
                          升级为改写本章走向（~40s）
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1 text-xs"
                        onClick={() => setFreeActionFeedback(null)}
                      >
                        知道了
                      </button>
                    </div>
                  </div>
                ) : null}

                {activeTalkTarget && text.trim() && !rerouting ? (
                  <div className="flex items-center justify-end px-1">
                    <button
                      type="button"
                      className="play-link rounded-lg px-2 py-1 text-xs"
                      disabled={interactionLocked}
                      onClick={() => void rerouteStory(text, rerouteProblems?.forAuthor ?? [])}
                    >
                      按这句话改写本章走向
                    </button>
                  </div>
                ) : null}

                {!activeTalkTarget && !choices && !rerouting && hint && hint.text === text.trim() ? (
                  <p className="text-xs text-[var(--text-muted)]">{describeModelInputReading(hint.reading)}</p>
                ) : null}

                {!activeTalkTarget && choices && !rerouting ? (
                  <div aria-label="确认这句话" className="flex flex-wrap items-center gap-2">
                    {choices.reading.kind === "BLOCKED" ? <p className="w-full text-sm">{choices.reading.reason}</p> : null}
                    {offered(choices.reading).map((action) => (
                      <button key={action.id} type="button" className="play-action play-primary rounded-lg px-3 py-2 text-sm" disabled={interactionLocked} onClick={() => void submit(action.id, choices.text)}>
                        {choices.reading.kind === "STEP" ? "按当前目标：" : "照这样做："}{action.label}
                      </button>
                    ))}
                    {choices.reading.kind === "FREE_ACTION" ? (
                      <>
                        <button
                          type="button"
                          className="play-action play-primary rounded-lg px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked}
                          onClick={() => void runFreeAction(choices.text, choices.reading.kind === "FREE_ACTION" ? choices.reading.ability : null)}
                        >
                          {choices.reading.usesDice || view.modules?.dice ? "🎲 自由行动检定（~4s）" : "✨ 尝试自由行动（~3.5s）"}
                        </button>
                        <button
                          type="button"
                          className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked}
                          onClick={() => void rerouteStory(choices.text, rerouteProblems?.forAuthor ?? [])}
                        >
                          按这句话改写本章走向
                        </button>
                      </>
                    ) : choices.reading.kind === "REROUTE_SUGGESTED" ? (
                      <>
                        <button
                          type="button"
                          className="play-action play-primary rounded-lg px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked}
                          onClick={() => void rerouteStory(choices.text, rerouteProblems?.forAuthor ?? [])}
                        >
                          🔀 按此提议重排本章走向（~40s）
                        </button>
                        <button
                          type="button"
                          className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked}
                          onClick={() => void runFreeAction(choices.text, null)}
                        >
                          仅在当前场景尝试自由行动
                        </button>
                      </>
                    ) : choices.reading.kind === "NARRATION" ? (
                      <>
                        <button type="button" className="play-action play-primary rounded-lg px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked} onClick={() => void rerouteStory(choices.text, rerouteProblems?.forAuthor ?? [])}>
                          按这句话推进剧情（改写本章走向）
                        </button>
                        <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50"
                          disabled={interactionLocked} onClick={() => void runFreeAction(choices.text, null)}>
                          {view.modules?.dice ? "🎲 尝试自由行动检定" : "✨ 尝试自由行动"}
                        </button>
                      </>
                    ) : (
                      <button type="button" className={`play-action rounded-lg px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50 ${choices.reading.kind === "BLOCKED" ? "play-primary" : "border border-[var(--glass-border)]"}`}
                        disabled={interactionLocked} onClick={() => void rerouteStory(choices.text, rerouteProblems?.forAuthor ?? [])}>
                        按这句话改写本章走向
                      </button>
                    )}
                    <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50" disabled={interactionLocked} onClick={() => void submit(null, choices.text)}>只描写，不改变世界</button>
                    <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50" disabled={interactionLocked} onClick={() => setChoices(null)}>取消</button>
                  </div>
                ) : null}

                {rerouting && rerouteProgress ? (
                  <ModelContinuationProgressView progress={rerouteProgress} elapsedSeconds={rerouteElapsedSeconds} />
                ) : null}

                {rerouteProblems && !rerouting ? (
                  <div role="alert" className="play-notice">
                    <p className="font-medium">{rerouteProblems.note}</p>
                    {rerouteProblems.list.length ? <ul className="mt-1 list-disc pl-5">{rerouteProblems.list.map((line, index) => <li key={index}>{line}</li>)}</ul> : null}
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <button type="button" className="play-action play-primary rounded-lg px-3 py-1.5 text-xs font-medium disabled:opacity-50"
                        disabled={interactionLocked}
                        onClick={() => void rerouteStory(text.trim() || rerouteProblems.intent, rerouteProblems.forAuthor)}>
                        按提示再试一次
                      </button>
                      <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-1.5 text-xs disabled:opacity-50"
                        disabled={interactionLocked}
                        onClick={() => setRerouteProblems(null)}>
                        收起提示
                      </button>
                    </div>
                    <p className="mt-1.5 text-xs opacity-85">
                      {rerouteProblems.forAuthor.length
                        ? "点击「按提示再试一次」会自动带上以上问题让作者避开；也可以先修改上方句子再试，不会自动重试。"
                        : "可以修改上方句子后再试，不会自动重试。"}
                    </p>
                  </div>
                ) : null}
              </div>
            </section>
          ) : null}
        </div>

        {/* 右侧实时状态栏（宽屏默认展开，可收起） */}
        {railOpen ? (
          <div className="play-status-rail-wrap">
            <ModelPlayStatusRail
              view={view}
              disabled={interactionLocked}
              onOpenInventory={openInventory}
              onOpenPrivateChat={openPrivateChat}
              onOpenJournal={() => openSceneJournal("journal")}
            />
          </div>
        ) : null}
      </div>

      {/* 抽屉：角色与背包 */}
      {activeDrawer === "inventory" ? (
        <ModelInventoryDrawer
          view={view}
          selectedItemKey={selectedItemKey}
          disabled={interactionLocked}
          onSelectItem={(key) => setSelectedItemKey(key)}
          onExecuteAction={(actionId) => {
            setActiveDrawer(null);
            void submit(actionId, null);
          }}
          onPrefillInput={(draftLine) => setText(draftLine)}
          onToggleFieldLock={(target, locked) => { void handleToggleFieldLock(target, locked); }}
          onClose={() => setActiveDrawer(null)}
        />
      ) : null}

      {/* 抽屉：人物一对一私聊 */}
      {activeDrawer === "chat" ? (
        <ModelPrivateChatDrawer
          view={view}
          selectedNpcKey={selectedNpcKey}
          busy={busy}
          rerouting={rerouting}
          onSelectNpc={(key) => setSelectedNpcKey(key)}
          onDirectTalk={(talkActionId, line) => submit(talkActionId, line)}
          onRerouteFromChat={(intent) => {
            setText(intent);
            void rerouteStory(intent, rerouteProblems?.forAuthor ?? []);
          }}
          onExecuteAction={(actionId) => {
            void submit(actionId, null);
          }}
          onClose={() => setActiveDrawer(null)}
        />
      ) : null}

      {/* 抽屉：场景与线索 */}
      {activeDrawer === "scene" ? (
        <ModelSceneJournalDrawer
          view={view}
          subTab={sceneSubTab}
          disabled={interactionLocked}
          onChangeSubTab={setSceneSubTab}
          onExecuteAction={(actionId) => {
            setActiveDrawer(null);
            void submit(actionId, null);
          }}
          onClose={() => setActiveDrawer(null)}
        />
      ) : null}

      {/* 抽屉：存档与读档 */}
      {activeDrawer === "archive" ? (
        <ModelArchiveDrawer
          view={view}
          worldBranches={worldBranches}
          worldSnapshots={worldSnapshots}
          submitting={archiveBusy || busy || continuing || rerouting}
          worldTheme={worldTheme}
          themeOverride={themeOverride}
          onCreateSnapshot={handleCreateSnapshot}
          onLoadSnapshot={handleLoadSnapshot}
          onSwitchBranch={handleSwitchBranch}
          onExportPackage={handleExportPackage}
          onClose={() => setActiveDrawer(null)}
        />
      ) : null}
    </div>
  );
}

/** 读法里可以照着做的动作 */
function offered(reading: ModelInputReading) {
  if (reading.kind === "STEP" || reading.kind === "ACTION") return [reading.action];
  if (reading.kind === "AMBIGUOUS") return reading.actions;
  return [];
}

/** 输入框下的提示 */
export function describeModelInputReading(reading: ModelInputReading): string {
  switch (reading.kind) {
    case "STEP": return `→ 按当前目标：${reading.action.label}`;
    case "ACTION": return `→ ${reading.action.label}`;
    case "AMBIGUOUS": return `→ 像是：${reading.actions.map((action) => action.label).join(" / ")}`;
    case "BLOCKED": return `→ ${reading.reason}`;
    case "FREE_ACTION":
      return reading.usesDice
        ? `→ 自由行动检定${reading.abilityName ? `（${reading.abilityName}）` : ""}：点「写下」快速投骰裁定（~4s）`
        : `→ 轻量自由行动${reading.abilityName ? `（${reading.abilityName}）` : ""}：点「写下」快速裁定（~3.5s）`;
    case "REROUTE_SUGGESTED":
      return "→ 检测到章节走向调整：点「写下」可重排本章走向，或仅在当前场景尝试自由行动";
    case "NARRATION": return "→ 未对应现成动作：点「写下」可按这句话改写本章走向，或只作描写";
  }
}

function TurnView({ turn }: { turn: ModelPlayTurn }) {
  const said = turn.inputText ?? turn.actionLabel;
  return (
    <article className="flex flex-col gap-2">
      {said ? <p className="play-player-action self-end rounded-xl bg-[var(--play-soft)] px-4 py-2 text-sm">{said}{turn.inputText && turn.actionLabel ? `（${turn.actionLabel}）` : ""}</p> : null}
      {turn.narration ? <p className="play-prose whitespace-pre-wrap leading-7">{turn.narration}</p> : null}
      {turn.result.length ? (
        <ul aria-label="这一轮的结果" className="space-y-1 rounded-lg border-l-2 border-[var(--glass-border)] bg-[var(--play-soft)] px-3 py-2 text-sm">
          {turn.result.map((line, index) => <li key={index}><ResultLine line={line} /></li>)}
        </ul>
      ) : null}
    </article>
  );
}

function DiceCheckCard({ dice }: { dice: ModelPlayDiceDetail }) {
  const isD100 = dice.system === "D100_PERCENTILE";
  const hasDropped = dice.rawRolls.length === 2 && (dice.diceExpr.includes("kh1") || dice.diceExpr.includes("kl1"));
  const keptIndex = hasDropped ? dice.rawRolls.indexOf(dice.keptRoll) : -1;
  const modText = dice.modifiers
    .map((m) => `${m.value >= 0 ? "+" : ""}${m.value}[${m.label}]`)
    .join(" ");

  return (
    <div className="model-dice-card" data-outcome={dice.outcome} aria-label="掷骰检定卡">
      <div className="model-dice-head">
        <span className="model-dice-expr">{dice.diceExpr}</span>
        <strong className="model-dice-summary">{dice.actionSummary}</strong>
        <span className="model-dice-outcome" data-outcome={dice.outcome}>{dice.outcomeLabel}</span>
      </div>
      <div className="model-dice-detail">
        <span className="model-dice-rolls">
          骰面：
          {dice.rawRolls.map((roll, idx) => {
            const dropped = hasDropped && idx !== keptIndex;
            return (
              <span key={idx} className={dropped ? "model-dice-dropped" : "model-dice-kept"}>
                {roll}
              </span>
            );
          })}
        </span>
        {modText ? <span className="model-dice-mods">{modText}</span> : null}
        <span className="model-dice-target">
          {isD100 ? `点数 ${dice.total} / 目标 ≤ ${dice.target}` : `总计 ${dice.total} vs DC ${dice.target}`}
          （{dice.difficultyLabel}）
        </span>
      </div>
    </div>
  );
}

function ResultLine({ line }: { line: ModelPlayResultLine }) {
  if (line.kind === "DICE_CHECK" && line.dice) return <DiceCheckCard dice={line.dice} />;
  if (line.kind === "MATERIAL") return <><strong>{line.title}</strong>：<span className="whitespace-pre-wrap">{line.text}</span></>;
  if (line.kind === "STATEMENT") return <>{line.speaker}：「{line.text}」</>;
  if (line.kind === "WITHHELD") return <em>{line.text}</em>;
  return <>{line.text}</>;
}
