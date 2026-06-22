import type { Dispatch, PointerEvent, ReactNode, SetStateAction } from "react";
import { startTransition, useEffect, useMemo, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  AppSettings,
  AsyncTaskSummary,
  BranchSummary,
  CreateBranchFromSnapshotInput,
  CreateSnapshotInput,
  CreateSkillTemplateInput,
  CreateSkillVersionInput,
  CreateWorldSkillVersionInput,
  DashboardOverview,
  EvalRunSummary,
  GenerateWorldSkillInput,
  GenerateNarrativeTurnInput,
  InteractionAction,
  InteractionActionGroup,
  InteractionEntity,
  InteractiveRelation,
  InteractiveEntitySummary,
  NarrativeChoice,
  NarrativeNodeSummary,
  NarrativeTurnResult,
  RunWorldbookEvalInput,
  ModelSummary,
  RuntimeLogSummary,
  SceneInteractionModel,
  TokenUsageSummary,
  SaveModelInput,
  SectionKey,
  SkillSummary,
  SkillTemplateDetail,
  SimulationStateGraph,
  SnapshotSummary,
  StreamProgress,
  SystemState,
  UpdateSkillTemplateInput,
  WorldbuildingDialogueMessage,
  WorldbuildingDialogueTurn,
  WorldbookVersionSummary,
  WorldSkillModuleDetail,
  WorldSkillSummary,
} from "@app/tauri/types";

// ─── Helpers ───

function formatError(context: string, error: unknown): string {
  const detail = error instanceof Error ? error.message : String(error);
  return `${context}：${detail}`;
}

function toLocalTime(utcString: string | null | undefined): string {
  if (!utcString) return "";
  const trimmed = utcString.trim();
  if (!trimmed) return "";
  // SQLite CURRENT_TIMESTAMP 格式为 "YYYY-MM-DD HH:MM:SS"（UTC）
  // 如果末尾没有 Z/+xx:xx，追加 Z 标识 UTC
  const normalized = /[Zz]$|[+-]\d{2}:\d{2}$/.test(trimmed)
    ? trimmed
    : trimmed.replace(" ", "T") + "Z";
  const date = new Date(normalized);
  if (Number.isNaN(date.getTime())) return trimmed;
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function extractJsonStringFieldFromStream(rawText: string, fieldName: string): { text: string; complete: boolean; found: boolean } {
  const fieldPattern = new RegExp(`"${fieldName}"\\s*:\\s*"`);
  const match = fieldPattern.exec(rawText);
  if (!match) return { text: "", complete: false, found: false };

  let result = "";
  let i = match.index + match[0].length;
  let foundEnd = false;
  while (i < rawText.length) {
    if (rawText[i] === "\\") {
      if (i + 1 < rawText.length) {
        const next = rawText[i + 1];
        if (next === '"') { result += '"'; i += 2; }
        else if (next === "\\") { result += "\\"; i += 2; }
        else if (next === "n") { result += "\n"; i += 2; }
        else if (next === "r") { result += "\r"; i += 2; }
        else if (next === "t") { result += "\t"; i += 2; }
        else if (next === "u" && i + 5 < rawText.length) {
          const hex = rawText.slice(i + 2, i + 6);
          if (/^[0-9a-fA-F]{4}$/.test(hex)) {
            result += String.fromCharCode(parseInt(hex, 16));
            i += 6;
          } else {
            result += "\\" + next;
            i += 2;
          }
        }
        else { result += "\\" + next; i += 2; }
      } else {
        break;
      }
    } else if (rawText[i] === '"') {
      foundEnd = true;
      break;
    } else {
      result += rawText[i];
      i++;
    }
  }
  return { text: result, complete: foundEnd, found: true };
}

function extractAssistantReplyFromStream(rawText: string): { text: string; complete: boolean } {
  const result = extractJsonStringFieldFromStream(rawText, "assistantReply");
  if (!result.found) {
    if (rawText.trimStart().startsWith("{")) return { text: "", complete: false };
    return { text: rawText, complete: false };
  }
  return { text: result.text, complete: result.complete };
}

function extractProseFromStream(rawText: string): { text: string; complete: boolean } {
  const result = extractJsonStringFieldFromStream(rawText, "prose");
  return { text: result.text, complete: result.complete };
}

// ─── Navigation Structure ───

const navSections: Array<{
  key: SectionKey;
  label: string;
  icon: string;
  group: "main" | "config" | "system";
}> = [
  { key: "worldPlay", label: "对话", icon: "◐", group: "main" },
  { key: "models", label: "模型", icon: "🤖", group: "config" },
  { key: "skills", label: "技能", icon: "✨", group: "config" },
  { key: "worldSkills", label: "世界技能", icon: "🎯", group: "config" },
  { key: "runtime", label: "观测", icon: "📊", group: "system" },
  { key: "evals", label: "验收", icon: "🧪", group: "system" },
  { key: "settings", label: "设置", icon: "⚙", group: "system" },
];

const scopeOptions = [
  "WORLD_GENERATION",
  "NARRATIVE_PLANNING",
  "NARRATIVE_WRITING",
  "MEMORY_COMPRESSION",
  "MEMORY_EXTRACTION",
  "EVAL_JUDGE",
  "SYSTEM",
];

const worldSkillModuleOptions = [
  "WORLD_CONTEXT_NORMALIZER",
  "DIALOGUE_INTENT_PARSER",
  "NARRATIVE_PLANNER",
  "NARRATIVE_WRITER",
  "CHOICE_GENERATOR",
  "STATE_UPDATER",
  "MEMORY_EXTRACTOR",
  "MEMORY_COMPRESSOR",
  "RETRIEVAL_ASSEMBLER",
  "LOOP_GUARD",
  "STYLE_GUARD",
  "EVAL_JUDGE",
];

const defaultWorldRuntimeModuleKeys = [
  "WORLD_CONTEXT_NORMALIZER",
  "DIALOGUE_INTENT_PARSER",
  "NARRATIVE_PLANNER",
  "NARRATIVE_WRITER",
  "CHOICE_GENERATOR",
  "STATE_UPDATER",
  "MEMORY_EXTRACTOR",
  "MEMORY_COMPRESSOR",
];

// ─── App Data ───

type AppData = {
  systemState: SystemState | null;
  overview: DashboardOverview | null;
  settings: AppSettings | null;
  worldbooks: WorldbookVersionSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  models: ModelSummary[];
  skills: SkillSummary[];
  worldSkills: WorldSkillSummary[];
  runtimeLogs: RuntimeLogSummary[];
  tokenUsage: TokenUsageSummary | null;
  asyncTasks: AsyncTaskSummary[];
  evalRuns: EvalRunSummary[];
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
};

const emptyData: AppData = {
  systemState: null,
  overview: null,
  settings: null,
  worldbooks: [],
  worldbookVersions: [],
  models: [],
  skills: [],
  worldSkills: [],
  runtimeLogs: [],
  tokenUsage: null,
  asyncTasks: [],
  evalRuns: [],
  branches: [],
  snapshots: [],
};

// ─── Draft Defaults ───

const emptyModelDraft: SaveModelInput = {
  id: null,
  name: "",
  provider: null,
  apiUrl: null,
  apiKey: null,
  accessKeyId: null,
  secretAccessKey: null,
  authType: null,
  callMethod: null,
  modelVersion: null,
  region: null,
  modelType: "CHAT",
  isActive: true,
};

const emptySkillTemplateDraft: CreateSkillTemplateInput = {
  key: "",
  name: "",
  scope: "SYSTEM",
  description: null,
  category: null,
  selectedModelId: null,
};

const emptySkillVersionDraft: CreateSkillVersionInput = {
  templateId: 0,
  systemPrompt: null,
  userPrompt: "",
  inputParams: null,
  params: null,
  outputSchema: null,
  enableThinking: false,
  enableSearch: false,
  streaming: false,
  topP: null,
};

const emptyWorldSkillGenerateDraft: GenerateWorldSkillInput = {
  worldbookVersionId: 0,
  moduleKey: "WORLD_CONTEXT_NORMALIZER",
  force: false,
};

const emptyWorldSkillVersionDraft: CreateWorldSkillVersionInput = {
  moduleId: 0,
  selectedModelId: null,
  systemPrompt: null,
  userPrompt: "",
  inputParams: null,
  params: null,
  outputSchema: null,
};

const emptyNarrativeDraft: GenerateNarrativeTurnInput = {
  worldbookId: 0,
  branchId: null,
  mode: "CHOICE",
  selectedChoice: null,
  customInput: null,
};

const emptySnapshotDraft: CreateSnapshotInput = {
  worldbookId: 0,
  branchId: null,
  title: "",
  description: null,
};

const emptyBranchFromSnapshotDraft: CreateBranchFromSnapshotInput = {
  snapshotId: 0,
  key: "",
  name: "",
};

const emptyEvalDraft: RunWorldbookEvalInput = {
  worldbookId: 0,
  branchId: null,
};

type ThemeMode = "system" | "light" | "dark";
type ResolvedTheme = "light" | "dark";

// ─── Root App ───

export function App() {
  const [activeSection, setActiveSection] = useState<SectionKey>("worldPlay");
  const [activeWorldbookId, setActiveWorldbookId] = useState<number | null>(null);
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => (localStorage.getItem("theme-mode") as ThemeMode | null) ?? "system");
  const [resolvedTheme, setResolvedTheme] = useState<ResolvedTheme>("light");
  const [data, setData] = useState<AppData>(emptyData);
  const [isLoading, setIsLoading] = useState(true);
  const [isSavingSettings, setIsSavingSettings] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [startupNotice, setStartupNotice] = useState<string | null>(null);
  const [settingsDraft, setSettingsDraft] = useState<AppSettings | null>(null);

  const [worldChatMessages, setWorldChatMessages] = useState<WorldbuildingDialogueMessage[]>([]);
  const [worldChatDraft, setWorldChatDraft] = useState<string | null>(null);
  const [worldChatReady, setWorldChatReady] = useState(false);

  async function loadDashboard() {
    setIsLoading(true);
    setErrorMessage(null);

    try {
      const [
        systemState,
        overview,
        settings,
        worldbookVersions,
        models,
        skills,
        worldSkills,
        runtimeLogs,
        tokenUsage,
        asyncTasks,
        evalRuns,
        branches,
        snapshots,
      ] = await Promise.all([
        desktopApi.getSystemState(),
        desktopApi.getDashboardOverview(),
        desktopApi.getAppSettings(),
        desktopApi.listWorldbookVersions(),
        desktopApi.listModels(),
        desktopApi.listSkillTemplates(),
        desktopApi.listWorldSkillModules(),
        desktopApi.listRuntimeLogs(),
        desktopApi.getTokenUsageSummary(),
        desktopApi.listAsyncTasks(),
        desktopApi.listEvalRuns(),
        desktopApi.listBranches(),
        desktopApi.listSnapshots(),
      ]);

      startTransition(() => {
        setData({
          systemState,
          overview,
          settings,
          worldbooks: worldbookVersions,
          worldbookVersions,
          models,
          skills,
          worldSkills,
          runtimeLogs,
          tokenUsage,
          asyncTasks,
          evalRuns,
          branches,
          snapshots,
        });
        setSettingsDraft(settings);
      });
    } catch (error) {
      setErrorMessage(formatError("桌面数据加载失败", error));
    } finally {
      setIsLoading(false);
    }
  }

  useEffect(() => {
    void loadDashboard();
  }, []);

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const resolve = () => {
      const nextTheme = themeMode === "system" ? (media.matches ? "dark" : "light") : themeMode;
      setResolvedTheme(nextTheme);
      document.documentElement.dataset.theme = nextTheme;
      document.documentElement.style.colorScheme = nextTheme;
      localStorage.setItem("theme-mode", themeMode);
    };
    resolve();
    media.addEventListener("change", resolve);
    return () => media.removeEventListener("change", resolve);
  }, [themeMode]);

  async function handleSaveSettings() {
    if (!settingsDraft) {
      return;
    }

    setIsSavingSettings(true);
    setErrorMessage(null);

    try {
      await desktopApi.saveAppSettings(settingsDraft);
      setStartupNotice("设置已保存。");
      await loadDashboard();
    } catch (error) {
      setErrorMessage(formatError("保存设置失败", error));
    } finally {
      setIsSavingSettings(false);
    }
  }

  async function handleCompleteInitialSetup() {
    if (!settingsDraft) {
      return;
    }

    setIsSavingSettings(true);
    setErrorMessage(null);

    try {
      await desktopApi.saveAppSettings({
        ...settingsDraft,
        hasCompletedOnboarding: true,
      });
      await loadDashboard();
      setActiveSection("models");
      setStartupNotice("初始化完成。下一步先接入文本生成模型。向量检索默认使用内置的 bge-small-zh-v1.5；如果你想替换向量模型，可以稍后到设置里的高级向量区调整。");
    } catch (error) {
      setErrorMessage(formatError("首次初始化失败", error));
    } finally {
      setIsSavingSettings(false);
    }
  }

  const needsOnboarding = !isLoading && Boolean(settingsDraft && !settingsDraft.hasCompletedOnboarding);

  const mainGroup = navSections.filter((s) => s.group === "main");
  const isDialogueSection = activeSection === "worldPlay";

  if (needsOnboarding) {
    return (
      <InitialSetupScreen
        settingsDraft={settingsDraft}
        isSaving={isSavingSettings}
        systemState={data.systemState}
        errorMessage={errorMessage}
        onChange={setSettingsDraft}
        onSave={() => void handleCompleteInitialSetup()}
      />
    );
  }

  return (
    <div className={`theme-${resolvedTheme} flex h-screen overflow-hidden bg-[var(--app-bg)] text-[var(--text-primary)] transition-colors duration-300`}>
      {/* ─── Sidebar ─── */}
      <aside className="flex h-full w-[258px] shrink-0 flex-col border-r border-[var(--glass-border)] bg-[var(--sidebar-bg)] shadow-[12px_0_40px_rgba(0,0,0,0.04)] backdrop-blur-xl transition-all duration-300 ease-out">
        <div className="flex h-14 items-center gap-3 border-b border-[var(--glass-border)] px-5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--glass-border)] bg-[var(--control-active-bg)] text-xs font-semibold text-[var(--control-active-text)] shadow-sm">
            {" >_".trim()}
          </div>
          <div className="min-w-0">
            <div className="truncate text-sm font-semibold text-[var(--text-primary)]">伊甸</div>
            <div className="text-[11px] text-[var(--text-muted)]">Local narrative agent</div>
          </div>
        </div>

        <nav className="flex-1 overflow-y-auto px-3 py-4">
          <NavGroup label="工作区" items={mainGroup} active={activeSection} onSelect={setActiveSection} />
          {/* 世界子菜单：已创建的世界显示为子项（按 worldbookId 去重） */}
          {(() => {
            const seen = new Set<number>();
            const uniqueWorlds = data.worldbookVersions.filter((wb) => {
              if (seen.has(wb.worldbookId)) return false;
              seen.add(wb.worldbookId);
              return true;
            });
            return (
              <div className="mb-5">
                <div className="mb-2 px-2 text-[10px] font-semibold uppercase tracking-widest text-[var(--text-faint)]">已创建世界</div>
                <div className="space-y-0.5">
                  {uniqueWorlds.map((wb) => {
                    const isActive = activeSection === "worldPlay" && activeWorldbookId === wb.worldbookId;
                    return (
                      <div key={wb.worldbookId} className="group relative flex items-center">
                        <button
                          type="button"
                          title={wb.worldbookName}
                          onClick={() => {
                            setActiveWorldbookId(wb.worldbookId);
                            setActiveSection("worldPlay");
                          }}
                          className={`flex flex-1 items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
                            isActive
                              ? "bg-[var(--nav-active-bg)] font-medium text-[var(--nav-active-text)]"
                              : "text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
                          }`}
                        >
                          <span className="text-base">◌</span>
                          <span className="max-w-[9.5rem] truncate">{wb.worldbookName}</span>
                        </button>
                        <button
                          type="button"
                          title="删除世界"
                          onClick={async (e) => {
                            e.stopPropagation();
                            if (!confirm(`确定要删除「${wb.worldbookName}」吗？所有关联的技能、记忆、剧情数据都会被删除，此操作不可撤销。`)) return;
                            try {
                              await desktopApi.deleteWorldbook(wb.worldbookId);
                              if (activeWorldbookId === wb.worldbookId) {
                                setActiveWorldbookId(null);
                              }
                              await loadDashboard();
                            } catch (error) {
                              alert(`删除失败：${error instanceof Error ? error.message : String(error)}`);
                            }
                          }}
                          className="absolute right-1 hidden rounded p-1 text-[var(--text-faint)] transition hover:bg-rose-50 hover:text-rose-500 group-hover:block"
                        >
                          <span className="text-xs">✕</span>
                        </button>
                      </div>
                    );
                  })}
                  <button
                    type="button"
                    title="新建世界"
                    onClick={() => {
                      setActiveWorldbookId(null);
                      setActiveSection("worldPlay");
                    }}
                    className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
                      activeSection === "worldPlay" && !activeWorldbookId
                        ? "bg-[var(--nav-active-bg)] font-medium text-[var(--nav-active-text)]"
                        : "text-[var(--text-faint)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-secondary)]"
                    }`}
                  >
                    <span className="text-base">＋</span>
                    <span className="truncate">新建世界</span>
                  </button>
                </div>
              </div>
            );
          })()}
        </nav>

        <div className="border-t border-[var(--glass-border)] px-3 py-3">
          <button
            type="button"
            onClick={() => setActiveSection("settings")}
            className="flex w-full items-center gap-2.5 rounded-xl px-3 py-2 text-left text-sm text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
          >
            <span>⚙</span>
            <span>设置与外观</span>
          </button>
        </div>
      </aside>

      {/* ─── Main Content ─── */}
      <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
        <DesktopTitleBar themeMode={themeMode} resolvedTheme={resolvedTheme} onThemeModeChange={setThemeMode} />
        <div className={`min-h-0 flex-1 transition-all duration-300 ease-out ${
          isDialogueSection ? "overflow-hidden p-0" : "overflow-y-auto px-6 py-6"
        }`}>
        <div className={`animate-[page-in_220ms_ease-out] ${
          isDialogueSection ? "h-full min-h-0" : "mx-auto max-w-[1400px]"
        }`}>
          {startupNotice ? (
            <div className="mb-4 rounded-xl border border-emerald-200 bg-emerald-50 px-4 py-3 text-sm text-emerald-700">
              {startupNotice}
            </div>
          ) : null}
          {errorMessage ? (
            <div className="mb-4 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700">
              {errorMessage}
            </div>
          ) : null}

          {activeSection === "worldPlay" && activeWorldbookId ? (
            <ChatPanel
              worldbooks={data.worldbooks}
              worldbookVersions={data.worldbookVersions}
              branches={data.branches}
              snapshots={data.snapshots}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
              onNavigate={setActiveSection}
              activeWorldbookId={activeWorldbookId}
            />
          ) : null}
          {activeSection === "worldPlay" && !activeWorldbookId ? (
            <WorldCreationPanel
              worldbooks={data.worldbooks}
              reloadDashboard={loadDashboard}
              onEnterWorld={(worldbookId) => {
                setActiveWorldbookId(worldbookId);
                setActiveSection("worldPlay");
              }}
              worldChatMessages={worldChatMessages}
              setWorldChatMessages={setWorldChatMessages}
              worldChatDraft={worldChatDraft}
              setWorldChatDraft={setWorldChatDraft}
              worldChatReady={worldChatReady}
              setWorldChatReady={setWorldChatReady}
            />
          ) : null}
          {activeSection === "stateMachine" ? (
            <StateMachinePanel worldbooks={data.worldbooks} branches={data.branches} isLoading={isLoading} />
          ) : null}
          {activeSection === "branches" ? (
            <BranchesPanel
              branches={data.branches}
              snapshots={data.snapshots}
              worldbooks={data.worldbooks}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
          {activeSection === "models" ? (
            <ModelsPanel
              models={data.models}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
              startupNotice={startupNotice}
            />
          ) : null}
          {activeSection === "skills" ? (
            <SkillsPanel
              skills={data.skills}
              models={data.models}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
          {activeSection === "worldSkills" ? (
            <WorldSkillsPanel
              worldSkills={data.worldSkills}
              worldbookVersions={data.worldbookVersions}
              models={data.models}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
          {activeSection === "runtime" ? (
            <RuntimePanel
              runtimeLogs={data.runtimeLogs}
              tokenUsage={data.tokenUsage}
              asyncTasks={data.asyncTasks}
              isLoading={isLoading}
            />
          ) : null}
          {activeSection === "evals" ? (
            <EvalPanel
              evalRuns={data.evalRuns}
              worldbooks={data.worldbooks}
              branches={data.branches}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
          {activeSection === "settings" ? (
            <SettingsPanel
              systemState={data.systemState}
              overview={data.overview}
              settingsDraft={settingsDraft}
              isSaving={isSavingSettings}
              onChange={setSettingsDraft}
              onSave={() => void handleSaveSettings()}
              isLoading={isLoading}
              onNavigate={setActiveSection}
              themeMode={themeMode}
              resolvedTheme={resolvedTheme}
              onThemeModeChange={setThemeMode}
            />
          ) : null}
        </div>
        </div>
      </main>
    </div>
  );
}

// ─── Navigation Group ───

function DesktopTitleBar({
  themeMode,
  resolvedTheme,
  onThemeModeChange,
}: {
  themeMode: ThemeMode;
  resolvedTheme: ResolvedTheme;
  onThemeModeChange: (mode: ThemeMode) => void;
}) {
  const appWindow = getCurrentWindow();
  const handleStartDragging = () => {
    void appWindow.startDragging().catch((error) => {
      console.error("启动窗口拖动失败", error);
    });
  };
  const handleMinimize = () => {
    void appWindow.minimize().catch((error) => {
      console.error("最小化窗口失败", error);
    });
  };
  const handleToggleMaximize = () => {
    void appWindow.toggleMaximize().catch((error) => {
      console.error("最大化/还原窗口失败", error);
    });
  };
  const handleClose = () => {
    void appWindow.close().catch((error) => {
      console.error("关闭窗口失败", error);
    });
  };

  return (
    <div className="flex h-11 shrink-0 items-center border-b border-[var(--glass-border)] bg-[var(--topbar-bg)] backdrop-blur-xl">
      <div
        className="flex h-full flex-1 cursor-default select-none items-center px-4 text-xs font-medium text-[var(--text-muted)]"
        onPointerDown={handleStartDragging}
      >
        <span>伊甸</span>
      </div>
      <div className="relative z-10 flex h-full items-center gap-2 px-3">
        <ThemeCoin themeMode={themeMode} resolvedTheme={resolvedTheme} onThemeModeChange={onThemeModeChange} />
        <WindowButton kind="minimize" title="最小化" onClick={handleMinimize} />
        <WindowButton kind="maximize" title="最大化/还原" onClick={handleToggleMaximize} />
        <WindowButton kind="close" title="关闭" danger onClick={handleClose} />
      </div>
    </div>
  );
}

function ThemeCoin({
  themeMode,
  resolvedTheme,
  onThemeModeChange,
}: {
  themeMode: ThemeMode;
  resolvedTheme: ResolvedTheme;
  onThemeModeChange: (mode: ThemeMode) => void;
}) {
  const modes: ThemeMode[] = ["system", "light", "dark"];
  const nextMode = modes[(modes.indexOf(themeMode) + 1) % modes.length];
  const icon = themeMode === "system" ? "◐" : themeMode === "light" ? "☀" : "☾";
  const title = themeMode === "system"
    ? `跟随系统，当前${resolvedTheme === "dark" ? "夜间" : "白天"}。点击切换到白天模式`
    : themeMode === "light"
      ? "白天模式。点击切换到夜间模式"
      : "夜间模式。点击切换到跟随系统";
  return (
    <button
      type="button"
      title={title}
      onPointerDown={(event) => event.stopPropagation()}
      onClick={() => onThemeModeChange(nextMode)}
      className="flex h-8 w-8 items-center justify-center rounded-full border border-[var(--glass-border)] bg-[var(--control-bg)] text-sm text-[var(--text-primary)] shadow-sm transition hover:scale-105 hover:bg-[var(--nav-hover-bg)]"
    >
      {icon}
    </button>
  );
}

function WindowButton({
  kind,
  title,
  danger,
  onClick,
}: {
  kind: "minimize" | "maximize" | "close";
  title: string;
  danger?: boolean;
  onClick: () => void;
}) {
  const icon = {
    minimize: <path d="M5 12h14" />,
    maximize: <rect x="6.5" y="6.5" width="11" height="11" rx="1.5" />,
    close: <path d="m7 7 10 10M17 7 7 17" />,
  }[kind];

  return (
    <button
      type="button"
      title={title}
      onPointerDown={(event) => event.stopPropagation()}
      onClick={onClick}
      className={`flex h-8 w-8 items-center justify-center rounded-full text-sm leading-none transition ${
        danger
          ? "text-[var(--text-muted)] hover:bg-rose-500 hover:text-white"
          : "text-[var(--text-muted)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
      }`}
    >
      <svg
        aria-hidden="true"
        viewBox="0 0 24 24"
        className="h-3.5 w-3.5"
        fill="none"
        stroke="currentColor"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeWidth="2"
      >
        {icon}
      </svg>
    </button>
  );
}

function NavGroup({
  label,
  items,
  active,
  onSelect,
  collapsed,
}: {
  label: string;
  items: typeof navSections;
  active: SectionKey;
  onSelect: (key: SectionKey) => void;
  collapsed?: boolean;
}) {
  return (
    <div className="mb-5">
      {!collapsed ? (
        <div className="mb-2 px-2 text-[10px] font-semibold uppercase tracking-widest text-slate-400">{label}</div>
      ) : null}
      <div className="space-y-0.5">
        {items.map((item) => (
          <button
            key={item.key}
            type="button"
            title={item.label}
            onClick={() => onSelect(item.key)}
            className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
              item.key === active
                ? "bg-[var(--nav-active-bg)] font-medium text-[var(--nav-active-text)]"
                : "text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
            }`}
          >
            <span className="text-base">{item.icon}</span>
            {!collapsed ? <span>{item.label}</span> : null}
          </button>
        ))}
      </div>
    </div>
  );
}

function InitialSetupScreen({
  settingsDraft,
  isSaving,
  systemState,
  errorMessage,
  onChange,
  onSave,
}: {
  settingsDraft: AppSettings | null;
  isSaving: boolean;
  systemState: SystemState | null;
  errorMessage: string | null;
  onChange: (value: AppSettings | null) => void;
  onSave: () => void;
}) {
  return (
    <div className="flex min-h-screen items-center justify-center bg-[radial-gradient(circle_at_top,_rgba(59,130,246,0.12),_transparent_40%),linear-gradient(135deg,_#f8fafc,_#eef6ff)] px-6 py-10">
      <div className="w-full max-w-5xl rounded-[28px] border border-slate-200 bg-white/95 p-8 shadow-[0_30px_80px_rgba(15,23,42,0.12)] backdrop-blur-sm">
        <div className="grid gap-8 xl:grid-cols-[1.05fr_0.95fr]">
          <div>
            <div className="inline-flex rounded-full bg-sky-100 px-3 py-1 text-xs font-medium text-sky-700">
              首次启动初始化
            </div>
            <h1 className="mt-4 text-3xl font-bold tracking-tight text-slate-900">先确定本地数据落点，再开始接入模型</h1>
            <p className="mt-3 max-w-xl text-sm leading-7 text-slate-600">
              安装包已经自带默认元 skill。第一次打开时，你只需要确认数据库、向量目录和日志目录，保存后应用会直接进入模型接入页。
            </p>

            {errorMessage ? (
              <div className="mt-5 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700">
                {errorMessage}
              </div>
            ) : null}

            <div className="mt-6 grid gap-4 md:grid-cols-3">
              <SetupStat label="应用数据目录" value={systemState?.appDataDir ?? "准备中"} />
              <SetupStat label="默认数据库" value={systemState?.databasePath ?? "准备中"} />
              <SetupStat label="日志目录" value={systemState?.logDir ?? "准备中"} />
            </div>
          </div>

          <div className="rounded-2xl border border-slate-200 bg-slate-50 p-5">
            <div className="text-sm font-semibold text-slate-800">初始化路径</div>
            <div className="mt-4 space-y-3">
              <FormInput
                label="数据库文件"
                value={settingsDraft?.databasePath ?? ""}
                onChange={(value) =>
                  onChange(settingsDraft ? { ...settingsDraft, databasePath: value } : null)
                }
              />
              <FormInput
                label="向量目录"
                value={settingsDraft?.vectorDir ?? ""}
                onChange={(value) =>
                  onChange(settingsDraft ? { ...settingsDraft, vectorDir: value } : null)
                }
              />
              <FormInput
                label="日志目录"
                value={settingsDraft?.logDir ?? ""}
                onChange={(value) =>
                  onChange(settingsDraft ? { ...settingsDraft, logDir: value } : null)
                }
              />
              <FormCheckbox
                label="如果发现旧数据库，首次初始化时尝试复制"
                checked={settingsDraft?.copyLegacyDataOnFirstRun ?? false}
                onChange={(checked) =>
                  onChange(
                    settingsDraft ? { ...settingsDraft, copyLegacyDataOnFirstRun: checked } : null,
                  )
                }
              />
            <div className="rounded-xl bg-white px-4 py-3 text-xs leading-6 text-slate-500">
                完成这一步后会自动进入“模型配置”。普通情况下你只需要先接入文本生成模型；向量检索默认走内置的
                {" "}
                <span className="font-semibold text-slate-700">bge-small-zh-v1.5</span>
                {" "}
                中文小模型，维度
                {" "}
                <span className="font-semibold text-slate-700">512</span>
                。这个本地模型会直接释放到你确认的向量目录下面。如果以后要替换向量模型，再到高级设置修改。
            </div>
              <PrimaryButton disabled={!settingsDraft || isSaving} onClick={onSave}>
                {isSaving ? "保存中..." : "保存并进入模型配置"}
              </PrimaryButton>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function SetupStat({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-2xl border border-slate-200 bg-white px-4 py-3">
      <div className="text-[11px] uppercase tracking-wider text-slate-400">{label}</div>
      <div className="mt-2 break-all text-xs leading-6 text-slate-700">{value}</div>
    </div>
  );
}

// ─── Actor Status Sidebar ───

function ActorStatusPlaceholder({ message }: { message: string }) {
  return (
    <div className="flex w-56 shrink-0 flex-col gap-3 border-r border-slate-100 bg-slate-50/60 px-4 py-4">
      <div className="text-sm font-semibold text-slate-700">角色状态</div>
      <div className="rounded-xl border border-dashed border-slate-200 bg-white px-3 py-4 text-xs leading-5 text-slate-400">
        {message || "暂无角色状态"}
      </div>
    </div>
  );
}

function formatStatusValue(value: unknown) {
  if (Array.isArray(value)) {
    return value.map((item) => String(item)).join("、");
  }
  if (value && typeof value === "object") {
    return Object.entries(value as Record<string, unknown>)
      .filter(([, item]) => item !== null && item !== undefined && item !== "" && JSON.stringify(item) !== "[]" && JSON.stringify(item) !== "{}")
      .map(([key, item]) => `${key}:${String(item)}`)
      .join(" / ");
  }
  return String(value);
}

function ActorStatusSidebar({ status }: { status: Record<string, unknown> }) {
  const name = String(status.name ?? "");
  const role = String(status.role ?? "");
  const biography = String(status.biography ?? "");
  const profile = status.profile as Record<string, unknown> | null;
  const stats = status.stats as Record<string, unknown> | null;
  const resources = status.resources as Array<Record<string, unknown>> | null;
  const resourceState = status.resourceState as Record<string, unknown> | null;
  const entityPayload = status.entityPayload as Record<string, unknown> | null;
  const ownedItems = status.ownedItems as Array<Record<string, unknown>> | null;

  const entityStats = entityPayload && typeof entityPayload === "object" && !Array.isArray(entityPayload)
    ? (entityPayload.stats ?? entityPayload.attributes)
    : null;
  // 合并属性：优先显示动态状态机中的属性字段，回退到旧的 stats。
  const payloadSource = entityStats && typeof entityStats === "object" && !Array.isArray(entityStats)
    ? entityStats as Record<string, unknown>
    : entityPayload;
  const payloadEntries = payloadSource && typeof payloadSource === "object" && !Array.isArray(payloadSource)
    ? Object.entries(payloadSource).filter(([k, v]) => (
      v !== null
      && v !== undefined
      && !["actorId", "role", "biography", "isPlayable", "visibility", "eventStatus", "stats", "attributes"].includes(k)
    ))
    : [];
  const statEntries = stats && typeof stats === "object" && !Array.isArray(stats)
    ? Object.entries(stats).filter(([, v]) => v !== null && v !== undefined)
    : [];
  const displayAttributes = payloadEntries.length > 0 ? payloadEntries : statEntries;

  const resourceItems = Array.isArray(resources) ? resources : [];
  const ownedItemsList = Array.isArray(ownedItems) ? ownedItems : [];
  const resourceStateEntries = resourceState && typeof resourceState === "object" && !Array.isArray(resourceState)
    ? Object.entries(resourceState).filter(([, v]) => v !== null && v !== undefined && v !== "" && JSON.stringify(v) !== "{}" && JSON.stringify(v) !== "[]")
    : [];
  const identityKeys = ["species", "race", "bodyForm", "currentForm", "desiredForm", "selfConcept"];
  const identityEntries = profile && typeof profile === "object" && !Array.isArray(profile)
    ? identityKeys
      .map((key) => [key, profile[key]] as const)
      .filter(([, value]) => value !== null && value !== undefined && value !== "" && JSON.stringify(value) !== "{}" && JSON.stringify(value) !== "[]")
    : [];
  const initialStatus = profile && typeof profile === "object" && !Array.isArray(profile)
    ? profile.initialStatus
    : null;
  const initialStatusEntries = initialStatus && typeof initialStatus === "object" && !Array.isArray(initialStatus)
    ? Object.entries(initialStatus as Record<string, unknown>)
      .filter(([, value]) => value !== null && value !== undefined && value !== "" && JSON.stringify(value) !== "{}" && JSON.stringify(value) !== "[]")
    : [];

  return (
    <div className="flex w-56 shrink-0 flex-col gap-4 overflow-y-auto border-r border-slate-100 bg-slate-50/60 px-4 py-4">
      {/* 角色名 + 身份 */}
      <div className="space-y-1">
        <div className="flex items-center gap-1.5 text-sm font-semibold text-slate-800">
          <span>🧑</span>
          <span>{name || "主控角色"}</span>
        </div>
        {role ? <p className="text-xs text-slate-500">{role}</p> : null}
        {biography ? <p className="line-clamp-4 text-[11px] leading-5 text-slate-400">{biography}</p> : null}
      </div>

      {/* 身份状态 */}
      {identityEntries.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">身份状态</h4>
          {identityEntries.map(([key, val]) => (
            <div key={key} className="rounded-md bg-sky-50 px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-sky-200/60">
              <div className="text-[10px] uppercase text-sky-500">{key}</div>
              <div className="mt-0.5 font-semibold text-sky-800">{formatStatusValue(val)}</div>
            </div>
          ))}
        </div>
      ) : null}

      {/* 初始状态 */}
      {initialStatusEntries.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">初始状态</h4>
          {initialStatusEntries.map(([key, val]) => (
            <div key={`initial-${key}`} className="flex items-center justify-between rounded-md bg-sky-50 px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-sky-200/60">
              <span className="text-sky-500">{key}</span>
              <span className="font-semibold text-sky-800">{formatStatusValue(val)}</span>
            </div>
          ))}
        </div>
      ) : null}

      {/* 属性（动态 payload 或旧 stats） */}
      {displayAttributes.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">属性</h4>
          {displayAttributes.map(([key, val]) => (
            <div key={key} className="flex items-center justify-between rounded-md bg-white px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-slate-200/60">
              <span className="text-slate-500">{key}</span>
              <span className="font-semibold text-slate-700">{formatStatusValue(val)}</span>
            </div>
          ))}
        </div>
      ) : null}

      {/* 物品（状态图谱 ACTOR_OWNS_ITEM） */}
      {ownedItemsList.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">物品</h4>
          {ownedItemsList.map((item, i) => {
            const itemName = String(item.name ?? item.key ?? `物品${i + 1}`);
            const itemStatus = String(item.status ?? "");
            const itemPayload = item.payload as Record<string, unknown> | null;
            const desc = itemPayload?.description ? String(itemPayload.description) : null;
            const qty = itemPayload?.quantity ?? itemPayload?.count;
            return (
              <div key={`owned-${i}`} className="rounded-md bg-amber-50 px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-amber-200/60">
                <div className="flex items-center justify-between">
                  <span className="font-medium text-amber-800">{itemName}</span>
                  {qty != null ? <span className="text-amber-600">×{String(qty)}</span> : null}
                  {itemStatus === "EQUIPPED" ? <span className="text-[9px] text-amber-500">装备中</span> : null}
                </div>
                {desc ? <p className="mt-0.5 text-[10px] text-amber-600/70">{desc}</p> : null}
              </div>
            );
          })}
        </div>
      ) : null}

      {/* 旧版物品（从 Actor.resources 字段） */}
      {ownedItemsList.length === 0 && resourceItems.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">物品</h4>
          {resourceItems.map((item, i) => {
            const itemName = String(item.name ?? item.item ?? `物品${i + 1}`);
            const qty = item.quantity ?? item.count;
            const desc = item.description ? String(item.description) : null;
            return (
              <div key={`res-${i}`} className="rounded-md bg-amber-50 px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-amber-200/60">
                <div className="flex items-center justify-between">
                  <span className="font-medium text-amber-800">{itemName}</span>
                  {qty != null ? <span className="text-amber-600">×{String(qty)}</span> : null}
                </div>
                {desc ? <p className="mt-0.5 text-[10px] text-amber-600/70">{desc}</p> : null}
              </div>
            );
          })}
        </div>
      ) : null}

      {/* 资源状态 */}
      {resourceStateEntries.length > 0 ? (
        <div className="space-y-1.5">
          <h4 className="text-[10px] font-semibold uppercase tracking-wider text-slate-400">资源</h4>
          {resourceStateEntries.map(([key, val]) => (
            <div key={`rs-${key}`} className="flex items-center justify-between rounded-md bg-emerald-50 px-2.5 py-1.5 text-xs shadow-sm ring-1 ring-emerald-200/60">
              <span className="text-emerald-600">{key}</span>
              <span className="font-semibold text-emerald-700">{formatStatusValue(val)}</span>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

// ─── Chat / Narrative Panel ───

function ChatPanel({
  worldbooks,
  worldbookVersions,
  branches,
  snapshots,
  isLoading,
  reloadDashboard,
  onNavigate,
  activeWorldbookId,
}: {
  worldbooks: WorldbookVersionSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  onNavigate: (section: SectionKey) => void;
  activeWorldbookId: number;
}) {
  const [narrativeDraft, setNarrativeDraft] = useState<GenerateNarrativeTurnInput>({
    ...emptyNarrativeDraft,
    worldbookId: activeWorldbookId,
  });
  const [narrativeResult, setNarrativeResult] = useState<NarrativeTurnResult | null>(null);
  const [narrativeNodes, setNarrativeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [worldTreeNodes, setWorldTreeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [chatInput, setChatInput] = useState("");
  const chatEndRef = useRef<HTMLDivElement>(null);
  const [nodesLoaded, setNodesLoaded] = useState(false);
  const autoStartedRef = useRef(false);
  const [actorStatus, setActorStatus] = useState<Record<string, unknown> | null>(null);
  const [actorStatusMessage, setActorStatusMessage] = useState("角色状态加载中...");
  const [narrativeStreamText, setNarrativeStreamText] = useState("");
  const narrativeRawStreamRef = useRef("");
  const narrativeStreamFlushTimerRef = useRef<number | null>(null);
  const [savePanelMode, setSavePanelMode] = useState<"save" | "load" | "tree" | "status" | null>(null);
  const [saveTitle, setSaveTitle] = useState("");
  const [saveDescription, setSaveDescription] = useState("");
  const [isSaveActionSubmitting, setIsSaveActionSubmitting] = useState(false);
  const [stateGraph, setStateGraph] = useState<SimulationStateGraph | null>(null);
  const [stateGraphMessage, setStateGraphMessage] = useState("状态图谱加载中...");
  const [sceneInteractions, setSceneInteractions] = useState<SceneInteractionModel | null>(null);
  const [sceneInteractionsMessage, setSceneInteractionsMessage] = useState("地点交互加载中...");

  useEffect(() => {
    if (activeWorldbookId && narrativeDraft.worldbookId !== activeWorldbookId) {
      autoStartedRef.current = false;
      setNodesLoaded(false);
      setActorStatus(null);
      setActorStatusMessage("角色状态加载中...");
      setStateGraph(null);
      setStateGraphMessage("状态图谱加载中...");
      setSceneInteractions(null);
      setSceneInteractionsMessage("地点交互加载中...");
      setNarrativeDraft((current) => ({ ...current, worldbookId: activeWorldbookId, branchId: null, selectedChoice: null, customInput: null }));
      setNarrativeResult(null);
      setNarrativeNodes([]);
      setWorldTreeNodes([]);
    }
  }, [activeWorldbookId, narrativeDraft.worldbookId]);

  useEffect(() => {
    if (!narrativeDraft.worldbookId) return;
    setActorStatusMessage("角色状态加载中...");
    desktopApi.getPlayableActorStatus(narrativeDraft.worldbookId)
      .then((status) => {
        setActorStatus(status);
        setActorStatusMessage("");
      })
      .catch((error) => {
        setActorStatus(null);
        setActorStatusMessage(formatError("角色状态加载失败", error));
      });
  }, [narrativeDraft.worldbookId, narrativeNodes.length]);

  useEffect(() => {
    if (!narrativeDraft.worldbookId) {
      setStateGraph(null);
      setStateGraphMessage("还没有选择世界。");
      return;
    }

    const branchId = narrativeResult?.branchId ?? narrativeDraft.branchId;
    let cancelled = false;
    setStateGraphMessage("状态图谱加载中...");
    desktopApi.getSimulationStateGraph(narrativeDraft.worldbookId, branchId)
      .then((graph) => {
        if (cancelled) return;
        setStateGraph(graph);
        setStateGraphMessage("");
      })
      .catch((error) => {
        if (cancelled) return;
        setStateGraph(null);
        setStateGraphMessage(formatError("状态图谱加载失败", error));
      });

    return () => {
      cancelled = true;
    };
  }, [narrativeDraft.branchId, narrativeDraft.worldbookId, narrativeNodes.length, narrativeResult?.branchId]);

  useEffect(() => {
    if (!narrativeDraft.worldbookId) {
      setSceneInteractions(null);
      setSceneInteractionsMessage("还没有选择世界。");
      return;
    }

    const branchId = narrativeResult?.branchId ?? narrativeDraft.branchId;
    let cancelled = false;
    setSceneInteractionsMessage("地点交互加载中...");
    desktopApi.getSceneInteractions(narrativeDraft.worldbookId, branchId)
      .then((model) => {
        if (cancelled) return;
        setSceneInteractions(model);
        setSceneInteractionsMessage("");
      })
      .catch((error) => {
        if (cancelled) return;
        setSceneInteractions(null);
        setSceneInteractionsMessage(formatError("地点交互加载失败", error));
      });

    return () => {
      cancelled = true;
    };
  }, [narrativeDraft.branchId, narrativeDraft.worldbookId, narrativeNodes.length, narrativeResult?.branchId]);

  useEffect(() => {
    async function loadNodes() {
      if (!narrativeDraft.worldbookId) {
        setNarrativeNodes([]);
        setWorldTreeNodes([]);
        setNodesLoaded(true);
        return;
      }

      try {
        const nodes = await desktopApi.listNarrativeNodes(
          narrativeDraft.worldbookId,
          narrativeDraft.branchId,
          50,
        );
        setNarrativeNodes(nodes);
      } catch {
        setNarrativeNodes([]);
      }
      setNodesLoaded(true);
    }

    void loadNodes();
  }, [narrativeDraft.branchId, narrativeDraft.worldbookId]);

  useEffect(() => {
    async function loadWorldTreeNodes() {
      if (!narrativeDraft.worldbookId) {
        setWorldTreeNodes([]);
        return;
      }

      const worldBranches = branches.filter((branch) => branch.worldbookId === narrativeDraft.worldbookId);
      if (worldBranches.length === 0) {
        setWorldTreeNodes([...narrativeNodes].reverse());
        return;
      }

      try {
        const branchNodeGroups = await Promise.all(
          worldBranches.map((branch) => desktopApi.listNarrativeNodes(narrativeDraft.worldbookId, branch.id, 120)),
        );
        const nodesById = new Map<number, NarrativeNodeSummary>();
        for (const node of branchNodeGroups.flat()) {
          nodesById.set(node.id, node);
        }
        setWorldTreeNodes(
          [...nodesById.values()].sort((a, b) => {
            const aTime = a.createdAt ? new Date(a.createdAt).getTime() : 0;
            const bTime = b.createdAt ? new Date(b.createdAt).getTime() : 0;
            return aTime - bTime || a.id - b.id;
          }),
        );
      } catch {
        setWorldTreeNodes([...narrativeNodes].reverse());
      }
    }

    void loadWorldTreeNodes();
  }, [branches, narrativeDraft.worldbookId, narrativeNodes]);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [narrativeNodes, isSubmitting]);

  // 世界创建后自动开始第一段剧情
  useEffect(() => {
    if (nodesLoaded && narrativeNodes.length === 0 && !isSubmitting && !autoStartedRef.current && narrativeDraft.worldbookId) {
      autoStartedRef.current = true;
      void handleSendAction();
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nodesLoaded, narrativeNodes.length, isSubmitting, narrativeDraft.worldbookId]);

  const selectedWorldbook = useMemo(
    () => worldbookVersions.find((worldbook) => worldbook.worldbookId === narrativeDraft.worldbookId) ?? null,
    [narrativeDraft.worldbookId, worldbookVersions],
  );
  const timelineNodes = useMemo(() => [...narrativeNodes].reverse(), [narrativeNodes]);
  const canEnterNarrative = worldbooks.length > 0 && narrativeDraft.worldbookId !== 0 && selectedWorldbook !== null;
  const latestNode = narrativeNodes[0] ?? null;
  const quickChoices = useMemo(
    () => narrativeResult?.choiceSet ?? latestNode?.choiceSet ?? [],
    [latestNode?.choiceSet, narrativeResult?.choiceSet],
  );
  const currentBranch = useMemo(
    () =>
      branches.find((branch) => branch.id === (narrativeResult?.branchId ?? narrativeDraft.branchId)) ??
      branches.find((branch) => branch.worldbookId === narrativeDraft.worldbookId && branch.key === "main") ??
      null,
    [branches, narrativeDraft.branchId, narrativeDraft.worldbookId, narrativeResult?.branchId],
  );
  const worldSnapshots = useMemo(
    () => snapshots.filter((snapshot) => snapshot.worldbookId === narrativeDraft.worldbookId),
    [narrativeDraft.worldbookId, snapshots],
  );
  const freeInputLocked = Boolean(sceneInteractions && sceneInteractions.freeInputAllowed === false && timelineNodes.length > 0);

  useEffect(() => {
    if (savePanelMode !== "save") return;
    const scene = narrativeResult?.currentScene ?? latestNode?.currentScene ?? "当前进度";
    const timeText = new Date().toLocaleString("zh-CN", { hour12: false });
    setSaveTitle(`${scene} / ${timeText}`);
    setSaveDescription(latestNode?.selectedChoice ?? latestNode?.inputText ?? narrativeResult?.summary ?? "");
  }, [latestNode, narrativeResult, savePanelMode]);

  async function handleSendAction(choice?: NarrativeChoice, interaction?: {
    group: InteractionActionGroup;
    action: InteractionAction;
  }) {
    const inferredInteraction = !choice && !interaction
      ? inferSceneInteraction(chatInput.trim(), sceneInteractions)
      : null;
    const resolvedInteraction = interaction ?? inferredInteraction ?? undefined;
    const choiceValue = choice?.id || choice?.label;
    const inputText = resolvedInteraction?.action.label ?? choice?.label ?? chatInput.trim();
    const isFirstTurn = timelineNodes.length === 0;

    if (!isFirstTurn && !inputText) {
      setMessage("请选择一个选项或输入你的行动。");
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    setNarrativeStreamText("");
    narrativeRawStreamRef.current = "";
    clearStreamingTimer(narrativeStreamFlushTimerRef);

    const requestId = `narrative-${Date.now()}`;
    const eventName = `narrative-progress-${requestId}`;

    try {
      const unlisten = await listen<StreamProgress>(eventName, (event) => {
        const payload = event.payload;
        if (payload.stage === "chunk" && payload.chunk) {
          narrativeRawStreamRef.current += payload.chunk;
          scheduleStreamingUpdate(narrativeStreamFlushTimerRef, () => {
            const { text } = extractProseFromStream(narrativeRawStreamRef.current);
            setNarrativeStreamText(text);
          });
        } else if (payload.stage === "done" && payload.content) {
          try {
            const result: NarrativeTurnResult = JSON.parse(payload.content);
            setNarrativeResult(result);
            setNarrativeDraft((current) => ({
              ...current,
              branchId: result.branchId,
              selectedChoice: null,
              customInput: null,
            }));
            setChatInput("");
            if (result.errorMessage) {
              setMessage(result.errorMessage);
            }
            reloadDashboard();
            desktopApi.listNarrativeNodes(narrativeDraft.worldbookId, result.branchId, 50)
              .then(setNarrativeNodes);
            desktopApi.getPlayableActorStatus(narrativeDraft.worldbookId)
              .then((status) => {
                setActorStatus(status);
                setActorStatusMessage("");
              })
              .catch((error) => {
                setActorStatus(null);
                setActorStatusMessage(formatError("角色状态加载失败", error));
              });
          } catch {
            setMessage("剧情结果解析失败");
          }
          clearStreamingTimer(narrativeStreamFlushTimerRef);
          narrativeRawStreamRef.current = "";
          setNarrativeStreamText("");
          setIsSubmitting(false);
          unlisten();
        } else if (payload.stage === "error") {
          setMessage(payload.error ?? "剧情推进失败");
          clearStreamingTimer(narrativeStreamFlushTimerRef);
          narrativeRawStreamRef.current = "";
          setNarrativeStreamText("");
          setIsSubmitting(false);
          unlisten();
        }
      });

      await desktopApi.streamNarrativeTurn({
        worldbookId: narrativeDraft.worldbookId,
        branchId: narrativeDraft.branchId,
        mode: choice || resolvedInteraction ? "CHOICE" : "DIALOGUE",
        selectedChoice: resolvedInteraction?.action.label ?? choiceValue ?? null,
        customInput: choice || resolvedInteraction ? null : (inputText || null),
        targetEntityType: resolvedInteraction?.group.targetType ?? null,
        targetEntityKey: resolvedInteraction?.group.targetKey ?? null,
        actionId: resolvedInteraction?.action.id ?? null,
        interactionMode: sceneInteractions?.mode ?? null,
        requestId,
        progressEventName: eventName,
      });
    } catch (error) {
      setMessage(formatError("剧情推进失败", error));
      clearStreamingTimer(narrativeStreamFlushTimerRef);
      narrativeRawStreamRef.current = "";
      setNarrativeStreamText("");
      setIsSubmitting(false);
    }
  }

  async function handleCreatePlaySnapshot() {
    if (!narrativeDraft.worldbookId) return;
    setIsSaveActionSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createSnapshot({
        worldbookId: narrativeDraft.worldbookId,
        branchId: narrativeResult?.branchId ?? narrativeDraft.branchId,
        title: saveTitle.trim() || "未命名存档",
        description: emptyToNull(saveDescription),
      });
      setSavePanelMode(null);
      setMessage("存档已保存。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("存档失败", error));
    } finally {
      setIsSaveActionSubmitting(false);
    }
  }

  async function handleLoadSnapshot(snapshot: SnapshotSummary) {
    setIsSaveActionSubmitting(true);
    setMessage(null);
    try {
      const branch = await desktopApi.createBranchFromSnapshot({
        snapshotId: snapshot.id,
        key: `save-${snapshot.id}-${Date.now().toString(36)}`,
        name: `${snapshot.title} 的新时间线`,
      });
      await desktopApi.switchActiveBranch(snapshot.worldbookId, branch.id);
      setNarrativeDraft((current) => ({
        ...current,
        branchId: branch.id,
        selectedChoice: null,
        customInput: null,
      }));
      const nodes = await desktopApi.listNarrativeNodes(snapshot.worldbookId, branch.id, 50);
      setNarrativeNodes(nodes);
      setNarrativeResult(null);
      setSavePanelMode(null);
      setMessage("已从存档开启新时间线。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("读档失败", error));
    } finally {
      setIsSaveActionSubmitting(false);
    }
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* Header */}
      <div className="shrink-0 border-b border-[var(--glass-border)] px-6 py-3">
        <div className="flex items-center justify-between gap-4">
        <div className="min-w-0">
          <h2 className="text-lg font-semibold text-[var(--text-primary)]">
            {selectedWorldbook ? selectedWorldbook.worldbookName : "剧情对话"}
          </h2>
          {selectedWorldbook?.summary ? (
            <p className="mt-0.5 max-w-xl truncate text-xs text-[var(--text-faint)]">{selectedWorldbook.summary}</p>
          ) : null}
          {currentBranch ? (
            <p className="mt-1 text-[11px] text-[var(--text-faint)]">当前时间线：{currentBranch.name}</p>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {(narrativeResult || latestNode) ? (
            <div className="hidden gap-4 text-xs text-[var(--text-muted)] xl:flex">
              <span>📍 {narrativeResult?.currentScene ?? latestNode?.currentScene ?? "—"}</span>
              <span>📋 {narrativeResult?.currentTask ?? latestNode?.currentTask ?? "—"}</span>
            </div>
          ) : null}
          <ArchiveHeaderButton onClick={() => setSavePanelMode("save")}>存档</ArchiveHeaderButton>
          <ArchiveHeaderButton onClick={() => setSavePanelMode("load")}>读档</ArchiveHeaderButton>
          <ArchiveHeaderButton onClick={() => setSavePanelMode("tree")}>世界树</ArchiveHeaderButton>
          <ArchiveHeaderButton onClick={() => setSavePanelMode("status")}>状态</ArchiveHeaderButton>
        </div>
        </div>
      </div>

      {savePanelMode ? (
        <PlayArchivePanel
          mode={savePanelMode}
          snapshots={worldSnapshots}
          branches={branches.filter((branch) => branch.worldbookId === narrativeDraft.worldbookId)}
          timelineNodes={worldTreeNodes.length > 0 ? worldTreeNodes : timelineNodes}
          saveTitle={saveTitle}
          saveDescription={saveDescription}
          actorStatus={actorStatus}
          actorStatusMessage={actorStatusMessage}
          stateGraph={stateGraph}
          stateGraphMessage={stateGraphMessage}
          isSubmitting={isSaveActionSubmitting}
          onTitleChange={setSaveTitle}
          onDescriptionChange={setSaveDescription}
          onClose={() => setSavePanelMode(null)}
          onCreateSnapshot={() => void handleCreatePlaySnapshot()}
          onLoadSnapshot={(snapshot) => void handleLoadSnapshot(snapshot)}
        />
      ) : null}

      {!canEnterNarrative ? (
        <div className="flex flex-1 items-center justify-center">
          <div className="text-center">
            <div className="text-4xl">🌟</div>
            <h3 className="mt-4 text-lg font-semibold text-slate-900">开始你的第一个故事</h3>
            <p className="mt-2 text-sm text-slate-500">先创建一个世界，然后就可以开始推进剧情了。</p>
            <div className="mt-6">
              <PrimaryButton onClick={() => onNavigate("worldPlay")}>创建世界</PrimaryButton>
            </div>
          </div>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 overflow-hidden">
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {/* Chat messages area */}
            <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4 pb-28">
              <div className="mx-auto max-w-2xl space-y-3">
                {timelineNodes.length === 0 && !isSubmitting ? (
                  <div className="flex flex-col items-center justify-center py-16 text-center">
                    <div className="text-3xl">🎭</div>
                    <p className="mt-3 text-sm text-slate-500">故事即将开始。点击下方「开始剧情」或输入你想做的事。</p>
                  </div>
                ) : null}

                {timelineNodes.map((node) => (
                  <div key={node.id}>
                    {/* User action */}
                    {node.selectedChoice || node.inputText ? (
                      <div className="mb-2 flex justify-end">
                        <div className="max-w-[75%] rounded-2xl rounded-br-md bg-indigo-600 px-4 py-3 text-sm text-white shadow-sm">
                          {node.selectedChoice ? `🎯 ${node.selectedChoice}` : node.inputText}
                        </div>
                      </div>
                    ) : null}
                    {/* Narrative prose */}
                    <div className="flex justify-start">
                      <div className="max-w-[85%] rounded-2xl rounded-bl-md border border-[var(--glass-border)] bg-[var(--card-bg)] px-5 py-4 text-sm leading-7 text-[var(--text-secondary)] shadow-sm backdrop-blur-xl">
                        <div className="mb-1.5 flex items-center gap-2 text-xs text-[var(--text-faint)]">
                          {node.currentScene ? <span>📍 {node.currentScene}</span> : null}
                          <span className="ml-auto">{toLocalTime(node.createdAt)}</span>
                        </div>
                        <div className="whitespace-pre-wrap">{node.prosePreview}</div>
                      </div>
                    </div>
                  </div>
                ))}

                {narrativeStreamText ? (
                  <div className="flex justify-start">
                    <div className="max-w-[85%] rounded-2xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-3 shadow-sm backdrop-blur-xl">
                      <div className="whitespace-pre-wrap text-sm text-[var(--text-primary)]">{narrativeStreamText}</div>
                    </div>
                  </div>
                ) : isSubmitting ? (
                  <div className="flex justify-start">
                    <div className="max-w-[85%]">
                      <LoadingBanner text="⏳ 正在推进剧情..." />
                    </div>
                  </div>
                ) : null}

                {message ? (
                  <div className="mx-auto max-w-md">
                    <Notice text={message} />
                  </div>
                ) : null}

                {quickChoices.length > 0 && !isSubmitting ? (
                  <div className="pt-2">
                    <div className="flex flex-wrap gap-2">
                      {quickChoices.map((choice) => (
                        <button
                          key={choice.id}
                          type="button"
                          onClick={() => choice.available !== false && void handleSendAction(choice)}
                          disabled={isSubmitting || choice.available === false}
                          title={choice.available === false && choice.reasons?.length > 0 ? choice.reasons.join("；") : undefined}
                          className={
                            choice.available === false
                              ? "cursor-not-allowed rounded-full border border-slate-200 bg-slate-100 px-4 py-2 text-sm text-slate-400"
                              : "rounded-full border border-indigo-200 bg-indigo-50 px-4 py-2 text-sm text-indigo-700 transition hover:bg-indigo-100 active:scale-[0.98] disabled:opacity-50"
                          }
                        >
                          {choice.label}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : null}

                <div ref={chatEndRef} />
              </div>
            </div>

            {/* 输入框固定在页面底边，按钮区留在上方消息流里。 */}
            <div className="shrink-0 border-t border-[var(--glass-border)] bg-[var(--topbar-bg)] px-4 py-3 shadow-[0_-18px_45px_rgba(15,23,42,0.06)] backdrop-blur-xl">
              {freeInputLocked ? (
                <div className="mx-auto mb-2 max-w-2xl rounded-2xl border border-amber-200 bg-amber-50 px-4 py-2 text-xs font-medium text-amber-800">
                  {sceneInteractions?.lockedReason ?? "当前事件暂时锁定自由输入，请从右侧地点交互选择行动。"}
                </div>
              ) : null}
              <div className="mx-auto flex max-w-2xl gap-2">
                <textarea
                  className="flex-1 resize-none rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3 text-sm text-[var(--text-primary)] placeholder:text-[var(--text-faint)] shadow-sm outline-none transition focus:border-indigo-300 focus:ring-2 focus:ring-indigo-100"
                  rows={2}
                  placeholder={freeInputLocked ? "当前事件锁定中，请使用右侧交互行动..." : timelineNodes.length === 0 ? "输入你想做的事，或直接点击「开始剧情」..." : "输入你的行动..."}
                  value={chatInput}
                  onChange={(e) => setChatInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.shiftKey) {
                      e.preventDefault();
                      void handleSendAction();
                    }
                  }}
                  disabled={isSubmitting || freeInputLocked}
                />
                <button
                  type="button"
                  className="self-end rounded-2xl bg-indigo-600 px-5 py-3 text-sm font-medium text-white shadow-sm transition hover:bg-indigo-700 active:scale-[0.98] disabled:opacity-50"
                  disabled={isSubmitting || freeInputLocked}
                  onClick={() => void handleSendAction()}
                >
                {isSubmitting ? "推进中..." : timelineNodes.length === 0 ? "开始剧情" : "发送"}
              </button>
            </div>
          </div>
          </div>
          <SceneInteractionPanel
            model={sceneInteractions}
            message={sceneInteractionsMessage}
            disabled={isSubmitting}
            onAction={(group, action) => void handleSendAction(undefined, { group, action })}
          />
        </div>
      )}
    </div>
  );
}

function SceneInteractionPanel({
  model,
  message,
  disabled,
  onAction,
}: {
  model: SceneInteractionModel | null;
  message: string;
  disabled: boolean;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
}) {
  const groupsByTarget = useMemo(() => {
    const map = new Map<string, InteractionActionGroup>();
    for (const group of model?.actionGroups ?? []) {
      map.set(`${group.targetType}:${group.targetKey ?? ""}`, group);
    }
    return map;
  }, [model?.actionGroups]);

  function groupFor(entity: InteractionEntity, fallbackType: InteractionActionGroup["targetType"]) {
    return groupsByTarget.get(`${fallbackType}:${entity.entityKey}`) ?? null;
  }

  return (
    <aside className="hidden h-full w-[340px] shrink-0 flex-col border-l border-[var(--glass-border)] bg-[var(--sidebar-bg)] shadow-[-12px_0_40px_rgba(0,0,0,0.035)] backdrop-blur-xl xl:flex">
      <div className="shrink-0 border-b border-[var(--glass-border)] px-4 py-3">
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-[11px] font-semibold uppercase tracking-[0.18em] text-[var(--text-faint)]">Scene</div>
            <div className="mt-1 truncate text-sm font-semibold text-[var(--text-primary)]">
              {model?.location?.name ?? "地点未同步"}
            </div>
          </div>
          <span className="flex h-7 w-7 items-center justify-center rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] text-[11px] text-[var(--text-muted)]">
            {model ? model.actionGroups.length : "?"}
          </span>
        </div>
        {model ? (
          <div className="mt-2 flex items-center gap-2">
            <span className="rounded-md border border-[var(--glass-border)] bg-[var(--control-bg)] px-2 py-0.5 text-[10px] text-[var(--text-muted)]">
              {interactionModeLabel(model.mode)}
            </span>
            <span className={`rounded-md px-2 py-0.5 text-[10px] ${
              model.freeInputAllowed ? "border border-[var(--glass-border)] bg-[var(--control-bg)] text-[var(--text-muted)]" : "bg-amber-50 text-amber-800"
            }`}>
              {model.freeInputAllowed ? "可自由行动" : "行动锁定"}
            </span>
          </div>
        ) : null}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-3">
        {!model ? (
          <EmptyState text={message || "地点交互加载中..."} />
        ) : (
          <div className="space-y-3">
            {model.lockedReason ? <Notice text={model.lockedReason} /> : null}
            <InteractionEntitySection
              title="人物"
              emptyText="当前地点暂无可见人物"
              entities={model.visibleActors}
              targetType="ACTOR"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            <InteractionEntitySection
              title="事件"
              emptyText="当前地点暂无事件"
              entities={model.activeEvents}
              targetType="TASK"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            <InteractionEntitySection
              title="前往"
              emptyText="暂无可前往地点"
              entities={model.exits}
              targetType="LOCATION"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            <InteractionEntitySection
              title="物品"
              emptyText="暂无可用物品"
              entities={model.usableItems}
              targetType="ITEM"
              disabled={disabled}
              groupFor={groupFor}
              onAction={onAction}
            />
            {model.location ? (
              <InteractionSelfSection
                location={model.location}
                group={groupsByTarget.get(`SELF:${model.location.entityKey}`) ?? groupsByTarget.get("SELF:") ?? null}
                disabled={disabled}
                onAction={onAction}
              />
            ) : null}
          </div>
        )}
      </div>
    </aside>
  );
}

function InteractionEntitySection({
  title,
  emptyText,
  entities,
  targetType,
  disabled,
  groupFor,
  onAction,
}: {
  title: string;
  emptyText: string;
  entities: InteractionEntity[];
  targetType: InteractionActionGroup["targetType"];
  disabled: boolean;
  groupFor: (entity: InteractionEntity, fallbackType: InteractionActionGroup["targetType"]) => InteractionActionGroup | null;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
}) {
  return (
    <section>
      <div className="mb-2 flex items-center justify-between">
        <div className="text-[11px] font-semibold uppercase tracking-[0.16em] text-[var(--text-faint)]">{title}</div>
        <div className="text-[10px] text-[var(--text-faint)]">{entities.length}</div>
      </div>
      <div className="space-y-2">
        {entities.length === 0 ? (
          <div className="rounded-lg border border-dashed border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-4 text-center text-[11px] text-[var(--text-faint)]">
            {emptyText}
          </div>
        ) : entities.map((entity) => (
          <InteractionTargetCard
            key={`${targetType}-${entity.entityKey}`}
            entity={entity}
            group={groupFor(entity, targetType)}
            disabled={disabled}
            onAction={onAction}
          />
        ))}
      </div>
    </section>
  );
}

function InteractionSelfSection({
  location,
  group,
  disabled,
  onAction,
}: {
  location: InteractionEntity;
  group: InteractionActionGroup | null;
  disabled: boolean;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
}) {
  if (!group || group.actions.length === 0) return null;
  return (
    <section>
      <div className="mb-2 text-[11px] font-semibold uppercase tracking-[0.16em] text-[var(--text-faint)]">当前地点行动</div>
      <InteractionTargetCard entity={location} group={group} disabled={disabled} onAction={onAction} />
    </section>
  );
}

function InteractionTargetCard({
  entity,
  group,
  disabled,
  onAction,
}: {
  entity: InteractionEntity;
  group: InteractionActionGroup | null;
  disabled: boolean;
  onAction: (group: InteractionActionGroup, action: InteractionAction) => void;
}) {
  return (
    <div className="group rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-3 shadow-sm transition duration-150 hover:border-[var(--brand-soft)] hover:bg-[var(--control-bg)]">
      <div className="flex items-start gap-2">
        <span className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-md border border-[var(--glass-border)] bg-[var(--control-bg)] text-[10px] font-semibold text-[var(--text-muted)]">
          {interactionEntityIcon(entity.entityType)}
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-semibold text-[var(--text-primary)]">{entity.name}</div>
          <div className="mt-0.5 flex items-center gap-1.5 text-[10px] text-[var(--text-faint)]">
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--text-faint)]" />
            <span>{entity.status}</span>
          </div>
          {entity.summary ? (
            <div className="mt-1 line-clamp-2 text-[11px] leading-4 text-[var(--text-muted)]">{entity.summary}</div>
          ) : null}
        </div>
      </div>
      <div className="mt-3 grid gap-1.5">
        {!group || group.actions.length === 0 ? (
          <span className="text-[11px] text-[var(--text-faint)]">暂无行动</span>
        ) : group.actions.map((action) => (
          <button
            key={action.id}
            type="button"
            disabled={disabled || !action.available}
            title={!action.available && action.reasons.length > 0 ? action.reasons.join("；") : undefined}
            onClick={() => onAction(group, action)}
            className={
              action.available
                ? "flex items-center justify-between rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-2.5 py-1.5 text-left text-[11px] text-[var(--text-secondary)] transition hover:border-[var(--brand-soft)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)] disabled:opacity-50"
                : "flex cursor-not-allowed items-center justify-between rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-2.5 py-1.5 text-left text-[11px] text-[var(--text-faint)] opacity-60"
            }
          >
            <span className="truncate">{action.label}</span>
            <span className="ml-2 text-[10px] text-[var(--text-faint)]">{action.difficulty}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

function interactionEntityIcon(entityType: string) {
  switch (entityType) {
    case "ACTOR":
      return "A";
    case "LOCATION":
      return "L";
    case "TASK":
      return "E";
    case "ITEM":
      return "I";
    default:
      return "◌";
  }
}

function interactionModeLabel(mode: string) {
  switch (mode) {
    case "EVENT_LOCKED":
      return "事件锁定";
    case "STORY_LOCKED":
      return "剧情锁定";
    case "DIALOGUE":
      return "对话中";
    case "FREE_ROAM":
    default:
      return "自由活动";
  }
}

function inferSceneInteraction(input: string, model: SceneInteractionModel | null): {
  group: InteractionActionGroup;
  action: InteractionAction;
} | null {
  const text = input.trim();
  if (!text || !model) return null;

  const candidates = [
    ...model.visibleActors.map((entity) => ({ entity, targetType: "ACTOR" as const })),
    ...model.activeEvents.map((entity) => ({ entity, targetType: "TASK" as const })),
    ...model.exits.map((entity) => ({ entity, targetType: "LOCATION" as const })),
    ...model.usableItems.map((entity) => ({ entity, targetType: "ITEM" as const })),
  ];

  for (const candidate of candidates) {
    if (!text.includes(candidate.entity.name)) continue;
    const group = model.actionGroups.find(
      (item) => item.targetType === candidate.targetType && item.targetKey === candidate.entity.entityKey,
    );
    if (!group) continue;
    const action = chooseInteractionAction(text, candidate.targetType, group.actions);
    if (action?.available) {
      return { group, action };
    }
  }

  return null;
}

function chooseInteractionAction(
  input: string,
  targetType: InteractionActionGroup["targetType"],
  actions: InteractionAction[],
) {
  const available = actions.filter((action) => action.available);
  if (available.length === 0) return null;
  const keywordIntent = resolveInputIntent(input, targetType);
  return (
    available.find((action) => action.intent === keywordIntent) ??
    available.find((action) => action.intent.includes(keywordIntent)) ??
    available[0]
  );
}

function resolveInputIntent(input: string, targetType: InteractionActionGroup["targetType"]) {
  if (targetType === "LOCATION" || /^(去|前往|进入|离开|走到|移动到)/.test(input)) {
    return "travel";
  }
  if (targetType === "ITEM" || /(用|使用|拿出|打开|装备)/.test(input)) {
    return "use_item";
  }
  if (targetType === "TASK" || /(调查|查看|观察|检查|追查|研究)/.test(input)) {
    return "inspect_task";
  }
  if (/(问|询问|聊天|交谈|说|告诉|打听)/.test(input)) {
    return "talk";
  }
  return targetType === "ACTOR" ? "talk" : "observe";
}

function ArchiveHeaderButton({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="rounded-full border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-1.5 text-xs text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
    >
      {children}
    </button>
  );
}

function PlayArchivePanel({
  mode,
  snapshots,
  branches,
  timelineNodes,
  saveTitle,
  saveDescription,
  actorStatus,
  actorStatusMessage,
  stateGraph,
  stateGraphMessage,
  isSubmitting,
  onTitleChange,
  onDescriptionChange,
  onClose,
  onCreateSnapshot,
  onLoadSnapshot,
}: {
  mode: "save" | "load" | "tree" | "status";
  snapshots: SnapshotSummary[];
  branches: BranchSummary[];
  timelineNodes: NarrativeNodeSummary[];
  saveTitle: string;
  saveDescription: string;
  actorStatus: Record<string, unknown> | null;
  actorStatusMessage: string;
  stateGraph: SimulationStateGraph | null;
  stateGraphMessage: string;
  isSubmitting: boolean;
  onTitleChange: (value: string) => void;
  onDescriptionChange: (value: string) => void;
  onClose: () => void;
  onCreateSnapshot: () => void;
  onLoadSnapshot: (snapshot: SnapshotSummary) => void;
}) {
  void onTitleChange;
  void onDescriptionChange;

  const title = mode === "save"
    ? "保存当前世界线"
    : mode === "load"
      ? "读取存档"
      : mode === "tree"
        ? "世界树"
        : "当前状态";
  const description = mode === "save"
    ? "保存当前剧情、状态图谱、记忆和分支上下文。"
    : mode === "load"
      ? "读档会从该存档开启一条新时间线，不覆盖已有世界线。"
      : mode === "tree"
        ? "查看这条时间线上曾经做出的选择和剧情节点。"
        : "查看当前角色、地点、任务和关系图谱。状态会跟随当前世界线自动更新。";
  const panelWidth = mode === "tree"
    ? "max-w-[1120px]"
    : mode === "status"
      ? "max-w-[860px]"
      : "max-w-[980px]";

  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-black/20 backdrop-blur-sm">
      <button type="button" className="flex-1 cursor-default" aria-label="关闭存档面板" onClick={onClose} />
      <aside className={`flex h-full w-full ${panelWidth} flex-col border-l border-[var(--glass-border)] bg-[var(--sidebar-bg)] shadow-2xl backdrop-blur-2xl`}>
        <div className="flex shrink-0 items-start justify-between border-b border-[var(--glass-border)] px-5 py-4">
          <div>
            <div className="text-base font-semibold text-[var(--text-primary)]">{title}</div>
            <p className="mt-1 text-xs leading-5 text-[var(--text-muted)]">{description}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-full px-2 py-1 text-sm text-[var(--text-muted)] transition hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
          >
            关闭
          </button>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          {mode === "save" ? (
            <ArchiveSaveGrid
              snapshots={snapshots}
              timelineNodes={timelineNodes}
              saveTitle={saveTitle}
              saveDescription={saveDescription}
              isSubmitting={isSubmitting}
              onCreateSnapshot={onCreateSnapshot}
            />
          ) : null}

          {mode === "load" ? (
            <ArchiveSnapshotList
              snapshots={snapshots}
              timelineNodes={timelineNodes}
              isSubmitting={isSubmitting}
              actionLabel="开启新时间线"
              emptyText="暂无存档。先在剧情页点击「存档」保存当前进度。"
              onAction={onLoadSnapshot}
            />
          ) : null}

          {mode === "tree" ? (
            <WorldTreeView
              snapshots={snapshots}
              branches={branches}
              timelineNodes={timelineNodes}
              isSubmitting={isSubmitting}
              onLoadSnapshot={onLoadSnapshot}
            />
          ) : null}

          {mode === "status" ? (
            <PlayStateView
              actorStatus={actorStatus}
              actorStatusMessage={actorStatusMessage}
              stateGraph={stateGraph}
              stateGraphMessage={stateGraphMessage}
            />
          ) : null}
        </div>
      </aside>
    </div>
  );
}

function ArchiveSaveGrid({
  snapshots,
  timelineNodes,
  saveTitle,
  saveDescription,
  isSubmitting,
  onCreateSnapshot,
}: {
  snapshots: SnapshotSummary[];
  timelineNodes: NarrativeNodeSummary[];
  saveTitle: string;
  saveDescription: string;
  isSubmitting: boolean;
  onCreateSnapshot: () => void;
}) {
  const latestNode = timelineNodes[0] ?? null;
  const scene = latestNode?.currentScene ?? saveTitle.split("/")[0]?.trim() ?? "当前场景";
  const excerpt = saveDescription || latestNode?.prosePreview || "将当前剧情、状态图谱、记忆和世界线冻结到一个新槽位。";

  return (
    <div className="space-y-5">
      <button
        type="button"
        disabled={isSubmitting || !saveTitle.trim()}
        onClick={onCreateSnapshot}
        className="group grid w-full grid-cols-[180px_1fr_auto] gap-4 rounded-[28px] border border-[var(--glass-border)] bg-[var(--card-bg)] p-4 text-left shadow-[0_22px_60px_rgba(0,0,0,0.12)] transition hover:-translate-y-0.5 hover:border-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-60"
      >
        <ArchiveSlotThumbnail label="NOW" scene={scene} active />
        <div className="min-w-0 py-1">
          <div className="flex items-center gap-2 text-xs uppercase tracking-[0.24em] text-[var(--text-faint)]">
            <span>New Save</span>
            <span className="h-px flex-1 bg-[var(--glass-border)]" />
          </div>
          <div className="mt-3 truncate text-xl font-semibold text-[var(--text-primary)]">{saveTitle || "当前进度"}</div>
          <p className="mt-3 line-clamp-3 text-sm leading-6 text-[var(--text-secondary)]">{excerpt}</p>
          <div className="mt-4 text-xs text-[var(--text-muted)]">
            保存会冻结当前节点、状态图谱、记忆和分支上下文。
          </div>
        </div>
        <div className="flex h-full items-center">
          <span className="rounded-full bg-[var(--control-active-bg)] px-4 py-2 text-xs font-semibold text-[var(--control-active-text)] shadow-sm">
            {isSubmitting ? "保存中" : "写入新槽"}
          </span>
        </div>
      </button>

      <div>
        <div className="mb-3 flex items-end justify-between gap-3">
          <div>
            <div className="text-sm font-semibold text-[var(--text-primary)]">已有存档</div>
            <div className="mt-1 text-xs text-[var(--text-muted)]">像 Galgame 一样从槽位辨认进度，不再填写表单。</div>
          </div>
          <div className="text-xs text-[var(--text-faint)]">{snapshots.length} slots</div>
        </div>
        <ArchiveSnapshotList
          snapshots={snapshots}
          timelineNodes={timelineNodes}
          isSubmitting={isSubmitting}
          actionLabel="从此读档"
          emptyText="还没有存档。点击上方「写入新槽」保存当前进度。"
          onAction={() => undefined}
          readOnly
        />
      </div>
    </div>
  );
}

function ArchiveSnapshotList({
  snapshots,
  timelineNodes,
  isSubmitting,
  actionLabel,
  emptyText,
  onAction,
  readOnly = false,
}: {
  snapshots: SnapshotSummary[];
  timelineNodes: NarrativeNodeSummary[];
  isSubmitting: boolean;
  actionLabel: string;
  emptyText: string;
  onAction: (snapshot: SnapshotSummary) => void;
  readOnly?: boolean;
}) {
  const nodesById = useMemo(() => {
    const map = new Map<number, NarrativeNodeSummary>();
    for (const node of timelineNodes) map.set(node.id, node);
    return map;
  }, [timelineNodes]);
  const slotCount = Math.max(8, snapshots.length + (snapshots.length % 2 === 0 ? 0 : 1));
  const slots = Array.from({ length: slotCount }, (_, index) => snapshots[index] ?? null);

  return (
    <div className="grid gap-3 md:grid-cols-2">
      {slots.map((snapshot, index) => (
        snapshot ? (
          <ArchiveSlotCard
            key={snapshot.id}
            slotNumber={index + 1}
            snapshot={snapshot}
            sourceNode={snapshot.sourceNodeId ? nodesById.get(snapshot.sourceNodeId) ?? null : null}
            isSubmitting={isSubmitting}
            actionLabel={actionLabel}
            onAction={onAction}
            readOnly={readOnly}
          />
        ) : (
          <ArchiveEmptySlot key={`empty-${index}`} slotNumber={index + 1} emptyText={emptyText} />
        )
      ))}
    </div>
  );
}

function ArchiveSlotCard({
  slotNumber,
  snapshot,
  sourceNode,
  isSubmitting,
  actionLabel,
  onAction,
  readOnly,
}: {
  slotNumber: number;
  snapshot: SnapshotSummary;
  sourceNode: NarrativeNodeSummary | null;
  isSubmitting: boolean;
  actionLabel: string;
  onAction: (snapshot: SnapshotSummary) => void;
  readOnly: boolean;
}) {
  const scene = sourceNode?.currentScene ?? snapshot.title;
  const excerpt = snapshot.description || sourceNode?.prosePreview || sourceNode?.selectedChoice || sourceNode?.inputText || "这个槽位保存了当时的世界状态。";
  const action = sourceNode?.selectedChoice ?? sourceNode?.inputText ?? null;

  return (
    <article className="group grid min-h-[154px] grid-cols-[132px_1fr] gap-3 rounded-[24px] border border-[var(--glass-border)] bg-[var(--card-bg)] p-3 shadow-sm transition hover:-translate-y-0.5 hover:border-[var(--text-primary)] hover:shadow-[0_18px_50px_rgba(0,0,0,0.12)]">
      <ArchiveSlotThumbnail label={slotNumber.toString().padStart(2, "0")} scene={scene} />
      <div className="flex min-w-0 flex-col">
        <div className="flex items-center justify-between gap-3">
          <div className="truncate text-sm font-semibold text-[var(--text-primary)]">{scene}</div>
          <div className="shrink-0 text-[10px] uppercase tracking-[0.18em] text-[var(--text-faint)]">Slot {slotNumber}</div>
        </div>
        <div className="mt-1 text-xs text-[var(--text-faint)]">
          {toLocalTime(snapshot.createdAt) || "未知时间"} / 节点 {snapshot.sourceNodeId ?? "—"}
        </div>
        {action ? (
          <div className="mt-2 truncate rounded-full border border-[var(--glass-border)] px-2 py-1 text-[11px] text-[var(--text-muted)]">
            {action}
          </div>
        ) : null}
        <p className="mt-2 line-clamp-2 text-xs leading-5 text-[var(--text-secondary)]">{excerpt}</p>
        <div className="mt-auto flex items-center justify-between gap-3 pt-3">
          <div className="text-[11px] text-[var(--text-faint)]">分支 {snapshot.branchId}</div>
          {readOnly ? (
            <span className="rounded-full border border-[var(--glass-border)] px-3 py-1 text-xs text-[var(--text-muted)]">已保存</span>
          ) : (
            <SecondaryButton disabled={isSubmitting} onClick={() => onAction(snapshot)}>
              {actionLabel}
            </SecondaryButton>
          )}
        </div>
      </div>
    </article>
  );
}

function ArchiveEmptySlot({ slotNumber, emptyText }: { slotNumber: number; emptyText: string }) {
  return (
    <div className="grid min-h-[154px] grid-cols-[132px_1fr] gap-3 rounded-[24px] border border-dashed border-[var(--glass-border)] bg-[var(--control-bg)]/60 p-3 opacity-80">
      <ArchiveSlotThumbnail label={slotNumber.toString().padStart(2, "0")} scene="NO DATA" empty />
      <div className="flex min-w-0 flex-col justify-center">
        <div className="text-sm font-semibold text-[var(--text-muted)]">空槽位</div>
        <p className="mt-2 line-clamp-2 text-xs leading-5 text-[var(--text-faint)]">{emptyText}</p>
      </div>
    </div>
  );
}

function ArchiveSlotThumbnail({ label, scene, active = false, empty = false }: { label: string; scene: string; active?: boolean; empty?: boolean }) {
  return (
    <div className={`relative flex h-full min-h-[126px] overflow-hidden rounded-[18px] border border-[var(--glass-border)] ${empty ? "bg-[var(--app-bg)]" : "bg-[var(--control-bg)]"}`}>
      <div className="absolute inset-0 opacity-70" style={{
        background: empty
          ? "repeating-linear-gradient(135deg, transparent 0 10px, rgba(128,128,128,0.08) 10px 20px)"
          : "linear-gradient(135deg, rgba(255,255,255,0.22), transparent 45%), radial-gradient(circle at 20% 15%, rgba(255,255,255,0.28), transparent 34%)",
      }} />
      <div className="relative flex w-full flex-col justify-between p-3">
        <div className="flex items-center justify-between">
          <span className={`rounded-full px-2 py-1 text-[10px] font-semibold tracking-[0.18em] ${active ? "bg-[var(--control-active-bg)] text-[var(--control-active-text)]" : "bg-[var(--card-bg)] text-[var(--text-muted)]"}`}>
            {label}
          </span>
          {empty ? <span className="text-[10px] text-[var(--text-faint)]">empty</span> : null}
        </div>
        <div>
          <div className="line-clamp-2 text-xs font-semibold text-[var(--text-primary)]">{scene}</div>
          <div className="mt-2 h-1 w-12 rounded-full bg-[var(--glass-border)]" />
        </div>
      </div>
    </div>
  );
}

function WorldTreeView({
  snapshots,
  branches,
  timelineNodes,
  isSubmitting,
  onLoadSnapshot,
}: {
  snapshots: SnapshotSummary[];
  branches: BranchSummary[];
  timelineNodes: NarrativeNodeSummary[];
  isSubmitting: boolean;
  onLoadSnapshot: (snapshot: SnapshotSummary) => void;
}) {
  const snapshotsByNode = useMemo(() => {
    const map = new Map<number, SnapshotSummary[]>();
    for (const snapshot of snapshots) {
      if (!snapshot.sourceNodeId) continue;
      map.set(snapshot.sourceNodeId, [...(map.get(snapshot.sourceNodeId) ?? []), snapshot]);
    }
    return map;
  }, [snapshots]);
  const mapRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{ isDragging: boolean; startX: number; scrollLeft: number }>({
    isDragging: false,
    startX: 0,
    scrollLeft: 0,
  });

  useEffect(() => {
    const el = mapRef.current;
    if (!el) return;
    el.scrollTo({ left: el.scrollWidth, behavior: "smooth" });
  }, [timelineNodes.length]);

  function handleMapPointerDown(event: PointerEvent<HTMLDivElement>) {
    if ((event.target as HTMLElement).closest("button")) return;
    const el = mapRef.current;
    if (!el) return;
    dragRef.current = {
      isDragging: true,
      startX: event.clientX,
      scrollLeft: el.scrollLeft,
    };
    el.setPointerCapture(event.pointerId);
  }

  function handleMapPointerMove(event: PointerEvent<HTMLDivElement>) {
    if (!dragRef.current.isDragging || !mapRef.current) return;
    const delta = event.clientX - dragRef.current.startX;
    mapRef.current.scrollLeft = dragRef.current.scrollLeft - delta;
  }

  function handleMapPointerEnd(event: PointerEvent<HTMLDivElement>) {
    if (mapRef.current?.hasPointerCapture(event.pointerId)) {
      mapRef.current.releasePointerCapture(event.pointerId);
    }
    dragRef.current.isDragging = false;
  }

  const branchRows = useMemo(() => {
    const nodesByBranch = new Map<number, NarrativeNodeSummary[]>();
    for (const node of timelineNodes) {
      if (!node.branchId) continue;
      nodesByBranch.set(node.branchId, [...(nodesByBranch.get(node.branchId) ?? []), node]);
    }

    const rows = branches
      .map((branch) => ({
        branch,
        nodes: nodesByBranch.get(branch.id) ?? [],
      }))
      .filter((row) => row.nodes.length > 0);

    const knownBranchIds = new Set(branches.map((branch) => branch.id));
    for (const [branchId, nodes] of nodesByBranch) {
      if (knownBranchIds.has(branchId)) continue;
      rows.push({
        branch: {
          id: branchId,
          worldbookId: nodes[0]?.worldbookId ?? 0,
          key: `branch-${branchId}`,
          name: `时间线 ${branchId}`,
          sourceSnapshotId: null,
          headNodeId: nodes.at(-1)?.id ?? null,
          createdAt: null,
        },
        nodes,
      });
    }

    return rows;
  }, [branches, timelineNodes]);

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between gap-3">
        <div className="min-w-0">
          <div className="truncate text-sm font-semibold text-[var(--text-primary)]">
            世界树
          </div>
          <div className="mt-0.5 text-[11px] text-[var(--text-faint)]">
            {branchRows.length} 分支 / {timelineNodes.length} 节点 / {snapshots.length} 存档 / 拖动地图移动
          </div>
        </div>
        <div className="rounded-full border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-1 text-[11px] text-[var(--text-muted)]">
          ← 过去　现在 →
        </div>
      </div>

      {branchRows.length === 0 ? (
        <EmptyState text="暂无剧情节点" />
      ) : (
        <div
          ref={mapRef}
          className="world-tree-map h-[520px] cursor-grab overflow-auto rounded-3xl border border-[var(--glass-border)] bg-[var(--control-bg)] p-6 active:cursor-grabbing"
          onPointerDown={handleMapPointerDown}
          onPointerMove={handleMapPointerMove}
          onPointerUp={handleMapPointerEnd}
          onPointerCancel={handleMapPointerEnd}
          onPointerLeave={handleMapPointerEnd}
        >
          <div className="min-w-max space-y-12 px-8 py-8">
            {branchRows.map((row) => (
              <div key={row.branch.id} className="grid grid-cols-[160px_minmax(0,1fr)] gap-8">
                <div className="sticky left-6 z-20 h-fit rounded-2xl border border-[var(--glass-border)] bg-[var(--sidebar-bg)] p-3 shadow-sm backdrop-blur-xl">
                  <div className="truncate text-sm font-semibold text-[var(--text-primary)]">{row.branch.name}</div>
                  <div className="mt-1 text-[11px] text-[var(--text-faint)]">
                    {row.nodes.length} 节点{row.branch.sourceSnapshotId ? ` / 源存档 ${row.branch.sourceSnapshotId}` : ""}
                  </div>
                </div>

                <div className="relative flex items-start gap-14 pb-6 pt-2">
                  <div className="absolute left-0 right-0 top-[17px] h-px bg-[var(--glass-border)]" />
                  {row.nodes.map((node, index) => {
                    const nodeSnapshots = snapshotsByNode.get(node.id) ?? [];
                    const action = node.selectedChoice ?? node.inputText ?? "开场";
                    const isHead = row.branch.headNodeId === node.id || index === row.nodes.length - 1;
                    return (
                      <div key={node.id} className="relative z-10 flex w-52 shrink-0 flex-col items-center">
                        <div className={`h-4 w-4 rounded-full border shadow-sm ${
                          isHead
                            ? "border-[var(--text-primary)] bg-[var(--text-primary)] ring-4 ring-[var(--glass-border)]"
                            : nodeSnapshots.length > 0
                              ? "border-[var(--text-primary)] bg-[var(--card-bg)]"
                              : "border-[var(--glass-border)] bg-[var(--card-bg)]"
                        }`} />
                        <div className={`mt-4 w-full rounded-2xl border p-3 shadow-sm backdrop-blur-xl ${
                          isHead
                            ? "border-[var(--text-primary)] bg-[var(--card-bg)]"
                            : "border-[var(--glass-border)] bg-[var(--card-bg)]"
                        }`}>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[11px] font-semibold text-[var(--text-faint)]">#{index + 1}</span>
                            <span className="truncate text-[11px] text-[var(--text-faint)]">{toLocalTime(node.createdAt).slice(5, 16) || "—"}</span>
                          </div>
                          <div className="mt-2 truncate text-sm font-semibold text-[var(--text-primary)]">
                            {node.currentScene ?? "未知场景"}
                          </div>
                          <div className="mt-2 line-clamp-2 min-h-10 text-xs leading-5 text-[var(--text-muted)]">
                            {action}
                          </div>
                          {nodeSnapshots.length > 0 ? (
                            <div className="mt-3 flex flex-wrap gap-1.5">
                              {nodeSnapshots.map((snapshot) => (
                                <button
                                  key={snapshot.id}
                                  type="button"
                                  disabled={isSubmitting}
                                  onClick={() => onLoadSnapshot(snapshot)}
                                  title={snapshot.title}
                                  className="rounded-full border border-[var(--glass-border)] bg-[var(--control-bg)] px-2 py-0.5 text-[10px] font-medium text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] disabled:opacity-50"
                                >
                                  存档
                                </button>
                              ))}
                            </div>
                          ) : null}
                        </div>
                        {nodeSnapshots.length > 0 ? (
                          <div className="absolute top-[132px] h-10 w-px bg-[var(--glass-border)]" />
                        ) : null}
                      </div>
                    );
                  })}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

function PlayStateView({
  actorStatus,
  actorStatusMessage,
  stateGraph,
  stateGraphMessage,
}: {
  actorStatus: Record<string, unknown> | null;
  actorStatusMessage: string;
  stateGraph: SimulationStateGraph | null;
  stateGraphMessage: string;
}) {
  const statusEntries = useMemo(() => Object.entries(actorStatus ?? {}).filter(([, value]) => value !== null && value !== undefined), [actorStatus]);
  const coreIdentityKeys = ["name", "role", "species", "bodyForm", "currentForm", "desiredForm"];
  const coreIdentity = statusEntries.filter(([key]) => coreIdentityKeys.includes(key));
  const otherStatus = statusEntries.filter(([key]) => !coreIdentityKeys.includes(key) && key !== "items");
  const items = Array.isArray(actorStatus?.items) ? actorStatus.items : [];

  return (
    <div className="space-y-5">
      <Card>
        <div className="flex items-center justify-between gap-3">
          <div>
            <CardLabel>主控角色状态</CardLabel>
            <p className="mt-1 text-xs text-[var(--text-muted)]">每轮剧情推进后自动刷新。</p>
          </div>
          <span className="rounded-full border border-emerald-200 bg-emerald-50 px-3 py-1 text-[11px] font-medium text-emerald-700">
            实时状态
          </span>
        </div>

        {!actorStatus ? (
          <div className="mt-4">
            <EmptyState text={actorStatusMessage || "角色状态暂未生成。"} />
          </div>
        ) : (
          <div className="mt-4 grid gap-4 lg:grid-cols-[240px_minmax(0,1fr)]">
            <div className="rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)] p-4">
              <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--nav-active-bg)] text-2xl">
                🧑
              </div>
              <div className="mt-3 text-lg font-semibold text-[var(--text-primary)]">
                {formatStatusValue(actorStatus.name) || "主控角色"}
              </div>
              <div className="mt-1 text-xs text-[var(--text-muted)]">
                {formatStatusValue(actorStatus.role) || "局中人"}
              </div>
              {coreIdentity.length > 0 ? (
                <div className="mt-4 space-y-2">
                  {coreIdentity.map(([key, value]) => (
                    <div key={key} className="flex items-center justify-between gap-3 text-xs">
                      <span className="text-[var(--text-faint)]">{key}</span>
                      <span className="max-w-[8rem] truncate font-medium text-[var(--text-primary)]">{formatStatusValue(value)}</span>
                    </div>
                  ))}
                </div>
              ) : null}
            </div>

            <div className="space-y-4">
              {otherStatus.length > 0 ? (
                <div className="grid gap-2 sm:grid-cols-2">
                  {otherStatus.map(([key, value]) => (
                    <div key={key} className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2">
                      <div className="text-[11px] text-[var(--text-faint)]">{key}</div>
                      <div className="mt-1 whitespace-pre-wrap text-sm font-medium text-[var(--text-primary)]">{formatStatusValue(value)}</div>
                    </div>
                  ))}
                </div>
              ) : (
                <EmptyState text="暂无额外状态字段。" />
              )}

              {items.length > 0 ? (
                <div>
                  <div className="mb-2 text-xs font-semibold uppercase tracking-wider text-[var(--text-faint)]">物品</div>
                  <div className="grid gap-2 sm:grid-cols-2">
                    {items.map((item, index) => (
                      <div key={`item-${index}`} className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)]">
                        {formatStatusValue(item)}
                      </div>
                    ))}
                  </div>
                </div>
              ) : null}
            </div>
          </div>
        )}
      </Card>

      <div>
        {!stateGraph ? (
          <Card>
            <EmptyState text={stateGraphMessage || "状态图谱暂未生成。"} />
          </Card>
        ) : stateGraph.entities.length === 0 ? (
          <Card>
            <EmptyState text="当前世界线还没有交互实体。继续推进剧情后会逐步生成地点、人物、任务和关系。" />
          </Card>
        ) : (
          <RelationGraphVisualization graph={stateGraph} />
        )}
      </div>
    </div>
  );
}

// ─── World Creation Panel ───

function WorldCreationPanel({
  worldbooks,
  reloadDashboard,
  onEnterWorld,
  worldChatMessages,
  setWorldChatMessages,
  worldChatDraft,
  setWorldChatDraft,
  worldChatReady,
  setWorldChatReady,
}: {
  worldbooks: WorldbookVersionSummary[];
  reloadDashboard: () => Promise<void>;
  onEnterWorld: (worldbookId: number) => void;
  worldChatMessages: WorldbuildingDialogueMessage[];
  setWorldChatMessages: Dispatch<SetStateAction<WorldbuildingDialogueMessage[]>>;
  worldChatDraft: string | null;
  setWorldChatDraft: Dispatch<SetStateAction<string | null>>;
  worldChatReady: boolean;
  setWorldChatReady: Dispatch<SetStateAction<boolean>>;
}) {
  const [chatInput, setChatInput] = useState("");
  const [streamingText, setStreamingText] = useState("");
  const [runtimeBootstrapStatus, setRuntimeBootstrapStatus] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const chatEndRef = useRef<HTMLDivElement>(null);
  const rawStreamRef = useRef("");
  const worldStreamFlushTimerRef = useRef<number | null>(null);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [worldChatMessages, streamingText]);

  async function handleSendChat() {
    const trimmed = chatInput.trim();
    if (!trimmed) return;

    setIsSubmitting(true);
    setMessage(null);
    setStreamingText("");
    rawStreamRef.current = "";
    clearStreamingTimer(worldStreamFlushTimerRef);
    setChatInput("");

    setWorldChatMessages((current) => [
      ...current,
      { role: "user", content: trimmed },
    ]);

    const requestId = `world-chat-${Date.now()}`;
    const eventName = `world-chat-progress-${requestId}`;

    try {
      const unlisten = await listen<StreamProgress>(eventName, (event) => {
        const payload = event.payload;
        if (payload.stage === "chunk" && payload.chunk) {
          rawStreamRef.current += payload.chunk;
          scheduleStreamingUpdate(worldStreamFlushTimerRef, () => {
            const { text } = extractAssistantReplyFromStream(rawStreamRef.current);
            setStreamingText(text);
          });
        } else if (payload.stage === "done" && payload.content) {
          clearStreamingTimer(worldStreamFlushTimerRef);
          try {
            const turn: WorldbuildingDialogueTurn = JSON.parse(payload.content);
            setWorldChatMessages((current) => [
              ...current,
              { role: "assistant", content: turn.assistantReply },
            ]);
            setWorldChatDraft(JSON.stringify(turn.worldDraft, null, 2));
            setWorldChatReady(turn.readyToCreate);
          } catch {
            setWorldChatMessages((current) => [
              ...current,
              { role: "assistant", content: payload.content ?? "" },
            ]);
          }
          rawStreamRef.current = "";
          setStreamingText("");
          setIsSubmitting(false);
          unlisten();
        } else if (payload.stage === "error") {
          setMessage(payload.error ?? "世界共创失败");
          clearStreamingTimer(worldStreamFlushTimerRef);
          rawStreamRef.current = "";
          setStreamingText("");
          setIsSubmitting(false);
          unlisten();
        }
      });

      await desktopApi.streamWorldbuildingDialogueTurn({
        history: worldChatMessages,
        userMessage: trimmed,
        currentDraftJson: worldChatDraft,
        requestId,
        progressEventName: eventName,
      });
    } catch (error) {
      setMessage(formatError("世界共创失败", error));
      clearStreamingTimer(worldStreamFlushTimerRef);
      rawStreamRef.current = "";
      setStreamingText("");
      setIsSubmitting(false);
    }
  }

  async function bootstrapWorldRuntime(worldbookVersionId: number) {
    const total = defaultWorldRuntimeModuleKeys.length;
    let completed = 0;

    const updateProgress = () => {
      completed++;
      setRuntimeBootstrapStatus(`⏳ 正在生成世界技能（${completed}/${total}），请耐心等待...`);
    };

    const concurrency = 2;
    setRuntimeBootstrapStatus(`⏳ 正在生成 ${total} 个世界技能（并发 ${concurrency}），请耐心等待...`);

    async function generateWithRetry(moduleKey: string) {
      try {
        await desktopApi.generateWorldSkillModule({ worldbookVersionId, moduleKey, force: true });
        updateProgress();
        return { moduleKey, ok: true as const };
      } catch (firstError) {
        console.warn(`世界技能 [${moduleKey}] 首次生成失败，正在重试...`, firstError);
        try {
          await desktopApi.generateWorldSkillModule({ worldbookVersionId, moduleKey, force: true });
          updateProgress();
          return { moduleKey, ok: true as const };
        } catch (retryError) {
          updateProgress();
          console.error(`世界技能 [${moduleKey}] 重试仍然失败:`, retryError);
          return { moduleKey, ok: false as const, error: retryError instanceof Error ? retryError.message : String(retryError) };
        }
      }
    }

    const generatedModules: string[] = [];
    const failedModules: string[] = [];
    const failedErrors: string[] = [];

    const results = await runLimited(defaultWorldRuntimeModuleKeys, concurrency, generateWithRetry);
    for (const value of results) {
      if (value.ok) {
        generatedModules.push(value.moduleKey);
      } else {
        failedModules.push(value.moduleKey);
        failedErrors.push(`${value.moduleKey}: ${"error" in value ? value.error : "未知错误"}`);
      }
    }
    setRuntimeBootstrapStatus(null);
    return { generatedModules, failedModules, failedErrors };
  }

  async function handleCreateWorld() {
    if (!worldChatDraft) {
      setMessage("还没有生成世界草案，无法创建。请继续和助手对话。");
      return;
    }
    setIsSubmitting(true);
    setMessage(null);
    try {
      const createdWorld = await desktopApi.createWorldbook({
        mode: "TEMPLATE_JSON",
        templateJson: worldChatDraft,
        worldName: null,
        worldSummary: null,
        worldTone: null,
        worldBackground: null,
        currentLocation: null,
        currentTask: null,
        playableActorName: null,
        playableActorRole: null,
        playableActorBiography: null,
        sourceBrief: worldChatMessages
          .filter((m) => m.role === "user")
          .map((m) => m.content)
          .join("\n"),
        genre: null,
        timeScale: null,
        geographyText: null,
        factionsText: null,
        rulesText: null,
        actorTagsText: null,
      });

      setRuntimeBootstrapStatus("正在初始化世界运行层...");
      const bootstrapResult = await bootstrapWorldRuntime(createdWorld.id);
      await reloadDashboard();

      setWorldChatMessages((current) => [
        ...current,
        {
          role: "assistant",
          content: bootstrapResult.failedModules.length > 0
            ? `世界已创建！已生成 ${bootstrapResult.generatedModules.length} 个世界技能（失败：${bootstrapResult.failedModules.join("、")}）。\n错误详情：\n${bootstrapResult.failedErrors.join("\n")}\n正在跳转到剧情...`
            : `世界已创建，${bootstrapResult.generatedModules.length} 个世界技能全部就绪。正在跳转到剧情...`,
        },
      ]);

      setTimeout(() => onEnterWorld(createdWorld.worldbookId), 1500);
    } catch (error) {
      const msg = formatError("创建世界失败", error);
      setMessage(msg);
      setWorldChatMessages((current) => [
        ...current,
        { role: "assistant", content: msg },
      ]);
    } finally {
      setIsSubmitting(false);
    }
  }

  const visibleMessages: WorldbuildingDialogueMessage[] = worldChatMessages.length > 0
    ? worldChatMessages
    : [{ role: "assistant", content: "你好！告诉我你想构建什么样的世界——题材、氛围、主角、冲突，随便聊。我会一步步帮你把世界搭起来，准备好了就可以直接开始游玩。" }];
  const inputLocked = isSubmitting || Boolean(runtimeBootstrapStatus);

  return (
    <div className="flex h-full min-h-0 flex-col">

      {message ? <div className="px-4 pt-3"><Notice text={message} /></div> : null}

      {/* 聊天消息区 */}
      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4 pb-28">
        <div className="mx-auto max-w-2xl space-y-4">
          {visibleMessages.map((msg, index) => (
            <DialogueBubble
              key={`world-chat-${index}`}
              role={msg.role === "user" ? "user" : "assistant"}
              title={msg.role === "user" ? "你" : "世界构建助手"}
            >
              {msg.content}
            </DialogueBubble>
          ))}
          {streamingText ? (
            <DialogueBubble role="assistant" title="世界构建助手">
              {streamingText}
              <LoadingDots label="正在生成中，请等待，暂时不能继续输入" />
            </DialogueBubble>
          ) : null}
          {inputLocked && !streamingText ? (
            <LoadingBanner text={runtimeBootstrapStatus ?? "⏳ 正在思考中，请等待..."} />
          ) : null}
          {worldChatReady && worldChatDraft && !isSubmitting ? (
            <div className="flex justify-center py-2">
              <button
                type="button"
                className="rounded-2xl bg-emerald-600 px-8 py-3 text-sm font-medium text-white shadow-md transition hover:bg-emerald-700 active:scale-[0.98]"
                onClick={() => void handleCreateWorld()}
              >
                创建世界并开始游玩
              </button>
            </div>
          ) : null}
          <div ref={chatEndRef} />
        </div>
      </div>

      {/* 输入区 */}
      <div className="shrink-0 border-t border-[var(--glass-border)] bg-[var(--topbar-bg)] px-4 py-3 shadow-[0_-18px_45px_rgba(15,23,42,0.06)] backdrop-blur-xl">
        <div className="mx-auto max-w-2xl">
          {inputLocked ? (
            <div className="mb-2 rounded-2xl border border-amber-200 bg-amber-50 px-4 py-3 text-sm font-medium text-amber-800">
              {runtimeBootstrapStatus ?? "世界构建助手正在生成回复，请等待当前回复完成后再继续输入。"}
            </div>
          ) : null}
        </div>
        <div className="mx-auto flex max-w-2xl gap-2">
          <textarea
            className="flex-1 resize-none rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3 text-sm text-[var(--text-primary)] placeholder:text-[var(--text-faint)] shadow-sm outline-none transition focus:border-indigo-300 focus:ring-2 focus:ring-indigo-100 disabled:cursor-not-allowed disabled:opacity-60"
            rows={2}
            placeholder={inputLocked ? "正在生成中，请等待..." : "描述你想要的世界..."}
            value={chatInput}
            onChange={(e) => setChatInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                if (!inputLocked) {
                  void handleSendChat();
                }
              }
            }}
            disabled={inputLocked}
          />
          <button
            type="button"
            className="self-end rounded-2xl bg-indigo-600 px-5 py-3 text-sm font-medium text-white shadow-sm transition hover:bg-indigo-700 active:scale-[0.98] disabled:opacity-50"
            disabled={inputLocked || !chatInput.trim()}
            onClick={() => void handleSendChat()}
          >
            {inputLocked ? "生成中" : "发送"}
          </button>
        </div>
      </div>
    </div>
  );
}


// ─── Graph Visualization ───

const ENTITY_ICON: Record<string, string> = {
  WORLD: "🌍",
  ACTOR: "🧑",
  LOCATION: "📍",
  TASK: "📋",
  EVENT: "⚡",
};
const ENTITY_COLOR: Record<string, { bg: string; border: string; text: string }> = {
  WORLD: { bg: "bg-purple-50", border: "border-purple-300", text: "text-purple-700" },
  ACTOR: { bg: "bg-blue-50", border: "border-blue-300", text: "text-blue-700" },
  LOCATION: { bg: "bg-emerald-50", border: "border-emerald-300", text: "text-emerald-700" },
  TASK: { bg: "bg-amber-50", border: "border-amber-300", text: "text-amber-700" },
};
const DEFAULT_COLOR = { bg: "bg-slate-50", border: "border-slate-300", text: "text-slate-700" };

function GraphVisualization({ graph }: { graph: SimulationStateGraph }) {
  const entities = graph.entities;
  const relations = graph.relations;

  // 按类型分组
  const grouped = useMemo(() => {
    const groups: Record<string, InteractiveEntitySummary[]> = {};
    for (const entity of entities) {
      const type = entity.entityType;
      if (!groups[type]) groups[type] = [];
      groups[type].push(entity);
    }
    return groups;
  }, [entities]);

  const typeOrder = ["WORLD", "ACTOR", "LOCATION", "TASK"];
  const orderedTypes = useMemo(() => {
    const known = typeOrder.filter((t) => grouped[t]);
    const unknown = Object.keys(grouped).filter((t) => !typeOrder.includes(t));
    return [...known, ...unknown];
  }, [grouped]);

  // 分配位置用于 SVG 连线
  const nodePositions = useMemo(() => {
    const positions: Record<number, { x: number; y: number }> = {};
    let yOffset = 0;
    for (const type of orderedTypes) {
      const items = grouped[type] ?? [];
      const colWidth = 200;
      const totalWidth = items.length * colWidth;
      const startX = Math.max(0, (800 - totalWidth) / 2);
      for (let i = 0; i < items.length; i++) {
        positions[items[i].id] = { x: startX + i * colWidth + colWidth / 2, y: yOffset + 40 };
      }
      yOffset += 100;
    }
    return { positions, totalHeight: yOffset };
  }, [orderedTypes, grouped]);

  const [hoveredEntity, setHoveredEntity] = useState<number | null>(null);

  // 高亮关联的 entity
  const relatedEntityIds = useMemo(() => {
    if (hoveredEntity === null) return new Set<number>();
    const ids = new Set<number>();
    for (const r of relations) {
      if (r.fromEntityId === hoveredEntity) ids.add(r.toEntityId);
      if (r.toEntityId === hoveredEntity) ids.add(r.fromEntityId);
    }
    return ids;
  }, [hoveredEntity, relations]);

  return (
    <div className="space-y-4">
      {/* SVG 连线图 */}
      <Card>
        <CardLabel>图谱视图</CardLabel>
        <div className="relative mt-3 overflow-x-auto">
          <svg
            width="100%"
            viewBox={`0 0 800 ${nodePositions.totalHeight || 100}`}
            className="min-h-[120px]"
            style={{ maxHeight: 400 }}
          >
            {relations.map((rel) => {
              const from = nodePositions.positions[rel.fromEntityId];
              const to = nodePositions.positions[rel.toEntityId];
              if (!from || !to) return null;
              const isHighlighted = hoveredEntity !== null &&
                (rel.fromEntityId === hoveredEntity || rel.toEntityId === hoveredEntity);
              const isActive = rel.status === "ACTIVE";
              return (
                <g key={rel.id}>
                  <line
                    x1={from.x} y1={from.y}
                    x2={to.x} y2={to.y}
                    stroke={isHighlighted ? "#6366f1" : isActive ? "#94a3b8" : "#e2e8f0"}
                    strokeWidth={isHighlighted ? 2.5 : 1.5}
                    strokeDasharray={isActive ? undefined : "4 4"}
                    markerEnd="url(#arrowhead)"
                  />
                  <text
                    x={(from.x + to.x) / 2}
                    y={(from.y + to.y) / 2 - 6}
                    textAnchor="middle"
                    fill={isHighlighted ? "#4f46e5" : "#94a3b8"}
                    fontSize={9}
                  >
                    {rel.relationType.replace(/_/g, " ")}
                  </text>
                </g>
              );
            })}
            <defs>
              <marker id="arrowhead" markerWidth="8" markerHeight="6" refX="8" refY="3" orient="auto">
                <polygon points="0 0, 8 3, 0 6" fill="#94a3b8" />
              </marker>
            </defs>
            {entities.map((entity) => {
              const pos = nodePositions.positions[entity.id];
              if (!pos) return null;
              const isHovered = hoveredEntity === entity.id;
              const isRelated = relatedEntityIds.has(entity.id);
              const icon = ENTITY_ICON[entity.entityType] ?? "📦";
              return (
                <g
                  key={entity.id}
                  onMouseEnter={() => setHoveredEntity(entity.id)}
                  onMouseLeave={() => setHoveredEntity(null)}
                  style={{ cursor: "pointer" }}
                >
                  <circle
                    cx={pos.x} cy={pos.y} r={isHovered ? 22 : 18}
                    fill={isHovered ? "#e0e7ff" : isRelated ? "#f0f4ff" : "#f8fafc"}
                    stroke={isHovered ? "#6366f1" : isRelated ? "#a5b4fc" : "#cbd5e1"}
                    strokeWidth={isHovered ? 2.5 : 1.5}
                  />
                  <text x={pos.x} y={pos.y + 4} textAnchor="middle" fontSize={14}>{icon}</text>
                  <text
                    x={pos.x} y={pos.y + 34}
                    textAnchor="middle" fontSize={10}
                    fill={isHovered ? "#312e81" : "#475569"}
                    fontWeight={isHovered ? "bold" : "normal"}
                  >
                    {entity.name.length > 12 ? `${entity.name.slice(0, 12)}…` : entity.name}
                  </text>
                </g>
              );
            })}
          </svg>
        </div>
      </Card>

      {/* 按类型分组的实体列表 */}
      {orderedTypes.map((type) => {
        const items = grouped[type] ?? [];
        const color = ENTITY_COLOR[type] ?? DEFAULT_COLOR;
        const icon = ENTITY_ICON[type] ?? "📦";
        return (
          <Card key={type}>
            <CardLabel>{icon} {type}</CardLabel>
            <div className="mt-3 grid gap-2 sm:grid-cols-2">
              {items.map((entity) => {
                const isActive = entity.status === "ACTIVE";
                return (
                  <div
                    key={entity.id}
                    className={`rounded-lg border p-3 ${color.bg} ${color.border} ${isActive ? "opacity-100" : "opacity-60"}`}
                  >
                    <div className={`text-sm font-medium ${color.text}`}>
                      {entity.name}
                    </div>
                    <div className="mt-1 text-[10px] text-slate-400">{entity.entityKey}</div>
                    {entity.status !== "ACTIVE" ? (
                      <span className="mt-1 inline-block rounded bg-slate-200 px-1.5 py-0.5 text-[10px] text-slate-500">{entity.status}</span>
                    ) : null}
                    {entity.summary ? (
                      <p className="mt-1.5 text-xs leading-relaxed text-slate-600">{entity.summary}</p>
                    ) : null}
                  </div>
                );
              })}
            </div>
          </Card>
        );
      })}

      {/* 关系列表 */}
      {relations.length > 0 ? (
        <Card>
          <CardLabel>关系连线</CardLabel>
          <div className="mt-3">
            <table className="w-full text-xs">
              <thead>
                <tr className="border-b border-slate-100 text-left text-slate-400">
                  <th className="pb-2 font-medium">起点</th>
                  <th className="pb-2 font-medium">关系</th>
                  <th className="pb-2 font-medium">终点</th>
                  <th className="pb-2 font-medium">状态</th>
                </tr>
              </thead>
              <tbody>
                {relations.map((rel) => {
                  const fromEntity = entities.find((e) => e.id === rel.fromEntityId);
                  const toEntity = entities.find((e) => e.id === rel.toEntityId);
                  const isActive = rel.status === "ACTIVE";
                  return (
                    <tr key={rel.id} className={`border-b border-slate-50 ${isActive ? "" : "opacity-50"}`}>
                      <td className="py-1.5 text-slate-700">{fromEntity?.name ?? `#${rel.fromEntityId}`}</td>
                      <td className="py-1.5 font-mono text-indigo-600">{rel.relationType.replace(/_/g, " ")}</td>
                      <td className="py-1.5 text-slate-700">{toEntity?.name ?? `#${rel.toEntityId}`}</td>
                      <td className="py-1.5">
                        <span className={`rounded px-1.5 py-0.5 ${isActive ? "bg-green-50 text-green-600" : "bg-slate-100 text-slate-400"}`}>
                          {rel.status}
                        </span>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Card>
      ) : null}
    </div>
  );
}

function RelationGraphVisualization({ graph }: { graph: SimulationStateGraph }) {
  const entities = graph.entities;
  const relations = graph.relations;
  const entityById = useMemo(() => new Map(entities.map((entity) => [entity.id, entity])), [entities]);
  const relationGroups = useMemo(() => {
    const groups = {
      actorActor: [] as InteractiveRelation[],
      actorLocation: [] as InteractiveRelation[],
      actorEvent: [] as InteractiveRelation[],
      other: [] as InteractiveRelation[],
    };

    for (const relation of relations) {
      const from = entityById.get(relation.fromEntityId);
      const to = entityById.get(relation.toEntityId);
      if (!from || !to) continue;

      const types = new Set([from.entityType, to.entityType]);
      if (from.entityType === "ACTOR" && to.entityType === "ACTOR") {
        groups.actorActor.push(relation);
      } else if (types.has("ACTOR") && types.has("LOCATION")) {
        groups.actorLocation.push(relation);
      } else if (types.has("ACTOR") && (types.has("TASK") || types.has("EVENT"))) {
        groups.actorEvent.push(relation);
      } else {
        groups.other.push(relation);
      }
    }

    return groups;
  }, [entityById, relations]);
  const actorCount = entities.filter((entity) => entity.entityType === "ACTOR").length;

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between gap-3">
          <CardLabel>关系视图</CardLabel>
          <div className="text-[11px] text-[var(--text-faint)]">
            {actorCount} 人物 / {relations.length} 关系
          </div>
        </div>
        <div className="mt-4 grid gap-3 md:grid-cols-2 xl:grid-cols-4">
          <RelationSummaryCard title="人物关系" value={relationGroups.actorActor.length} />
          <RelationSummaryCard title="人物-地点" value={relationGroups.actorLocation.length} />
          <RelationSummaryCard title="人物-事件" value={relationGroups.actorEvent.length} />
          <RelationSummaryCard title="其他" value={relationGroups.other.length} />
        </div>
      </Card>

      <RelationSection
        title="人物与人物"
        emptyText="暂无人物间关系"
        relations={relationGroups.actorActor}
        entityById={entityById}
      />
      <RelationSection
        title="人物与地点"
        emptyText="暂无人物地点关系"
        relations={relationGroups.actorLocation}
        entityById={entityById}
      />
      <RelationSection
        title="人物与事件/任务"
        emptyText="暂无人物事件关系"
        relations={relationGroups.actorEvent}
        entityById={entityById}
      />
      {relationGroups.other.length > 0 ? (
        <RelationSection
          title="其他关系"
          emptyText="暂无其他关系"
          relations={relationGroups.other}
          entityById={entityById}
        />
      ) : null}
    </div>
  );
}

function RelationSummaryCard({ title, value }: { title: string; value: number }) {
  return (
    <div className="rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3">
      <div className="text-[11px] text-[var(--text-faint)]">{title}</div>
      <div className="mt-1 text-2xl font-semibold text-[var(--text-primary)]">{value}</div>
    </div>
  );
}

function RelationSection({
  title,
  emptyText,
  relations,
  entityById,
}: {
  title: string;
  emptyText: string;
  relations: InteractiveRelation[];
  entityById: Map<number, InteractiveEntitySummary>;
}) {
  return (
    <Card>
      <div className="flex items-center justify-between">
        <CardLabel>{title}</CardLabel>
        <span className="text-[11px] text-[var(--text-faint)]">{relations.length}</span>
      </div>
      <div className="mt-3 grid gap-3 xl:grid-cols-2">
        {relations.length === 0 ? (
          <EmptyState text={emptyText} />
        ) : relations.map((relation) => {
          const from = entityById.get(relation.fromEntityId);
          const to = entityById.get(relation.toEntityId);
          if (!from || !to) return null;
          return <RelationEdgeCard key={relation.id} relation={relation} from={from} to={to} />;
        })}
      </div>
    </Card>
  );
}

function RelationEdgeCard({
  relation,
  from,
  to,
}: {
  relation: InteractiveRelation;
  from: InteractiveEntitySummary;
  to: InteractiveEntitySummary;
}) {
  const isActive = relation.status === "ACTIVE";
  return (
    <div className={`rounded-2xl border bg-[var(--control-bg)] p-3 ${isActive ? "border-[var(--glass-border)]" : "border-dashed border-[var(--glass-border)] opacity-60"}`}>
      <div className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2">
        <RelationEntityPill entity={from} />
        <div className="flex flex-col items-center">
          <span className="rounded-full border border-[var(--glass-border)] bg-[var(--card-bg)] px-2 py-1 text-[10px] font-medium text-[var(--text-muted)]">
            {formatRelationType(relation.relationType)}
          </span>
          <span className="mt-1 text-[10px] text-[var(--text-faint)]">{relation.status}</span>
        </div>
        <RelationEntityPill entity={to} />
      </div>
    </div>
  );
}

function RelationEntityPill({ entity }: { entity: InteractiveEntitySummary }) {
  const icon = ENTITY_ICON[entity.entityType] ?? "◌";
  return (
    <div className="min-w-0 rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-3 py-2">
      <div className="flex items-center gap-2">
        <span className="text-base">{icon}</span>
        <span className="truncate text-sm font-semibold text-[var(--text-primary)]">{entity.name}</span>
      </div>
      <div className="mt-1 truncate text-[10px] text-[var(--text-faint)]">{entity.entityType} / {entity.status}</div>
      {entity.summary ? (
        <div className="mt-1 line-clamp-2 text-[11px] leading-4 text-[var(--text-muted)]">{entity.summary}</div>
      ) : null}
    </div>
  );
}

function formatRelationType(value: string) {
  return value
    .replace(/^ACTOR_/, "")
    .replace(/_/g, " ")
    .toLowerCase();
}

// ─── State Machine Panel ───

function StateMachinePanel({
  worldbooks,
  branches,
  isLoading,
}: {
  worldbooks: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
}) {
  const [worldbookId, setWorldbookId] = useState<number>(worldbooks[0]?.id ?? 0);
  const [branchId, setBranchId] = useState<number | null>(null);
  const [graph, setGraph] = useState<SimulationStateGraph | null>(null);
  const [isFetching, setIsFetching] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (worldbooks.length > 0 && worldbookId === 0) {
      setWorldbookId(worldbooks[0]?.id ?? 0);
    }
  }, [worldbookId, worldbooks]);

  async function handleLoadGraph() {
    if (!worldbookId) {
      setMessage("请先选择世界。");
      return;
    }

    setIsFetching(true);
    setMessage(null);
    try {
      const nextGraph = await desktopApi.getSimulationStateGraph(worldbookId, branchId);
      setGraph(nextGraph);
    } catch (error) {
      setMessage(formatError("加载状态机图谱失败", error));
    } finally {
      setIsFetching(false);
    }
  }

  return (
    <div>
      <PageHeader title="交互状态机" description="查看人物、地点、任务等交互实体图谱与关系边。每轮剧情推进都会同步更新状态。" />

      <div className="mt-6 grid gap-6 xl:grid-cols-[340px_minmax(0,1fr)]">
        <Card>
          <CardLabel>查询图谱</CardLabel>
          <div className="mt-3 space-y-3">
            <FormSelect
              label="世界"
              value={worldbookId ? worldbookId.toString() : ""}
              options={worldbooks.map((wb) => ({
                value: wb.id.toString(),
                label: wb.worldbookName,
              }))}
              onChange={(value) => {
                setWorldbookId(Number(value) || 0);
                setBranchId(null);
              }}
            />
            <FormSelect
              label="分支"
              value={branchId?.toString() ?? ""}
              options={[
                { value: "", label: "当前活动分支" },
                ...branches
                  .filter((branch) => branch.worldbookId === worldbookId)
                  .map((branch) => ({
                    value: branch.id.toString(),
                    label: `${branch.key} / ${branch.name}`,
                  })),
              ]}
              onChange={(value) => setBranchId(value ? Number(value) : null)}
            />
            <PrimaryButton disabled={isFetching || !worldbookId} onClick={() => void handleLoadGraph()}>
              {isFetching ? "加载中..." : "读取图谱"}
            </PrimaryButton>
            {message ? <Notice text={message} /> : null}
          </div>
        </Card>

        <div className="space-y-4">
          {isLoading || isFetching ? (
            <Card><EmptyState text="正在加载..." /></Card>
          ) : !graph || graph.entities.length === 0 ? (
            <Card><EmptyState text="当前分支还没有交互实体。先推进剧情一轮。" /></Card>
          ) : (
            <RelationGraphVisualization graph={graph} />
          )}
        </div>
      </div>
    </div>
  );
}

// ─── Models Panel ───

function ModelsPanel({
  models,
  isLoading,
  reloadDashboard,
  startupNotice,
}: {
  models: ModelSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  startupNotice: string | null;
}) {
  const [draft, setDraft] = useState<SaveModelInput>(emptyModelDraft);
  const [message, setMessage] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  function loadModelIntoForm(model: ModelSummary) {
    setDraft({
      id: model.id,
      name: model.name,
      provider: model.provider,
      apiUrl: model.apiUrl,
      apiKey: null,
      accessKeyId: null,
      secretAccessKey: null,
      authType: model.authType,
      callMethod: model.callMethod,
      modelVersion: model.modelVersion,
      region: model.region,
      modelType: model.modelType,
      isActive: model.isActive,
    });
    setMessage(null);
  }

  async function handleSaveModel() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.saveModel(draft);
      setDraft(emptyModelDraft);
      setMessage(draft.id ? "模型已更新。" : "模型已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("保存模型失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleToggleModel(modelId: number) {
    try {
      await desktopApi.toggleModel(modelId);
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("切换模型状态失败", error));
    }
  }

  async function handleDeleteModel(modelId: number) {
    try {
      await desktopApi.deleteModel(modelId);
      if (draft.id === modelId) {
        setDraft(emptyModelDraft);
      }
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("删除模型失败", error));
    }
  }

  return (
    <div>
      <PageHeader title="模型配置" description="这里就是接入模型。为不同用途登记 API 地址、密钥和模型名，运行时会按用途选用。" />

      {startupNotice ? (
        <div className="mt-4 rounded-xl border border-sky-200 bg-sky-50 px-4 py-3 text-sm text-sky-700">
          {startupNotice}
        </div>
      ) : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-[400px_minmax(0,1fr)]">
        <Card>
          <div className="flex items-center justify-between">
            <CardLabel>{draft.id ? `编辑 #${draft.id}` : "创建模型"}</CardLabel>
            {draft.id ? (
              <button
                type="button"
                onClick={() => setDraft(emptyModelDraft)}
                className="text-xs text-indigo-600 hover:underline"
              >
                取消
              </button>
            ) : null}
          </div>
          <div className="mt-4 space-y-3">
            <FormInput label="模型名称" value={draft.name} onChange={(value) => updateDraft(setDraft, "name", value)} />
            <div className="grid gap-3 md:grid-cols-2">
              <FormSelect
                label="接入用途"
                value={draft.modelType}
                options={[
                  { value: "CHAT", label: "文本生成 / 剧情对话" },
                  { value: "EMBEDDING", label: "远程嵌入 / 高级替代" },
                ]}
                onChange={(value) => updateDraft(setDraft, "modelType", value)}
              />
              <FormInput label="Provider" value={draft.provider ?? ""} onChange={(value) => updateDraft(setDraft, "provider", emptyToNull(value))} />
            </div>
              <div className="rounded-lg bg-slate-50 px-3 py-2 text-[11px] leading-6 text-slate-500">
                {draft.modelType === "CHAT"
                  ? "文本生成模型：用于世界生成、剧情推进、技能生成、评测等会产出文字或结构化 JSON 的场景。"
                  : "远程嵌入模型：高级替代方案。默认情况下，向量检索会优先使用内置的 bge-small-zh-v1.5 本地中文小模型。"}
              </div>
            <FormInput label="API 地址" value={draft.apiUrl ?? ""} onChange={(value) => updateDraft(setDraft, "apiUrl", emptyToNull(value))} />
            <FormTextArea
              label="API Key"
              rows={3}
              value={draft.apiKey ?? ""}
              onChange={(value) => updateDraft(setDraft, "apiKey", emptyToNull(value))}
              helper="留空则不修改。"
            />
            <div className="grid gap-3 md:grid-cols-2">
              <FormInput label="Access Key ID" value={draft.accessKeyId ?? ""} onChange={(value) => updateDraft(setDraft, "accessKeyId", emptyToNull(value))} />
              <FormInput label="Secret Key" value={draft.secretAccessKey ?? ""} onChange={(value) => updateDraft(setDraft, "secretAccessKey", emptyToNull(value))} />
            </div>
            <div className="grid gap-3 md:grid-cols-2">
              <FormInput label="认证方式" value={draft.authType ?? ""} onChange={(value) => updateDraft(setDraft, "authType", emptyToNull(value))} />
              <FormInput label="调用方式" value={draft.callMethod ?? ""} onChange={(value) => updateDraft(setDraft, "callMethod", emptyToNull(value))} />
            </div>
            <div className="grid gap-3 md:grid-cols-2">
              <FormInput label="模型版本" value={draft.modelVersion ?? ""} onChange={(value) => updateDraft(setDraft, "modelVersion", emptyToNull(value))} />
              <FormInput label="区域" value={draft.region ?? ""} onChange={(value) => updateDraft(setDraft, "region", emptyToNull(value))} />
            </div>
            <FormCheckbox
              label="启用模型"
              checked={draft.isActive}
              onChange={(checked) => updateDraft(setDraft, "isActive", checked)}
            />
            <PrimaryButton disabled={isSubmitting} onClick={() => void handleSaveModel()}>
              {isSubmitting ? "保存中..." : draft.id ? "保存修改" : "创建模型"}
            </PrimaryButton>
            {message ? <Notice text={message} /> : null}
          </div>
        </Card>

        <Card>
          <CardLabel>模型列表</CardLabel>
          {isLoading ? (
            <EmptyState text="加载中..." />
          ) : models.length === 0 ? (
            <EmptyState text="还没有模型。" />
          ) : (
            <div className="mt-3 space-y-3">
              {models.map((model) => (
                <div key={model.id} className="rounded-xl border border-slate-100 bg-slate-50 p-4">
                  <div className="flex items-start justify-between">
                    <div>
                      <div className="font-medium text-slate-900">{model.name}</div>
                      <div className="mt-1 text-xs text-slate-500">
                        {model.provider || "—"} / {modelTypeLabel(model.modelType)} / {model.modelVersion || "—"}
                      </div>
                      <div className="mt-1 text-xs text-slate-400">
                        Key {model.hasApiKey ? "✓" : "✗"} / AK {model.hasAccessKeyId ? "✓" : "✗"}
                      </div>
                    </div>
                    <Tag tone={model.isActive ? "success" : "neutral"}>{model.isActive ? "启用" : "停用"}</Tag>
                  </div>
                  <div className="mt-3 flex flex-wrap gap-2">
                    <SecondaryButton onClick={() => loadModelIntoForm(model)}>编辑</SecondaryButton>
                    <SecondaryButton onClick={() => void handleToggleModel(model.id)}>
                      {model.isActive ? "停用" : "启用"}
                    </SecondaryButton>
                    <DangerButton onClick={() => void handleDeleteModel(model.id)}>删除</DangerButton>
                  </div>
                </div>
              ))}
            </div>
          )}
        </Card>
      </div>
    </div>
  );
}

// ─── Skills Panel ───

function SkillsPanel({
  skills,
  models,
  isLoading,
  reloadDashboard,
}: {
  skills: SkillSummary[];
  models: ModelSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [selectedTemplateId, setSelectedTemplateId] = useState<number | null>(null);
  const [selectedTemplate, setSelectedTemplate] = useState<SkillTemplateDetail | null>(null);
  const [isDetailLoading, setIsDetailLoading] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [templateDraft, setTemplateDraft] = useState<CreateSkillTemplateInput>(emptySkillTemplateDraft);
  const [versionDraft, setVersionDraft] = useState<CreateSkillVersionInput>(emptySkillVersionDraft);

  useEffect(() => {
    if (!selectedTemplateId) {
      setSelectedTemplate(null);
      return;
    }

    let cancelled = false;
    setIsDetailLoading(true);
    setMessage(null);

    void desktopApi
      .getSkillTemplateDetail(selectedTemplateId)
      .then((detail) => {
        if (cancelled) return;
        setSelectedTemplate(detail);
        setTemplateDraft({
          key: detail.key,
          name: detail.name,
          scope: detail.scope,
          description: detail.description,
          category: detail.category,
          selectedModelId: detail.selectedModelId,
        });
        setVersionDraft((current) => ({ ...current, templateId: detail.id }));
      })
      .catch((error) => {
        if (!cancelled) setMessage(formatError("读取技能详情失败", error));
      })
      .finally(() => {
        if (!cancelled) setIsDetailLoading(false);
      });

    return () => { cancelled = true; };
  }, [selectedTemplateId]);

  async function refreshSkillDetail(templateId: number) {
    const detail = await desktopApi.getSkillTemplateDetail(templateId);
    setSelectedTemplate(detail);
    setSelectedTemplateId(detail.id);
    setTemplateDraft({
      key: detail.key,
      name: detail.name,
      scope: detail.scope,
      description: detail.description,
      category: detail.category,
      selectedModelId: detail.selectedModelId,
    });
    setVersionDraft((current) => ({ ...current, templateId: detail.id }));
  }

  async function handleCreateTemplate() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.createSkillTemplate(templateDraft);
      setMessage("技能模板已创建。");
      setSelectedTemplateId(detail.id);
      setTemplateDraft(emptySkillTemplateDraft);
      await reloadDashboard();
      await refreshSkillDetail(detail.id);
    } catch (error) {
      setMessage(formatError("创建技能模板失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleUpdateTemplate() {
    if (!selectedTemplate) return;
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.updateSkillTemplate({
        templateId: selectedTemplate.id,
        name: templateDraft.name,
        scope: templateDraft.scope,
        description: templateDraft.description,
        category: templateDraft.category,
        selectedModelId: templateDraft.selectedModelId,
      } satisfies UpdateSkillTemplateInput);
      setMessage("技能模板已保存。");
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(formatError("更新失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateVersion() {
    if (!selectedTemplate) return;
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createSkillVersion({ ...versionDraft, templateId: selectedTemplate.id });
      setMessage("技能版本已创建。");
      setVersionDraft({ ...emptySkillVersionDraft, templateId: selectedTemplate.id });
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(formatError("创建版本失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handlePublishVersion(versionId: number) {
    if (!selectedTemplate) return;
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.publishSkillVersion(selectedTemplate.id, versionId);
      setMessage("技能版本已发布。");
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(formatError("发布失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div>
      <PageHeader title="平台技能" description="管理技能模板与版本。技能定义了 AI 如何生成、如何运行、如何评估。" />
      {message ? <div className="mt-4"><Notice text={message} /></div> : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-[360px_minmax(0,1fr)]">
        <div className="space-y-4">
          <Card>
            <CardLabel>创建技能模板</CardLabel>
            <div className="mt-3 space-y-3">
              <FormInput label="Key" value={templateDraft.key} onChange={(value) => setTemplateDraft((c) => ({ ...c, key: value }))} />
              <FormInput label="名称" value={templateDraft.name} onChange={(value) => setTemplateDraft((c) => ({ ...c, name: value }))} />
              <FormSelect
                label="Scope"
                value={templateDraft.scope}
                options={scopeOptions.map((s) => ({ value: s, label: s }))}
                onChange={(value) => setTemplateDraft((c) => ({ ...c, scope: value }))}
              />
              <FormSelect
                label="绑定模型"
                value={String(templateDraft.selectedModelId ?? "")}
                options={[
                  { value: "", label: "暂不绑定" },
                  ...models.map((m) => ({ value: String(m.id), label: m.name })),
                ]}
                onChange={(value) => setTemplateDraft((c) => ({ ...c, selectedModelId: value ? Number(value) : null }))}
              />
              <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateTemplate()}>
                创建模板
              </PrimaryButton>
            </div>
          </Card>

          <Card>
            <CardLabel>技能列表</CardLabel>
            {isLoading ? (
              <EmptyState text="加载中..." />
            ) : skills.length === 0 ? (
              <EmptyState text="还没有技能模板。" />
            ) : (
              <div className="mt-3 space-y-1">
                {skills.map((skill) => (
                  <button
                    key={skill.id}
                    type="button"
                    onClick={() => setSelectedTemplateId(skill.id)}
                    className={`w-full rounded-lg px-3 py-2 text-left text-sm transition ${
                      selectedTemplateId === skill.id
                        ? "bg-indigo-50 text-indigo-700"
                        : "text-slate-600 hover:bg-slate-50"
                    }`}
                  >
                    <div className="font-medium">{skill.name}</div>
                    <div className="text-xs text-slate-400">{skill.key} / {skill.scope}</div>
                  </button>
                ))}
              </div>
            )}
          </Card>
        </div>

        <div className="space-y-4">
          {selectedTemplate ? (
            <>
              <Card>
                <CardLabel>编辑模板 — {selectedTemplate.key}</CardLabel>
                <div className="mt-3 space-y-3">
                  <FormInput label="名称" value={templateDraft.name} onChange={(value) => setTemplateDraft((c) => ({ ...c, name: value }))} />
                  <FormSelect
                    label="Scope"
                    value={templateDraft.scope}
                    options={scopeOptions.map((s) => ({ value: s, label: s }))}
                    onChange={(value) => setTemplateDraft((c) => ({ ...c, scope: value }))}
                  />
                  <FormTextArea
                    label="描述"
                    rows={3}
                    value={templateDraft.description ?? ""}
                    onChange={(value) => setTemplateDraft((c) => ({ ...c, description: emptyToNull(value) }))}
                  />
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleUpdateTemplate()}>
                    保存修改
                  </SecondaryButton>
                </div>
              </Card>

              <Card>
                <CardLabel>创建新版本</CardLabel>
                <div className="mt-3 space-y-3">
                  <FormTextArea label="System Prompt" rows={4} value={versionDraft.systemPrompt ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, systemPrompt: emptyToNull(value) }))} />
                  <FormTextArea label="User Prompt" rows={4} value={versionDraft.userPrompt} onChange={(value) => setVersionDraft((c) => ({ ...c, userPrompt: value }))} />
                  <FormTextArea label="Output Schema" rows={3} value={versionDraft.outputSchema ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, outputSchema: emptyToNull(value) }))} />
                  <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateVersion()}>
                    创建版本
                  </PrimaryButton>
                </div>
              </Card>

              {selectedTemplate.versions.length > 0 ? (
                <Card>
                  <CardLabel>版本历史</CardLabel>
                  <div className="mt-3 space-y-2">
                    {selectedTemplate.versions.map((ver) => (
                      <div key={ver.id} className="flex items-center justify-between rounded-lg border border-slate-100 bg-slate-50 px-4 py-3">
                        <div>
                          <span className="font-mono text-sm text-slate-700">v{ver.version}</span>
                          <span className="ml-2 text-xs text-slate-400">{ver.updatedAt ?? ""}</span>
                        </div>
                        <div className="flex gap-2">
                          {ver.isPublished ? (
                            <Tag tone="success">已发布</Tag>
                          ) : (
                            <SecondaryButton onClick={() => void handlePublishVersion(ver.id)}>
                              发布
                            </SecondaryButton>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                </Card>
              ) : null}
            </>
          ) : (
            <Card className="flex items-center justify-center py-16">
              <div className="text-center text-sm text-slate-400">
                {isDetailLoading ? "加载中..." : "← 选择一个技能查看详情"}
              </div>
            </Card>
          )}
        </div>
      </div>
    </div>
  );
}

// ─── World Skills Panel ───

function WorldSkillsPanel({
  worldSkills,
  worldbookVersions,
  models,
  isLoading,
  reloadDashboard,
}: {
  worldSkills: WorldSkillSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  models: ModelSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [generateDraft, setGenerateDraft] = useState<GenerateWorldSkillInput>(emptyWorldSkillGenerateDraft);
  const [selectedModule, setSelectedModule] = useState<WorldSkillModuleDetail | null>(null);
  const [versionDraft, setVersionDraft] = useState<CreateWorldSkillVersionInput>(emptyWorldSkillVersionDraft);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  async function handleGenerateModule() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.generateWorldSkillModule(generateDraft);
      setSelectedModule(detail);
      setMessage("世界技能模块已生成并发布。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("生成失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateVersion() {
    if (!selectedModule) return;
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.createWorldSkillVersion({ ...versionDraft, moduleId: selectedModule.id });
      setSelectedModule(detail);
      setVersionDraft((current) => ({ ...emptyWorldSkillVersionDraft, moduleId: detail.id, selectedModelId: current.selectedModelId }));
      setMessage("新版本已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("创建版本失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handlePublishVersion(versionId: number) {
    if (!selectedModule) return;
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.publishWorldSkillVersion(selectedModule.id, versionId);
      setSelectedModule(detail);
      setMessage("版本已发布。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("发布失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleLoadModuleDetail(moduleId: number) {
    try {
      const detail = await desktopApi.getWorldSkillModuleDetail(moduleId);
      setSelectedModule(detail);
      setVersionDraft((current) => ({ ...current, moduleId: detail.id }));
    } catch (error) {
      setMessage(formatError("加载模块详情失败", error));
    }
  }

  return (
    <div>
      <PageHeader title="世界技能" description="管理世界版本运行模块。生成、编辑、发布世界技能版本。" />
      {message ? <div className="mt-4"><Notice text={message} /></div> : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-[400px_minmax(0,1fr)]">
        <div className="space-y-4">
          <Card>
            <CardLabel>生成世界技能模块</CardLabel>
            <div className="mt-3 space-y-3">
              <FormSelect
                label="世界版本"
                value={generateDraft.worldbookVersionId ? generateDraft.worldbookVersionId.toString() : ""}
                options={worldbookVersions.map((wb) => ({
                  value: wb.id.toString(),
                  label: `${wb.worldbookName} v${wb.versionNumber}`,
                }))}
                onChange={(value) => setGenerateDraft((c) => ({ ...c, worldbookVersionId: Number(value) || 0 }))}
              />
              <FormSelect
                label="模块 Key"
                value={generateDraft.moduleKey}
                options={worldSkillModuleOptions.map((k) => ({ value: k, label: k }))}
                onChange={(value) => setGenerateDraft((c) => ({ ...c, moduleKey: value }))}
              />
              <FormCheckbox
                label="强制重新生成"
                checked={generateDraft.force}
                onChange={(checked) => setGenerateDraft((c) => ({ ...c, force: checked }))}
              />
              <PrimaryButton disabled={isSubmitting || generateDraft.worldbookVersionId === 0} onClick={() => void handleGenerateModule()}>
                {isSubmitting ? "生成中..." : "生成并发布"}
              </PrimaryButton>
            </div>
          </Card>

          <Card>
            <CardLabel>模块列表</CardLabel>
            {isLoading ? (
              <EmptyState text="加载中..." />
            ) : worldSkills.length === 0 ? (
              <EmptyState text="还没有世界技能模块。" />
            ) : (
              <div className="mt-3 space-y-1">
                {worldSkills.map((ws) => (
                  <button
                    key={ws.id}
                    type="button"
                    onClick={() => void handleLoadModuleDetail(ws.id)}
                    className={`w-full rounded-lg px-3 py-2 text-left text-sm transition ${
                      selectedModule?.id === ws.id
                        ? "bg-indigo-50 text-indigo-700"
                        : "text-slate-600 hover:bg-slate-50"
                    }`}
                  >
                    <div className="font-medium">{ws.moduleKey}</div>
                    <div className="text-xs text-slate-400">{ws.worldbookName ?? "—"} / v{ws.activeVersion ?? "—"}</div>
                  </button>
                ))}
              </div>
            )}
          </Card>
        </div>

        <div className="space-y-4">
          {selectedModule ? (
            <>
              <Card>
                <CardLabel>人工建版 — {selectedModule.moduleKey}</CardLabel>
                <div className="mt-3 space-y-3">
                  <FormSelect
                    label="绑定模型"
                    value={versionDraft.selectedModelId?.toString() ?? ""}
                    options={[
                      { value: "", label: "不绑定" },
                      ...models.map((m) => ({ value: m.id.toString(), label: m.name })),
                    ]}
                    onChange={(value) => setVersionDraft((c) => ({ ...c, selectedModelId: value ? Number(value) : null }))}
                  />
                  <FormTextArea label="System Prompt" rows={4} value={versionDraft.systemPrompt ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, systemPrompt: emptyToNull(value) }))} />
                  <FormTextArea label="User Prompt" rows={4} value={versionDraft.userPrompt} onChange={(value) => setVersionDraft((c) => ({ ...c, userPrompt: value }))} />
                  <FormTextArea label="Output Schema" rows={3} value={versionDraft.outputSchema ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, outputSchema: emptyToNull(value) }))} />
                  <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateVersion()}>
                    创建版本
                  </PrimaryButton>
                </div>
              </Card>

              {selectedModule.versions && selectedModule.versions.length > 0 ? (
                <Card>
                  <CardLabel>版本历史</CardLabel>
                  <div className="mt-3 space-y-2">
                    {selectedModule.versions.map((ver) => (
                      <div key={ver.id} className="flex items-center justify-between rounded-lg border border-slate-100 bg-slate-50 px-4 py-3">
                        <div>
                          <span className="font-mono text-sm">v{ver.version}</span>
                          <span className="ml-2 text-xs text-slate-400">{ver.updatedAt ?? ""}</span>
                        </div>
                        {ver.isPublished ? (
                          <Tag tone="success">活动</Tag>
                        ) : (
                          <SecondaryButton onClick={() => void handlePublishVersion(ver.id)}>发布</SecondaryButton>
                        )}
                      </div>
                    ))}
                  </div>
                </Card>
              ) : null}
            </>
          ) : (
            <Card className="flex items-center justify-center py-16">
              <div className="text-sm text-slate-400">← 选择模块查看详情</div>
            </Card>
          )}
        </div>
      </div>
    </div>
  );
}

// ─── Runtime Panel ───

function RuntimePanel({
  runtimeLogs,
  tokenUsage,
  asyncTasks,
  isLoading,
}: {
  runtimeLogs: RuntimeLogSummary[];
  tokenUsage: TokenUsageSummary | null;
  asyncTasks: AsyncTaskSummary[];
  isLoading: boolean;
}) {
  const formatRuntimeStatus = (log: RuntimeLogSummary) => {
    if (!log.errorType) {
      return "正常";
    }
    if (!log.errorMessage) {
      return log.errorType;
    }
    const message =
      log.errorMessage.length > 36 ? `${log.errorMessage.slice(0, 36)}...` : log.errorMessage;
    return `${log.errorType}：${message}`;
  };

  return (
    <div>
      <PageHeader title="运行观测" description="查看 Token 消耗、LLM 调用日志和后台任务状态。" />

      <div className="mt-6 space-y-6">
        <Card>
          <div className="flex items-start justify-between gap-4">
            <div>
              <CardLabel>Token 消耗</CardLabel>
              <p className="mt-1 text-xs leading-5 text-slate-400">
                异步任务已改为后台自动运行；这里主要观察模型调用量、Token 用量和失败比例。
              </p>
            </div>
            <Tag tone={asyncTasks.some((task) => task.status === "FAILED") ? "danger" : "success"}>
              后台任务自动运行
            </Tag>
          </div>
          <div className="mt-4 grid gap-3 md:grid-cols-4">
            <TokenMetric label="总 Tokens" value={formatNumber(tokenUsage?.totalTokens ?? 0)} />
            <TokenMetric label="输入 / 输出" value={`${formatNumber(tokenUsage?.inputTokens ?? 0)} / ${formatNumber(tokenUsage?.outputTokens ?? 0)}`} />
            <TokenMetric label="调用成功 / 失败" value={`${formatNumber(tokenUsage?.successCount ?? 0)} / ${formatNumber(tokenUsage?.errorCount ?? 0)}`} />
            <TokenMetric label="平均延迟" value={tokenUsage?.avgLatencyMs ? `${tokenUsage.avgLatencyMs}ms` : "—"} />
          </div>
          <div className="mt-4 text-xs text-slate-400">
            最近调用：{toLocalTime(tokenUsage?.lastCallAt) || "暂无"}
          </div>
        </Card>

        <DataPanel
          title="模型 Token 分布"
          description="按模型聚合的消耗统计"
          isLoading={isLoading}
          emptyText="暂无 Token 统计"
          headers={["模型", "调用", "输入", "输出", "总量"]}
          rows={(tokenUsage?.byModel ?? []).map((item) => [
            item.providerName ? `${item.modelName} / ${item.providerName}` : item.modelName,
            item.callCount.toString(),
            formatNumber(item.inputTokens),
            formatNumber(item.outputTokens),
            formatNumber(item.totalTokens),
          ])}
        />

        <DataPanel
          title="运行日志"
          description="LLM 调用记录"
          isLoading={isLoading}
          emptyText="暂无日志"
          headers={["时间", "模型", "技能", "延迟", "Tokens", "状态"]}
          rows={runtimeLogs.map((log) => [
            toLocalTime(log.createdAt) || "—",
            log.modelName,
            `${log.skillKey ?? "?"} v${log.skillVersion ?? "?"}`,
            log.latencyMs ? `${log.latencyMs}ms` : "—",
            `${log.inputTokens ?? 0}/${log.outputTokens ?? 0}`,
            formatRuntimeStatus(log),
          ])}
        />

        <DataPanel
          title="任务队列"
          description="后台自动任务，仅用于调试状态和错误"
          isLoading={isLoading}
          emptyText="暂无任务"
          headers={["类型", "状态", "世界/分支", "重试", "错误"]}
          rows={asyncTasks.map((task) => [
            task.taskType,
            task.status,
            `${task.worldbookId ?? "—"}/${task.branchId ?? "—"}`,
            task.retryCount.toString(),
            task.lastError ?? "—",
          ])}
        />
      </div>
    </div>
  );
}

// ─── Eval Panel ───

function EvalPanel({
  evalRuns,
  worldbooks,
  branches,
  isLoading,
  reloadDashboard,
}: {
  evalRuns: EvalRunSummary[];
  worldbooks: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [draft, setDraft] = useState<RunWorldbookEvalInput>(emptyEvalDraft);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (worldbooks.length > 0 && draft.worldbookId === 0) {
      setDraft((current) => ({ ...current, worldbookId: worldbooks[0]?.id ?? 0 }));
    }
  }, [draft.worldbookId, worldbooks]);

  async function handleRunEval() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.runWorldbookEval(draft);
      setMessage("回归验收已执行。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("执行 Eval 失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div>
      <PageHeader title="回归验收" description="执行桌面本地 Eval，检查世界观、主控角色、分支叙事节点和活动任务。" />

      <div className="mt-6 space-y-6">
        <Card>
          <CardLabel>执行验收</CardLabel>
          <div className="mt-3 grid gap-3 md:grid-cols-2">
            <FormSelect
              label="世界"
              value={draft.worldbookId ? draft.worldbookId.toString() : ""}
              options={worldbooks.map((wb) => ({ value: wb.id.toString(), label: wb.worldbookName }))}
              onChange={(value) => setDraft((c) => ({ ...c, worldbookId: Number(value) || 0, branchId: null }))}
            />
            <FormSelect
              label="分支"
              value={draft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "当前活动分支" },
                ...branches.filter((b) => b.worldbookId === draft.worldbookId).map((b) => ({
                  value: b.id.toString(),
                  label: `${b.key} / ${b.name}`,
                })),
              ]}
              onChange={(value) => setDraft((c) => ({ ...c, branchId: value ? Number(value) : null }))}
            />
          </div>
          <div className="mt-4">
            <PrimaryButton disabled={isSubmitting || draft.worldbookId === 0} onClick={() => void handleRunEval()}>
              {isSubmitting ? "执行中..." : "执行回归"}
            </PrimaryButton>
          </div>
          {message ? <div className="mt-3"><Notice text={message} /></div> : null}
        </Card>

        <DataPanel
          title="验收记录"
          description="Eval 运行历史"
          isLoading={isLoading}
          emptyText="暂无记录"
          headers={["评测集", "目标", "通过/总数", "状态", "时间"]}
          rows={evalRuns.map((run) => [
            run.suiteName,
            `${run.targetType} / ${run.targetKey}`,
            `${run.passedCases}/${run.totalCases}`,
            run.status,
            toLocalTime(run.createdAt) || "—",
          ])}
        />
      </div>
    </div>
  );
}

// ─── Branches Panel ───

function BranchesPanel({
  branches,
  snapshots,
  worldbooks,
  isLoading,
  reloadDashboard,
}: {
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
  worldbooks: WorldbookVersionSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [snapshotDraft, setSnapshotDraft] = useState<CreateSnapshotInput>(emptySnapshotDraft);
  const [branchDraft, setBranchDraft] = useState<CreateBranchFromSnapshotInput>(emptyBranchFromSnapshotDraft);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (worldbooks.length > 0 && snapshotDraft.worldbookId === 0) {
      setSnapshotDraft((current) => ({ ...current, worldbookId: worldbooks[0]?.id ?? 0 }));
    }
  }, [worldbooks, snapshotDraft.worldbookId]);

  useEffect(() => {
    if (snapshots.length > 0 && branchDraft.snapshotId === 0) {
      setBranchDraft((current) => ({ ...current, snapshotId: snapshots[0]?.id ?? 0 }));
    }
  }, [branchDraft.snapshotId, snapshots]);

  async function handleCreateSnapshot() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createSnapshot(snapshotDraft);
      setSnapshotDraft((current) => ({ ...current, title: "", description: null }));
      setMessage("快照已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("创建快照失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateBranch() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createBranchFromSnapshot(branchDraft);
      setBranchDraft((current) => ({ ...current, key: "", name: "" }));
      setMessage("分支已创建，状态与记忆基线已复制。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("创建分支失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleSwitchBranch(worldbookId: number, branchId: number) {
    setIsSubmitting(true);
    try {
      await desktopApi.switchActiveBranch(worldbookId, branchId);
      setMessage("已切换活动分支。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("切换失败", error));
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div>
      <PageHeader title="剧情分支" description="创建快照保存当前进度，从快照派生新分支探索不同剧情走向。" />
      {message ? <div className="mt-4"><Notice text={message} /></div> : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-3">
        <Card>
          <CardLabel>创建快照</CardLabel>
          <div className="mt-3 space-y-3">
            <FormSelect
              label="世界"
              value={snapshotDraft.worldbookId ? snapshotDraft.worldbookId.toString() : ""}
              options={worldbooks.map((wb) => ({ value: wb.id.toString(), label: wb.worldbookName }))}
              onChange={(value) => setSnapshotDraft((c) => ({ ...c, worldbookId: Number(value) || 0, branchId: null }))}
            />
            <FormSelect
              label="分支"
              value={snapshotDraft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "当前活动分支" },
                ...branches.filter((b) => b.worldbookId === snapshotDraft.worldbookId).map((b) => ({
                  value: b.id.toString(),
                  label: `${b.key} / ${b.name}`,
                })),
              ]}
              onChange={(value) => setSnapshotDraft((c) => ({ ...c, branchId: value ? Number(value) : null }))}
            />
            <FormInput label="标题" value={snapshotDraft.title} onChange={(value) => setSnapshotDraft((c) => ({ ...c, title: value }))} />
            <FormTextArea label="描述" rows={2} value={snapshotDraft.description ?? ""} onChange={(value) => setSnapshotDraft((c) => ({ ...c, description: emptyToNull(value) }))} />
            <PrimaryButton disabled={isSubmitting || snapshotDraft.worldbookId === 0} onClick={() => void handleCreateSnapshot()}>
              创建快照
            </PrimaryButton>
          </div>
        </Card>

        <Card>
          <CardLabel>从快照派生</CardLabel>
          <div className="mt-3 space-y-3">
            <FormSelect
              label="源快照"
              value={branchDraft.snapshotId ? branchDraft.snapshotId.toString() : ""}
              options={snapshots.map((s) => ({ value: s.id.toString(), label: `#${s.id} ${s.title}` }))}
              onChange={(value) => setBranchDraft((c) => ({ ...c, snapshotId: Number(value) || 0 }))}
            />
            <FormInput label="新分支 Key" value={branchDraft.key} onChange={(value) => setBranchDraft((c) => ({ ...c, key: value }))} />
            <FormInput label="新分支名称" value={branchDraft.name} onChange={(value) => setBranchDraft((c) => ({ ...c, name: value }))} />
            <PrimaryButton disabled={isSubmitting || branchDraft.snapshotId === 0} onClick={() => void handleCreateBranch()}>
              派生分支
            </PrimaryButton>
          </div>
        </Card>

        <Card>
          <CardLabel>快照列表</CardLabel>
          {snapshots.length === 0 ? (
            <EmptyState text="暂无快照" />
          ) : (
            <div className="mt-3 space-y-2">
              {snapshots.map((s) => (
                <div key={s.id} className="rounded-lg border border-slate-100 bg-slate-50 px-3 py-2">
                  <div className="text-sm font-medium">{s.title}</div>
                  <div className="text-xs text-slate-400">世界 {s.worldbookId} / 分支 {s.branchId}</div>
                </div>
              ))}
            </div>
          )}
        </Card>
      </div>

      <div className="mt-6">
        <Card>
          <CardLabel>分支列表</CardLabel>
          {isLoading ? (
            <EmptyState text="加载中..." />
          ) : branches.length === 0 ? (
            <EmptyState text="暂无分支" />
          ) : (
            <div className="mt-3 space-y-2">
              {branches.map((branch) => (
                <div key={branch.id} className="flex items-center justify-between rounded-xl border border-slate-100 bg-slate-50 p-4">
                  <div>
                    <div className="font-medium text-slate-900">{branch.key} / {branch.name}</div>
                    <div className="mt-1 text-xs text-slate-500">
                      世界 {branch.worldbookId} / 源快照 {branch.sourceSnapshotId ?? "—"} / 头节点 {branch.headNodeId ?? "—"}
                    </div>
                  </div>
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleSwitchBranch(branch.worldbookId, branch.id)}>
                    切换
                  </SecondaryButton>
                </div>
              ))}
            </div>
          )}
        </Card>
      </div>
    </div>
  );
}

// ─── Settings Panel ───

function SettingsPanel({
  systemState,
  overview,
  settingsDraft,
  isSaving,
  onChange,
  onSave,
  isLoading,
  onNavigate,
  themeMode,
  resolvedTheme,
  onThemeModeChange,
}: {
  systemState: SystemState | null;
  overview: DashboardOverview | null;
  settingsDraft: AppSettings | null;
  isSaving: boolean;
  onChange: (value: AppSettings | null) => void;
  onSave: () => void;
  isLoading: boolean;
  onNavigate: (section: SectionKey) => void;
  themeMode: ThemeMode;
  resolvedTheme: ResolvedTheme;
  onThemeModeChange: (mode: ThemeMode) => void;
}) {
  const cards = [
    { label: "世界", value: overview?.worldbookCount ?? 0 },
    { label: "模型", value: overview?.modelCount ?? 0 },
    { label: "平台技能", value: overview?.skillCount ?? 0 },
    { label: "已发布技能", value: overview?.publishedSkillVersionCount ?? 0 },
    { label: "世界技能包", value: overview?.worldSkillPackCount ?? 0 },
    { label: "运行日志", value: overview?.runtimeLogCount ?? 0 },
  ];

  return (
    <div>
      <PageHeader title="设置" description="模型、技能、观测、Eval 和本地路径都收纳在这里。" />

      <div className="mt-6 grid gap-3 md:grid-cols-5">
        {[
          { key: "models" as const, title: "模型", desc: "接入本地或远程模型" },
          { key: "skills" as const, title: "平台技能", desc: "编辑元技能和版本" },
          { key: "worldSkills" as const, title: "世界技能", desc: "管理世界运行模块" },
          { key: "runtime" as const, title: "观测", desc: "Token、日志和任务" },
          { key: "evals" as const, title: "Eval", desc: "本地回归验收" },
        ].map((item) => (
          <button
            key={item.key}
            type="button"
            onClick={() => onNavigate(item.key)}
            className="group rounded-2xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-4 text-left shadow-sm transition duration-200 hover:-translate-y-0.5 hover:border-[var(--brand-soft)] hover:shadow-md"
          >
            <div className="text-sm font-semibold text-[var(--text-primary)]">{item.title}</div>
            <div className="mt-1 text-xs leading-5 text-[var(--text-muted)]">{item.desc}</div>
          </button>
        ))}
      </div>

      <div className="mt-6">
        <Card>
          <CardLabel>外观</CardLabel>
          <div className="mt-4 flex flex-wrap items-center gap-3">
            {([
              ["system", "◐", "自动", `跟随系统，当前为${resolvedTheme === "dark" ? "夜间" : "白天"}`],
              ["light", "☀", "白天", "明亮、轻量"],
              ["dark", "☾", "夜间", "低亮、沉浸"],
            ] as const).map(([mode, icon, title, desc]) => (
              <button
                key={mode}
                type="button"
                onClick={() => onThemeModeChange(mode)}
                className={`flex min-w-32 items-center gap-3 rounded-2xl border px-4 py-3 text-left transition duration-200 ${
                  themeMode === mode
                    ? "border-[var(--brand-soft)] bg-[var(--nav-active-bg)] text-[var(--nav-active-text)]"
                    : "border-[var(--glass-border)] bg-[var(--control-bg)] text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)]"
                }`}
              >
                <span className="flex h-8 w-8 items-center justify-center rounded-full bg-[var(--control-bg)] text-base shadow-sm">{icon}</span>
                <span>
                  <span className="block text-sm font-semibold">{title}</span>
                  <span className="mt-1 block text-xs opacity-70">{desc}</span>
                </span>
              </button>
            ))}
          </div>
        </Card>
      </div>

      <div className="mt-6 grid gap-4 md:grid-cols-3 xl:grid-cols-6">
        {cards.map((card) => (
          <div key={card.label} className="rounded-xl border border-slate-200 bg-white p-4 text-center">
            <div className="text-2xl font-semibold">{isLoading ? "..." : card.value}</div>
            <div className="mt-1 text-xs text-slate-500">{card.label}</div>
          </div>
        ))}
      </div>

      <div className="mt-6 grid gap-6 xl:grid-cols-2">
        <Card>
          <CardLabel>路径配置</CardLabel>
          <div className="mt-4 space-y-3">
            <FormInput
              label="数据库路径"
              value={settingsDraft?.databasePath ?? ""}
              onChange={(value) => onChange(settingsDraft ? { ...settingsDraft, databasePath: value } : null)}
            />
            <FormInput
              label="向量目录"
              value={settingsDraft?.vectorDir ?? ""}
              onChange={(value) => onChange(settingsDraft ? { ...settingsDraft, vectorDir: value } : null)}
            />
            <FormInput
              label="日志目录"
              value={settingsDraft?.logDir ?? ""}
              onChange={(value) => onChange(settingsDraft ? { ...settingsDraft, logDir: value } : null)}
            />
            <FormCheckbox
              label="若检测到旧数据库，初始化时尝试复制"
              checked={settingsDraft?.copyLegacyDataOnFirstRun ?? false}
              onChange={(checked) =>
                onChange(settingsDraft ? { ...settingsDraft, copyLegacyDataOnFirstRun: checked } : null)
              }
            />
            <div className="rounded-xl border border-slate-200 bg-slate-50 px-4 py-3">
              <div className="text-xs font-semibold text-slate-700">高级向量设置</div>
              <div className="mt-1 text-[11px] leading-6 text-slate-500">
                默认内置本地向量模型为
                {" "}
                <span className="font-semibold text-slate-700">bge-small-zh-v1.5</span>
                ，体积通常约 100MB ~ 150MB，默认向量维度为
                {" "}
                <span className="font-semibold text-slate-700">512</span>
                。模型文件会跟着当前“向量目录”一起放置到
                {" "}
                <span className="font-semibold text-slate-700">embedding-models/bge-small-zh-v1.5</span>
                {" "}
                子目录下。
              </div>
              <div className="mt-3 grid gap-3 md:grid-cols-2">
                <FormInput
                  label="向量模型 Key"
                  value={settingsDraft?.vectorModelKey ?? ""}
                  onChange={(value) =>
                    onChange(settingsDraft ? { ...settingsDraft, vectorModelKey: value } : null)
                  }
                />
                <FormInput
                  label="向量维度"
                  value={(settingsDraft?.vectorModelDimension ?? 512).toString()}
                  onChange={(value) =>
                    onChange(
                      settingsDraft
                        ? {
                            ...settingsDraft,
                            vectorModelDimension: Number(value.replace(/[^\d]/g, "")) || 512,
                          }
                        : null,
                    )
                  }
                />
              </div>
            </div>
            <PrimaryButton disabled={!settingsDraft || isSaving} onClick={onSave}>
              {isSaving ? "保存中..." : "保存设置"}
            </PrimaryButton>
          </div>
        </Card>

        <Card>
          <CardLabel>运行状态</CardLabel>
          <div className="mt-4 space-y-2">
            <StatusLine label="应用数据目录" value={systemState?.appDataDir ?? "未初始化"} />
            <StatusLine label="数据库路径" value={systemState?.databasePath ?? "未初始化"} />
            <StatusLine label="向量目录" value={systemState?.vectorDir ?? "未初始化"} />
            <StatusLine
              label="默认向量模型"
              value={
                settingsDraft
                  ? `${settingsDraft.vectorModelKey} / ${settingsDraft.vectorModelDimension} 维`
                  : "未初始化"
              }
            />
            <StatusLine
              label="向量模型目录"
              value={systemState?.vectorModelDir ?? "未初始化"}
            />
            <StatusLine
              label="向量模型状态"
              value={systemState ? (systemState.vectorModelReady ? "已就绪" : "待释放") : "未初始化"}
            />
            <StatusLine label="日志目录" value={systemState?.logDir ?? "未初始化"} />
            <StatusLine label="设置文件" value={systemState?.settingsPath ?? "未初始化"} />
          </div>
        </Card>
      </div>

      <div className="mt-6">
        <Card>
          <CardLabel>干净卸载</CardLabel>
          <div className="mt-4 space-y-3">
            <Notice
              text="如果你要完全卸载，可以先关闭应用，再运行安装包内置的 Windows 清理脚本。它会先调用卸载器，然后只删除当前应用自己的数据库文件、内置向量模型目录、向量索引目录、日志目录和应用数据目录，不会直接整段抹掉你自定义的整个向量目录或日志目录。"
            />
            <StatusLine
              label="卸载脚本路径"
              value={systemState?.cleanUninstallScriptPath ?? "未找到"}
            />
            <div className="rounded-xl border border-slate-200 bg-slate-50 px-4 py-3 text-xs leading-6 text-slate-600">
              推荐命令：
              <div className="mt-2 break-all rounded-lg bg-white px-3 py-2 font-mono text-[11px] text-slate-700">
                powershell -ExecutionPolicy Bypass -File "{systemState?.cleanUninstallScriptPath ?? ""}" -Force
              </div>
              <div className="mt-2 text-[11px] text-slate-500">
                如果你只想清理数据、不调用安装卸载器，可以额外加上 `-SkipUninstaller`。
              </div>
            </div>
          </div>
        </Card>
      </div>
    </div>
  );
}

// ─── Shared UI Components ───

function PageHeader({ title, description }: { title: string; description: string }) {
  return (
    <div>
      <h1 className="text-2xl font-bold tracking-tight text-[var(--text-primary)]">{title}</h1>
      <p className="mt-1 text-sm text-[var(--text-muted)]">{description}</p>
    </div>
  );
}

function Card({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={`rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-5 shadow-sm backdrop-blur-xl ${className ?? ""}`}>
      {children}
    </div>
  );
}

function CardLabel({ children }: { children: ReactNode }) {
  return <div className="text-sm font-semibold text-[var(--text-primary)]">{children}</div>;
}


function InfoRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-2">
      <span className="text-xs text-slate-400">{label}</span>
      <span className="text-right text-sm font-medium text-slate-700">{value}</span>
    </div>
  );
}

function TokenMetric({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-2xl border border-slate-100 bg-slate-50 px-4 py-3">
      <div className="text-[11px] uppercase tracking-wider text-slate-400">{label}</div>
      <div className="mt-2 text-lg font-semibold text-slate-800">{value}</div>
    </div>
  );
}

function formatNumber(value: number) {
  return new Intl.NumberFormat("zh-CN").format(value);
}

function scheduleStreamingUpdate(timerRef: { current: number | null }, update: () => void) {
  if (timerRef.current !== null) return;
  timerRef.current = window.setTimeout(() => {
    timerRef.current = null;
    update();
  }, 50);
}

function clearStreamingTimer(timerRef: { current: number | null }) {
  if (timerRef.current === null) return;
  window.clearTimeout(timerRef.current);
  timerRef.current = null;
}

async function runLimited<T, R>(
  items: T[],
  limit: number,
  worker: (item: T) => Promise<R>,
): Promise<R[]> {
  const results: R[] = [];
  let nextIndex = 0;

  async function runWorker() {
    while (nextIndex < items.length) {
      const index = nextIndex;
      nextIndex += 1;
      results[index] = await worker(items[index]);
    }
  }

  const workerCount = Math.min(Math.max(limit, 1), items.length);
  await Promise.all(Array.from({ length: workerCount }, () => runWorker()));
  return results;
}

function StatusLine({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-lg bg-slate-50 px-3 py-2">
      <div className="text-[10px] uppercase tracking-wider text-slate-400">{label}</div>
      <div className="mt-0.5 break-all text-xs text-slate-700">{value}</div>
    </div>
  );
}

function RelationCard({
  relation,
  entities,
}: {
  relation: InteractiveRelation;
  entities: InteractiveEntitySummary[];
}) {
  const fromEntity = entities.find((e) => e.id === relation.fromEntityId);
  const toEntity = entities.find((e) => e.id === relation.toEntityId);

  return (
    <div className="rounded-xl border border-slate-100 bg-slate-50 p-3">
      <div className="text-sm font-medium text-slate-900">
        {fromEntity?.name || `#${relation.fromEntityId}`} → {toEntity?.name || `#${relation.toEntityId}`}
      </div>
      <div className="mt-1 text-xs text-slate-500">
        {relation.relationType} / {relation.status}
      </div>
    </div>
  );
}

function DialogueBubble({
  role,
  title,
  children,
}: {
  role: "assistant" | "user";
  title: string;
  children: ReactNode;
}) {
  const containerClass = role === "assistant" ? "justify-start" : "justify-end";
  const bubbleClass = role === "assistant"
    ? "border-[var(--glass-border)] bg-[var(--card-bg)] text-[var(--text-secondary)]"
    : "border-[var(--brand-soft)] bg-[var(--nav-active-bg)] text-[var(--nav-active-text)]";

  return (
    <div className={`flex ${containerClass}`}>
      <div className={`max-w-[88%] rounded-2xl border px-4 py-3 shadow-sm ${bubbleClass}`}>
        <div className="text-[11px] font-medium uppercase tracking-wider text-[var(--text-faint)]">{title}</div>
        <div className="mt-2 whitespace-pre-wrap text-sm leading-6">{children}</div>
      </div>
    </div>
  );
}

function FormInput({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return (
    <label className="block space-y-1">
      <div className="text-xs font-medium text-[var(--text-secondary)]">{label}</div>
      <input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none transition placeholder:text-[var(--text-faint)] focus:border-[var(--brand-soft)] focus:ring-1 focus:ring-[var(--brand-soft)]"
      />
    </label>
  );
}

function FormTextArea({
  label,
  value,
  onChange,
  rows,
  helper,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  rows: number;
  helper?: string;
}) {
  return (
    <label className="block space-y-1">
      <div className="text-xs font-medium text-[var(--text-secondary)]">{label}</div>
      <textarea
        rows={rows}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none transition placeholder:text-[var(--text-faint)] focus:border-[var(--brand-soft)] focus:ring-1 focus:ring-[var(--brand-soft)]"
      />
      {helper ? <div className="text-[11px] text-[var(--text-faint)]">{helper}</div> : null}
    </label>
  );
}

function FormSelect({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: Array<{ value: string; label: string }>;
  onChange: (value: string) => void;
}) {
  return (
    <label className="block space-y-1">
      <div className="text-xs font-medium text-[var(--text-secondary)]">{label}</div>
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none transition focus:border-[var(--brand-soft)]"
      >
        {options.map((option) => (
          <option key={`${label}-${option.value}`} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    </label>
  );
}

function FormCheckbox({ label, checked, onChange }: { label: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return (
    <label className="flex items-center gap-2 rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-xs text-[var(--text-secondary)]">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} className="rounded" />
      {label}
    </label>
  );
}

function PrimaryButton({ children, disabled, onClick }: { children: ReactNode; disabled?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white shadow-sm transition hover:bg-indigo-700 disabled:cursor-not-allowed disabled:bg-slate-300"
    >
      {children}
    </button>
  );
}

function SecondaryButton({ children, disabled, onClick }: { children: ReactNode; disabled?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-1.5 text-xs text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] disabled:opacity-50"
    >
      {children}
    </button>
  );
}

function DangerButton({ children, disabled, onClick }: { children: ReactNode; disabled?: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-lg border border-rose-200 bg-rose-50 px-3 py-1.5 text-xs text-rose-600 transition hover:bg-rose-100 disabled:opacity-50"
    >
      {children}
    </button>
  );
}

function Tag({ children, tone }: { children: ReactNode; tone: "success" | "neutral" | "danger" }) {
  const cls = tone === "success"
    ? "bg-emerald-100 text-emerald-700"
    : tone === "danger"
      ? "bg-rose-100 text-rose-700"
      : "bg-slate-200 text-slate-600";
  return <span className={`rounded px-2 py-0.5 text-[11px] font-medium ${cls}`}>{children}</span>;
}

function Notice({ text, className }: { text: string; className?: string }) {
  return (
    <div className={`rounded-lg border border-sky-200 bg-sky-50 px-3 py-2 text-xs text-sky-700 ${className ?? ""}`}>
      {text}
    </div>
  );
}

function LoadingBanner({ text }: { text: string }) {
  return (
    <div className="flex items-center gap-3 rounded-xl border border-indigo-200 bg-indigo-50 px-5 py-4 shadow-sm">
      <span className="relative flex h-4 w-4">
        <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-indigo-400 opacity-75" />
        <span className="relative inline-flex h-4 w-4 rounded-full bg-indigo-500" />
      </span>
      <span className="text-sm font-medium text-indigo-700">{text}</span>
    </div>
  );
}

function LoadingDots({ label }: { label?: string }) {
  return (
    <span className="mt-2 flex items-center gap-2 text-xs text-slate-500">
      <span className="inline-flex gap-0.5">
        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-indigo-400" style={{ animationDelay: "0ms" }} />
        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-indigo-400" style={{ animationDelay: "150ms" }} />
        <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-indigo-400" style={{ animationDelay: "300ms" }} />
      </span>
      {label ? <span>{label}</span> : null}
    </span>
  );
}

function EmptyState({ text }: { text: string }) {
  return (
    <div className="rounded-lg border border-dashed border-[var(--glass-border)] px-4 py-8 text-center text-xs text-[var(--text-faint)]">
      {text}
    </div>
  );
}

function modelTypeLabel(modelType: string) {
  switch (modelType.trim().toUpperCase()) {
    case "EMBEDDING":
      return "向量嵌入";
    case "CHAT":
    default:
      return "文本生成";
  }
}

function DataPanel({
  title,
  description,
  headers,
  rows,
  emptyText,
  isLoading,
}: {
  title: string;
  description: string;
  headers: string[];
  rows: string[][];
  emptyText: string;
  isLoading: boolean;
}) {
  return (
    <Card>
      <CardLabel>{title}</CardLabel>
      <p className="mt-1 text-xs text-slate-400">{description}</p>
      <div className="mt-4">
        {isLoading ? (
          <EmptyState text="加载中..." />
        ) : rows.length === 0 ? (
          <EmptyState text={emptyText} />
        ) : (
          <div className="overflow-hidden rounded-lg border border-slate-200">
            <div
              className="grid bg-slate-50 text-[10px] uppercase tracking-wider text-slate-500"
              style={{ gridTemplateColumns: `repeat(${headers.length}, minmax(0, 1fr))` }}
            >
              {headers.map((h) => (
                <div key={h} className="px-3 py-2">{h}</div>
              ))}
            </div>
            <div>
              {rows.map((row, i) => (
                <div
                  key={`row-${i}`}
                  className="grid border-t border-slate-100 text-xs text-slate-700"
                  style={{ gridTemplateColumns: `repeat(${headers.length}, minmax(0, 1fr))` }}
                >
                  {row.map((cell, j) => (
                    <div key={`cell-${i}-${j}`} className="whitespace-pre-wrap px-3 py-2.5 leading-5">{cell}</div>
                  ))}
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </Card>
  );
}

function emptyToNull(value: string) {
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}


function updateDraft<T extends object, K extends keyof T>(
  setter: Dispatch<SetStateAction<T>>,
  key: K,
  value: T[K],
) {
  setter((current) => ({ ...current, [key]: value }));
}
