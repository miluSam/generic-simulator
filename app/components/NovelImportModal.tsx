import { useEffect, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type {
  EnabledModulesMask,
  MergedNovelKnowledge,
  NovelEntryConfig,
  NovelEntryPerspectiveMode,
  NovelImportBudgetEstimate,
  NovelImportJobSummary,
  NovelImportParseResponse,
  NovelImportProgressEvent,
  NovelImportTocEntry,
  NovelSynthesizeResult,
} from "@app/tauri/types";
import { EMPTY_MODULES_MASK } from "@app/components/WorldModulePresetBar";

type WizardStep = 1 | 2 | 3 | 4;
type StagingTab = "characters" | "locations" | "powerSystem" | "items" | "plotArcs" | "customSheets";

const STAGING_TABS: { id: StagingTab; label: string }[] = [
  { id: "characters", label: "人物表" },
  { id: "locations", label: "地点拓扑表" },
  { id: "powerSystem", label: "境界与模块表" },
  { id: "items", label: "物品法宝表" },
  { id: "plotArcs", label: "主线暗线表" },
  { id: "customSheets", label: "自定义扩展表" },
];

export function NovelImportModal({
  onClose,
  onWorldCreated,
  initialStep,
  initialKnowledge,
  initialJobs,
}: {
  onClose: () => void;
  onWorldCreated: (result: NovelSynthesizeResult) => void;
  /** 供 Vitest 组件测试注入初始步骤 */
  initialStep?: WizardStep;
  initialKnowledge?: MergedNovelKnowledge | null;
  initialJobs?: NovelImportJobSummary[];
}) {
  const fileRef = useRef<HTMLInputElement>(null);
  const [step, setStep] = useState<WizardStep>(initialStep ?? 1);
  const [jobs, setJobs] = useState<NovelImportJobSummary[]>(initialJobs ?? []);
  const [jobId, setJobId] = useState<number | null>(null);
  const [parsed, setParsed] = useState<NovelImportParseResponse | null>(null);
  const [toc, setToc] = useState<NovelImportTocEntry[]>([]);
  const [selectedChapters, setSelectedChapters] = useState<number[]>([]);
  const [budget, setBudget] = useState<NovelImportBudgetEstimate | null>(null);
  const [confirmedBudget, setConfirmedBudget] = useState<number>(0);
  const [progress, setProgress] = useState<NovelImportProgressEvent | null>(null);
  const [pausedForBudget, setPausedForBudget] = useState(false);
  const [raiseBudgetInput, setRaiseBudgetInput] = useState<number>(0);
  const [knowledge, setKnowledge] = useState<MergedNovelKnowledge | null>(initialKnowledge ?? null);
  const [activeTab, setActiveTab] = useState<StagingTab>("characters");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [entryMode, setEntryMode] = useState<NovelEntryPerspectiveMode>("CANON_PROTAGONIST");
  const [selectedCharId, setSelectedCharId] = useState<string>("");
  const [ocName, setOcName] = useState("");
  const [ocRole, setOcRole] = useState("");
  const [ocBio, setOcBio] = useState("");
  const [ocMotivation, setOcMotivation] = useState("");
  const [ocPerk, setOcPerk] = useState("");
  const [customWorldName, setCustomWorldName] = useState("");
  const [enabledModules, setEnabledModules] = useState<EnabledModulesMask>(
    initialKnowledge?.powerSystem.recommendedModules ?? EMPTY_MODULES_MASK,
  );
  const [enableDirector, setEnableDirector] = useState(true);
  const [enableAiDirector, setEnableAiDirector] = useState(false);

  useEffect(() => {
    if (initialJobs) return;
    let active = true;
    void desktopApi
      .novelImportListJobs()
      .then((list) => {
        if (active) setJobs(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [initialJobs]);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void desktopApi
      .listenNovelImportProgress((ev) => {
        setProgress(ev);
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busy) {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [busy, onClose]);

  useEffect(() => {
    if (!knowledge || entryMode === "ORIGINAL_CHARACTER") return;
    const includedChars = knowledge.characters.filter((c) => c.included);
    if (includedChars.length > 0 && !includedChars.some((c) => c.id === selectedCharId)) {
      const nextDefault = includedChars.find((c) => c.isProtagonistCandidate) ?? includedChars[0];
      setSelectedCharId(nextDefault.id);
    }
  }, [knowledge, entryMode, selectedCharId]);

  function applyLoadedKnowledge(next: MergedNovelKnowledge) {
    setKnowledge(next);
    setEnabledModules(next.powerSystem.recommendedModules);
    const protag = next.characters.find((c) => c.included && c.isProtagonistCandidate) ?? next.characters[0];
    setSelectedCharId(protag?.id ?? "");
    setCustomWorldName(next.bookTitle);
  }

  async function handleFileSelect(file: File | null) {
    if (!file) return;
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const buffer = await file.arrayBuffer();
      const res = await desktopApi.novelImportParseBytes(file.name, buffer);
      setParsed(res);
      setJobId(res.jobId);
      setToc(res.toc);
      setSelectedChapters(res.defaultSelectedChapters);
      setBudget(res.defaultBudget);
      setConfirmedBudget(res.defaultBudget.recommendedBudgetTokens);
      if (res.resumedExistingJob && (res.status === "READY_PREVIEW" || res.status === "COMPLETED")) {
        const detail = await desktopApi.novelImportGetJob(res.jobId);
        if (detail.mergedKnowledge) {
          applyLoadedKnowledge(detail.mergedKnowledge);
          setNotice("检测到该小说已有归并好的本地暂存设定（0 重抽复用），已直接进入预览台。");
          setStep(4);
          return;
        }
      }
      if (res.resumedExistingJob && res.completedChunks > 0) {
        setNotice(`检测到未完成断点任务（已完成 ${res.completedChunks}/${res.totalChunks} 块），确认预算后将自动跳过已完成分块。`);
      }
      setStep(2);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleResumeJob(summary: NovelImportJobSummary) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const detail = await desktopApi.novelImportGetJob(summary.id);
      setJobId(summary.id);
      setToc(detail.toc);
      setSelectedChapters(detail.selectedChapters);
      setConfirmedBudget(summary.maxTokenBudget);
      setRaiseBudgetInput(Math.max(summary.maxTokenBudget + 50_000, summary.usedInputTokens + summary.usedOutputTokens + 50_000));
      if (detail.mergedKnowledge) {
        applyLoadedKnowledge(detail.mergedKnowledge);
        setStep(4);
      } else if (summary.status === "PAUSED_BUDGET") {
        setPausedForBudget(true);
        setProgress({
          jobId: summary.id,
          status: summary.status,
          completedChunks: summary.completedChunks,
          totalChunks: summary.totalChunks,
          usedInputTokens: summary.usedInputTokens,
          usedOutputTokens: summary.usedOutputTokens,
          maxTokenBudget: summary.maxTokenBudget,
          message: summary.lastError ?? "已触发 115% Token 预算熔断并暂停。",
        });
        setStep(3);
      } else if (summary.totalChunks > 0) {
        setPausedForBudget(false);
        setStep(3);
        await runExtraction(summary.id, detail.selectedChapters, summary.maxTokenBudget);
      } else {
        setNotice("该任务尚未切分分块，请重新选择原文件确认范围。");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function updateRange(nextSelected: number[]) {
    setSelectedChapters(nextSelected);
    if (!jobId || nextSelected.length === 0) {
      setBudget(null);
      return;
    }
    try {
      const est = await desktopApi.novelImportEstimateBudget({ jobId, selectedChapters: nextSelected });
      setBudget(est);
      setConfirmedBudget(est.recommendedBudgetTokens);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function runExtraction(targetJobId: number, chapters: number[], budgetTokens: number) {
    setError(null);
    setPausedForBudget(false);
    setBusy(true);
    setStep(3);
    try {
      const entryIdx = chapters.length ? chapters[chapters.length - 1] : 1;
      const res = await desktopApi.novelImportStartExtraction({
        jobId: targetJobId,
        selectedChapters: chapters,
        entryChapterIndex: entryIdx,
        confirmedBudgetTokens: budgetTokens,
      });
      if (res.pausedForBudget) {
        setPausedForBudget(true);
        setRaiseBudgetInput(Math.ceil((res.usedInputTokens + res.usedOutputTokens) * 1.4) + 30_000);
        setError(res.lastError ?? "已触发 115% 预算熔断并挂起。");
        return;
      }
      if (res.status === "FAILED") {
        setError(res.lastError ?? "分块拆解中断，已完成分块已落库，可稍后从断点续跑。");
        return;
      }
      if (res.mergedKnowledge) {
        applyLoadedKnowledge(res.mergedKnowledge);
        setStep(4);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRaiseAndResume() {
    if (!jobId) return;
    setError(null);
    setBusy(true);
    try {
      const updated = await desktopApi.novelImportRaiseBudget({
        jobId,
        newMaxTokenBudget: raiseBudgetInput,
      });
      setConfirmedBudget(updated.maxTokenBudget);
      await runExtraction(jobId, selectedChapters, updated.maxTokenBudget);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setBusy(false);
    }
  }

  async function handleSynthesize() {
    if (!jobId || !knowledge) return;
    setError(null);
    setBusy(true);
    try {
      await desktopApi.novelImportUpdateStagedKnowledge({ jobId, knowledge });
      const entryConfig: NovelEntryConfig = {
        mode: entryMode,
        selectedCharacterId: entryMode === "ORIGINAL_CHARACTER" ? null : selectedCharId || null,
        originalCharacter:
          entryMode === "ORIGINAL_CHARACTER"
            ? {
                name: ocName.trim() || "无名旅人",
                role: ocRole.trim() || "外来者",
                biography: ocBio.trim(),
                motivation: ocMotivation.trim(),
                startingPerk: ocPerk.trim(),
              }
            : null,
        enabledModules,
        enableDirector,
        enableAiDirector,
        customWorldName: customWorldName.trim() || null,
      };
      const result = await desktopApi.novelImportSynthesizeWorld({ jobId, entryConfig });
      if (!result.created) {
        setError(result.issues?.join("；") || "合成草案未通过核验，可微调暂存表后重试（无需重新扫描原文）。");
        return;
      }
      onWorldCreated(result);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleClearCache(targetJobId?: number) {
    setError(null);
    try {
      await desktopApi.novelImportClearCache(targetJobId ?? null);
      const refreshed = await desktopApi.novelImportListJobs();
      setJobs(refreshed);
      if (targetJobId === undefined || targetJobId === jobId) {
        setJobId(null);
        setParsed(null);
        setKnowledge(null);
        setStep(1);
      }
      setNotice("已清理本地小说拆解暂存缓存（不会影响已创建的可玩世界）。");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  const toggleModuleKey = (key: keyof EnabledModulesMask) => {
    setEnabledModules((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4 backdrop-blur-xs"
      onClick={() => {
        if (!busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="从 TXT / EPUB 小说创建世界"
        className="flex max-h-[88vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-[var(--glass-border)] bg-[var(--card-bg)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-[var(--hairline)] px-5 py-3.5">
          <div>
            <h3 className="text-base font-semibold text-[var(--text-primary)]">从 TXT / EPUB 小说拆解创建世界</h3>
            <p className="mt-0.5 text-xs text-[var(--text-muted)]">
              步骤 {step}/4 · {step === 1 ? "选择小说或继续断点任务" : step === 2 ? "选章范围与预算确认门控" : step === 3 ? "分块断点抽取" : "6 表暂存预览与多视角开局合成"}
            </p>
          </div>
          <button type="button" className="play-link rounded-lg px-2.5 py-1 text-xs" onClick={onClose}>
            关闭
          </button>
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto px-5 py-4">
          {notice ? (
            <div className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3.5 py-2.5 text-xs text-[var(--text-secondary)]">
              {notice}
            </div>
          ) : null}
          {error ? (
            <div
              role="alert"
              className="rounded-xl border border-[var(--play-danger)]/35 bg-[var(--play-danger-soft)] px-3.5 py-2.5 text-xs text-[var(--play-danger)]"
            >
              {error}
            </div>
          ) : null}

          {step === 1 ? (
            <div className="space-y-4">
              <div className="rounded-xl border border-dashed border-[var(--glass-border)] bg-[var(--control-bg)] p-6 text-center">
                <p className="text-sm font-medium text-[var(--text-primary)]">选择本地 .txt 或 .epub 小说文件</p>
                <p className="mt-1 text-xs text-[var(--text-muted)]">
                  本地 0 Token 自动识别 UTF-8 / UTF-16 / GBK / GB18030 与 EPUB 目录结构，绝不直接全本送入大模型。
                </p>
                <input
                  ref={fileRef}
                  type="file"
                  accept=".txt,.epub"
                  className="hidden"
                  onChange={(e) => {
                    const chosen = e.currentTarget.files?.[0] ?? null;
                    e.currentTarget.value = "";
                    void handleFileSelect(chosen);
                  }}
                />
                <button
                  type="button"
                  disabled={busy}
                  className="play-action play-primary mt-3 rounded-xl px-4 py-2 text-xs font-medium disabled:opacity-50"
                  onClick={() => fileRef.current?.click()}
                >
                  {busy ? "本地解析目录中…" : "选择 TXT / EPUB 文件"}
                </button>
              </div>

              {jobs.length > 0 ? (
                <section aria-label="本地拆解暂存与断点任务" className="space-y-2">
                  <div className="flex items-center justify-between">
                    <h4 className="text-xs font-medium text-[var(--text-muted)]">本地拆解暂存任务（支持断点续跑 / 换主角复用）</h4>
                    <button
                      type="button"
                      className="play-link rounded-lg px-2 py-1 text-xs"
                      onClick={() => void handleClearCache()}
                    >
                      清理全部导入暂存缓存
                    </button>
                  </div>
                  <div className="space-y-2">
                    {jobs.map((job) => (
                      <div
                        key={job.id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3.5 py-2.5 text-xs"
                      >
                        <div className="min-w-0 flex-1">
                          <p className="truncate font-medium text-[var(--text-primary)]">
                            {job.sourceFileName} <span className="text-[var(--text-faint)]">({job.sourceFormat} · {job.sourceEncoding})</span>
                          </p>
                          <p className="mt-0.5 text-[11px] text-[var(--text-muted)]">
                            状态：{job.status} · 分块 {job.completedChunks}/{job.totalChunks} · 已用 {job.usedInputTokens + job.usedOutputTokens} tokens
                          </p>
                        </div>
                        <div className="flex items-center gap-2">
                          <button
                            type="button"
                            disabled={busy}
                            className="play-action rounded-lg border border-[var(--glass-border)] px-2.5 py-1 text-xs"
                            onClick={() => void handleResumeJob(job)}
                          >
                            {job.hasMergedKnowledge ? "打开 6 表预览（0 重抽）" : "继续断点任务"}
                          </button>
                          <button
                            type="button"
                            disabled={busy}
                            className="play-link rounded-lg px-2 py-1 text-xs"
                            onClick={() => void handleClearCache(job.id)}
                          >
                            清缓存
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                </section>
              ) : null}
            </div>
          ) : null}

          {step === 2 ? (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-4 py-3 text-xs">
                <div>
                  <p className="font-semibold text-[var(--text-primary)]">
                    《{parsed?.title ?? "小说"}》 · {parsed?.sourceFormat} ({parsed?.sourceEncoding})
                  </p>
                  <p className="mt-0.5 text-[var(--text-muted)]">
                    全书共 {toc.length} 章 / {parsed?.totalChars.toLocaleString()} 字（默认仅选开篇，防爆账单）
                  </p>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <button
                    type="button"
                    className="world-preset-chip"
                    onClick={() => void updateRange(toc.slice(0, 10).map((c) => c.index))}
                  >
                    前 10 章
                  </button>
                  <button
                    type="button"
                    className="world-preset-chip"
                    onClick={() => void updateRange(toc.slice(0, 20).map((c) => c.index))}
                  >
                    前 20 章
                  </button>
                </div>
              </div>

              <div className="max-h-56 space-y-1 overflow-y-auto rounded-xl border border-[var(--hairline)] p-2.5">
                {toc.map((ch) => {
                  const checked = selectedChapters.includes(ch.index);
                  return (
                    <label key={ch.index} className="flex cursor-pointer items-center justify-between gap-2 rounded-lg px-2 py-1 text-xs hover:bg-[var(--nav-hover-bg)]">
                      <span className="flex items-center gap-2 truncate">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => {
                            const next = checked
                              ? selectedChapters.filter((i) => i !== ch.index)
                              : [...selectedChapters, ch.index].sort((a, b) => a - b);
                            void updateRange(next);
                          }}
                        />
                        <span className="truncate text-[var(--text-primary)]">{ch.title}</span>
                      </span>
                      <span className="shrink-0 text-[11px] text-[var(--text-faint)]">{ch.charCount.toLocaleString()} 字</span>
                    </label>
                  );
                })}
              </div>

              {budget ? (
                <div
                  className={`rounded-xl border px-4 py-3 text-xs ${
                    budget.blocked
                      ? "border-red-400/50 bg-red-500/10 text-red-400"
                      : budget.riskTier === "ORANGE"
                        ? "border-amber-400/50 bg-amber-500/10 text-amber-300"
                        : "border-[var(--glass-border)] bg-[var(--control-bg)] text-[var(--text-secondary)]"
                  }`}
                >
                  <p className="font-medium">{budget.riskMessage}</p>
                  <p className="mt-1">
                    共 <strong>{budget.chunkCount}</strong> 个文本块 · 预计调用 <strong>{budget.estimatedLlmCalls}</strong> 次模型 ·
                    预估输入 <strong>{budget.estInputTokens.toLocaleString()}</strong> / 输出 <strong>{budget.estOutputTokens.toLocaleString()}</strong> tokens
                    （超出确认预算 115% 自动熔断挂起）
                  </p>
                  {!budget.blocked ? (
                    <div className="mt-2.5 flex flex-wrap items-center gap-3">
                      <label className="flex items-center gap-2">
                        <span>确认 Token 预算上限：</span>
                        <input
                          type="number"
                          min={1000}
                          step={5000}
                          value={confirmedBudget}
                          onChange={(e) => setConfirmedBudget(Number(e.target.value) || 0)}
                          className="w-32 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2 py-1 text-xs text-[var(--text-primary)]"
                        />
                      </label>
                      <button
                        type="button"
                        disabled={busy || confirmedBudget <= 0 || !jobId}
                        className="play-action play-primary rounded-xl px-4 py-1.5 text-xs font-medium disabled:opacity-50"
                        onClick={() => jobId && void runExtraction(jobId, selectedChapters, confirmedBudget)}
                      >
                        确认预算并开始拆解
                      </button>
                    </div>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : null}

          {step === 3 ? (
            <div className="space-y-4 py-4">
              <div className="rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] p-4 text-xs">
                <p className="font-medium text-[var(--text-primary)]">{progress?.message ?? "正在按分块拆解并逐块落库…"}</p>
                <div className="mt-2.5 h-2 w-full overflow-hidden rounded-full bg-black/20">
                  <div
                    className="h-full bg-[var(--play-accent)] transition-all"
                    style={{
                      width: `${
                        progress?.totalChunks
                          ? Math.min(100, Math.round(((progress.completedChunks ?? 0) / progress.totalChunks) * 100))
                          : 15
                      }%`,
                    }}
                  />
                </div>
                <p className="mt-2 text-[11px] text-[var(--text-muted)]">
                  进度：{progress?.completedChunks ?? 0}/{progress?.totalChunks ?? 0} 块 · 已消耗{" "}
                  {((progress?.usedInputTokens ?? 0) + (progress?.usedOutputTokens ?? 0)).toLocaleString()} /{" "}
                  {(progress?.maxTokenBudget ?? confirmedBudget).toLocaleString()} tokens
                </p>
              </div>
              {pausedForBudget ? (
                <div className="rounded-xl border border-amber-400/40 bg-amber-500/10 p-4 text-xs">
                  <p className="font-medium text-amber-300">已触发 115% 预算熔断并安全暂停（已完成分块已落库，绝不重复计费）</p>
                  <div className="mt-2.5 flex flex-wrap items-center gap-2">
                    <input
                      type="number"
                      step={10000}
                      value={raiseBudgetInput}
                      onChange={(e) => setRaiseBudgetInput(Number(e.target.value) || 0)}
                      className="w-36 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2 py-1 text-xs"
                    />
                    <button
                      type="button"
                      disabled={busy}
                      className="play-action play-primary rounded-lg px-3.5 py-1.5 text-xs font-medium"
                      onClick={() => void handleRaiseAndResume()}
                    >
                      上调 Token 预算上限并从断点继续
                    </button>
                  </div>
                </div>
              ) : null}
            </div>
          ) : null}

          {step === 4 && knowledge ? (
            <div className="space-y-4">
              {/* 6 张结构化暂存表 Tab 栏 */}
              <div className="flex flex-wrap gap-1.5 border-b border-[var(--hairline)] pb-2" role="tablist" aria-label="6 表暂存预览">
                {STAGING_TABS.map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    role="tab"
                    aria-selected={activeTab === tab.id}
                    className="world-preset-chip"
                    data-active={activeTab === tab.id ? "true" : undefined}
                    onClick={() => setActiveTab(tab.id)}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              <div className="max-h-56 space-y-2 overflow-y-auto pr-1 text-xs">
                {activeTab === "characters"
                  ? knowledge.characters.map((ch, idx) => (
                      <div key={ch.id} className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3 py-2">
                        <label className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={ch.included}
                            onChange={(e) => {
                              const next = [...knowledge.characters];
                              next[idx] = { ...ch, included: e.target.checked };
                              setKnowledge({ ...knowledge, characters: next });
                            }}
                          />
                          <input
                            aria-label={`人物名-${ch.id}`}
                            value={ch.name}
                            onChange={(e) => {
                              const next = [...knowledge.characters];
                              next[idx] = { ...ch, name: e.target.value };
                              setKnowledge({ ...knowledge, characters: next });
                            }}
                            className="w-28 rounded border border-[var(--glass-border)] bg-transparent px-1.5 py-0.5 font-medium text-[var(--text-primary)]"
                          />
                          <span className="text-[var(--text-muted)]">{ch.role}</span>
                        </label>
                        <div className="flex items-center gap-2">
                          {ch.secretIdentities.length > 0 ? (
                            <span className="model-slot-badge">已隔离 {ch.secretIdentities.length} 项秘密马甲</span>
                          ) : null}
                          <label className="flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                            <input
                              type="checkbox"
                              checked={ch.locked}
                              onChange={(e) => {
                                const next = [...knowledge.characters];
                                next[idx] = { ...ch, locked: e.target.checked };
                                setKnowledge({ ...knowledge, characters: next });
                              }}
                            />
                            初始锁
                          </label>
                        </div>
                      </div>
                    ))
                  : null}

                {activeTab === "locations"
                  ? knowledge.locations.map((loc, idx) => (
                      <div key={loc.id} className="flex items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3 py-2">
                        <label className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={loc.included}
                            onChange={(e) => {
                              const next = [...knowledge.locations];
                              next[idx] = { ...loc, included: e.target.checked };
                              setKnowledge({ ...knowledge, locations: next });
                            }}
                          />
                          <span className="font-medium text-[var(--text-primary)]">{loc.name}</span>
                          <span className="text-[var(--text-muted)]">{loc.description}</span>
                        </label>
                        <label className="flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                          <input
                            type="checkbox"
                            checked={loc.locked}
                            onChange={(e) => {
                              const next = [...knowledge.locations];
                              next[idx] = { ...loc, locked: e.target.checked };
                              setKnowledge({ ...knowledge, locations: next });
                            }}
                          />
                          初始锁
                        </label>
                      </div>
                    ))
                  : null}

                {activeTab === "powerSystem" ? (
                  <div className="space-y-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] p-3">
                    <div className="flex items-center justify-between">
                      <span className="font-medium text-[var(--text-primary)]">自动识别题材预设：{knowledge.powerSystem.genrePreset}</span>
                      <label className="flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                        <input
                          type="checkbox"
                          checked={knowledge.powerSystem.locked}
                          onChange={(e) =>
                            setKnowledge({
                              ...knowledge,
                              powerSystem: { ...knowledge.powerSystem, locked: e.target.checked },
                            })
                          }
                        />
                        初始锁定全部基础属性
                      </label>
                    </div>
                    <div className="flex flex-wrap gap-2">
                      {(
                        [
                          ["attributes", "属性"],
                          ["vitals", "生命/理智条"],
                          ["progression", "境界/序列"],
                          ["abilities", "功法/能力"],
                          ["economy", "货币体系"],
                          ["dice", "骰子检定"],
                          ["sheets", "自定义扩展表"],
                        ] as [keyof EnabledModulesMask, string][]
                      ).map(([k, label]) => (
                        <label key={k} className="flex items-center gap-1 rounded-lg border border-[var(--glass-border)] px-2 py-1">
                          <input type="checkbox" checked={enabledModules[k]} onChange={() => toggleModuleKey(k)} />
                          <span>{label}</span>
                        </label>
                      ))}
                    </div>
                    {knowledge.powerSystem.tiers.length > 0 ? (
                      <p className="text-[var(--text-muted)]">阶位：{knowledge.powerSystem.tiers.join(" → ")}</p>
                    ) : null}
                    {knowledge.powerSystem.abilities.length > 0 ? (
                      <p className="text-[var(--text-muted)]">功法/能力：{knowledge.powerSystem.abilities.join("、")}</p>
                    ) : null}
                  </div>
                ) : null}

                {activeTab === "items"
                  ? knowledge.items.map((it, idx) => (
                      <div key={it.id} className="flex items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3 py-2">
                        <label className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={it.included}
                            onChange={(e) => {
                              const next = [...knowledge.items];
                              next[idx] = { ...it, included: e.target.checked };
                              setKnowledge({ ...knowledge, items: next });
                            }}
                          />
                          <span className="font-medium text-[var(--text-primary)]">{it.name}</span>
                          <span className="text-[var(--text-muted)]">{it.category} · {it.description}</span>
                        </label>
                      </div>
                    ))
                  : null}

                {activeTab === "plotArcs"
                  ? knowledge.plotArcs.map((arc, idx) => (
                      <div key={arc.id} className="flex items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3 py-2">
                        <label className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={arc.included}
                            onChange={(e) => {
                              const next = [...knowledge.plotArcs];
                              next[idx] = { ...arc, included: e.target.checked };
                              setKnowledge({ ...knowledge, plotArcs: next });
                            }}
                          />
                          <span className="model-slot-badge">{arc.phase === "DIRECTOR_ARC" ? "幕后局势钟" : "开局背景"}</span>
                          <span className="font-medium text-[var(--text-primary)]">{arc.title}</span>
                          <span className="text-[var(--text-muted)]">{arc.summary}</span>
                        </label>
                      </div>
                    ))
                  : null}

                {activeTab === "customSheets"
                  ? knowledge.customSheets.length > 0
                    ? knowledge.customSheets.map((row, idx) => (
                        <div key={row.id} className="flex items-center justify-between gap-2 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] px-3 py-2">
                          <label className="flex items-center gap-2">
                            <input
                              type="checkbox"
                              checked={row.included}
                              onChange={(e) => {
                                const next = [...knowledge.customSheets];
                                next[idx] = { ...row, included: e.target.checked };
                                setKnowledge({ ...knowledge, customSheets: next });
                              }}
                            />
                            <span className="font-medium text-[var(--text-primary)]">{row.sheetTitle}</span>
                            <span className="text-[var(--text-muted)]">{Object.values(row.cells).join(" · ")}</span>
                          </label>
                          <label className="flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                            <input
                              type="checkbox"
                              checked={row.locked}
                              onChange={(e) => {
                                const next = [...knowledge.customSheets];
                                next[idx] = { ...row, locked: e.target.checked };
                                setKnowledge({ ...knowledge, customSheets: next });
                              }}
                            />
                            行锁
                          </label>
                        </div>
                      ))
                    : <p className="text-[var(--text-muted)]">当前题材暂无需自定义扩展表行。</p>
                  : null}
              </div>

              {/* 三视角开局切入配置（复用 mergedKnowledgeJson，换主角 0 重抽） */}
              <div className="space-y-3 rounded-xl border border-[var(--hairline)] bg-[var(--control-bg)] p-3.5 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium text-[var(--text-primary)]">选择开局切入视角（切换角色复用已归并设定，0 重抽）</span>
                  <div className="flex items-center gap-3">
                    <label className="flex items-center gap-1">
                      <input type="checkbox" checked={enableDirector} onChange={(e) => setEnableDirector(e.target.checked)} />
                      启用幕后导演
                    </label>
                    {enableDirector ? (
                      <label className="flex items-center gap-1">
                        <input type="checkbox" checked={enableAiDirector} onChange={(e) => setEnableAiDirector(e.target.checked)} />
                        Layer 2 AI 导演
                      </label>
                    ) : null}
                  </div>
                </div>

                <div className="flex flex-wrap gap-2">
                  {(
                    [
                      ["CANON_PROTAGONIST", "代入原作主角"],
                      ["CANON_SUPPORTING", "代入重要配角"],
                      ["ORIGINAL_CHARACTER", "自创角色空降"],
                    ] as [NovelEntryPerspectiveMode, string][]
                  ).map(([mode, label]) => (
                    <button
                      key={mode}
                      type="button"
                      className="world-preset-chip"
                      data-active={entryMode === mode ? "true" : undefined}
                      onClick={() => setEntryMode(mode)}
                    >
                      {label}
                    </button>
                  ))}
                </div>

                {entryMode !== "ORIGINAL_CHARACTER" ? (
                  <label className="flex items-center gap-2">
                    <span>扮演人物：</span>
                    <select
                      value={selectedCharId}
                      onChange={(e) => setSelectedCharId(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1 text-xs text-[var(--text-primary)]"
                    >
                      {knowledge.characters
                        .filter((c) => c.included)
                        .map((c) => (
                          <option key={c.id} value={c.id}>
                            {c.name}（{c.role}）
                          </option>
                        ))}
                    </select>
                  </label>
                ) : (
                  <div className="grid gap-2 sm:grid-cols-2">
                    <input
                      placeholder="自创角色姓名"
                      value={ocName}
                      onChange={(e) => setOcName(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs"
                    />
                    <input
                      placeholder="身份/出身（如：外门杂役/落魄侦探）"
                      value={ocRole}
                      onChange={(e) => setOcRole(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs"
                    />
                    <input
                      placeholder="初始动机/想改变什么"
                      value={ocMotivation}
                      onChange={(e) => setOcMotivation(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs"
                    />
                    <input
                      placeholder="金手指/初始特长（可选）"
                      value={ocPerk}
                      onChange={(e) => setOcPerk(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs"
                    />
                    <input
                      placeholder="背景简介/来历（可选）"
                      value={ocBio}
                      onChange={(e) => setOcBio(e.target.value)}
                      className="rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs sm:col-span-2"
                    />
                  </div>
                )}

                <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                  <input
                    placeholder="世界名称"
                    value={customWorldName}
                    onChange={(e) => setCustomWorldName(e.target.value)}
                    className="w-56 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-2.5 py-1.5 text-xs"
                  />
                  <button
                    type="button"
                    disabled={busy}
                    className="play-action play-primary rounded-xl px-4 py-2 text-xs font-medium disabled:opacity-50"
                    onClick={() => void handleSynthesize()}
                  >
                    {busy ? progress?.message || "正在合成并核验世界…" : "合成并创建可玩世界"}
                  </button>
                </div>
              </div>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
