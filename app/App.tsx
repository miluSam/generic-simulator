import type { Dispatch, PointerEvent, ReactNode, SetStateAction } from "react";
import { startTransition, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import { inferSceneInteraction, isNpcDialogueInteraction, prepareSceneSubmission, sceneFreeInputBlockReason, type SceneInteraction } from "@core/state-machine/interaction-inference";
import { buildStoryContinuationSubmission, clearsDraftOnNewChapter, choiceHasAmbiguousTarget, currentObjectiveActions, inspectionInputOptions, interactionKey, itemRecordActions, itemRecordInputOption, narrativeErrorMessage, narrativeFailureMessage, narrativeNoExecutionFeedback, narrativeOutcomeMessage, narrativeReadiness, npcDialogueTargets, prepareInspectionSubmission, prepareItemRecordSubmission, resolveChoiceInteraction, singleInspectionInputOption, storyChapterFeedback, storyJournal, visibleNarrativeChoices, type InspectionInputOption, type ItemRecordInputOption, type NarrativeHistoryLoad } from "@core/state-machine/play-feedback";
import { resolveCurrentBranch } from "@core/state-machine/active-branch";
import { extractWorldCreationReply } from "@core/state-machine/world-creation-stream";
import { buildOpeningSubmission, canExpandAuthorOpening, isAuthorOpening } from "@core/state-machine/author-opening";
import { createPlaySessionStore, createPlayRequestGuard, reconcilePlayReceipt, samePlayScope, watchNarrativeGeneration, type PlayScope, type PlaySessionStore } from "@core/state-machine/play-session";
import { compareHistoryNodes, createNarrativeHistoryStore, prependScrollTop, type NarrativeHistoryStore } from "@core/state-machine/narrative-history";
import { ModelSetupPanel as ModelsPanel } from "@app/components/ModelSetupPanel";
import { ModelBindingSelect } from "@app/components/ModelBindingSelect";
import { SceneInteractionPanel } from "@app/components/play/SceneInteractionPanel";
import { PlayStatusRail } from "@app/components/play/PlayStatusRail";
import { TurnPhaseIndicator } from "@app/components/play/TurnPhaseIndicator";
import { TypewriterProse } from "@app/components/play/TypewriterProse";
import { advanceTurnPhase, parseTurnPhase, type TurnPhase } from "@core/state-machine/turn-phase";
import { proseSections, recheckNote } from "@core/state-machine/prose-sections";
import { useApplyWorldTheme, useWorldThemeOverride, useWorldThemeOverrideVersion } from "@app/components/play/useWorldTheme";
import { resolveWorldTheme, WORLD_THEMES, writeWorldThemeOverride } from "@core/ui/world-theme";
import { worldListView } from "@core/ui/world-list";
import { npcMoodView } from "@core/state-machine/npc-mood-view";
import { TurnProgressCard } from "@app/components/TurnProgressCard";
import { TurnOutcomeBadge } from "@app/components/TurnOutcomeBadge";
import { TurnRecoveryPanel } from "@app/components/TurnRecoveryPanel";
import { ConfirmDialog } from "@app/components/ConfirmDialog";
import { NpcClueRecheckPanel } from "@app/components/NpcClueRecheckPanel";
import { npcClueRecheckSources, prepareNpcClueRecheck, npcClueRecheckResultMatches, npcClueRecheckMessage, type NpcClueRecheckView } from "@core/state-machine/npc-clue-recheck";
import { StoryJournalPanel } from "@app/components/StoryJournalPanel";
import { StoryContinuationRevisionPanel } from "@app/components/StoryContinuationRevisionPanel";
import { prepareContinuationRevision, type ContinuationRevisionView } from "@core/state-machine/story-continuation-revision";
import { TaskRepairPanel } from "@app/components/TaskRepairPanel";
import { taskDiagnosticsMatch } from "@core/state-machine/task-repair";
import { NpcProfileEditor } from "@app/components/NpcProfileEditor";
import { WorldKnowledgeEditor } from "@app/components/WorldKnowledgeEditor";
import { ActorStatusView, type ItemRecordControls } from "@app/components/play/ActorStatusView";
import { ItemRecordInputConfirmation } from "@app/components/ItemRecordInputConfirmation";
import { ActionInputFeedback, ActionMatchPanel } from "@app/components/ActionMatchPanel";
import { actionMatchPreviewCurrent, canOfferActionMatching, ordinarySendNeedsActionOptions, prepareMatchedActionSubmission, routeUnboundInputSend, sameActionMatchView, type ActionMatchPreview, type ActionMatchView } from "@core/state-machine/action-match";
import { WorldRuntimeSetup } from "@app/components/WorldRuntimeSetup";
import { ModelPlayPanel } from "@app/components/ModelPlayPanel";

/** 新模型建世界（架构重设计第 3 阶段，开发中）：只存在本机，默认关 */
const WORLD_MODEL_TOGGLE_KEY = "yidian.worldModelPreview";
function readWorldModelToggle(): boolean {
  // 默认开（阶段 4 起）；只有明确关掉才记成 "0"
  try { return localStorage.getItem(WORLD_MODEL_TOGGLE_KEY) !== "0"; } catch { return true; }
}
function writeWorldModelToggle(on: boolean) {
  try { if (on) localStorage.removeItem(WORLD_MODEL_TOGGLE_KEY); else localStorage.setItem(WORLD_MODEL_TOGGLE_KEY, "0"); } catch { /* 只影响开关是否记住 */ }
}
import { WorldRuntimeDraftEditor } from "@app/components/WorldRuntimeDraftEditor";
import { ContinuationStageChoice } from "@app/components/ContinuationStageChoice";
import { confirmedRuntimeVersion, displayedWorldVersion, resolveStageSelection, type StageDraftReadSnapshot } from "@core/skill/world-runtime-draft";
import { updateRuntimeBusyLease, type RuntimeBusyChange, type RuntimeBusyLease } from "@core/skill/world-runtime-bootstrap";
import { shouldSubmitTextOnEnter } from "@core/ui/text-submit";
import { revealInScrollRegion, scrollReadingToEnd } from "@core/ui/local-scroll";
import { actorStatusDisplay, type ActorStatusScope } from "@core/state-machine/actor-status-view";
import { canEditVisibleNpc, type NpcProfileScope } from "@core/state-machine/npc-profile-editor";
import { worldKnowledgeMatchesScope, type WorldKnowledgeScope } from "@core/state-machine/world-knowledge-editor";
import { createChapterPreparation, PREPARE_DELAY_MS, preparationScope, readPrepareSetting, writePrepareSetting } from "@app/components/chapter-preparation";
import { emptyWorldCreationSession, restoreWorldCreation, reviewedWorldCreation, serializeWorldCreation, WORLD_CREATION_PHASE_LABEL, WORLD_CREATION_STORAGE_KEY, worldCreationSessionReducer, type WorldCreationSession, type WorldCreationSessionAction } from "@app/components/world-creation-session";
import { WorldBlueprintCard, WorldCreationLiveProgress, WorldCreationRequestStatus, WorldDraftRevisionCard, WORLD_CREATION_COST_NOTICE, withoutListedIssues } from "@app/components/WorldDraftRevisionCard";
import { authoringReviewMessage } from "@core/state-machine/authoring-review";
import { createWorldCreationRequest, WORLD_REQUEST_DETACHED_NOTICE } from "@app/components/world-creation-request";
import { createWorldCreationCommit } from "@app/components/world-creation-commit";
import { detectGenrePresetId, EMPTY_MODULES_MASK, hasAnyEnabledModule, WorldModulePresetBar } from "@app/components/WorldModulePresetBar";
import { WorldPackageImportModal } from "@app/components/WorldPackageImportModal";
import { NovelImportModal } from "@app/components/NovelImportModal";
import type { EnabledModulesMask } from "@app/tauri/types";
import { isAvailableChatModel, worldSkillDraftFromPublished } from "@core/skill/model-setup";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  AppSettings,
  AsyncTaskSummary,
  BranchSummary,
  BranchTaskDiagnosticsDto,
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
  NarrativeGenerationStatus,
  StoryContinuationRevisionDto,
  NpcClueRecheckDto,
  NpcClueRecheckResult,
  PlayableActorStatus,
  RunWorldbookEvalInput,
  ModelSummary,
  RuntimeLogSummary,
  SceneInteractionModel,
  TokenUsageSummary,
  SectionKey,
  SkillSummary,
  SkillTemplateDetail,
  SimulationStateGraph,
  SnapshotSummary,
  StreamProgress,
  SystemState,
  UpdateSkillTemplateInput,
  WorldbuildingDialogueMessage,
  WorldbookVersionSummary,
  WorldSkillModuleDetail,
  WorldSkillSummary,
  WorldRuntimeDraftDetail,
  WorldSkillBlueprint,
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

/** 伊甸标志：伊甸之果，与应用图标同一图形。 */
function EdenMark({ size = 28 }: { size?: number }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 512 512" width={size} height={size} className="eden-mark">
      <rect width="512" height="512" rx="116" fill="#f3ead6" />
      <path d="M256 196C214 168 140 176 130 266C122 344 182 412 222 412C238 412 246 404 256 404C266 404 274 412 290 412C330 412 390 344 382 266C372 176 298 168 256 196Z" fill="#b8553e" />
      <path d="M256 196V150M256 150C256 128 242 112 226 104M256 160C262 132 286 112 314 108" fill="none" stroke="#2f4a36" strokeWidth="16" strokeLinecap="round" />
    </svg>
  );
}

function NavigationIcon({ kind }: { kind: SectionKey | "world" | "brand" }) {
  const paths: Record<string, ReactNode> = {
    worldPlay: <><path d="M4 5h6a3 3 0 0 1 3 3v13a4 4 0 0 0-4-3H4z" /><path d="M13 8a3 3 0 0 1 3-3h5v13h-4a4 4 0 0 0-4 3" /></>,
    models: <><rect x="6" y="6" width="12" height="12" rx="3" /><path d="M9 2v4m6-4v4M9 18v4m6-4v4M2 9h4m-4 6h4m12-6h4m-4 6h4M10 10h4v4h-4z" /></>,
    skills: <><path d="m12 3 2.5 6.5L21 12l-6.5 2.5L12 21l-2.5-6.5L3 12l6.5-2.5z" /></>,
    worldSkills: <><circle cx="12" cy="12" r="8" /><circle cx="12" cy="12" r="3" /><path d="M12 1v3m0 16v3M1 12h3m16 0h3" /></>,
    runtime: <><path d="M4 4v16h16M8 15v-4m4 4V7m4 8v-6" /></>,
    evals: <><path d="M9 3h6m-5 0v7L5 18a2 2 0 0 0 2 3h10a2 2 0 0 0 2-3l-5-8V3M8 15h8" /></>,
    settings: <><path d="M4 7h16M4 17h16" /><circle cx="9" cy="7" r="2" /><circle cx="15" cy="17" r="2" /></>,
    world: <><circle cx="12" cy="12" r="8" /><path d="M4 12h16M12 4c4 4 4 12 0 16-4-4-4-12 0-16Z" /></>,
    brand: <><path d="M19 4C9 3 4 7 5 13c1 5 7 6 11 2 3-3 3-7 3-11Z" /><path d="M5 21c1-6 4-10 10-13" /></>,
  };
  return <svg aria-hidden="true" viewBox="0 0 24 24" className="h-[18px] w-[18px] shrink-0" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">{paths[kind]}</svg>;
}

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
  "NPC_STIMULUS",
  "NPC_DIALOGUE",
  "CHOICE_GENERATOR",
  "STATE_UPDATER",
  "MEMORY_EXTRACTOR",
  "MEMORY_COMPRESSOR",
  "RETRIEVAL_ASSEMBLER",
  "LOOP_GUARD",
  "STYLE_GUARD",
  "EVAL_JUDGE",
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
  // 侧边栏世界列表：折叠状态跨重启保留，截断与搜索只在本次会话
  const [worldListCollapsed, setWorldListCollapsed] = useState(() => { try { return localStorage.getItem("eden.world-list.collapsed") === "1"; } catch { return false; } });
  const [worldListShowAll, setWorldListShowAll] = useState(false);
  // 删除世界改用应用内确认框，不再使用浏览器原生 confirm/alert
  const [deleteTarget, setDeleteTarget] = useState<{ id: number; name: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [worldListQuery, setWorldListQuery] = useState("");
  const updateWorldListCollapsed = (collapsed: boolean) => {
    setWorldListCollapsed(collapsed);
    try { localStorage.setItem("eden.world-list.collapsed", collapsed ? "1" : "0"); } catch { /* 存储不可用时只影响本次 */ }
  };
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => (localStorage.getItem("theme-mode") as ThemeMode | null) ?? "system");
  const [resolvedTheme, setResolvedTheme] = useState<ResolvedTheme>("light");
  const [data, setData] = useState<AppData>(emptyData);
  const worldThemeVersion = useWorldThemeOverrideVersion();
  const [isLoading, setIsLoading] = useState(true);
  const [isSavingSettings, setIsSavingSettings] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [startupNotice, setStartupNotice] = useState<string | null>(null);
  const [settingsDraft, setSettingsDraft] = useState<AppSettings | null>(null);
  const playSession = useRef(createPlaySessionStore()).current;
  const narrativeHistory = useRef(createNarrativeHistoryStore()).current;

  // 关闭应用后恢复未完成的共创；记录所属数据库，载入时与当前数据库不符就丢弃
  const restoredWorldCreation = useRef<{ database: string | null; session: WorldCreationSession } | null>(null);
  if (restoredWorldCreation.current === null) {
    let stored: { database?: unknown; session?: unknown } = {};
    try { stored = JSON.parse(localStorage.getItem(WORLD_CREATION_STORAGE_KEY) ?? "{}"); } catch { /* 存储不可用时从空白开始 */ }
    restoredWorldCreation.current = { database: typeof stored.database === "string" ? stored.database : null,
      session: restoreWorldCreation(typeof stored.session === "string" ? stored.session : null) };
  }
  const [worldCreationSession, dispatchWorldCreation] = useReducer(worldCreationSessionReducer, undefined, () => restoredWorldCreation.current!.session);
  const worldCreationSessionRef = useRef(worldCreationSession);
  worldCreationSessionRef.current = worldCreationSession;
  const worldCreationDatabaseRef = useRef<string | null>(null);
  const [worldCreationModules, setWorldCreationModules] = useState<EnabledModulesMask>(() => ({ ...EMPTY_MODULES_MASK }));
  const worldCreationModulesRef = useRef<EnabledModulesMask>(worldCreationModules);
  worldCreationModulesRef.current = worldCreationModules;
  const [importPackageOpen, setImportPackageOpen] = useState(false);
  const [novelImportOpen, setNovelImportOpen] = useState(false);
  const worldCreationSnapshot = useMemo(() => serializeWorldCreation(worldCreationSession), [worldCreationSession]);
  useEffect(() => {
    const database = worldCreationDatabaseRef.current ?? restoredWorldCreation.current?.database ?? null;
    try {
      if (worldCreationSnapshot && database) localStorage.setItem(WORLD_CREATION_STORAGE_KEY, JSON.stringify({ database, session: worldCreationSnapshot }));
      else if (!worldCreationSnapshot) localStorage.removeItem(WORLD_CREATION_STORAGE_KEY);
    } catch { /* 只影响关闭后能否恢复 */ }
  }, [worldCreationSnapshot, data.systemState?.databasePath]);
  const worldCreationViewRef = useRef(false);
  worldCreationViewRef.current = activeSection === "worldPlay" && activeWorldbookId === null;
  const databaseSwitchRef = useRef(false);
  const dashboardLoadIdRef = useRef(0);
  const worldCreationRequestRef = useRef<ReturnType<typeof createWorldCreationRequest> | null>(null);
  if (!worldCreationRequestRef.current) worldCreationRequestRef.current = createWorldCreationRequest({
    read: () => worldCreationSessionRef.current,
    dispatch: changeWorldCreationSession,
    databaseKey: () => worldCreationDatabaseRef.current,
    requestId: () => `world-chat-${crypto.randomUUID()}`,
    listen: (eventName, receive) => listen<StreamProgress>(eventName, (event) => receive(event.payload)),
    invoke: (input) => desktopApi.streamWorldbuildingDialogueTurn(input),
    decodeChunk: (raw) => extractWorldCreationReply(raw).text,
    worldModel: readWorldModelToggle,
    enabledModules: () => (hasAnyEnabledModule(worldCreationModulesRef.current) ? worldCreationModulesRef.current : undefined),
    genrePreset: () => detectGenrePresetId(worldCreationModulesRef.current) ?? undefined,
    reviewAgain: (draftJson) => desktopApi.retryWorldbuildingReview(draftJson),
  });
  const worldCreationCommitRef = useRef<ReturnType<typeof createWorldCreationCommit> | null>(null);
  if (!worldCreationCommitRef.current) worldCreationCommitRef.current = createWorldCreationCommit({
    read: () => worldCreationSessionRef.current,
    dispatch: changeWorldCreationSession,
    databaseKey: () => worldCreationDatabaseRef.current,
    requestId: () => `world-create-${crypto.randomUUID()}`,
    invoke: (input) => desktopApi.createWorldbook(input),
    reload: loadDashboard,
    isViewingCreation: () => worldCreationViewRef.current,
    enter: (worldbookId, notice) => {
      resetWorldCreation();
      setStartupNotice(notice);
      setActiveWorldbookId(worldbookId);
      setActiveSection("worldPlay");
    },
  });

  function changeWorldCreationSession(action: WorldCreationSessionAction) {
    worldCreationSessionRef.current = worldCreationSessionReducer(worldCreationSessionRef.current, action);
    dispatchWorldCreation(action);
  }

  useEffect(() => () => {
    worldCreationRequestRef.current?.invalidate();
    worldCreationCommitRef.current?.invalidate();
  }, []);

  function resetWorldCreation(notice?: string) {
    // Invalidate asynchronous callbacks immediately, before React renders.
    const detached = worldCreationSessionRef.current.request?.status === "RUNNING"
      || worldCreationSessionRef.current.creation?.status === "RUNNING";
    worldCreationRequestRef.current?.invalidate();
    worldCreationCommitRef.current?.invalidate();
    changeWorldCreationSession({ type: "reset", notice: notice ?? (detached ? WORLD_REQUEST_DETACHED_NOTICE : undefined) });
  }

  async function loadDashboard() {
    if (databaseSwitchRef.current) return;
    const loadId = ++dashboardLoadIdRef.current;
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

      if (loadId !== dashboardLoadIdRef.current || databaseSwitchRef.current) return;
      // The database scope comes from the running backend, never the editable
      // path field. A changed store must not inherit an old review receipt.
      if (worldCreationDatabaseRef.current !== null && worldCreationDatabaseRef.current !== systemState.databasePath) {
        resetWorldCreation("数据库已切换，原创建会话已结束。原请求仍可能在后台完成，可查看运行观测；不会自动重新发送。");
      }
      if (worldCreationDatabaseRef.current === null && restoredWorldCreation.current?.database
        && restoredWorldCreation.current.database !== systemState.databasePath) {
        resetWorldCreation();
      }
      worldCreationDatabaseRef.current = systemState.databasePath;
      startTransition(() => {
        setData({
          systemState,
          overview,
          settings,
          worldbooks: worldbookVersions.filter(version => version.sourceType !== "RUNTIME_DRAFT"),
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
      if (loadId === dashboardLoadIdRef.current) setErrorMessage(formatError("桌面数据加载失败", error));
    } finally {
      if (loadId === dashboardLoadIdRef.current) setIsLoading(false);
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

    const switchingDatabase = worldCreationDatabaseRef.current !== null
      && settingsDraft.databasePath.trim() !== worldCreationDatabaseRef.current;
    if (switchingDatabase) {
      resetWorldCreation("正在切换数据库，原创建会话已结束。原请求仍可能在后台完成，可查看运行观测；不会自动重新发送。");
      worldCreationDatabaseRef.current = null;
      databaseSwitchRef.current = true;
      dashboardLoadIdRef.current += 1;
    }

    try {
      await desktopApi.saveAppSettings(settingsDraft);
      databaseSwitchRef.current = false;
      setStartupNotice("设置已保存。");
      await loadDashboard();
    } catch (error) {
      databaseSwitchRef.current = false;
      setErrorMessage(formatError("保存设置失败", error));
      if (switchingDatabase) await loadDashboard();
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
      {deleteTarget ? <ConfirmDialog danger busy={deleting} error={deleteError}
        title={`删除「${deleteTarget.name}」？`}
        message="这个世界关联的技能、记忆、剧情、存档和时间线都会被删除，无法撤销。"
        confirmLabel="删除世界"
        onCancel={() => { if (!deleting) setDeleteTarget(null); }}
        onConfirm={async () => {
          setDeleting(true);
          setDeleteError(null);
          try {
            await desktopApi.deleteWorldbook(deleteTarget.id);
            if (activeWorldbookId === deleteTarget.id) setActiveWorldbookId(null);
            setDeleteTarget(null);
            await loadDashboard();
          } catch (error) {
            setDeleteError(`删除失败：${error instanceof Error ? error.message : String(error)}`);
          } finally {
            setDeleting(false);
          }
        }} /> : null}
      {/* ─── Sidebar ─── */}
      <aside className="app-sidebar flex h-full shrink-0 flex-col border-r border-[var(--glass-border)] bg-[var(--sidebar-bg)]">
        <div className="app-brand flex shrink-0 items-center gap-3 px-4">
          <EdenMark size={30} />
          <div className="min-w-0">
            <div className="app-brand-name truncate text-[var(--text-primary)]">伊甸</div>
            <div className="app-brand-sub truncate">世界与故事工作区</div>
          </div>
        </div>

        <nav aria-label="主导航" className="min-h-0 flex-1 overflow-y-auto px-3 py-2">
          <button type="button" title="新建世界" className="app-new-world"
            onClick={() => { resetWorldCreation(); setActiveWorldbookId(null); setActiveSection("worldPlay"); }}>
            <span aria-hidden="true">＋</span><span>新建世界</span>
          </button>
          <NavGroup label="" items={mainGroup} active={activeSection === "worldPlay" && activeWorldbookId !== null ? null : activeSection} onSelect={setActiveSection} />
          {/* 世界子菜单：已创建的世界显示为子项（按 worldbookId 去重） */}
          {(() => {
            const seen = new Set<number>();
            const uniqueWorlds = data.worldbooks.filter((wb) => {
              if (seen.has(wb.worldbookId)) return false;
              seen.add(wb.worldbookId);
              return true;
            });
            const worldList = worldListView(uniqueWorlds, {
              collapsed: worldListCollapsed, showAll: worldListShowAll, query: worldListQuery,
              activeId: activeSection === "worldPlay" ? activeWorldbookId : null,
            });
            return (
              <div className="app-world-list">
                <button type="button" className="app-nav-heading app-world-toggle" aria-expanded={!worldListCollapsed}
                  onClick={() => updateWorldListCollapsed(!worldListCollapsed)} title={worldListCollapsed ? "展开我的世界" : "折叠我的世界"}>
                  <span className="app-world-toggle-label"><span aria-hidden="true" className="app-world-chevron" data-collapsed={worldListCollapsed || undefined}>›</span>我的世界</span>
                  <span className="app-world-count">{uniqueWorlds.length}</span>
                </button>
                {!worldListCollapsed && worldList.searchable ? <input type="search" className="app-world-search" value={worldListQuery}
                  placeholder="搜索世界" aria-label="搜索我的世界" onChange={(event) => setWorldListQuery(event.target.value)} /> : null}
                <div className="space-y-0.5">
                  {!worldListCollapsed && worldListQuery.trim() && worldList.searchable && worldList.items.length === 0
                    ? <p className="px-3 py-2 text-xs text-[var(--text-faint)]">没有匹配的世界</p> : null}
                  {worldList.items.map((wb) => {
                    const isActive = activeSection === "worldPlay" && activeWorldbookId === wb.worldbookId;
                    return (
                      <div key={wb.worldbookId} className="group relative flex items-center">
                        <button
                          type="button"
                          title={wb.worldbookName}
                          aria-current={isActive ? "page" : undefined}
                          onClick={() => {
                            setActiveWorldbookId(wb.worldbookId);
                            setActiveSection("worldPlay");
                          }}
                          className={`app-nav-item flex flex-1 items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
                            isActive
                              ? "bg-[var(--nav-active-bg)] font-medium text-[var(--nav-active-text)]"
                              : "text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
                          }`}
                        >
                          {(() => {
                            void worldThemeVersion;
                            const theme = resolveWorldTheme({ worldbookId: wb.worldbookId, name: wb.worldbookName, summary: wb.summary,
                              override: (() => { try { return localStorage.getItem(`eden.world-theme.${wb.worldbookId}`); } catch { return null; } })() }).theme;
                            const palette = theme[resolvedTheme];
                            return <span className="app-world-avatar" aria-hidden="true" title={`风格：${theme.name}`}
                              style={{ background: palette.accentSoft, color: palette.accentInk, fontFamily: theme.display }}>{wb.worldbookName.slice(0, 1)}</span>;
                          })()}
                          <span className="app-world-name">{wb.worldbookName}</span>
                        </button>
                        <button
                          type="button"
                          title="删除世界"
                          aria-label={`删除世界「${wb.worldbookName}」`}
                          onClick={(e) => {
                            e.stopPropagation();
                            setDeleteError(null);
                            setDeleteTarget({ id: wb.worldbookId, name: wb.worldbookName });
                          }}
                          className="absolute right-1 rounded p-1 text-[var(--text-faint)] opacity-0 transition hover:bg-rose-50 hover:text-rose-500 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                        >
                          <span className="text-xs">✕</span>
                        </button>
                      </div>
                    );
                  })}
                  {!worldListCollapsed && worldList.searchable && !worldListQuery.trim() && (worldListShowAll || worldList.hiddenCount > 0) ? <button type="button" className="app-world-more"
                    onClick={() => setWorldListShowAll(!worldListShowAll)}>
                    {worldListShowAll ? "收起" : `显示其余 ${worldList.hiddenCount} 个世界`}
                  </button> : null}
                  {worldCreationSession.messages.length > 0 && (activeWorldbookId || activeSection !== "worldPlay") ? <button type="button"
                    className="flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-xs text-[var(--text-muted)] hover:bg-[var(--nav-hover-bg)]"
                    onClick={() => {
                      setActiveWorldbookId(worldCreationSession.createdWorldId);
                      if (worldCreationSession.createdWorldId !== null) resetWorldCreation();
                      setActiveSection("worldPlay");
                    }}>
                    <span>↩</span><span>{worldCreationSession.createdWorldId !== null ? "进入刚创建的世界" : worldCreationSession.creation?.status === "RUNNING" ? "世界创建中" : worldCreationSession.request?.status === "RUNNING" ? "世界草案生成中" : "继续未保存草案"}</span>
                  </button> : null}
                </div>
              </div>
            );
          })()}
        </nav>

        <div className="app-sidebar-settings shrink-0 px-3 py-2">
          <details className="app-advanced-nav" open={["skills", "worldSkills", "runtime", "evals"].includes(activeSection) || undefined}>
            <summary className="cursor-pointer px-3 py-2 text-xs text-[var(--text-muted)]">高级设置</summary>
            <NavGroup label="" items={navSections.filter((section) => ["skills", "worldSkills", "runtime", "evals"].includes(section.key))} active={activeSection} onSelect={setActiveSection} />
          </details>
          <NavGroup label="" items={navSections.filter((section) => section.key === "models")} active={activeSection} onSelect={setActiveSection} />
          <button
            type="button"
            onClick={() => setActiveSection("settings")}
            className="app-nav-item flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
          >
            <NavigationIcon kind="settings" />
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
          isDialogueSection ? "flex h-full min-h-0 flex-col" : "mx-auto max-w-[1400px]"
        }`}>
          {startupNotice ? (
            <div className="mb-4 shrink-0 rounded-xl border border-emerald-200 bg-emerald-50 px-4 py-3 text-sm text-emerald-700">
              {startupNotice}
            </div>
          ) : null}
          {errorMessage ? (
            <div className="mb-4 shrink-0 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700">
              {errorMessage}
            </div>
          ) : null}

          {isDialogueSection ? <div className="min-h-0 flex-1">
          {activeSection === "worldPlay" && activeWorldbookId && data.worldbooks.some((world) => world.worldbookId === activeWorldbookId && world.sourceType === "WORLD_MODEL") ? (
            <ModelPlayPanel
              key={`${data.systemState?.databasePath}:${activeWorldbookId}`}
              worldbookId={activeWorldbookId}
              branches={data.branches}
              snapshots={data.snapshots}
              reloadDashboard={loadDashboard}
            />
          ) : activeSection === "worldPlay" && activeWorldbookId ? (
            <ChatPanel
              key={`${data.systemState?.databasePath}:${activeWorldbookId}`}
              worldbooks={data.worldbooks}
              worldbookVersions={data.worldbookVersions}
              branches={data.branches}
              snapshots={data.snapshots}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
              onNavigate={setActiveSection}
              activeWorldbookId={activeWorldbookId}
              playSession={playSession}
              narrativeHistory={narrativeHistory}
            />
          ) : null}
          {activeSection === "worldPlay" && !activeWorldbookId ? (
            <WorldCreationPanel
              key={worldCreationSession.epoch}
              worldbooks={data.worldbooks}
              onEnterWorld={(worldbookId, notice) => {
                if (worldCreationSessionRef.current.epoch !== worldCreationSession.epoch) return;
                resetWorldCreation();
                setStartupNotice(notice);
                setActiveWorldbookId(worldbookId);
                setActiveSection("worldPlay");
              }}
              session={worldCreationSession}
              onSessionChange={changeWorldCreationSession}
              isSessionCurrent={(epoch) => worldCreationSessionRef.current.epoch === epoch}
              onGenerate={() => worldCreationRequestRef.current!.start()}
              onCreate={() => worldCreationCommitRef.current!.start()}
              onRetryReview={() => worldCreationRequestRef.current!.retryReview()}
              databaseReady={worldCreationDatabaseRef.current !== null}
              enabledModules={worldCreationModules}
              onChangeEnabledModules={setWorldCreationModules}
              onOpenImportPackage={() => setImportPackageOpen(true)}
              onOpenNovelImport={() => setNovelImportOpen(true)}
            />
          ) : null}
          {importPackageOpen ? (
            <WorldPackageImportModal
              onClose={() => setImportPackageOpen(false)}
              onImported={async (imported) => {
                setImportPackageOpen(false);
                await loadDashboard();
                resetWorldCreation();
                setStartupNotice(`已导入世界「${imported.title}」（${imported.packageKind === "SAVE_ARCHIVE" ? `含 ${imported.turnCount} 回合进度` : "纯净世界种子"}）。`);
                setActiveWorldbookId(imported.worldbookId);
                setActiveSection("worldPlay");
              }}
            />
          ) : null}
          {novelImportOpen ? (
            <NovelImportModal
              onClose={() => setNovelImportOpen(false)}
              onWorldCreated={async (created) => {
                setNovelImportOpen(false);
                await loadDashboard();
                resetWorldCreation();
                if (created.worldbookId) {
                  setStartupNotice(`已从小说拆解创建世界「${created.title ?? "新世界"}」并完成作者核验。`);
                  setActiveWorldbookId(created.worldbookId);
                  setActiveSection("worldPlay");
                }
              }}
            />
          ) : null}
          </div> : null}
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
              key={data.systemState?.databasePath ?? "no-database"}
              databaseKey={data.systemState?.databasePath ?? ""}
              isDatabaseCurrent={(key) => !databaseSwitchRef.current && worldCreationDatabaseRef.current === key}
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
    <div className="desktop-titlebar flex h-8 shrink-0 items-center bg-[var(--topbar-bg)]">
      <div
        className="flex h-full flex-1 cursor-default select-none items-center px-4 text-xs font-medium text-[var(--text-muted)]"
        onPointerDown={handleStartDragging}
      >
        <span className="sr-only">伊甸</span>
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
  active: SectionKey | null;
  onSelect: (key: SectionKey) => void;
  collapsed?: boolean;
}) {
  return (
    <div className="app-nav-group">
      {!collapsed && label ? (
        <div className="app-nav-heading">{label}</div>
      ) : null}
      <div className="space-y-0.5">
        {items.map((item) => (
          <button
            key={item.key}
            type="button"
            title={item.label}
            aria-current={item.key === active ? "page" : undefined}
            onClick={() => onSelect(item.key)}
            className={`app-nav-item flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
              item.key === active
                ? "bg-[var(--nav-active-bg)] font-medium text-[var(--nav-active-text)]"
                : "text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)]"
            }`}
          >
            <NavigationIcon kind={item.key} />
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

// ─── Chat / Narrative Panel ───

type TreeHistoryPage = { cursor: number | null; loading: boolean; error: string | null };

function ChatPanel({
  worldbooks,
  worldbookVersions,
  branches,
  snapshots,
  isLoading,
  reloadDashboard,
  onNavigate,
  activeWorldbookId,
  playSession,
  narrativeHistory,
}: {
  worldbooks: WorldbookVersionSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  onNavigate: (section: SectionKey) => void;
  activeWorldbookId: number;
  playSession: PlaySessionStore;
  narrativeHistory: NarrativeHistoryStore;
}) {
  const [narrativeDraft, setNarrativeDraft] = useState<GenerateNarrativeTurnInput>({
    ...emptyNarrativeDraft,
    worldbookId: activeWorldbookId,
  });
  const [narrativeResult, setNarrativeResult] = useState<NarrativeTurnResult | null>(null);
  const [narrativeNodes, setNarrativeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [worldTreeNodes, setWorldTreeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [treePages, setTreePages] = useState<Record<number, TreeHistoryPage>>({});
  const treeLoadRef = useRef(0);
  const treeBusyRef = useRef(new Set<number>());
  const [olderCursor, setOlderCursor] = useState<number | null>(null);
  const [historyGap, setHistoryGap] = useState(false);
  const [olderLoading, setOlderLoading] = useState(false);
  const [olderError, setOlderError] = useState<string | null>(null);
  const olderRequestRef = useRef(0);
  const chatScrollRef = useRef<HTMLDivElement>(null);
  const composerContextRef = useRef<HTMLDivElement>(null);
  const prependAnchor = useRef<{ scope: PlayScope; scrollHeight: number; scrollTop: number } | null>(null);
  const [localSubmitting, setIsSubmitting] = useState(false);
  const [clueRecheckBusy, setClueRecheckBusy] = useState(false);
  const [backgroundRunning, setBackgroundRunning] = useState(false);
  const [generationStatus, setGenerationStatus] = useState<NarrativeGenerationStatus | null>(null);
  const isSubmitting = localSubmitting || backgroundRunning || clueRecheckBusy;
  const narrativeSubmittingRef = useRef(false);
  const playScopeRef = useRef<PlayScope | null>(null);
  const turnGuard = useRef(createPlayRequestGuard()).current;
  const clueRecheckGuard = useRef(createPlayRequestGuard()).current;
  const clueRecheckViewRef = useRef<NpcClueRecheckView | null>(null);
  const actionMatchGuard = useRef(createPlayRequestGuard()).current;
  const actionMatchBusyRef = useRef(false);
  const [isMatchingAction, setIsMatchingAction] = useState(false);
  const [actionMatchPreview, setActionMatchPreview] = useState<ActionMatchPreview | null>(null);
  const [actionMatchError, setActionMatchError] = useState<string | null>(null);
  const [actionOptionsView, setActionOptionsView] = useState<ActionMatchView | null>(null);
  const actionMatchPanelRef = useRef<HTMLElement>(null);
  const actionOptionsFocusRef = useRef(false);
  const [message, setMessage] = useState<string | null>(null);
  const [chatInput, setChatInput] = useState("");
  const [chapterDirection, setChapterDirection] = useState("");
  const [stageSelection, setStageSelection] = useState<{ scope: string; draft: WorldRuntimeDraftDetail } | null>(null);
  const [stageDraftRead, setStageDraftRead] = useState<StageDraftReadSnapshot | null>(null);
  const [isContinuingStory, setIsContinuingStory] = useState(false);
  const [waitingForPreparedChapter, setWaitingForPreparedChapter] = useState(false);
  const [continuationRevisionReload, setContinuationRevisionReload] = useState(0);
  const [historyLoad, setHistoryLoad] = useState<NarrativeHistoryLoad | null>(null);
  const autoStartedRef = useRef(false);
  const [actorStatus, setActorStatus] = useState<PlayableActorStatus | null>(null);
  const [actorStatusMessage, setActorStatusMessage] = useState("角色状态加载中...");
  const [narrativeStreamText, setNarrativeStreamText] = useState("");
  const narrativeRawStreamRef = useRef("");
  const narrativeStreamFlushTimerRef = useRef<number | null>(null);
  // 回合阶段进度；正文先审后显示时，已提交正文以打字机节奏呈现
  const [turnPhase, setTurnPhase] = useState<{ phase: TurnPhase; npcInvolved: boolean; startedAt: number } | null>(null);
  const turnPhaseRef = useRef<TurnPhase | null>(null);
  const [typewriterNodeId, setTypewriterNodeId] = useState<number | null>(null);
  const [savePanelMode, setSavePanelMode] = useState<"save" | "load" | "tree" | "status" | null>(null);
  const [saveTitle, setSaveTitle] = useState("");
  const [saveDescription, setSaveDescription] = useState("");
  const [isSaveActionSubmitting, setIsSaveActionSubmitting] = useState(false);
  const saveSubmittingRef = useRef(false);
  const [stateGraph, setStateGraph] = useState<SimulationStateGraph | null>(null);
  const [stateGraphMessage, setStateGraphMessage] = useState("状态图谱加载中...");
  const [sceneInteractions, setSceneInteractions] = useState<SceneInteractionModel | null>(null);
  const [sceneInteractionsMessage, setSceneInteractionsMessage] = useState("地点交互加载中...");
  const [scenePanelOpen, setScenePanelOpen] = useState(false);
  const [journalOpen, setJournalOpen] = useState(false);
  const [statusRailOpen, setStatusRailOpen] = useState(() => { try { return localStorage.getItem("eden.status-rail") !== "hidden"; } catch { return true; } });
  function toggleStatusRail() {
    setStatusRailOpen((open) => {
      try { localStorage.setItem("eden.status-rail", open ? "hidden" : "shown"); } catch { /* 仅本机偏好 */ }
      return !open;
    });
  }
  const [taskDiagnostics, setTaskDiagnostics] = useState<BranchTaskDiagnosticsDto | null>(null);
  const [taskDiagnosticsError, setTaskDiagnosticsError] = useState<string | null>(null);
  const [taskRepairScope, setTaskRepairScope] = useState<(PlayScope & { taskKey: string }) | null>(null);
  const taskRepairOpenRef = useRef<(PlayScope & { taskKey: string }) | null>(null);
  const [npcProfileScope, setNpcProfileScope] = useState<NpcProfileScope | null>(null);
  const [worldKnowledgeScope, setWorldKnowledgeScope] = useState<WorldKnowledgeScope | null>(null);
  const worldKnowledgeOpenRef = useRef<WorldKnowledgeScope | null>(null);
  const [dialogueTarget, setDialogueTarget] = useState<SceneInteraction | null>(null);
  const [isSceneRefreshing, setIsSceneRefreshing] = useState(true);
  const sceneLoadIdRef = useRef(0);
  const chatInputRef = useRef<HTMLTextAreaElement>(null);
  const streamUnlistenRef = useRef<(() => void) | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      turnGuard.invalidate();
      clueRecheckGuard.invalidate();
      actionMatchGuard.invalidate();
      streamUnlistenRef.current?.();
      clearStreamingTimer(narrativeStreamFlushTimerRef);
    };
  }, []);

  function showDraft(scope: PlayScope) {
    playScopeRef.current = scope;
    const draft = playSession.read(scope);
    setChatInput(draft.chatInput);
    setChapterDirection(draft.chapterDirection);
  }

  function editChatInput(value: string) {
    if (!playScopeRef.current) return;
    invalidateActionMatch();
    playSession.update(playScopeRef.current, "chatInput", value);
    setChatInput(value);
  }

  function editChapterDirection(value: string) {
    if (!playScopeRef.current) return;
    playSession.update(playScopeRef.current, "chapterDirection", value);
    setChapterDirection(value);
  }

  function selectDialogueTarget(target: SceneInteraction | null) {
    if (!playScopeRef.current) return;
    invalidateActionMatch();
    playSession.setDialogueTarget(playScopeRef.current, target?.group.targetKey
      ? { targetKey: target.group.targetKey, actionId: target.action.id } : null);
    setDialogueTarget(target);
  }

  useEffect(() => {
    if (activeWorldbookId && narrativeDraft.worldbookId !== activeWorldbookId) {
      clueRecheckGuard.invalidate();
      autoStartedRef.current = false;
      setHistoryLoad(null);
      setActorStatus(null);
      setActorStatusMessage("角色状态加载中...");
      setStateGraph(null);
      setStateGraphMessage("状态图谱加载中...");
      setSceneInteractions(null);
      setScenePanelOpen(false);
      setJournalOpen(false);
      setTaskDiagnostics(null);
      taskRepairOpenRef.current = null;
      setTaskRepairScope(null);
      setNpcProfileScope(null);
      worldKnowledgeOpenRef.current = null;
      setWorldKnowledgeScope(null);
      setDialogueTarget(null);
      setChapterDirection("");
      setChatInput("");
      setSceneInteractionsMessage("地点交互加载中...");
      setNarrativeDraft((current) => ({ ...current, worldbookId: activeWorldbookId, branchId: null, selectedChoice: null, customInput: null }));
      setNarrativeResult(null);
      setNarrativeNodes([]);
      setWorldTreeNodes([]);
    }
  }, [activeWorldbookId, narrativeDraft.worldbookId]);

  async function refreshPlayContext(worldbookId: number, branchId: number | null) {
    invalidateActionMatch();
    setStageDraftRead(null);
    const loadId = ++sceneLoadIdRef.current;
    olderRequestRef.current += 1;
    setOlderLoading(false);
    setOlderError(null);
    setIsSceneRefreshing(true);
    setHistoryLoad({ worldbookId, branchId, status: "loading" });
    setSceneInteractions(null);
    setStateGraph(null);
    setTaskDiagnostics(null);
    setTaskDiagnosticsError(null);
    setActorStatus(null);
    setActorStatusMessage("角色状态加载中...");
    setStateGraphMessage("状态图谱加载中...");
    setSceneInteractionsMessage("正在更新当前目标与可用行动...");
    const [scene, graph, actor, generation] = await Promise.allSettled([
      desktopApi.getSceneInteractions(worldbookId, branchId),
      desktopApi.getSimulationStateGraph(worldbookId, branchId),
      desktopApi.getPlayableActorStatus(worldbookId, branchId),
      desktopApi.getNarrativeGenerationStatus(worldbookId, branchId),
    ]);
    if (!mountedRef.current || loadId !== sceneLoadIdRef.current) return;
    // Resolve an implicit active branch once, then read its history explicitly.
    // A failed history read must never become an empty, playable opening.
    let history: NarrativeHistoryLoad = { worldbookId, branchId, status: "error", error: "当前时间线加载失败，请重试。" };
    if (scene.status === "fulfilled" && graph.status === "fulfilled" && generation.status === "fulfilled"
      && scene.value.worldbookId === worldbookId && graph.value.worldbookId === worldbookId
      && scene.value.branchId === graph.value.branchId && (branchId === null || graph.value.branchId === branchId)
      && samePlayScope(graph.value, generation.value)) {
      try {
        const scope = { worldbookId, branchId: graph.value.branchId };
        playScopeRef.current = scope;
        const recovered = reconcilePlayReceipt(playSession, scope, generation.value);
        if ((recovered || generation.value.stage === "FAILED") && !localSubmitting) setMessage(generation.value.stage === "FAILED"
          ? narrativeFailureMessage(generation.value.failureKind)
          : narrativeOutcomeMessage(generation.value.outcome, true));
        setGenerationStatus(generation.value);
        setBackgroundRunning(generation.value.running);
        const page = await desktopApi.listNarrativeNodePage(worldbookId, graph.value.branchId);
        if (!mountedRef.current || loadId !== sceneLoadIdRef.current) return;
        const loaded = narrativeHistory.latest(scope, page);
        setNarrativeNodes(loaded.nodes);
        if (!localSubmitting && generation.value.stage === "SUCCEEDED" && generation.value.outcome === "NOT_EXECUTED") {
          const recoveredNode = loaded.nodes.find(node => node.id === generation.value.resultNodeId);
          if (recoveredNode?.id === loaded.nodes[0]?.id) setMessage(narrativeOutcomeMessage(generation.value.outcome, true, recoveredNode?.progress));
        }
        setOlderCursor(loaded.nextBeforeNodeId);
        setHistoryGap(loaded.fillingGap);
        showDraft({ worldbookId, branchId: graph.value.branchId });
        history = { worldbookId, branchId, status: "ready" };
        try {
          const diagnosis = await desktopApi.getBranchTaskDiagnostics(worldbookId, graph.value.branchId);
          if (!mountedRef.current || loadId !== sceneLoadIdRef.current) return;
          if (!samePlayScope(scope, diagnosis)) throw new Error("章节诊断与当前时间线不一致");
          setTaskDiagnostics(diagnosis);
        } catch {
          if (!mountedRef.current || loadId !== sceneLoadIdRef.current) return;
          setTaskDiagnosticsError("章节状态未能核对，续章暂不可用。可重新加载当前进度；已有行动仍可使用。");
        }
      } catch (error) {
        history.error = formatError("剧情记录加载失败", error);
      }
    } else if (generation.status === "rejected") {
      history.error = formatError("后台生成状态读取失败，请重新加载当前进度", generation.reason);
    }
    if (!mountedRef.current || loadId !== sceneLoadIdRef.current) return;
    if (history.status === "error") {
      setBackgroundRunning(false);
      setGenerationStatus(null);
    }
    setHistoryLoad(history);
    if (scene.status === "fulfilled") {
      setSceneInteractions(scene.value);
      setSceneInteractionsMessage("");
      if (history.status === "ready") {
        const scope = { worldbookId, branchId: scene.value.branchId };
        const savedTarget = playSession.dialogueTarget(scope);
        const target = savedTarget ? npcDialogueTargets(scene.value).find((item) => item.group.targetKey === savedTarget.targetKey && item.action.id === savedTarget.actionId) ?? null : null;
        setDialogueTarget(target);
        if (savedTarget && !target) {
          playSession.setDialogueTarget(scope, null);
          // 走开后交谈自然结束，不当作错误提示；人物仍在场却不能交谈时才说明
          const stillHere = scene.value.visibleActors.some((actor) => actor.entityKey === savedTarget.targetKey);
          if (stillHere) setMessage("这个人物现在不能交谈，输入已保留，可以换个对象或自由行动。");
        }
      }
    } else {
      setSceneInteractionsMessage(formatError("地点交互加载失败", scene.reason));
    }
    setStateGraph(graph.status === "fulfilled" ? graph.value : null);
    setStateGraphMessage(graph.status === "fulfilled" ? "" : formatError("状态图谱加载失败", graph.reason));
    setActorStatus(actor.status === "fulfilled" ? actor.value : null);
    setActorStatusMessage(actor.status === "fulfilled" ? "" : formatError("角色状态加载失败", actor.reason));
    setIsSceneRefreshing(false);
  }

  useEffect(() => {
    if (!narrativeDraft.worldbookId) return;
    void refreshPlayContext(narrativeDraft.worldbookId, narrativeResult?.branchId ?? narrativeDraft.branchId);
    return () => { sceneLoadIdRef.current += 1; };
  }, [narrativeDraft.branchId, narrativeDraft.worldbookId, narrativeResult?.branchId]);

  useEffect(() => {
    if (!generationStatus?.running || localSubmitting) return;
    const scope = { worldbookId: generationStatus.worldbookId, branchId: generationStatus.branchId };
    return watchNarrativeGeneration({ scope,
      readStatus: (target) => desktopApi.getNarrativeGenerationStatus(target.worldbookId, target.branchId),
      isCurrent: () => mountedRef.current && samePlayScope(playScopeRef.current, scope),
      onComplete: async (status) => {
        if (status.stage === "FAILED") setMessage(narrativeFailureMessage(status.failureKind));
        else if (status.stage === "SUCCEEDED") setMessage(narrativeOutcomeMessage(status.outcome, true));
        // Promote the initially implicit active branch before an explicit refresh;
        // otherwise history.branchId would differ from the requested null scope.
        setNarrativeDraft((current) => ({ ...current, branchId: scope.branchId }));
        setNarrativeResult(null);
        await refreshPlayContext(scope.worldbookId, scope.branchId);
      },
      onError: (error) => {
        setBackgroundRunning(false);
        setGenerationStatus(null);
        setHistoryLoad({ worldbookId: scope.worldbookId, branchId: narrativeResult?.branchId ?? narrativeDraft.branchId,
          status: "error", error: formatError("后台生成状态读取失败，请重新加载当前进度", error) });
      },
    });
  }, [generationStatus, localSubmitting]);

  async function loadEarlierHistory() {
    const scope = playScopeRef.current;
    if (!scope || olderCursor === null || olderLoading || isSubmitting || isSceneRefreshing) return;
    const cursor = olderCursor;
    const request = ++olderRequestRef.current;
    setOlderLoading(true); setOlderError(null);
    try {
      const page = await desktopApi.listNarrativeNodePage(scope.worldbookId, scope.branchId, cursor);
      if (!mountedRef.current || request !== olderRequestRef.current || !samePlayScope(scope, playScopeRef.current)) return;
      const loaded = narrativeHistory.earlier(scope, cursor, page);
      if (chatScrollRef.current) prependAnchor.current = { scope, scrollHeight: chatScrollRef.current.scrollHeight, scrollTop: chatScrollRef.current.scrollTop };
      setNarrativeNodes(loaded.nodes);
      setOlderCursor(loaded.nextBeforeNodeId); setHistoryGap(loaded.fillingGap);
      publishTreeHistory();
    } catch (error) {
      if (mountedRef.current && request === olderRequestRef.current && samePlayScope(scope, playScopeRef.current)) setOlderError(formatError("更早内容加载失败", error));
    } finally {
      if (mountedRef.current && request === olderRequestRef.current) setOlderLoading(false);
    }
  }

  useLayoutEffect(() => {
    const anchor = prependAnchor.current;
    if (anchor && chatScrollRef.current && samePlayScope(anchor.scope, playScopeRef.current)) {
      chatScrollRef.current.scrollTop = prependScrollTop(anchor, chatScrollRef.current.scrollHeight);
    }
    prependAnchor.current = null;
  }, [narrativeNodes]);

  function publishTreeHistory() {
    const nodes = branches.filter((branch) => branch.worldbookId === narrativeDraft.worldbookId)
      .flatMap((branch) => narrativeHistory.read({ worldbookId: branch.worldbookId, branchId: branch.id }).nodes);
    setWorldTreeNodes(nodes.sort((a, b) => -compareHistoryNodes(a, b)));
    setTreePages((current) => Object.fromEntries(branches.filter((branch) => branch.worldbookId === narrativeDraft.worldbookId)
      .map((branch) => [branch.id, { cursor: narrativeHistory.read({ worldbookId: branch.worldbookId, branchId: branch.id }).nextBeforeNodeId,
        loading: current[branch.id]?.loading ?? false, error: current[branch.id]?.error ?? null }])));
  }

  async function loadEarlierTreeBranch(branchId: number) {
    const branch = branches.find((item) => item.id === branchId && item.worldbookId === narrativeDraft.worldbookId);
    if (!branch || isSubmitting || treeBusyRef.current.has(branchId) || olderLoading) return;
    const scope = { worldbookId: branch.worldbookId, branchId };
    const cursor = narrativeHistory.read(scope).nextBeforeNodeId;
    if (cursor === null && !treePages[branchId]?.error) return;
    const epoch = treeLoadRef.current;
    treeBusyRef.current.add(branchId);
    setTreePages((current) => ({ ...current, [branchId]: { cursor, loading: true, error: null } }));
    try {
      const page = await desktopApi.listNarrativeNodePage(scope.worldbookId, branchId, cursor);
      if (!mountedRef.current || epoch !== treeLoadRef.current) return;
      const loaded = cursor === null ? narrativeHistory.latest(scope, page) : narrativeHistory.earlier(scope, cursor, page);
      publishTreeHistory();
      if (samePlayScope(scope, playScopeRef.current)) {
        if (chatScrollRef.current) prependAnchor.current = { scope, scrollHeight: chatScrollRef.current.scrollHeight, scrollTop: chatScrollRef.current.scrollTop };
        setNarrativeNodes(loaded.nodes); setOlderCursor(loaded.nextBeforeNodeId); setHistoryGap(loaded.fillingGap);
      }
    } catch (error) {
      if (mountedRef.current && epoch === treeLoadRef.current) setTreePages((current) => ({ ...current,
        [branchId]: { cursor: narrativeHistory.read(scope).nextBeforeNodeId, loading: false, error: formatError("历史加载失败", error) } }));
    } finally {
      treeBusyRef.current.delete(branchId);
      if (mountedRef.current && epoch === treeLoadRef.current) setTreePages((current) => ({ ...current,
        [branchId]: { ...(current[branchId] ?? { cursor, error: null }), loading: false } }));
    }
  }

  useEffect(() => {
    const epoch = ++treeLoadRef.current;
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

      const pages = await Promise.allSettled(worldBranches.map((branch) => desktopApi.listNarrativeNodePage(narrativeDraft.worldbookId, branch.id)));
      if (!mountedRef.current || epoch !== treeLoadRef.current) return;
      const errors: Record<number, TreeHistoryPage> = {};
      pages.forEach((result, index) => {
        const scope = { worldbookId: narrativeDraft.worldbookId, branchId: worldBranches[index].id };
        try {
          if (result.status === "rejected") throw result.reason;
          const loaded = narrativeHistory.latest(scope, result.value);
          errors[scope.branchId] = { cursor: loaded.nextBeforeNodeId, loading: false, error: null };
        } catch (error) {
          errors[scope.branchId] = { cursor: narrativeHistory.read(scope).nextBeforeNodeId, loading: false, error: formatError("历史加载失败", error) };
        }
      });
      publishTreeHistory();
      setTreePages(errors);
      if (playScopeRef.current) {
        const loaded = narrativeHistory.read(playScopeRef.current);
        setOlderCursor(loaded.nextBeforeNodeId); setHistoryGap(loaded.fillingGap);
      }
    }

    void loadWorldTreeNodes();
    return () => { treeLoadRef.current += 1; };
  }, [branches, narrativeDraft.worldbookId, narrativeNodes[0]?.id]);

  useEffect(() => {
    scrollReadingToEnd(chatScrollRef.current);
  }, [narrativeNodes[0]?.id, isSubmitting]);

  const requestedBranchId = narrativeResult?.branchId ?? narrativeDraft.branchId;
  const readiness = narrativeReadiness({ worldbookId: narrativeDraft.worldbookId, activeWorldbookId, branchId: requestedBranchId,
    history: historyLoad, scene: sceneInteractions, graph: stateGraph, refreshing: isSceneRefreshing });
  const currentWorldVersionId = confirmedRuntimeVersion(actorStatus, readiness === "ready" && sceneInteractions
    ? { worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId } : null);
  const selectedWorldbook = displayedWorldVersion(worldbookVersions, narrativeDraft.worldbookId, currentWorldVersionId);
  // 世界风格：玩家选择 > 世界数据声明 > 关键词推断 > 稳定分配，见 core/ui/world-theme.ts
  const themeOverride = useWorldThemeOverride(selectedWorldbook?.worldbookId ?? null);
  const worldEntity = stateGraph?.worldbookId === selectedWorldbook?.worldbookId
    ? stateGraph?.entities.find((entity) => entity.entityType === "WORLD") ?? null : null;
  const worldTheme = useMemo(() => selectedWorldbook ? resolveWorldTheme({
    worldbookId: selectedWorldbook.worldbookId, name: selectedWorldbook.worldbookName, summary: selectedWorldbook.summary,
    worldPayload: worldEntity?.payload, worldSummary: worldEntity?.summary, override: themeOverride,
  }) : null, [selectedWorldbook?.worldbookId, selectedWorldbook?.worldbookName, selectedWorldbook?.summary, worldEntity?.payload, worldEntity?.summary, themeOverride]);
  useApplyWorldTheme(worldTheme);
  const historyMatchesScope = narrativeDraft.worldbookId === activeWorldbookId && historyLoad?.worldbookId === narrativeDraft.worldbookId
    && historyLoad.branchId === requestedBranchId && (historyLoad.status === "ready"
      || (historyLoad.status === "loading" && narrativeNodes.length > 0 && narrativeNodes.every((node) =>
        node.worldbookId === narrativeDraft.worldbookId && node.branchId === (requestedBranchId ?? playScopeRef.current?.branchId))));
  const timelineNodes = useMemo(() => historyMatchesScope ? [...narrativeNodes].reverse() : [], [historyMatchesScope, narrativeNodes]);
  const canEnterNarrative = worldbooks.length > 0 && narrativeDraft.worldbookId !== 0 && selectedWorldbook !== null;
  const latestNode = historyMatchesScope ? narrativeNodes[0] ?? null : null;
  const stageScope = `${narrativeDraft.worldbookId}:${requestedBranchId ?? sceneInteractions?.branchId}:${latestNode?.id}`;
  const requestedStage = stageSelection?.scope === stageScope ? stageSelection.draft : null;
  const stageChoice = resolveStageSelection(requestedStage, stageDraftRead, stageScope, worldbookVersions, narrativeDraft.worldbookId, currentWorldVersionId);
  const selectedStage = stageChoice.draft;
  const stageChoiceBlocked = stageChoice.status === "checking" || stageChoice.status === "invalid";
  const latestNoExecution = narrativeNoExecutionFeedback(latestNode?.outcome
    ?? (latestNode?.id === narrativeResult?.nodeId ? narrativeResult?.outcome : undefined),
  latestNode?.progress ?? (latestNode?.id === narrativeResult?.nodeId ? narrativeResult?.progress : undefined));
  const quickChoices = useMemo(
    () => visibleNarrativeChoices(narrativeResult?.choiceSet ?? latestNode?.choiceSet ?? [], sceneInteractions),
    [latestNode?.choiceSet, narrativeResult?.choiceSet, sceneInteractions],
  );
  const currentTaskName = narrativeResult?.currentTask?.trim() || latestNode?.currentTask?.trim();
  const chapterFeedback = useMemo(() => storyChapterFeedback({
    graph: stateGraph,
    worldbookId: narrativeDraft.worldbookId,
    branchId: narrativeResult?.branchId ?? narrativeDraft.branchId,
    currentTaskName,
  }), [stateGraph, narrativeDraft.worldbookId, narrativeDraft.branchId, narrativeResult?.branchId, currentTaskName]);
  const dialogueTargets = useMemo(() => npcDialogueTargets(sceneInteractions), [sceneInteractions]);
  const journal = useMemo(() => storyJournal({ graph: readiness === "ready" ? stateGraph : null,
    worldbookId: narrativeDraft.worldbookId, branchId: requestedBranchId, currentTaskName,
  }), [readiness, stateGraph, narrativeDraft.worldbookId, requestedBranchId, currentTaskName]);
  const objectiveActions = useMemo(() => currentObjectiveActions(journal, sceneInteractions, stateGraph), [journal, sceneInteractions, stateGraph]);
  const otherChoices = useMemo(() => {
    const focusedActions = new Set(objectiveActions.map(interactionKey));
    return quickChoices.filter((choice) => {
      const interaction = resolveChoiceInteraction(choice, sceneInteractions);
      return !interaction || !focusedActions.has(interactionKey(interaction));
    });
  }, [objectiveActions, quickChoices, sceneInteractions]);
  const inputInference = useMemo(() => chatInput.trim() && !dialogueTarget
    ? inferSceneInteraction(chatInput, sceneInteractions) : null, [chatInput, dialogueTarget, sceneInteractions]);
  const chapterKey = journal.current?.key ?? null;
  const chapterKeyRef = useRef(chapterKey);
  useEffect(() => {
    if (clearsDraftOnNewChapter(chapterKeyRef.current, chapterKey, inputInference)) setChatInput("");
    if (chapterKey) chapterKeyRef.current = chapterKey;
    // 只在章节变化时判断，草稿本身的修改不触发
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chapterKey]);
  // A saved local read is a turn, so it must not replace the formal opening.
  // timelineNodes is empty until this exact world's/branch's history is loaded.
  const recordActions = useMemo(() => readiness === "ready" && timelineNodes.length > 0
    ? itemRecordActions(sceneInteractions) : [], [readiness, timelineNodes.length, sceneInteractions]);
  const recordInputOption = useMemo(() => !dialogueTarget && readiness === "ready" && timelineNodes.length > 0
    ? itemRecordInputOption(chatInput, sceneInteractions) : null, [chatInput, dialogueTarget, readiness, timelineNodes.length, sceneInteractions]);
  const inspectionHeadNodeId = narrativeResult?.nodeId ?? latestNode?.id ?? null;
  const inspectionSceneVersion = sceneLoadIdRef.current;
  const clueRecheckView = useMemo<NpcClueRecheckView | null>(() => {
    const task = journal.current, objective = task?.objectives.find(item => item.status === "next");
    if (readiness !== "ready" || !sceneInteractions || !inspectionHeadNodeId || !task || objective?.kind !== "TALK") return null;
    return { worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId,
      headNodeId: inspectionHeadNodeId, sceneVersion: inspectionSceneVersion,
      taskKey: task.key, taskName: task.name, objectiveId: objective.id };
  }, [readiness, sceneInteractions, inspectionHeadNodeId, inspectionSceneVersion, journal]);
  clueRecheckViewRef.current = clueRecheckView;
  const clueRecheckSources = useMemo(() => clueRecheckView ? npcClueRecheckSources(narrativeNodes, clueRecheckView) : [],
    [narrativeNodes, clueRecheckView]);
  const inspectionOptions = useMemo(() => !dialogueTarget && !recordInputOption && readiness === "ready" && timelineNodes.length > 0
    ? inspectionInputOptions(chatInput, journal, sceneInteractions, { headNodeId: inspectionHeadNodeId, sceneVersion: inspectionSceneVersion }) : [],
  [chatInput, dialogueTarget, recordInputOption, readiness, timelineNodes.length, journal, sceneInteractions, inspectionHeadNodeId, inspectionSceneVersion]);
  const primaryInspectionOption = singleInspectionInputOption(inspectionOptions);
  const actionsRefreshing = readiness !== "ready";
  const actionMatchView: ActionMatchView | null = readiness === "ready" && sceneInteractions && inspectionHeadNodeId && timelineNodes.length > 0
    ? { worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId, headNodeId: inspectionHeadNodeId,
      sceneVersion: inspectionSceneVersion, inputText: chatInput } : null;
  const currentActionMatchPreview = actionMatchPreviewCurrent(actionMatchPreview, actionMatchView) ? actionMatchPreview : null;
  const canMatchAction = Boolean(actionMatchView && chatInput.trim() && !dialogueTarget && !recordInputOption && inspectionOptions.length === 0
    && sceneInteractions?.mode === "FREE_ROAM" && !sceneFreeInputBlockReason(sceneInteractions) && canOfferActionMatching(inputInference));
  const needsActionOptions = ordinarySendNeedsActionOptions(inputInference, canMatchAction);
  const currentActionOptions = needsActionOptions && sameActionMatchView(actionOptionsView, actionMatchView);
  useEffect(() => {
    if (!currentActionOptions || !actionOptionsFocusRef.current) return;
    actionOptionsFocusRef.current = false;
    actionMatchPanelRef.current?.focus({ preventScroll: true });
    revealInScrollRegion(composerContextRef.current, actionMatchPanelRef.current);
  }, [currentActionOptions, actionOptionsView]);
  useEffect(() => {
    if (!currentActionMatchPreview) return;
    // The result is bound to this exact view/input. Reveal it locally without
    // moving the fixed workspace or focusing an executable confirmation button.
    composerContextRef.current?.scrollTo({ top: 0, behavior: "auto" });
    actionMatchPanelRef.current?.focus({ preventScroll: true });
  }, [currentActionMatchPreview]);
  const confirmedTaskDiagnostics = readiness === "ready" && taskDiagnosticsMatch(taskDiagnostics, playScopeRef.current) ? taskDiagnostics : null;
  const canContinueStory = Boolean(confirmedTaskDiagnostics?.continuation.allowed);
  const continuationRevisionView = useMemo<ContinuationRevisionView | null>(() =>
    canContinueStory && sceneInteractions && inspectionHeadNodeId && timelineNodes.length > 0
      ? { worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId,
        headNodeId: inspectionHeadNodeId, sceneVersion: inspectionSceneVersion } : null,
  [canContinueStory, sceneInteractions, inspectionHeadNodeId, inspectionSceneVersion, timelineNodes.length]);
  const [hasRevisableContinuation, setHasRevisableContinuation] = useState(false);
  // 后台预备下一章：章节结束、玩家没写想法也没选阶段玩法时，过一会儿按默认路线先生成并核验好
  const [prepareNextChapter, setPrepareNextChapter] = useState(readPrepareSetting);
  const [, setPreparationVersion] = useState(0);
  const chapterPreparation = useRef(createChapterPreparation({
    prepare: (worldbookId, branchId) => desktopApi.prepareStoryContinuation(worldbookId, branchId),
    ready: (worldbookId, branchId) => desktopApi.preparedStoryContinuationReady(worldbookId, branchId),
    onChange: () => setPreparationVersion((version) => version + 1),
  })).current;
  const preparationKey = continuationRevisionView
    ? preparationScope(continuationRevisionView.worldbookId, continuationRevisionView.branchId, continuationRevisionView.headNodeId) : null;
  const preparation = chapterPreparation.status(preparationKey);
  const defaultContinuationRoute = !chapterDirection.trim() && !selectedStage && !hasRevisableContinuation;
  useEffect(() => {
    if (!continuationRevisionView || !preparationKey) return;
    void chapterPreparation.check(preparationKey, continuationRevisionView.worldbookId, continuationRevisionView.branchId);
  }, [chapterPreparation, continuationRevisionView, preparationKey]);
  useEffect(() => {
    if (!prepareNextChapter || !continuationRevisionView || !preparationKey || !defaultContinuationRoute
      || isSubmitting || actionsRefreshing || chapterPreparation.status(preparationKey) !== "idle") return;
    const { worldbookId, branchId } = continuationRevisionView;
    const timer = window.setTimeout(() => chapterPreparation.start(preparationKey, worldbookId, branchId), PREPARE_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [prepareNextChapter, continuationRevisionView, preparationKey, defaultContinuationRoute, isSubmitting, actionsRefreshing, chapterPreparation]);
  const repairableTasks =confirmedTaskDiagnostics?.tasks.filter((task) => task.repairable) ?? [];
  const currentObjective = actionsRefreshing ? readiness === "error" ? "当前进度加载失败，请重试" : "正在加载当前进度…"
    : chapterFeedback.currentObjective || (timelineNodes.length === 0 ? "等待开场确认目标" : chapterFeedback.ready ? "暂无进行中的目标" : "当前目标暂未加载");
  const currentBranch = useMemo(
    () => resolveCurrentBranch({
      worldbookId: narrativeDraft.worldbookId,
      confirmedBranchId: narrativeResult?.branchId ?? narrativeDraft.branchId,
      graph: stateGraph,
      branches,
    }),
    [branches, narrativeDraft.branchId, narrativeDraft.worldbookId, narrativeResult?.branchId, stateGraph],
  );
  const worldSnapshots = useMemo(
    () => snapshots.filter((snapshot) => snapshot.worldbookId === narrativeDraft.worldbookId),
    [narrativeDraft.worldbookId, snapshots],
  );
  const freeInputLocked = Boolean(sceneFreeInputBlockReason(sceneInteractions));

  useEffect(() => {
    if (taskRepairScope && (taskRepairScope.worldbookId !== activeWorldbookId
      || (requestedBranchId !== null && taskRepairScope.branchId !== requestedBranchId)
      || (stateGraph !== null && taskRepairScope.branchId !== stateGraph.branchId))) closeTaskRepair();
  }, [activeWorldbookId, requestedBranchId, stateGraph, taskRepairScope]);

  function closeTaskRepair() { taskRepairOpenRef.current = null; setTaskRepairScope(null); }
  function openTaskRepair(taskKey: string) {
    if (!confirmedTaskDiagnostics || confirmedTaskDiagnostics.readOnly || actionsRefreshing || isSubmitting || narrativeSubmittingRef.current
      || isSaveActionSubmitting || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current
      || !confirmedTaskDiagnostics.tasks.some((task) => task.taskKey === taskKey && task.repairable)) return;
    const scope = { worldbookId: confirmedTaskDiagnostics.worldbookId, branchId: confirmedTaskDiagnostics.branchId, taskKey };
    taskRepairOpenRef.current = scope; setTaskRepairScope(scope);
    setJournalOpen(false); setSavePanelMode(null); setScenePanelOpen(false);
  }

  useEffect(() => {
    if (npcProfileScope && (npcProfileScope.worldbookId !== activeWorldbookId
      || (requestedBranchId !== null && requestedBranchId !== npcProfileScope.branchId)
      || (stateGraph !== null && stateGraph.branchId !== npcProfileScope.branchId))) setNpcProfileScope(null);
  }, [activeWorldbookId, requestedBranchId, stateGraph, npcProfileScope]);

  useEffect(() => {
    if (worldKnowledgeScope && (worldKnowledgeScope.worldbookId !== activeWorldbookId
      || (requestedBranchId !== null && requestedBranchId !== worldKnowledgeScope.branchId)
      || (stateGraph !== null && stateGraph.branchId !== worldKnowledgeScope.branchId))) closeWorldKnowledge();
  }, [activeWorldbookId, requestedBranchId, stateGraph, worldKnowledgeScope]);

  function closeWorldKnowledge() {
    worldKnowledgeOpenRef.current = null;
    setWorldKnowledgeScope(null);
  }

  function openWorldKnowledge() {
    if (readiness !== "ready" || !sceneInteractions || sceneInteractions.worldbookId !== activeWorldbookId
      || isSubmitting || narrativeSubmittingRef.current || saveSubmittingRef.current || isSaveActionSubmitting || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    const scope = { worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId };
    worldKnowledgeOpenRef.current = scope;
    setWorldKnowledgeScope(scope);
    setJournalOpen(false); setSavePanelMode(null); setScenePanelOpen(false);
  }

  function openNpcProfile(entity: InteractionEntity) {
    if (readiness !== "ready" || !sceneInteractions || isSubmitting || narrativeSubmittingRef.current || isSaveActionSubmitting
      || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || !canEditVisibleNpc(entity) || !sceneInteractions.visibleActors.some((actor) => actor.entityKey === entity.entityKey && canEditVisibleNpc(actor))) return;
    setJournalOpen(false); setSavePanelMode(null);
    setNpcProfileScope({ worldbookId: sceneInteractions.worldbookId, branchId: sceneInteractions.branchId, entityKey: entity.entityKey });
  }

  // Only a confirmed empty history may start the opening automatically.
  useEffect(() => {
    if (readiness === "ready" && canEnterNarrative && narrativeNodes.length === 0 && !isSubmitting && !isSaveActionSubmitting && !npcProfileScope && !worldKnowledgeScope && !taskRepairScope && !autoStartedRef.current
      && generationStatus?.stage === "IDLE" && playScopeRef.current && !playSession.hasAttempted(playScopeRef.current)) {
      autoStartedRef.current = true;
      void handleOpening("AUTHOR");
    }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [readiness, canEnterNarrative, narrativeNodes.length, isSubmitting, isSaveActionSubmitting, narrativeDraft.worldbookId, npcProfileScope, worldKnowledgeScope, taskRepairScope, generationStatus]);

  useEffect(() => {
    if (savePanelMode !== "save") return;
    const scene = narrativeResult?.currentScene ?? latestNode?.currentScene ?? "当前进度";
    const timeText = new Date().toLocaleString("zh-CN", { hour12: false });
    setSaveTitle(`${scene} / ${timeText}`);
    // 用玩家能认出的进度描述存档，而不是最后一次点的按钮
    // 已完成列表的顺序取决于图谱，按步骤完成所在的节点找出最近完成的一章
    const lastNode = (task: (typeof journal.completed)[number]) =>
      Math.max(0, ...task.objectives.map((objective) => objective.source?.sourceNodeId ?? 0));
    const finishedName = journal.current?.name
      ?? [...journal.completed].sort((a, b) => lastNode(b) - lastNode(a))[0]?.name;
    const progress = canContinueStory ? (finishedName ? `「${finishedName}」已完成` : "这一段已完成")
      : chapterFeedback.currentObjective ? `下一步：${chapterFeedback.currentObjective}` : null;
    setSaveDescription(progress ?? (latestNode?.inputText?.trim() ? latestNode.inputText : latestNode?.selectedChoice || narrativeResult?.summary || ""));
  }, [latestNode, narrativeResult, savePanelMode, canContinueStory, journal, chapterFeedback.currentObjective]);

  async function handleSendAction(choice?: NarrativeChoice, interaction?: {
    group: InteractionActionGroup;
    action: InteractionAction;
  }) {
    if (actionMatchBusyRef.current) { setMessage("正在匹配已有行动，请等待结果；尚未执行。"); return; }
    if (narrativeSubmittingRef.current || isSubmitting || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    if (actionsRefreshing) {
      setMessage("当前时间线尚未加载完成，请等待加载或点击重试。");
      return;
    }
    if (timelineNodes.length === 0) {
      await handleOpening("AUTHOR");
      return;
    }
    if (!choice && !interaction && currentActionMatchPreview?.result.status === "MATCHED") {
      setMessage("请先确认上方候选，或收起建议后按原输入发送；不会自动执行 AI 建议。");
      return;
    }
    if (!choice && !interaction && recordInputOption && !dialogueTarget) {
      await handleConfirmItemRecords(recordInputOption);
      return;
    }
    if (!choice && !interaction && !dialogueTarget && inspectionOptions.length > 0) {
      if (primaryInspectionOption) await handleConfirmInspection(primaryInspectionOption);
      else setMessage("有多个可用调查，请在上方明确选择本次要执行的一个。");
      return;
    }
    if (!choice && !interaction && routeUnboundInputSend(inputInference, canMatchAction, () => {
      if (!actionMatchView || actionMatchView.sceneVersion !== sceneLoadIdRef.current) return;
      actionOptionsFocusRef.current = true;
      setActionOptionsView({ ...actionMatchView });
      setMessage(null);
    })) return;
    const prepared = prepareSceneSubmission({
      input: chatInput,
      model: sceneInteractions,
      choice,
      interaction,
      dialogueTarget: !choice && !interaction ? dialogueTarget ?? undefined : undefined,
      isFirstTurn: timelineNodes.length === 0,
    });
    if (prepared.status !== "ready") {
      setMessage(prepared.message);
      return;
    }
    await submitNarrativeTurn(prepared.submission);
  }

  async function handleOpening(openingMode: "AUTHOR" | "AI") {
    if (readiness !== "ready" || (timelineNodes.length > 0
      && (openingMode !== "AI" || olderCursor !== null || !canExpandAuthorOpening(timelineNodes)))) return;
    await submitNarrativeTurn(buildOpeningSubmission(openingMode));
  }

  function invalidateActionMatch() {
    actionMatchGuard.invalidate();
    setActionMatchPreview(null);
    setActionMatchError(null);
    setActionOptionsView(null);
    actionOptionsFocusRef.current = false;
  }

  async function handleMatchAction() {
    if (!canMatchAction || !actionMatchView || actionMatchBusyRef.current || isSubmitting || narrativeSubmittingRef.current
      || isSaveActionSubmitting || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    const view = { ...actionMatchView }, request = actionMatchGuard.begin(view);
    const isCurrent = () => mountedRef.current && request.isCurrent(playScopeRef.current)
      && sceneLoadIdRef.current === view.sceneVersion && playSession.read(view).chatInput === view.inputText;
    actionMatchBusyRef.current = true;
    setIsMatchingAction(true); setActionMatchPreview(null); setActionMatchError(null);
    try {
      const result = await desktopApi.matchCurrentAction({ worldbookId: view.worldbookId, branchId: view.branchId,
        expectedHeadNodeId: view.headNodeId, inputText: view.inputText });
      if (!isCurrent()) return;
      const preview = { view, result };
      if (!actionMatchPreviewCurrent(preview, view)) throw new Error("匹配结果与当前输入或时间线不一致");
      setActionMatchPreview(preview);
    } catch {
      // Never echo an arbitrary provider/IPC response into the play interface.
      if (isCurrent()) setActionMatchError("匹配请求未完成，没有执行行动。你可以稍后主动重试，或直接选择已有行动。");
    } finally {
      actionMatchBusyRef.current = false;
      if (mountedRef.current) setIsMatchingAction(false);
    }
  }

  async function handleConfirmMatchedAction() {
    if (!currentActionMatchPreview || !actionMatchView || actionMatchBusyRef.current || actionsRefreshing
      || isSubmitting || narrativeSubmittingRef.current || isSaveActionSubmitting || saveSubmittingRef.current
      || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || dialogueTarget) return;
    const prepared = prepareMatchedActionSubmission({ preview: currentActionMatchPreview,
      view: { ...actionMatchView, sceneVersion: sceneLoadIdRef.current }, model: sceneInteractions });
    if (prepared.status !== "ready") { setActionMatchError(prepared.message); setActionMatchPreview(null); return; }
    await submitNarrativeTurn(prepared.submission);
  }

  async function handleContinueStory() {
    if (actionMatchBusyRef.current || narrativeSubmittingRef.current || isSubmitting || isSaveActionSubmitting
      || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    if (actionsRefreshing || !canContinueStory || timelineNodes.length === 0) {
      setMessage(confirmedTaskDiagnostics?.continuation.blockers.join("；") || "请先核对章节状态，并完成当前任务后再开启下一段。");
      return;
    }
    if (stageChoiceBlocked) { setMessage("所选阶段草稿需要重新确认。请重新选择阶段，或明确选择沿用当前玩法；尚未发送续章。"); return; }
    // 同一位置的后台预备还在进行时先等它，免得同时再生成一份；之后照常发送，后端按请求是否相同决定复用
    if (defaultContinuationRoute && chapterPreparation.status(preparationKey) === "preparing") {
      setWaitingForPreparedChapter(true);
      try { await chapterPreparation.settle(preparationKey); } finally { setWaitingForPreparedChapter(false); }
    }
    chapterPreparation.forget(preparationKey);
    await submitNarrativeTurn({ ...buildStoryContinuationSubmission(chapterDirection),
      ...(selectedStage ? { continuationWorldbookVersionId: selectedStage.worldbookVersionId } : {}) });
  }

  async function handleReviseContinuation(candidate: StoryContinuationRevisionDto, captured: ContinuationRevisionView) {
    if (actionMatchBusyRef.current || narrativeSubmittingRef.current || isSubmitting || isSaveActionSubmitting
      || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current
      || actionsRefreshing || !canContinueStory || !continuationRevisionView
      || captured.worldbookId !== activeWorldbookId || !samePlayScope(captured, playScopeRef.current)) return;
    const submission = prepareContinuationRevision(candidate, captured,
      { ...continuationRevisionView, sceneVersion: sceneLoadIdRef.current }, chapterDirection, currentWorldVersionId);
    if (!submission) {
      setMessage("当前进度已变化，请重新读取续章预案。方向输入已保留，没有发送修订请求。");
      setContinuationRevisionReload(value => value + 1);
      return;
    }
    await submitNarrativeTurn(submission);
  }

  async function handleRecheckNpcClue(preview: NpcClueRecheckDto, view: NpcClueRecheckView): Promise<NpcClueRecheckResult | null> {
    if (isSubmitting || narrativeSubmittingRef.current || actionMatchBusyRef.current || actionsRefreshing
      || isSaveActionSubmitting || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return null;
    const input = prepareNpcClueRecheck(preview, view, clueRecheckViewRef.current);
    if (!input) return null;
    const request = clueRecheckGuard.begin(view);
    const isCurrent = () => mountedRef.current && request.isCurrent(playScopeRef.current);
    narrativeSubmittingRef.current = true; setClueRecheckBusy(true); setMessage(null);
    invalidateActionMatch();
    try {
      const result = await desktopApi.recheckNpcClue(input);
      if (!isCurrent()) return null;
      if (!npcClueRecheckResultMatches(result, input)) throw new Error("recheck scope mismatch");
      if (result.status === "CONFIRMED") {
        // This request never submitted the player's draft. Do not finish a play
        // session or clear text/selected NPC when its saved reply is confirmed.
        setNarrativeResult(null);
        setNarrativeDraft(current => ({ ...current, branchId: view.branchId }));
        await refreshPlayContext(view.worldbookId, view.branchId);
      }
      if (!isCurrent()) return null;
      await reloadDashboard();
      if (isCurrent()) setMessage(npcClueRecheckMessage(result.status));
      return result;
    } catch {
      if (isCurrent()) setMessage("复核结果暂未能载入。请先重新查看复核条件，核对是否已有进展；输入保留，不会自动重试。");
      throw new Error("复核结果暂未能载入");
    } finally {
      narrativeSubmittingRef.current = false;
      if (mountedRef.current) setClueRecheckBusy(false);
    }
  }

  async function handleConfirmInspection(option: InspectionInputOption) {
    if (actionsRefreshing || timelineNodes.length === 0 || narrativeSubmittingRef.current || isSubmitting || isSaveActionSubmitting
      || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || dialogueTarget || !samePlayScope(playScopeRef.current, option)) return;
    const prepared = prepareInspectionSubmission({ input: chatInput, journal, model: sceneInteractions, option,
      view: { headNodeId: inspectionHeadNodeId, sceneVersion: sceneLoadIdRef.current } });
    if (prepared.status !== "ready") { setMessage(prepared.message); return; }
    await submitNarrativeTurn(prepared.submission);
  }

  async function handleConfirmItemRecords(option: ItemRecordInputOption) {
    if (actionsRefreshing || narrativeSubmittingRef.current || isSubmitting || isSaveActionSubmitting
      || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || dialogueTarget || !samePlayScope(playScopeRef.current, option)) return;
    const prepared = prepareItemRecordSubmission({ input: chatInput, model: sceneInteractions, option });
    if (prepared.status !== "ready") { setMessage(prepared.message); return; }
    await submitNarrativeTurn(prepared.submission);
  }

  async function submitNarrativeTurn(submission: Omit<GenerateNarrativeTurnInput, "worldbookId" | "branchId">) {
    if (actionMatchBusyRef.current || narrativeSubmittingRef.current || isSubmitting || isSaveActionSubmitting || saveSubmittingRef.current || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || readiness !== "ready") return;
    const scope = playScopeRef.current;
    if (!scope || scope.worldbookId !== narrativeDraft.worldbookId) return;
    const continuingStory = submission.mode === "CONTINUE_STORY";
    const request = turnGuard.begin(scope);
    invalidateActionMatch();
    const isCurrent = () => mountedRef.current && request.isCurrent(playScopeRef.current);
    narrativeSubmittingRef.current = true;
    setIsSubmitting(true);
    setIsContinuingStory(continuingStory);
    setMessage(null);
    setNarrativeStreamText("");
    narrativeRawStreamRef.current = "";
    clearStreamingTimer(narrativeStreamFlushTimerRef);
    turnPhaseRef.current = "preparing";
    setTurnPhase({ phase: "preparing", npcInvolved: false, startedAt: Date.now() });
    setTypewriterNodeId(null);
    const endTurnPhase = () => { turnPhaseRef.current = null; setTurnPhase(null); };

    const requestId = `narrative-${crypto.randomUUID()}`;
    const eventName = `narrative-progress-${requestId}`;
    playSession.begin(scope, requestId, continuingStory ? "chapterDirection" : submission.customInput ? "chatInput" : null);

    let unlisten: (() => void) | undefined;
    try {
      unlisten = await listen<StreamProgress>(eventName, async (event) => {
        if (!isCurrent() || event.payload.requestId !== requestId) return;
        const payload = event.payload;
        if (payload.stage === "phase") {
          const phase = parseTurnPhase(payload.content);
          if (!phase) return;
          turnPhaseRef.current = advanceTurnPhase(turnPhaseRef.current, phase);
          const next = turnPhaseRef.current;
          setTurnPhase((current) => current && { ...current, phase: next, npcInvolved: current.npcInvolved || phase === "npc" });
        } else if (payload.stage === "chunk" && payload.chunk && turnPhaseRef.current === "saving" && !narrativeRawStreamRef.current) {
          // 先审后显示的回合：保存阶段才收到的唯一一段是已提交全文，交给时间线的打字机呈现，
          // 不在流式区域闪现一次全文。
        } else if (payload.stage === "chunk" && payload.chunk) {
          narrativeRawStreamRef.current += payload.chunk;
          scheduleStreamingUpdate(narrativeStreamFlushTimerRef, () => {
            if (!isCurrent()) return;
            const { text } = extractProseFromStream(narrativeRawStreamRef.current);
            setNarrativeStreamText(text);
          });
        } else if (payload.stage === "done" && payload.content) {
          try {
            const result: NarrativeTurnResult = JSON.parse(payload.content);
            if (result.branchId !== scope.branchId || !Number.isSafeInteger(result.nodeId) || result.nodeId <= 0) throw new Error("剧情结果与提交时间线不一致");
            playSession.finish(scope, requestId, result.outcome);
            // 没有边写边显示过的正文（先审后显示或本地结算），载入后以打字机节奏呈现
            if (!narrativeRawStreamRef.current) setTypewriterNodeId(result.nodeId);
            setNarrativeResult(result);
            setNarrativeDraft((current) => ({
              ...current,
              branchId: result.branchId,
              selectedChoice: null,
              customInput: null,
            }));
            showDraft(scope);
            setMessage(narrativeOutcomeMessage(result.outcome, false, result.progress) ?? result.errorMessage);
            void reloadDashboard();
            setIsSceneRefreshing(true);
            await refreshPlayContext(scope.worldbookId, scope.branchId);
            if (!isCurrent()) return;
          } catch {
            setMessage("暂时无法显示这次回合的结果。请重新进入当前时间线核对进度，再决定是否发送；不会自动重试。");
          }
          clearStreamingTimer(narrativeStreamFlushTimerRef);
          narrativeRawStreamRef.current = "";
          setNarrativeStreamText("");
          narrativeSubmittingRef.current = false;
          setIsSubmitting(false);
          setIsContinuingStory(false);
          endTurnPhase();
          unlisten?.();
        } else if (payload.stage === "error") {
          playSession.finish(scope, requestId, null);
          setMessage(narrativeErrorMessage(payload.error));
          if (continuingStory) setContinuationRevisionReload(value => value + 1);
          clearStreamingTimer(narrativeStreamFlushTimerRef);
          narrativeRawStreamRef.current = "";
          setNarrativeStreamText("");
          narrativeSubmittingRef.current = false;
          setIsSubmitting(false);
          setIsContinuingStory(false);
          endTurnPhase();
          unlisten?.();
        }
      });

      streamUnlistenRef.current = unlisten;
      if (!isCurrent()) { unlisten(); return; }

      await desktopApi.streamNarrativeTurn({
        worldbookId: scope.worldbookId,
        branchId: scope.branchId,
        ...submission,
        requestId,
        progressEventName: eventName,
      });
    } catch (error) {
      unlisten?.();
      if (!isCurrent()) return;
      playSession.finish(scope, requestId, null);
      setMessage(narrativeErrorMessage(error));
      if (continuingStory) setContinuationRevisionReload(value => value + 1);
      clearStreamingTimer(narrativeStreamFlushTimerRef);
      narrativeRawStreamRef.current = "";
      setNarrativeStreamText("");
      narrativeSubmittingRef.current = false;
      setIsSubmitting(false);
      setIsContinuingStory(false);
      endTurnPhase();
    }
  }

  function chooseSceneAction(interaction: SceneInteraction) {
    if (actionsRefreshing || isSubmitting || narrativeSubmittingRef.current || isSaveActionSubmitting || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    setScenePanelOpen(false);
    if (recordActions.some((item) => interactionKey(item) === interactionKey(interaction))) setSavePanelMode(null);
    if (isNpcDialogueInteraction(interaction) && interaction.action.available && !freeInputLocked) {
      selectDialogueTarget(interaction);
      setMessage(null);
      chatInputRef.current?.focus({ preventScroll: true });
    } else {
      void handleSendAction(undefined, interaction);
    }
  }

  function chooseNarrativeAction(choice: NarrativeChoice) {
    if (!choice.available) return;
    if (choiceHasAmbiguousTarget(choice, sceneInteractions)) {
      setMessage("这个选项对应多个目标，请从「人物与地点」选择具体对象。");
      return;
    }
    const interaction = resolveChoiceInteraction(choice, sceneInteractions);
    if (interaction) chooseSceneAction(interaction);
    else void handleSendAction(choice);
  }

  async function handleCreatePlaySnapshot() {
    if (!narrativeDraft.worldbookId || isSubmitting || narrativeSubmittingRef.current || saveSubmittingRef.current || isSaveActionSubmitting || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current || actionsRefreshing) return;
    saveSubmittingRef.current = true;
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
      saveSubmittingRef.current = false;
      setIsSaveActionSubmitting(false);
    }
  }

  async function handleLoadSnapshot(snapshot: SnapshotSummary) {
    if (isSubmitting || narrativeSubmittingRef.current || saveSubmittingRef.current || isSaveActionSubmitting || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    saveSubmittingRef.current = true;
    setIsSaveActionSubmitting(true);
    setMessage(null);
    try {
      const branch = await desktopApi.createBranchFromSnapshot({
        snapshotId: snapshot.id,
        key: `save-${snapshot.id}-${Date.now().toString(36)}`,
        name: `${snapshot.title} 的新时间线`,
      });
      const activeBranch = await desktopApi.switchActiveBranch(snapshot.worldbookId, branch.id);
      if (!mountedRef.current) return;
      turnGuard.invalidate();
      playScopeRef.current = null;
      setNarrativeDraft((current) => ({
        ...current,
        branchId: activeBranch.id,
        selectedChoice: null,
        customInput: null,
      }));
      setNarrativeResult(null);
      setDialogueTarget(null);
      setChapterDirection("");
      setChatInput("");
      await refreshPlayContext(snapshot.worldbookId, activeBranch.id);
      setSavePanelMode(null);
      setMessage("已从存档开启新时间线。");
      await reloadDashboard();
    } catch (error) {
      setMessage(formatError("读档失败", error));
    } finally {
      saveSubmittingRef.current = false;
      setIsSaveActionSubmitting(false);
    }
  }

  async function handleContinueBranch(branch: BranchSummary) {
    if (branch.worldbookId !== narrativeDraft.worldbookId || isSubmitting || narrativeSubmittingRef.current
      || saveSubmittingRef.current || isSaveActionSubmitting || actionsRefreshing || npcProfileScope || worldKnowledgeOpenRef.current || taskRepairOpenRef.current) return;
    saveSubmittingRef.current = true;
    setIsSaveActionSubmitting(true);
    setMessage(null);
    try {
      const activeBranch = await desktopApi.switchActiveBranch(branch.worldbookId, branch.id);
      if (!mountedRef.current) return;
      turnGuard.invalidate();
      playScopeRef.current = null;
      setNarrativeDraft((current) => ({ ...current, branchId: activeBranch.id, selectedChoice: null, customInput: null }));
      setNarrativeResult(null);
      setDialogueTarget(null);
      setNarrativeStreamText("");
      await refreshPlayContext(branch.worldbookId, activeBranch.id);
      if (!mountedRef.current) return;
      setSavePanelMode(null);
      setMessage(`已继续「${activeBranch.name}」，保留这条时间线的最新进度。`);
      await reloadDashboard();
    } catch (error) {
      if (mountedRef.current) setMessage(formatError("继续时间线失败", error));
    } finally {
      saveSubmittingRef.current = false;
      if (mountedRef.current) setIsSaveActionSubmitting(false);
    }
  }

  return (
    <div className="play-page relative flex h-full min-h-0 flex-col">
      {/* Header */}
      <div className="play-header shrink-0 border-b border-[var(--glass-border)] px-4 py-3 sm:px-7">
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3 gap-y-0.5">
          <h2 className="max-w-full truncate text-lg font-semibold tracking-tight text-[var(--text-primary)]" title={selectedWorldbook?.worldbookName}>
            {selectedWorldbook ? selectedWorldbook.worldbookName : "剧情对话"}
          </h2>
          {currentBranch ? (
            <span className="play-branch max-w-full truncate text-[11px] text-[var(--text-muted)]" title={currentBranch.name}>{currentBranch.name}</span>
          ) : null}
        </div>
        <div className="play-header-tools flex max-w-full flex-wrap items-center gap-1">
          <button type="button" aria-controls="play-status-rail" aria-pressed={statusRailOpen}
            className="play-link play-rail-toggle rounded-lg px-2.5 py-1.5 text-xs" title={statusRailOpen ? "收起实时状态" : "显示实时状态"}
            onClick={toggleStatusRail}>状态栏</button>
          <button type="button" aria-controls="story-journal" aria-expanded={journalOpen}
            className="play-link rounded-lg px-2.5 py-1.5 text-xs font-medium"
            onClick={() => { setJournalOpen((open) => !open); setSavePanelMode(null); }}>剧情与任务</button>
          <ArchiveHeaderButton onClick={() => setSavePanelMode("status")}>角色与背包</ArchiveHeaderButton>
          <button type="button" aria-controls="scene-interactions" aria-expanded={scenePanelOpen}
            className="play-link rounded-lg px-2.5 py-1.5 text-xs"
            onClick={() => setScenePanelOpen((open) => !open)}>人物与地点</button>
          <details className="relative text-xs text-[var(--text-secondary)]">
            <summary className="play-link cursor-pointer rounded-lg px-2.5 py-1.5">更多</summary>
            <div className="absolute right-0 top-full z-30 mt-2 flex w-64 max-w-[calc(100vw-2rem)] flex-col gap-1 rounded-xl border border-[var(--glass-border)] bg-[var(--sidebar-bg)] p-2 shadow-lg [&>button]:whitespace-nowrap">
              <ArchiveHeaderButton disabled={isSubmitting || isSaveActionSubmitting || Boolean(npcProfileScope) || Boolean(worldKnowledgeScope || taskRepairScope) || actionsRefreshing} onClick={() => setSavePanelMode("save")}>存档</ArchiveHeaderButton>
              <ArchiveHeaderButton disabled={isSubmitting || isSaveActionSubmitting || Boolean(npcProfileScope) || Boolean(worldKnowledgeScope || taskRepairScope)} onClick={() => setSavePanelMode("load")}>读档</ArchiveHeaderButton>
              <ArchiveHeaderButton onClick={() => setSavePanelMode("tree")}>世界树</ArchiveHeaderButton>
              <ArchiveHeaderButton disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(npcProfileScope) || Boolean(worldKnowledgeScope || taskRepairScope)} onClick={openWorldKnowledge}>世界知识（创作）</ArchiveHeaderButton>
              {selectedWorldbook ? <div className="play-theme-picker" role="group" aria-label="世界风格">
                <p>世界风格<span>{worldTheme?.reason === "override" ? "已手动选择" : worldTheme?.reason === "declared" ? "来自世界设定" : "自动匹配"}</span></p>
                <div>
                  <button type="button" aria-pressed={!themeOverride} onClick={() => writeWorldThemeOverride(selectedWorldbook.worldbookId, null)} className="play-theme-auto">自动</button>
                  {WORLD_THEMES.map((theme) => <button key={theme.id} type="button" title={`${theme.name} · ${theme.description}`}
                    aria-pressed={themeOverride === theme.id} data-current={worldTheme?.theme.id === theme.id ? "true" : undefined}
                    style={{ ["--swatch" as string]: theme.light.accent, ["--swatch-bg" as string]: theme.light.bg }}
                    onClick={() => writeWorldThemeOverride(selectedWorldbook.worldbookId, theme.id)}>{theme.name}</button>)}
                </div>
              </div> : null}
              {selectedWorldbook?.summary ? <div className="mt-1 border-t border-[var(--glass-border)] px-2 py-3 text-xs leading-6 text-[var(--text-muted)]"><p className="mb-1 font-medium text-[var(--text-secondary)]">世界简介</p>{selectedWorldbook.summary}</div> : null}
            </div>
          </details>
        </div>
        </div>
        <div className="play-context mt-3 flex flex-wrap items-start gap-x-5 gap-y-1 text-xs leading-5 text-[var(--text-muted)]">
          <span className="min-w-0"><span className="mr-2 text-[var(--text-faint)]">地点</span><span className="play-location-name font-medium text-[var(--text-primary)]">{actionsRefreshing ? "加载中…" : sceneInteractions?.location?.name ?? narrativeResult?.currentScene ?? latestNode?.currentScene ?? "等待开场"}</span></span>
          <div className="min-w-0 flex-1">
            {canContinueStory && !actionsRefreshing ? <span className="font-medium text-[var(--text-secondary)]">这一段已完成</span>
              : <details className="play-goal-details"><summary>当前目标
                {!actionsRefreshing && chapterFeedback.activeProgress ? <span className="whitespace-nowrap">{chapterFeedback.activeProgress.completed} / {chapterFeedback.activeProgress.total} 已完成</span> : null}
              </summary><p className="play-goal-name">{currentObjective}</p></details>}
          </div>
        </div>
      </div>

      {savePanelMode ? (
        <PlayArchivePanel
          mode={savePanelMode}
          snapshots={worldSnapshots}
          branches={branches.filter((branch) => branch.worldbookId === narrativeDraft.worldbookId)}
          currentBranchId={currentBranch?.id ?? null}
          treePages={treePages}
          timelineNodes={worldTreeNodes.length > 0 ? worldTreeNodes : timelineNodes}
          saveTitle={saveTitle}
          saveDescription={saveDescription}
          actorStatus={actorStatus}
          actorStatusMessage={actorStatusMessage}
          itemRecords={{ actions: recordActions, disabled: isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(npcProfileScope) || Boolean(worldKnowledgeScope || taskRepairScope), onAction: chooseSceneAction }}
          statusScope={{ worldbookId: narrativeDraft.worldbookId, branchId: requestedBranchId ?? currentBranch?.id ?? null }}
          stateGraph={stateGraph}
          stateGraphMessage={stateGraphMessage}
          isSubmitting={isSaveActionSubmitting || isSubmitting || actionsRefreshing}
          onTitleChange={setSaveTitle}
          onDescriptionChange={setSaveDescription}
          onClose={() => setSavePanelMode(null)}
          onCreateSnapshot={() => void handleCreatePlaySnapshot()}
          onLoadSnapshot={(snapshot) => void handleLoadSnapshot(snapshot)}
          onContinueBranch={(branch) => void handleContinueBranch(branch)}
          onLoadEarlierBranch={(branchId) => void loadEarlierTreeBranch(branchId)}
        />
      ) : null}

      {!canEnterNarrative && isLoading ? <div className="flex flex-1 items-center justify-center"><LoadingBanner text="正在加载世界…" /></div> : !canEnterNarrative ? (
        <div className="flex flex-1 items-center justify-center">
          <div className="text-center">
            <span className="mx-auto inline-flex"><EdenMark size={52} /></span>
            <h3 className="mt-4 text-lg font-semibold text-slate-900" style={{ fontFamily: "var(--font-display)" }}>开始你的第一个故事</h3>
            <p className="mt-2 text-sm text-slate-500">先创建一个世界，然后就可以开始推进剧情了。</p>
            <div className="mt-6">
              <PrimaryButton onClick={() => onNavigate("worldPlay")}>创建世界</PrimaryButton>
            </div>
          </div>
        </div>
      ) : (
        <div className="relative flex min-h-0 flex-1 overflow-hidden">
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {/* Story reading area */}
            <div ref={chatScrollRef} className="play-reading-scroll min-h-0 flex-1 overflow-y-auto px-4 py-6 sm:px-7 sm:py-8">
              <div className="play-reading-column mx-auto w-full max-w-[56rem] space-y-7">
                {actionsRefreshing && !isSubmitting ? <div className="rounded-2xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-5 py-5 text-sm text-[var(--text-muted)]">
                  {readiness === "loading" ? <p role="status">正在加载当前时间线的剧情、目标与可用行动…</p> : <>
                    <p role="alert">{historyLoad?.error || "当前进度加载失败，暂时不能提交行动。"}</p>
                    <button type="button" className="play-action mt-3" onClick={() => void refreshPlayContext(narrativeDraft.worldbookId, requestedBranchId)}>重新加载当前进度</button>
                  </>}
                </div> : null}
                {timelineNodes.length === 0 && !isSubmitting && !actionsRefreshing ? (
                  <div className="play-opening">
                    <h3>从作者设定的处境开始</h3>
                    <p>载入开场即可行动，不调用模型。输入框中的草稿会保留。</p>
                    <button type="button" className="play-link mt-3" disabled={isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                      onClick={() => void handleOpening("AI")}>AI 扩写开场</button>
                    <p className="mt-1 text-xs text-[var(--text-faint)]">可选 · 调用文字模型，结果经核验，按模型用量计费</p>
                  </div>
                ) : null}

                {historyMatchesScope && (olderCursor !== null || olderError) ? <div className="space-y-2 py-2 text-center">
                  <button type="button" disabled={olderLoading || isSubmitting || isSceneRefreshing}
                    onClick={() => void loadEarlierHistory()}
                    className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-2 text-xs text-[var(--text-secondary)] disabled:opacity-50">
                    {olderLoading ? "正在加载更早内容…" : olderError ? "重试加载更早内容" : historyGap ? "补齐这期间的剧情" : "查看更早内容"}
                  </button>
                  {olderError ? <p role="alert" className="text-xs text-[var(--text-muted)]">{olderError}</p> : null}
                </div> : null}
                {timelineNodes.map((node, nodeIndex) => (
                  <article key={node.id} className="play-turn space-y-4">
                    {/* User action */}
                    {node.inputText?.trim() || node.selectedChoice ? (
                      <div className="flex justify-end pb-1">
                        <div className="play-player-action max-w-[92%] rounded-xl bg-[var(--play-soft)] px-4 py-2.5 text-sm leading-6 text-[var(--text-secondary)] sm:max-w-[80%]">
                          <span className="sr-only">你的输入</span>
                          <span className="whitespace-pre-wrap break-words">{node.inputText?.trim() ? node.inputText : node.selectedChoice}</span>
                        </div>
                      </div>
                    ) : null}
                    {/* Narrative prose */}
                    <div className="w-full">
                      <div className="min-w-0 w-full">
                        <div className="play-turn-meta mb-3 flex flex-wrap items-center gap-2 text-[11px] text-[var(--text-faint)]">
                          {node.currentScene ? <span className="font-medium">{node.currentScene}</span> : null}
                          {isAuthorOpening(node) ? <span>作者开场</span> : null}
                          <TurnOutcomeBadge outcome={node.outcome ?? (node.id === narrativeResult?.nodeId ? narrativeResult.outcome : undefined)}
                            progress={node.progress ?? (node.id === narrativeResult?.nodeId ? narrativeResult.progress : undefined)} />
                          <span className="play-turn-time ml-auto">{toLocalTime(node.createdAt)}</span>
                        </div>
                        {(() => {
                          // 本地结算正文的记账段落改由结果卡与「剧情与任务」显示；保存的原文不变
                          // 原话复核的说明不是故事，作为轻提示；结局与前几轮已读到的发现重复的句子不再显示
                          const recheck = node.nodeType === "NPC_CLUE_RECHECK" ? recheckNote(node.prosePreview) : null;
                          const earlier = timelineNodes.slice(Math.max(0, nodeIndex - 4), nodeIndex).map((previous) => previous.prosePreview).join("\n");
                          const { story, hook } = proseSections(recheck ? recheck.rest : node.prosePreview, earlier, node.inputText ?? "");
                          const typing = node.id === typewriterNodeId;
                          return <>
                            {recheck?.note ? <p className="play-system-note">{recheck.note}</p> : null}
                            {typing
                              ? <TypewriterProse text={story} onDone={() => setTypewriterNodeId(null)}
                                className="play-prose whitespace-pre-wrap break-words text-[15px] leading-[1.95] text-[var(--text-primary)] sm:text-base" />
                              : <div className="play-prose whitespace-pre-wrap break-words text-[15px] leading-[1.95] text-[var(--text-primary)] sm:text-base">{story}</div>}
                            {hook && !typing ? <p className="play-hook">可以继续：{hook}<span className="sr-only">（尚未核实的线索）</span></p> : null}
                          </>;
                        })()}
                      </div>
                    </div>
                    {node.id === latestNode?.id && olderCursor === null && canExpandAuthorOpening(timelineNodes) ? <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-[var(--text-faint)]">
                      <span>可以直接开始行动</span>
                      <button type="button" className="play-link" disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                        onClick={() => void handleOpening("AI")}>AI 扩写开场</button>
                      <span>可选 · 调用文字模型并核验，按用量计费</span>
                    </div> : null}
                    {node.id === typewriterNodeId ? null : node.progress && !isAuthorOpening(node) ? node.id === latestNode?.id
                      ? <TurnProgressCard progress={node.progress} prose={node.prosePreview} onOpenJournal={() => { setJournalOpen(true); setSavePanelMode(null); }} />
                      : <details className="text-xs text-[var(--text-muted)]"><summary className="w-fit cursor-pointer py-1">查看本轮进展</summary><div className="mt-2"><TurnProgressCard progress={node.progress} prose={node.prosePreview} /></div></details>
                      : !isAuthorOpening(node) && node.id === narrativeResult?.nodeId && narrativeResult.progress
                        ? <TurnProgressCard progress={narrativeResult.progress} prose={node.prosePreview} onOpenJournal={() => { setJournalOpen(true); setSavePanelMode(null); }} /> : null}
                  </article>
                ))}

                {narrativeStreamText ? (
                  <div className="w-full">
                    <div className="min-w-0 w-full">
                      <div className="play-prose whitespace-pre-wrap break-words text-[15px] leading-[1.95] text-[var(--text-primary)] sm:text-base">{narrativeStreamText}</div>
                    </div>
                  </div>
                ) : isSubmitting && turnPhase && !clueRecheckBusy ? (
                  <TurnPhaseIndicator phase={turnPhase.phase} npcInvolved={turnPhase.npcInvolved}
                    continuingStory={isContinuingStory} startedAt={turnPhase.startedAt} />
                ) : isSubmitting ? (
                  <div className="flex justify-start">
                    <div className="w-full">
                      <div role="status" className="play-waiting"><span aria-hidden="true" />{clueRecheckBusy ? "正在复核已保存的对话，不会重新生成对白…" : backgroundRunning && !localSubmitting ? "后台生成中，完成后会自动载入这条时间线的最新进度…" : isContinuingStory ? "正在构思下一段剧情…" : "正在推进剧情，请稍候…"}</div>
                    </div>
                  </div>
                ) : null}

                {message && !(latestNoExecution && !actionsRefreshing && !isSubmitting
                  && message === narrativeOutcomeMessage("NOT_EXECUTED", false, latestNode?.progress)) ? (
                  <div role="status" className="play-notice w-full whitespace-pre-wrap leading-6"
                    data-tone={PLAY_SUCCESS_MESSAGES.has(message) ? "info" : undefined}>
                    {message}
                  </div>
                ) : null}

                {latestNoExecution && !actionsRefreshing && !isSubmitting ? <TurnRecoveryPanel feedback={latestNoExecution}
                  inference={inputInference} objective={chapterFeedback.currentObjective} actions={objectiveActions}
                  hasDraft={Boolean(chatInput.trim())}
                  canMatch={canMatchAction && !currentActionMatchPreview}
                  disabled={isMatchingAction || isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                  onAction={chooseSceneAction} onMatch={() => void handleMatchAction()} onBrowse={() => setScenePanelOpen(true)}
                  onEdit={() => chatInputRef.current?.focus({ preventScroll: true })}
                  onRegenerate={() => void handleSendAction()} /> : null}

                {clueRecheckView && clueRecheckSources.length > 0 ? <NpcClueRecheckPanel
                  key={`${clueRecheckView.worldbookId}:${clueRecheckView.branchId}:${clueRecheckView.headNodeId}:${clueRecheckView.sceneVersion}:${clueRecheckView.taskKey}:${clueRecheckView.objectiveId}`}
                  view={clueRecheckView} sourceIds={clueRecheckSources}
                  disabled={isSubmitting || isMatchingAction || isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                  onConfirm={handleRecheckNpcClue}
                  onReload={() => { if (!isSubmitting && !isSaveActionSubmitting && !actionMatchBusyRef.current) void refreshPlayContext(clueRecheckView.worldbookId, requestedBranchId); }} /> : null}

                {!actionsRefreshing && taskDiagnosticsError ? <div className="play-notice px-4 py-3 text-xs"><p>{taskDiagnosticsError}</p><button type="button" disabled={isSubmitting || isSaveActionSubmitting} onClick={() => void refreshPlayContext(narrativeDraft.worldbookId, requestedBranchId)} className="play-link mt-2">重新核对章节状态</button></div> : null}
                {!actionsRefreshing && repairableTasks.length > 0 ? <section className="play-notice px-5 py-4" aria-label="旧任务玩法待补全">
                  <p className="text-sm font-medium text-[var(--text-primary)]">当前时间线有尚未定义完成规则的旧任务</p>
                  <p className="mt-2 text-xs leading-6 text-[var(--text-muted)]">可先预览一份可执行玩法，再决定是否应用。应用属于创作，不会把任务直接标为完成；输入会保留。</p>
                  <div className="mt-3 flex flex-wrap gap-2">{repairableTasks.map((task) => <button key={task.taskKey} type="button" disabled={isSubmitting || isSaveActionSubmitting || Boolean(taskRepairScope) || confirmedTaskDiagnostics?.readOnly}
                    onClick={() => openTaskRepair(task.taskKey)} className="play-action disabled:opacity-40">补全「{task.name}」的玩法</button>)}</div>
                </section> : null}
                {otherChoices.length > 0 && !isSubmitting && !isSaveActionSubmitting && !actionsRefreshing ? (
                  <details className="play-explore">
                    <summary>{objectiveActions.length ? "其他行动" : "自由探索"}<span>{otherChoices.length} 个行动</span></summary>
                    <div className="play-explore-actions mt-3 flex flex-wrap gap-2">
                      {otherChoices.map((choice) => (
                        <button
                          key={`${choice.id}:${choice.label}`}
                          type="button"
                          onClick={() => chooseNarrativeAction(choice)}
                          disabled={isSubmitting || Boolean(worldKnowledgeScope || taskRepairScope) || choice.available === false}
                          title={choice.available === false && choice.reasons?.length > 0 ? choice.reasons.join("；") : undefined}
                          className={
                            choice.available === false
                              ? "play-explore-action cursor-not-allowed opacity-60"
                              : "play-explore-action transition disabled:opacity-50"
                          }
                        >
                          {choice.label}
                        </button>
                      ))}
                    </div>
                  </details>
                ) : null}

              </div>
            </div>

            {/* Current objective stays beside the input; long confirmations scroll within their own region. */}
            <div className="play-composer shrink-0 px-4 py-3 sm:px-7">
              <div ref={composerContextRef} className="play-composer-context mx-auto mb-2 w-full max-w-[56rem] space-y-1.5 text-xs"
                data-match-preview={Boolean(currentActionMatchPreview)}
                data-confirmation={Boolean(recordInputOption || inspectionOptions.length > 0 || currentActionMatchPreview || isMatchingAction || currentActionOptions)}>
                {canContinueStory && !actionsRefreshing && timelineNodes.length > 0 ? (
                  <section aria-label="本段剧情已完成" className="play-chapter-end border-t border-[var(--glass-border)] pt-4">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div><p className="text-sm font-semibold text-[var(--text-primary)]">这一段已完成</p><p className="mt-0.5 text-xs leading-5 text-[var(--text-muted)]">{
                        !defaultContinuationRoute && preparation === "ready" ? "写了想法或换了阶段玩法，会按新的方向重新生成，需要等一会儿。"
                          : preparation === "ready" ? "下一段已经在后台备好，开启后直接进入。"
                          : preparation === "preparing" ? "正在后台准备下一段；可以先看看或自由探索，直接点击会接着等它，不会重复生成。"
                          : "继续故事，或留在这里自由探索。"}</p></div>
                      {/* 有可修订的被拒预案时，主操作是下方的「修订这份预案」；这里退为重新生成一份 */}
                      <button type="button" className={`play-action ${hasRevisableContinuation ? "" : "play-primary "}rounded-lg px-4 py-2.5 text-sm font-medium disabled:opacity-50`} disabled={stageChoiceBlocked || isSubmitting || waitingForPreparedChapter || isMatchingAction || isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)} onClick={() => void handleContinueStory()}>
                        {waitingForPreparedChapter ? "正在接上备好的下一段…" : isContinuingStory ? "正在开启下一段…" : hasRevisableContinuation ? "不修订，重新生成一份" : "开启下一段剧情"}
                      </button>
                    </div>
                    {/* 两个可选项收起时并排一行，展开的那个占满整行，减少输入区高度 */}
                    <div className="play-chapter-options flex flex-wrap items-start gap-x-6">
                      <details className="mt-2 text-xs text-[var(--text-muted)]">
                        <summary className="cursor-pointer">给下一段一个想法（可选）</summary>
                        <textarea aria-label="下一段剧情的想法（可选）" rows={2} value={chapterDirection}
                          onChange={(event) => editChapterDirection(event.target.value)} disabled={isSubmitting || isSaveActionSubmitting || Boolean(worldKnowledgeScope || taskRepairScope)}
                          placeholder="留空即可继续，也可以写下想探索的方向。"
                          className="play-direction-input mt-2 w-full resize-none rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)] outline-none focus:border-[var(--play-accent)]" />
                      </details>
                      <ContinuationStageChoice key={stageScope} worldbookId={narrativeDraft.worldbookId}
                        currentVersionId={currentWorldVersionId} scopeKey={stageScope} versions={worldbookVersions} selected={requestedStage}
                        onRead={setStageDraftRead}
                        disabled={isSubmitting || isMatchingAction || isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                        onSelect={draft => setStageSelection(draft ? { scope: stageScope, draft } : null)} />
                    </div>
                    <label className="mt-2 flex w-fit cursor-pointer items-center gap-1.5 text-[11px] text-[var(--text-faint)]">
                      <input type="checkbox" checked={prepareNextChapter} onChange={(event) => {
                        setPrepareNextChapter(event.target.checked); writePrepareSetting(event.target.checked);
                      }} />
                      章节结束一会儿后在后台预先准备下一段（会多调用一次模型；写了想法或换了玩法时用不上）
                    </label>
                      {continuationRevisionView ? <StoryContinuationRevisionPanel
                        key={`${continuationRevisionView.worldbookId}:${continuationRevisionView.branchId}:${continuationRevisionView.headNodeId}:${continuationRevisionView.sceneVersion}:${continuationRevisionReload}`}
                        view={continuationRevisionView}
                        currentWorldbookVersionId={currentWorldVersionId}
                        disabled={isSubmitting || isMatchingAction || isSaveActionSubmitting || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                        onRevise={handleReviseContinuation}
                        onRevisableChange={setHasRevisableContinuation} /> : null}
                  </section>
                ) : null}

                {objectiveActions.length > 0 && !latestNoExecution && !isSubmitting && !isSaveActionSubmitting && !actionsRefreshing && !worldKnowledgeScope && !taskRepairScope ? <section className="play-next-step" aria-label="当前目标行动">
                  <p className="play-next-step-title"><span>下一步</span>{chapterFeedback.currentObjective}</p>
                  <div className="mt-3 flex flex-wrap items-end gap-2">{objectiveActions.map((interaction) => <div key={interactionKey(interaction)} className="min-w-0 max-w-full">
                    {interaction.guidance ? <p className="mb-1 text-xs text-[var(--text-muted)]">{interaction.guidance}</p> : null}
                    <button type="button" disabled={!interaction.action.available} onClick={() => chooseSceneAction(interaction)}
                      className="play-action max-w-full rounded-lg px-4 py-2.5 text-left text-sm font-medium disabled:cursor-not-allowed disabled:opacity-50">
                      {interaction.action.label.includes(interaction.group.targetName) ? interaction.action.label : `${interaction.group.targetName} · ${interaction.action.label}`}
                    </button>
                    {!interaction.action.available ? <p className="mt-1 text-xs text-[var(--play-warning)]">{interaction.action.reasons.join("；") || "当前工具行动不可用"}</p> : null}
                  </div>)}</div>
                  {chatInput.trim() && !dialogueTarget && !recordInputOption && inspectionOptions.length === 0 && inputInference?.status !== "matched"
                    && objectiveActions.some((interaction) => interaction.action.available && !isNpcDialogueInteraction(interaction))
                    ? <p className="mt-2 text-xs text-[var(--text-muted)]">点上方按钮不会发送输入框里的文字，草稿会保留。</p> : null}
                  {journal.current?.objectives.some((objective) => objective.status === "next" && objective.toolAction)
                    ? <p className="mt-2 text-xs text-[var(--text-faint)]">这一步要到指定地点真正用一次工具（会消耗对应的资源），只是看看不算完成。</p> : null}
                  {objectiveActions.some((interaction) => interaction.guidance) ? <p className="mt-2 text-xs text-[var(--text-faint)]">抵达后会根据当时的状态更新下一步行动。</p> : null}
                </section> : null}

                <label className="play-input-mode flex flex-wrap items-center gap-2 text-[var(--text-muted)]">
                  <span className="sr-only">输入方式</span>
                  <select aria-label="本次输入的对话对象" disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || freeInputLocked || Boolean(worldKnowledgeScope || taskRepairScope)}
                    className="min-w-0 max-w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-2.5 py-1.5 text-[var(--text-secondary)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--play-accent)]"
                    value={dialogueTarget ? interactionKey(dialogueTarget) : ""}
                    onChange={(event) => selectDialogueTarget(dialogueTargets.find((item) => interactionKey(item) === event.target.value) ?? null)}>
                    <option value="">自由输入</option>
                    {dialogueTargets.map((item) => <option key={interactionKey(item)} value={interactionKey(item)}>对 {item.group.targetName} 说话 · {item.action.label}</option>)}
                  </select>
                  {actionsRefreshing ? <span role="status">{readiness === "error" ? "进度加载失败，请重试" : "正在加载当前进度…"}</span> : null}
                </label>
                {dialogueTarget ? (() => {
                  const npc = dialogueTarget.group.targetKey ? npcMoodView(stateGraph, dialogueTarget.group.targetKey) : null;
                  return <div className="play-dialogue-strip" data-tone={npc?.tone}>
                    <span className="play-dialogue-avatar" aria-hidden="true">{dialogueTarget.group.targetName.slice(0, 1)}</span>
                    <span className="min-w-0 flex-1">正在与 <strong>{dialogueTarget.group.targetName}</strong> 交谈
                      {npc ? <span className="play-dialogue-mood"><i aria-hidden="true" />{npc.recorded ? npc.mood : "尚未交谈"} · 信任 {Math.round(npc.trust)} · 好感 {Math.round(npc.affinity)}</span> : null}
                      <small>这段话只发给 TA；要调查或移动，请切回自由输入。</small>
                    </span>
                    <button type="button" className="play-link" onClick={() => selectDialogueTarget(null)} disabled={isSubmitting}>结束交谈</button>
                  </div>;
                })()
                  : recordInputOption || primaryInspectionOption || currentActionMatchPreview || isMatchingAction || currentActionOptions ? null
                  : inputInference?.status === "matched" ? <p className="text-[var(--text-muted)]">识别目标：{inputInference.group.targetName} · {inputInference.action.label}</p>
                  : inputInference?.status === "blocked" || inputInference?.status === "ambiguous" ? <ActionInputFeedback status={inputInference.status} message={inputInference.message} />
                  : null}
                {recordInputOption ? <ItemRecordInputConfirmation option={recordInputOption} /> : null}
                {canMatchAction || isMatchingAction || currentActionMatchPreview || actionMatchError ? <ActionMatchPanel
                  busy={isMatchingAction} preview={currentActionMatchPreview} error={actionMatchError}
                  optionsRequested={currentActionOptions} panelRef={actionMatchPanelRef}
                  disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || (!canMatchAction && !currentActionMatchPreview)
                    || Boolean(npcProfileScope || worldKnowledgeScope || taskRepairScope)}
                  onMatch={() => void handleMatchAction()} onConfirm={() => void handleConfirmMatchedAction()} onDismiss={invalidateActionMatch} /> : null}
                {inspectionOptions.length > 0 ? <div className="space-y-1.5" aria-label="确认当前目标调查">
                  {primaryInspectionOption ? <p className="font-medium text-[var(--play-accent)]">本次调查：{primaryInspectionOption.group.targetName} · {primaryInspectionOption.action.label}。点击「按当前目标调查」或按 Enter 确认。</p> : null}
                  <p className="text-[var(--text-muted)]">{inspectionOptions.some((option) => option.group.targetType === "ITEM")
                    ? "按这段输入实际使用所选工具进行调查，并按行动规则结算资源；保留你写下的限制。"
                    : primaryInspectionOption ? "保留完整输入及你写下的限制；未知物件仍需实际查证。"
                    : "按当前目标调查，并保留你写下的限制。请选择调查对象；未知物件仍需实际查证。"}</p>
                  {!primaryInspectionOption ? <div className="flex flex-wrap gap-2">{inspectionOptions.map((option) => <button key={interactionKey(option)} type="button"
                    disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(worldKnowledgeScope || taskRepairScope)}
                    onClick={() => void handleConfirmInspection(option)}
                    className="play-link rounded-lg px-3 py-1.5 text-left text-xs font-medium disabled:opacity-50">
                    用这段输入 · {option.group.targetName} · {option.action.label}
                  </button>)}</div> : null}
                </div> : !dialogueTarget && journal.current?.objectives.some((objective) => objective.status === "next" && objective.kind === "INSPECT")
                  && objectiveActions.length === 0 && readiness === "ready" ? <p className="text-[var(--play-warning)]">当前还不能调查这个目标。请先抵达目标地点或查看行动条件；普通观察不会完成它。</p> : null}
              </div>
              {freeInputLocked ? (
                <div className="mx-auto mb-3 max-w-[56rem] rounded-xl bg-[var(--play-warning-soft)] px-4 py-2 text-xs font-medium text-[var(--play-warning)]">
                  {sceneFreeInputBlockReason(sceneInteractions)}
                </div>
              ) : null}
              <div className="play-input-shell mx-auto flex w-full max-w-[56rem] items-end gap-2 sm:gap-3">
                <textarea
                  ref={chatInputRef}
                  aria-label="你想做什么"
                  aria-describedby="play-input-help"
                  className="min-w-0 flex-1 resize-none rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3 text-[15px] leading-6 text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none transition focus:border-[var(--play-accent)] focus:ring-1 focus:ring-[var(--play-accent)]"
                  rows={2}
                  placeholder={actionsRefreshing ? "当前时间线尚未就绪…" : freeInputLocked ? sceneInteractions?.mode === "STORY_LOCKED" ? "剧情锁定中，请选择剧情选项..." : "当前事件锁定中，请使用人物与地点中的行动..." : dialogueTarget ? `你想对${dialogueTarget.group.targetName}说什么？` : timelineNodes.length === 0 ? "可以先写下想做的事，载入开场后再发送…" : "描述具体行动，或从人物与地点选择目标…"}
                  value={chatInput}
                  onChange={(e) => editChatInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (shouldSubmitTextOnEnter(e.nativeEvent)) {
                      e.preventDefault();
                      void handleSendAction();
                    }
                  }}
                  disabled={isSubmitting || isSaveActionSubmitting || freeInputLocked || actionsRefreshing || Boolean(worldKnowledgeScope || taskRepairScope)}
                />
                <button
                  type="button"
                  className="play-action play-primary shrink-0 self-end rounded-xl px-4 py-3 text-sm font-medium transition disabled:opacity-50 sm:px-5"
                  disabled={isSubmitting || isMatchingAction || currentActionMatchPreview?.result.status === "MATCHED" || isSaveActionSubmitting || freeInputLocked || actionsRefreshing || Boolean(worldKnowledgeScope || taskRepairScope)}
                  onClick={() => void handleSendAction()}
                >
                {isSubmitting ? clueRecheckBusy ? "复核中…" : backgroundRunning && !localSubmitting ? "后台生成中" : isContinuingStory ? "续章中…" : "处理中…" : actionsRefreshing ? "等待加载" : isMatchingAction ? "匹配中…" : currentActionMatchPreview?.result.status === "MATCHED" ? "待确认" : recordInputOption ? recordInputOption.wholeInventory ? "查看背包资料" : "查看已有资料" : primaryInspectionOption ? "按当前目标调查" : timelineNodes.length === 0 ? "载入开场" : needsActionOptions ? "查看行动选项" : "发送"}
              </button>
            </div>
            <p id="play-input-help" className="play-input-help mx-auto mt-2 w-full max-w-[56rem] text-[11px] text-[var(--text-faint)]">{timelineNodes.length === 0 ? "Enter 载入开场，草稿保留" : currentActionMatchPreview?.result.status === "MATCHED" ? "请在上方确认匹配的行动" : primaryInspectionOption ? "Enter 确认调查" : recordInputOption ? "Enter 确认查看" : needsActionOptions ? "Enter 查看选项，不调用模型" : "Enter 发送"} · Shift + Enter 换行<span>与人物交谈时，可先选择对话对象</span></p>
          </div>
          </div>
          {statusRailOpen ? <div id="play-status-rail" className="play-status-rail-wrap">
            <PlayStatusRail
              actorStatus={actorStatus}
              actorStatusMessage={actorStatusMessage}
              statusScope={{ worldbookId: narrativeDraft.worldbookId, branchId: requestedBranchId ?? currentBranch?.id ?? null }}
              stateGraph={readiness === "ready" ? stateGraph : null}
              scene={actionsRefreshing ? null : sceneInteractions}
              objective={canContinueStory && !actionsRefreshing ? "这一段已完成，可以开启下一段剧情" : currentObjective}
              progress={!actionsRefreshing ? chapterFeedback.activeProgress : null}
              dialogueTargetKey={dialogueTarget?.group.targetKey ?? null}
              talkableKeys={dialogueTargets.map((item) => item.group.targetKey).filter((key): key is string => Boolean(key))}
              disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || freeInputLocked || Boolean(worldKnowledgeScope || taskRepairScope)}
              onTalk={(entityKey) => {
                const target = dialogueTargets.find((item) => item.group.targetKey === entityKey);
                if (target) { selectDialogueTarget(target); chatInputRef.current?.focus({ preventScroll: true }); }
              }}
              onOpenRole={() => setSavePanelMode("status")}
              onOpenJournal={() => { setJournalOpen(true); setSavePanelMode(null); }}
            />
          </div> : null}
          {scenePanelOpen ? <button type="button" aria-label="收起人物与地点" className="eden-scrim absolute inset-0 z-20" onClick={() => setScenePanelOpen(false)} /> : null}
          <SceneInteractionPanel
            model={sceneInteractions}
            message={sceneInteractionsMessage}
            disabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(worldKnowledgeScope || taskRepairScope) || sceneInteractions?.mode === "STORY_LOCKED"}
            expanded={scenePanelOpen}
            onClose={() => setScenePanelOpen(false)}
            onAction={(group, action) => chooseSceneAction({ group, action })}
            editorDisabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing || Boolean(npcProfileScope) || Boolean(worldKnowledgeScope || taskRepairScope)}
            onEditNpc={openNpcProfile}
          />
        </div>
      )}
      {journalOpen ? <div className="absolute inset-0 z-40 flex justify-end">
        <button type="button" aria-label="收起剧情与任务" className="eden-scrim absolute inset-0" onClick={() => setJournalOpen(false)} />
        <div className="relative h-full w-[min(460px,100%)]">
          <StoryJournalPanel key={`${narrativeDraft.worldbookId}:${requestedBranchId ?? stateGraph?.branchId ?? "loading"}`}
            journal={journal} ready={readiness === "ready"}
            diagnostics={confirmedTaskDiagnostics} diagnosticsError={taskDiagnosticsError}
            repairDisabled={isSubmitting || isSaveActionSubmitting || actionsRefreshing} onRepair={openTaskRepair}
            scope={readiness === "ready" && stateGraph ? { worldbookId: stateGraph.worldbookId, branchId: stateGraph.branchId } : null}
            onClose={() => setJournalOpen(false)} />
        </div>
      </div> : null}
      {taskRepairScope && taskRepairScope.worldbookId === activeWorldbookId
        && (requestedBranchId === null || taskRepairScope.branchId === requestedBranchId)
        && (!stateGraph || stateGraph.branchId === taskRepairScope.branchId) ? <div className="eden-scrim-fill absolute inset-0 z-50 flex justify-end">
          <TaskRepairPanel key={`${taskRepairScope.worldbookId}:${taskRepairScope.branchId}:${taskRepairScope.taskKey}`}
            scope={taskRepairScope} taskKey={taskRepairScope.taskKey} onClose={closeTaskRepair} onApplied={async (saved) => {
              if (!mountedRef.current || !samePlayScope(saved, taskRepairOpenRef.current)) return;
              closeTaskRepair();
              setMessage("章节玩法已应用，目标尚未执行。原输入已保留，可从当前目标行动开始。");
              setNarrativeResult(null);
              setNarrativeDraft((current) => ({ ...current, branchId: saved.branchId }));
              await refreshPlayContext(saved.worldbookId, saved.branchId);
              await reloadDashboard();
            }} />
        </div> : null}
      {npcProfileScope && npcProfileScope.worldbookId === activeWorldbookId
        && (requestedBranchId === null || npcProfileScope.branchId === requestedBranchId)
        && (!stateGraph || stateGraph.branchId === npcProfileScope.branchId) ? <div className="eden-scrim-fill absolute inset-0 z-50 flex justify-end">
          <NpcProfileEditor key={`${npcProfileScope.worldbookId}:${npcProfileScope.branchId}:${npcProfileScope.entityKey}`} scope={npcProfileScope}
            onClose={() => setNpcProfileScope(null)} onSaved={async (profile) => {
              setNpcProfileScope(null);
              setMessage(`已保存「${profile.npcName}」在「${profile.branchName}」的设定。`);
              await refreshPlayContext(profile.worldbookId, profile.branchId);
              await reloadDashboard();
            }} />
        </div> : null}
      {worldKnowledgeScope && worldKnowledgeScope.worldbookId === activeWorldbookId
        && (requestedBranchId === null || worldKnowledgeScope.branchId === requestedBranchId)
        && (!stateGraph || stateGraph.branchId === worldKnowledgeScope.branchId) ? <div className="eden-scrim-fill absolute inset-0 z-50 flex justify-end">
          <WorldKnowledgeEditor key={`${worldKnowledgeScope.worldbookId}:${worldKnowledgeScope.branchId}`} scope={worldKnowledgeScope}
            onClose={closeWorldKnowledge} onSaved={async (saved) => {
              if (!mountedRef.current || !worldKnowledgeOpenRef.current || !worldKnowledgeMatchesScope(saved, worldKnowledgeOpenRef.current)) return;
              closeWorldKnowledge();
              setMessage(`已保存「${saved.branchName}」的世界知识，将用于今后的对话。`);
              await refreshPlayContext(saved.worldbookId, saved.branchId);
              await reloadDashboard();
            }} />
        </div> : null}
    </div>
  );
}

function ArchiveHeaderButton({ children, onClick, disabled = false }: { children: ReactNode; onClick: () => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className="rounded-full border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-1.5 text-xs text-[var(--text-secondary)] transition hover:bg-[var(--nav-hover-bg)] hover:text-[var(--text-primary)] disabled:opacity-50"
    >
      {children}
    </button>
  );
}

function PlayArchivePanel({
  mode,
  snapshots,
  branches,
  currentBranchId,
  treePages,
  timelineNodes,
  saveTitle,
  saveDescription,
  actorStatus,
  actorStatusMessage,
  itemRecords,
  statusScope,
  stateGraph,
  stateGraphMessage,
  isSubmitting,
  onTitleChange,
  onDescriptionChange,
  onClose,
  onCreateSnapshot,
  onLoadSnapshot,
  onContinueBranch,
  onLoadEarlierBranch,
}: {
  mode: "save" | "load" | "tree" | "status";
  snapshots: SnapshotSummary[];
  branches: BranchSummary[];
  currentBranchId: number | null;
  treePages: Record<number, TreeHistoryPage>;
  timelineNodes: NarrativeNodeSummary[];
  saveTitle: string;
  saveDescription: string;
  actorStatus: PlayableActorStatus | null;
  actorStatusMessage: string;
  itemRecords: ItemRecordControls;
  statusScope: ActorStatusScope;
  stateGraph: SimulationStateGraph | null;
  stateGraphMessage: string;
  isSubmitting: boolean;
  onTitleChange: (value: string) => void;
  onDescriptionChange: (value: string) => void;
  onClose: () => void;
  onCreateSnapshot: () => void;
  onLoadSnapshot: (snapshot: SnapshotSummary) => void;
  onContinueBranch: (branch: BranchSummary) => void;
  onLoadEarlierBranch: (branchId: number) => void;
}) {
  void onTitleChange;
  void onDescriptionChange;
  const panelRef = useRef<HTMLElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panelRef.current?.focus();
    const handleKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing) return;
      event.preventDefault();
      event.stopPropagation();
      onCloseRef.current();
    };
    document.addEventListener("keydown", handleKey, true);
    return () => {
      document.removeEventListener("keydown", handleKey, true);
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const title = mode === "save"
    ? "保存当前世界线"
    : mode === "load"
      ? "读取存档"
      : mode === "tree"
        ? "世界树"
        : "角色与背包";
  const description = mode === "save"
    ? "保存当前剧情、状态图谱、记忆和分支上下文。"
    : mode === "load"
      ? "继续已有时间线会回到其最新进度；读取存档则开启新时间线，不覆盖原进度。"
      : mode === "tree"
        ? "查看各条时间线；继续已有进度不会创建新分支，读取存档会开启新时间线。"
        : "查看角色属性与随身物品。每轮剧情后，记录会跟随当前时间线更新。";
  const panelWidth = mode === "tree"
    ? "max-w-[1120px]"
    : mode === "status"
      ? "max-w-[480px]"
      : "max-w-[980px]";

  return (
    <div className="eden-scrim-fill fixed inset-0 z-40 flex justify-end">
      <button type="button" className="flex-1 cursor-default" aria-label={`关闭${title}面板`} onClick={onClose} />
      <aside ref={panelRef} tabIndex={-1} role="dialog" aria-modal="true" aria-label={title}
        className={`eden-drawer flex h-full w-full ${panelWidth} flex-col outline-none`}>
        <div className="eden-drawer-head flex shrink-0 items-start justify-between gap-3">
          <div>
            <div className="eden-drawer-title">{title}</div>
            <p className="eden-drawer-sub">{description}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="eden-drawer-close"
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
            <div className="space-y-6">
              <section aria-label="继续已有时间线" className="space-y-3">
                <div>
                  <h3 className="text-sm font-semibold text-[var(--text-primary)]">继续已有时间线</h3>
                  <p className="mt-1 text-xs text-[var(--text-muted)]">回到这条时间线的最新进度，不创建副本。</p>
                </div>
                <div className="grid gap-2 sm:grid-cols-2">{branches.map((branch) => <div key={branch.id}
                  className="flex min-w-0 items-center justify-between gap-3 rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-3">
                  <span className="min-w-0 break-words text-sm text-[var(--text-secondary)]">{branch.name}</span>
                  <button type="button" disabled={isSubmitting || branch.id === currentBranchId}
                    onClick={() => onContinueBranch(branch)}
                    className="shrink-0 whitespace-nowrap rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-xs text-[var(--text-secondary)] disabled:opacity-50">
                    {branch.id === currentBranchId ? "当前时间线" : "继续"}
                  </button>
                </div>)}</div>
              </section>
              <section className="space-y-3" aria-label="从存档开启新时间线">
                <h3 className="text-sm font-semibold text-[var(--text-primary)]">从存档开启新时间线</h3>
                <ArchiveSnapshotList snapshots={snapshots} timelineNodes={timelineNodes} isSubmitting={isSubmitting}
                  actionLabel="开启新时间线" emptyText="暂无存档。先在剧情页点击「存档」保存当前进度。" onAction={onLoadSnapshot} />
              </section>
            </div>
          ) : null}

          {mode === "tree" ? (
            <WorldTreeView
              snapshots={snapshots}
              branches={branches}
              currentBranchId={currentBranchId}
              treePages={treePages}
              timelineNodes={timelineNodes}
              isSubmitting={isSubmitting}
              onLoadSnapshot={onLoadSnapshot}
              onContinueBranch={onContinueBranch}
              onLoadEarlierBranch={onLoadEarlierBranch}
            />
          ) : null}

          {mode === "status" ? (
            <PlayStateView
              actorStatus={actorStatus}
              actorStatusMessage={actorStatusMessage}
              itemRecords={itemRecords}
              statusScope={statusScope}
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
  // timelineNodes 按时间正序，最后一个才是当前进度
  const latestNode = timelineNodes.at(-1) ?? null;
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
        <ArchiveSlotThumbnail label="此刻" scene={scene} active />
        <div className="min-w-0 py-1">
          <div className="flex items-center gap-2 text-xs tracking-[0.2em] text-[var(--text-faint)]">
            <span>新存档</span>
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
            <div className="mt-1 text-xs text-[var(--text-muted)]">按场景和时间辨认进度，读取会开启新的时间线。</div>
          </div>
          <div className="text-xs text-[var(--text-faint)]">共 {snapshots.length} 个</div>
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
  const action = sourceNode?.inputText?.trim() ? sourceNode.inputText : sourceNode?.selectedChoice || null;
  const excerpt = snapshot.description || sourceNode?.prosePreview || action || "这个槽位保存了当时的世界状态。";

  return (
    <article className="group grid min-h-[154px] grid-cols-[132px_1fr] gap-3 rounded-[24px] border border-[var(--glass-border)] bg-[var(--card-bg)] p-3 shadow-sm transition hover:-translate-y-0.5 hover:border-[var(--text-primary)] hover:shadow-[0_18px_50px_rgba(0,0,0,0.12)]">
      <ArchiveSlotThumbnail label={slotNumber.toString().padStart(2, "0")} scene={scene} />
      <div className="flex min-w-0 flex-col">
        <div className="flex items-center justify-between gap-3">
          <div className="truncate text-sm font-semibold text-[var(--text-primary)]">{scene}</div>
          <div className="shrink-0 text-[10px] tracking-[0.18em] text-[var(--text-faint)]">第 {slotNumber} 档</div>
        </div>
        <div className="mt-1 text-xs text-[var(--text-faint)]">
          {toLocalTime(snapshot.createdAt) || "未知时间"}
        </div>
        {/* 旧存档的描述就是最后一次行动，避免同一句显示两遍 */}
        {action && action !== excerpt ? (
          <div className="mt-2 truncate rounded-full border border-[var(--glass-border)] px-2 py-1 text-[11px] text-[var(--text-muted)]">
            {action}
          </div>
        ) : null}
        <p className="mt-2 line-clamp-2 text-xs leading-5 text-[var(--text-secondary)]">{excerpt}</p>
        <div className="mt-auto flex items-center justify-end gap-3 pt-3">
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
      <ArchiveSlotThumbnail label={slotNumber.toString().padStart(2, "0")} scene="空" empty />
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
          {empty ? <span className="text-[10px] text-[var(--text-faint)]">空槽</span> : null}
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
  currentBranchId,
  treePages,
  timelineNodes,
  isSubmitting,
  onLoadSnapshot,
  onContinueBranch,
  onLoadEarlierBranch,
}: {
  snapshots: SnapshotSummary[];
  branches: BranchSummary[];
  currentBranchId: number | null;
  treePages: Record<number, TreeHistoryPage>;
  timelineNodes: NarrativeNodeSummary[];
  isSubmitting: boolean;
  onLoadSnapshot: (snapshot: SnapshotSummary) => void;
  onContinueBranch: (branch: BranchSummary) => void;
  onLoadEarlierBranch: (branchId: number) => void;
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
  const mapAnchor = useRef<{ branchId: number; nodeId: string; left: number; count: number } | null>(null);
  const dragRef = useRef<{ isDragging: boolean; startX: number; scrollLeft: number }>({
    isDragging: false,
    startX: 0,
    scrollLeft: 0,
  });

  useEffect(() => {
    const el = mapRef.current;
    if (!el) return;
    el.scrollTo({ left: el.scrollWidth, behavior: "smooth" });
  }, [timelineNodes.at(-1)?.id]);

  function captureMapAnchor(branchId: number) {
    const el = mapRef.current;
    if (!el) return null;
    const bounds = el.getBoundingClientRect();
    const nodes = Array.from(el.querySelectorAll<HTMLElement>(`[data-tree-branch="${branchId}"] [data-tree-node]`));
    // The sticky branch card covers the first part of the horizontal viewport.
    const visible = nodes.find((node) => {
      const rect = node.getBoundingClientRect();
      return rect.right > bounds.left + 192 && rect.left < bounds.right;
    }) ?? nodes[0];
    return visible ? { branchId, nodeId: visible.dataset.treeNode!, left: visible.getBoundingClientRect().left - bounds.left, count: nodes.length } : null;
  }

  function requestEarlierBranch(branchId: number) {
    mapAnchor.current = captureMapAnchor(branchId);
    onLoadEarlierBranch(branchId);
  }

  useLayoutEffect(() => {
    const anchor = mapAnchor.current;
    const el = mapRef.current;
    if (!anchor || !el) return;
    const row = el.querySelector<HTMLElement>(`[data-tree-branch="${anchor.branchId}"]`);
    const count = row?.querySelectorAll("[data-tree-node]").length ?? 0;
    if (count > anchor.count) {
      const node = row?.querySelector<HTMLElement>(`[data-tree-node="${anchor.nodeId}"]`);
      if (node) {
        const before = el.scrollLeft;
        el.scrollLeft += node.getBoundingClientRect().left - el.getBoundingClientRect().left - anchor.left;
        // Preserve pointer-drag continuity if a response arrives mid-drag.
        if (dragRef.current.isDragging) dragRef.current.scrollLeft += el.scrollLeft - before;
      }
      mapAnchor.current = null;
    } else if (!treePages[anchor.branchId]?.loading) {
      mapAnchor.current = null;
    }
  }, [timelineNodes, treePages]);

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
      }));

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
            {branchRows.length} 分支 / 已载入 {timelineNodes.length} 节点 / {snapshots.length} 存档 / 拖动地图移动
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
          onScroll={() => { if (mapAnchor.current) mapAnchor.current = captureMapAnchor(mapAnchor.current.branchId); }}
        >
          <div className="min-w-max space-y-12 px-8 py-8">
            {branchRows.map((row) => (
              <div key={row.branch.id} data-tree-branch={row.branch.id} className="grid grid-cols-[160px_minmax(0,1fr)] gap-8">
                <div className="world-tree-label sticky left-6 z-20 h-fit rounded-2xl border border-[var(--glass-border)] p-3">
                  <div className="truncate text-sm font-semibold text-[var(--text-primary)]">{row.branch.name}</div>
                  <div className="mt-1 text-[11px] text-[var(--text-faint)]">
                    {row.nodes.length} 节点{row.branch.sourceSnapshotId ? ` / 源存档 ${row.branch.sourceSnapshotId}` : ""}
                  </div>
                  <button type="button" disabled={isSubmitting || row.branch.id === currentBranchId}
                    onClick={() => onContinueBranch(row.branch)}
                    className="mt-3 w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-2 py-2 text-xs text-[var(--text-secondary)] disabled:opacity-50">
                    {row.branch.id === currentBranchId ? "当前时间线" : "继续这条时间线"}
                  </button>
                  {treePages[row.branch.id]?.cursor != null || treePages[row.branch.id]?.error ? <div className="mt-2 space-y-1">
                    <button type="button" disabled={isSubmitting || treePages[row.branch.id]?.loading}
                      onClick={() => requestEarlierBranch(row.branch.id)}
                      className="w-full rounded-lg border border-[var(--glass-border)] px-2 py-2 text-xs text-[var(--text-secondary)] disabled:opacity-50">
                      {treePages[row.branch.id]?.loading ? "加载中…" : treePages[row.branch.id]?.error ? "重试加载历史" : "查看更早节点"}
                    </button>
                    {treePages[row.branch.id]?.error ? <p role="alert" className="text-[11px] text-[var(--text-muted)]">{treePages[row.branch.id].error}</p> : null}
                  </div> : null}
                </div>

                <div className="relative flex items-start gap-14 pb-6 pt-2">
                  <div className="absolute left-0 right-0 top-[17px] h-px bg-[var(--glass-border)]" />
                  {row.nodes.map((node, index) => {
                    const nodeSnapshots = snapshotsByNode.get(node.id) ?? [];
                    const action = node.inputText?.trim() ? node.inputText : node.selectedChoice || "开场";
                    const isHead = row.branch.headNodeId === node.id || index === row.nodes.length - 1;
                    return (
                      <div key={node.id} data-tree-node={node.id} className="relative z-10 flex w-52 shrink-0 flex-col items-center">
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
  itemRecords,
  statusScope,
  stateGraph,
  stateGraphMessage,
}: {
  actorStatus: PlayableActorStatus | null;
  actorStatusMessage: string;
  itemRecords: ItemRecordControls;
  statusScope: ActorStatusScope;
  stateGraph: SimulationStateGraph | null;
  stateGraphMessage: string;
}) {
  const display = actorStatusDisplay(actorStatus, statusScope);
  const graph = stateGraph?.worldbookId === statusScope.worldbookId
    && (statusScope.branchId === null || stateGraph.branchId === statusScope.branchId)
    ? stateGraph : null;
  return (
    <div className="min-w-0 space-y-4">
      <Card>
        <div className="mb-4 flex flex-wrap items-center justify-between gap-2 border-b border-[var(--glass-border)] pb-3">
          <CardLabel>角色与物品</CardLabel>
          {display ? <span className="text-[11px] text-[var(--text-faint)]">当前时间线</span> : null}
        </div>
        <ActorStatusView status={actorStatus} scope={statusScope} message={actorStatusMessage} itemRecords={itemRecords} />
      </Card>
      <details className="rounded-2xl border border-[var(--glass-border)] bg-[var(--control-bg)]">
        <summary className="cursor-pointer px-4 py-3 text-sm font-medium text-[var(--text-secondary)]">查看人物与地点关系</summary>
        <div className="min-w-0 space-y-3 px-3 pb-3">
          {!graph ? <EmptyState text={stateGraphMessage || "关系记录暂未载入。"} />
            : graph.entities.length === 0 ? <EmptyState text="当前时间线暂无关系记录。" />
              : <RelationGraphVisualization graph={graph} />}
        </div>
      </details>
    </div>
  );
}
// ─── World Creation Panel ───

function WorldCreationPanel({
  worldbooks,
  onEnterWorld,
  session,
  onSessionChange,
  isSessionCurrent,
  onGenerate,
  onCreate,
  onRetryReview,
  databaseReady,
  enabledModules,
  onChangeEnabledModules,
  onOpenImportPackage,
  onOpenNovelImport,
}: {
  worldbooks: WorldbookVersionSummary[];
  onEnterWorld: (worldbookId: number, notice: string) => void;
  session: WorldCreationSession;
  onSessionChange: Dispatch<WorldCreationSessionAction>;
  isSessionCurrent: (epoch: number) => boolean;
  onGenerate: () => Promise<boolean>;
  onCreate: () => Promise<boolean>;
  onRetryReview: () => Promise<boolean>;
  databaseReady: boolean;
  enabledModules: EnabledModulesMask;
  onChangeEnabledModules: (next: EnabledModulesMask) => void;
  onOpenImportPackage: () => void;
  onOpenNovelImport: () => void;
}) {
  const { messages: worldChatMessages, input: chatInput, epoch } = session;
  const reviewedCreation = reviewedWorldCreation(session);
  const streamingText = session.request?.streamingText ?? "";
  const isSubmitting = session.creation?.status === "RUNNING" || session.request?.status === "RUNNING";
  const worldChatScrollRef = useRef<HTMLDivElement>(null);
  const mountedRef = useRef(true);
  const requestIsCurrent = () => mountedRef.current && isSessionCurrent(epoch);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    scrollReadingToEnd(worldChatScrollRef.current);
  }, [worldChatMessages, streamingText, isSubmitting, session.request?.phase]);

  const creationInputRef = useRef<HTMLTextAreaElement>(null);
  async function handleSendChat() {
    if (!chatInput.trim() || isSubmitting || !databaseReady || !requestIsCurrent() || session.createdWorldId !== null) return;
    await onGenerate();
  }

  async function handleCreateWorld() {
    if (isSubmitting || !databaseReady || !requestIsCurrent() || session.createdWorldId !== null) return;
    await onCreate();
  }

  const visibleMessages: WorldbuildingDialogueMessage[] = worldChatMessages;
  const [worldModelOn, setWorldModelOn] = useState(readWorldModelToggle);
  const inputLocked = isSubmitting || !databaseReady || session.createdWorldId !== null;
  const notice = session.notice;

  return (
    <div className="world-creation flex h-full min-h-0 flex-col">
      {visibleMessages.length > 0 ? <header className="world-creation-header">
        <div><p className="world-creation-kicker">新建世界</p><h2>一起完善故事的起点</h2></div>
        <span>{session.createdWorldId !== null ? "已创建" : session.request?.status === "RUNNING" ? WORLD_CREATION_PHASE_LABEL[session.request.phase] : isSubmitting ? "创建世界" : reviewedCreation ? "草案已就绪" : "草案可继续修改"}</span>
      </header> : null}
      {notice ? <div className="world-creation-notice px-4 pt-3"><div role="status" className="whitespace-pre-wrap border px-3 py-2 leading-6">{notice}</div></div> : null}
      {session.createdWorldId !== null && !isSubmitting ? <div className="px-4 pt-3">
        <button type="button" className="play-action play-primary" onClick={() => onEnterWorld(session.createdWorldId!, "世界已创建。")}>进入已创建的世界</button>
      </div> : null}

      {/* 聊天消息区 */}
      <div ref={worldChatScrollRef} className="world-creation-scroll min-h-0 flex-1 overflow-y-auto px-4 py-4 pb-6">
        <div className="world-creation-column mx-auto space-y-6">
          {visibleMessages.length === 0 ? <section className="world-welcome">
            <p className="world-welcome-eyebrow">一个念头，一整个世界</p>
            <h1>你想从怎样的故事开始？</h1>
            <p className="world-welcome-description">聊聊你想去的地方、想成为的人。伊甸会先设计这个世界的玩法，再完善设定，审核后便可进入故事。</p>
            <div className="world-welcome-guide">
              <div><span>01 · 世界</span><p>题材、氛围，或一个特别的地方</p></div>
              <div><span>02 · 主角</span><p>你的身份，以及你在意的事情</p></div>
              <div><span>03 · 开场</span><p>一个愿望、一场相遇或眼前的困境</p></div>
            </div>
            <p className="world-welcome-note">不用一次想完整，从一句话开始就好。</p>
            <label className="world-welcome-note flex items-center justify-center gap-2">
              <input type="checkbox" checked={worldModelOn} onChange={(event) => { setWorldModelOn(event.target.checked); writeWorldModelToggle(event.target.checked); }} />
              用新的世界模型建立（关掉则用旧的任务链）
            </label>
          </section> : null}
          {visibleMessages.map((msg, index) => (
            <DialogueBubble
              key={`world-chat-${index}`}
              role={msg.role === "user" ? "user" : "assistant"}
              title={msg.role === "user" ? "你" : "世界构建助手"}
            >
              {index === visibleMessages.length - 1 && msg.role === "assistant" && !isSubmitting && session.missingFields.length > 0
                ? withoutListedIssues(msg.content) : msg.content}
            </DialogueBubble>
          ))}
          {streamingText ? (
            <DialogueBubble role="assistant" title="世界构建助手">
              {streamingText}
            </DialogueBubble>
          ) : null}
          <WorldCreationLiveProgress session={session} />
          <WorldBlueprintCard session={session} />
          {!isSubmitting ? <WorldDraftRevisionCard session={session} onSuggest={(value) => {
            onSessionChange({ type: "input", epoch, value });
            creationInputRef.current?.focus();
          }} onRetryReview={databaseReady ? () => void onRetryReview() : undefined} /> : null}
          {reviewedCreation && !isSubmitting ? (
            <div className="world-draft-ready">
              <div><p>世界草案已准备好</p><span>现在进入故事，或在下方继续补充设定。</span></div>
              <button
                type="button"
                className="play-action play-primary shrink-0 px-5 py-3 text-sm font-medium"
                onClick={() => void handleCreateWorld()}
              >
                创建世界并开始游玩
              </button>
            </div>
          ) : null}
        </div>
      </div>

      {/* 输入区 */}
      <div className="world-creation-composer shrink-0 px-4 py-4">
        <div className="world-creation-column mx-auto">
          <WorldCreationRequestStatus session={session} />
          <WorldModulePresetBar
            mask={enabledModules}
            draftInput={chatInput}
            disabled={inputLocked}
            onChange={(next) => {
              onChangeEnabledModules(next);
              if (hasAnyEnabledModule(next) && !worldModelOn) {
                setWorldModelOn(true);
                writeWorldModelToggle(true);
              }
            }}
            onOpenImportPackage={onOpenImportPackage}
            onOpenNovelImport={onOpenNovelImport}
          />
          <div className="world-creation-input-heading"><span>{visibleMessages.length === 0 ? "描述你的想法" : "补充或调整设定"}</span><span>Enter 发送 · Shift + Enter 换行</span></div>
        </div>
        <div className="world-creation-column play-input-shell mx-auto flex gap-2">
          <textarea
            ref={creationInputRef}
            aria-label="描述你想要的世界"
            className="min-w-0 flex-1 resize-none text-sm text-[var(--text-primary)] placeholder:text-[var(--text-faint)] outline-none disabled:cursor-not-allowed disabled:opacity-60"
            rows={2}
            placeholder={session.createdWorldId !== null ? "世界已创建，可进入游玩或点击新建世界。" : inputLocked ? "正在生成中，请等待..." : "描述你想要的世界..."}
            value={chatInput}
            onChange={(e) => onSessionChange({ type: "input", epoch, value: e.target.value })}
            onKeyDown={(e) => {
              if (shouldSubmitTextOnEnter(e.nativeEvent)) {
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
            className="play-action play-primary self-end px-5 py-3 text-sm font-medium disabled:opacity-50"
            disabled={inputLocked || !chatInput.trim()}
            onClick={() => void handleSendChat()}
          >
            {session.createdWorldId !== null ? "已创建" : inputLocked ? "生成中" : "发送"}
          </button>
        </div>
        {session.createdWorldId === null ? <p className="world-creation-column mx-auto mt-2 text-xs leading-5 text-[var(--text-muted)]">{WORLD_CREATION_COST_NOTICE}</p> : null}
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
      const nextGraph = await desktopApi.getAuthoringStateGraph(worldbookId, branchId);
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
  const inheritedWorldBuilder = templateDraft.key.startsWith("meta.module.")
    ? models.find((model) => model.name === skills.find((skill) => skill.key === "world_generation_dialogue")?.selectedModelName && isAvailableChatModel(model)) ?? null
    : null;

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
            <details>
            <summary className="cursor-pointer text-sm font-medium text-[var(--text-secondary)]">新建技能模板 · 高级</summary>
            <div className="mt-3 space-y-3">
              <FormInput label="Key" value={templateDraft.key} onChange={(value) => setTemplateDraft((c) => ({ ...c, key: value }))} />
              <FormInput label="名称" value={templateDraft.name} onChange={(value) => setTemplateDraft((c) => ({ ...c, name: value }))} />
              <FormSelect
                label="Scope"
                value={templateDraft.scope}
                options={scopeOptions.map((s) => ({ value: s, label: s }))}
                onChange={(value) => setTemplateDraft((c) => ({ ...c, scope: value }))}
              />
              <ModelBindingSelect models={models} value={templateDraft.selectedModelId} inheritedModel={inheritedWorldBuilder}
                onChange={(selectedModelId) => setTemplateDraft((current) => ({ ...current, selectedModelId }))} />
              <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateTemplate()}>
                创建模板
              </PrimaryButton>
            </div>
            </details>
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
                  <ModelBindingSelect models={models} value={templateDraft.selectedModelId} inheritedModel={inheritedWorldBuilder}
                    onChange={(selectedModelId) => setTemplateDraft((current) => ({ ...current, selectedModelId }))} />
                  <details>
                    <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">高级 · 名称、用途与描述</summary>
                    <div className="mt-2 space-y-3">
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
                    </div>
                  </details>
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleUpdateTemplate()}>
                    保存修改
                  </SecondaryButton>
                </div>
              </Card>

              <Card>
                <details>
                <summary className="cursor-pointer text-sm font-medium text-[var(--text-secondary)]">高级 · 提示词与新版本</summary>
                <div className="mt-3 space-y-3">
                  <FormTextArea label="System Prompt" rows={4} value={versionDraft.systemPrompt ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, systemPrompt: emptyToNull(value) }))} />
                  <FormTextArea label="User Prompt" rows={4} value={versionDraft.userPrompt} onChange={(value) => setVersionDraft((c) => ({ ...c, userPrompt: value }))} />
                  <FormTextArea label="Output Schema" rows={3} value={versionDraft.outputSchema ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, outputSchema: emptyToNull(value) }))} />
                  <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateVersion()}>
                    创建版本
                  </PrimaryButton>
                </div>
                </details>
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
  databaseKey,
  isDatabaseCurrent,
  worldSkills,
  worldbookVersions,
  models,
  isLoading,
  reloadDashboard,
}: {
  databaseKey: string;
  isDatabaseCurrent: (key: string) => boolean;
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
  const [isRuntimeBusy, setIsRuntimeBusy] = useState(false);
  const [runtimeDraft, setRuntimeDraft] = useState<WorldRuntimeDraftDetail | null>(null);
  const [runtimeDraftError, setRuntimeDraftError] = useState<string | null>(null);
  const [runtimeDraftReload, setRuntimeDraftReload] = useState(0);
  const draftReadEpoch = useRef(0);
  const runtimeBusyRef = useRef<RuntimeBusyLease | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const mountedRef = useRef(true);
  const requestEpoch = useRef(0);
  const submittingRef = useRef(false);
  const scopeRef = useRef(generateDraft.worldbookVersionId);
  scopeRef.current = generateDraft.worldbookVersionId;
  const databaseCurrentRef = useRef(isDatabaseCurrent);
  databaseCurrentRef.current = isDatabaseCurrent;
  const selectedWorldVersion = worldbookVersions.find((world) => world.id === generateDraft.worldbookVersionId);
  const scopeIsCurrent = () => mountedRef.current && databaseCurrentRef.current(databaseKey);
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; requestEpoch.current += 1; };
  }, []);
  useEffect(() => {
    const token = ++draftReadEpoch.current;
    setRuntimeDraft(null); setRuntimeDraftError(null);
    if (!selectedWorldVersion || !scopeIsCurrent()) return;
    const { id, worldbookId } = selectedWorldVersion;
    const current = () => scopeIsCurrent() && token === draftReadEpoch.current && scopeRef.current === id;
    void desktopApi.getWorldRuntimeDraft({ worldbookId, worldbookVersionId: id }).then(result => {
      if (!current()) return;
      if (result.worldbookId !== worldbookId || result.worldbookVersionId !== id) throw new Error("阶段资料与所选世界版本不一致。");
      setRuntimeDraft(result);
    }).catch(error => { if (current()) setRuntimeDraftError(formatError("未能检查版本是否可编辑", error)); });
    return () => { draftReadEpoch.current += 1; };
  }, [selectedWorldVersion?.id, selectedWorldVersion?.worldbookId, databaseKey, runtimeDraftReload]);

  function selectWorldVersion(worldbookVersionId: number) {
    requestEpoch.current += 1;
    draftReadEpoch.current += 1;
    scopeRef.current = worldbookVersionId;
    submittingRef.current = false;
    runtimeBusyRef.current = null;
    setIsRuntimeBusy(false);
    setIsSubmitting(false); setSelectedModule(null); setMessage(null); setRuntimeDraft(null); setRuntimeDraftError(null);
    setVersionDraft(emptyWorldSkillVersionDraft);
    setGenerateDraft((current) => ({ ...current, worldbookVersionId, force: false }));
  }

  function handleRuntimeBusyChange(change: RuntimeBusyChange) {
    if (!scopeIsCurrent() || change.worldbookVersionId !== scopeRef.current) return false;
    if (change.busy && (submittingRef.current || runtimeBusyRef.current)) return false;
    const next = updateRuntimeBusyLease(runtimeBusyRef.current, change, `settings:${scopeRef.current}`, scopeRef.current);
    if (next === runtimeBusyRef.current) return true;
    if (next) requestEpoch.current += 1; // Ignore an older module-detail read.
    runtimeBusyRef.current = next;
    setIsRuntimeBusy(next !== null);
    return true;
  }

  async function mutateModule(run: () => Promise<WorldSkillModuleDetail>, failure: string, success: string, updateDraft = true) {
    if (submittingRef.current || runtimeBusyRef.current || !generateDraft.worldbookVersionId || !scopeIsCurrent() || !runtimeDraft?.isMutable) return;
    const versionId = generateDraft.worldbookVersionId;
    const token = ++requestEpoch.current;
    const current = () => scopeIsCurrent() && requestEpoch.current === token && scopeRef.current === versionId;
    submittingRef.current = true;
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await run();
      if (!current()) return;
      await reloadDashboard();
      if (!current()) return;
      if (detail.worldbookVersionId !== versionId) throw new Error("返回模块与所选世界版本不一致，请重新检查。");
      setSelectedModule(detail);
      if (updateDraft) setVersionDraft(worldSkillDraftFromPublished(detail));
      setMessage(success);
    } catch (error) {
      if (current()) setMessage(formatError(failure, error));
    } finally {
      if (current()) { submittingRef.current = false; setIsSubmitting(false); }
    }
  }

  async function handleGenerateModule() {
    const input = { ...generateDraft };
    await mutateModule(() => desktopApi.generateWorldSkillModule(input), "准备失败", input.force
      ? "世界技能模块已重新生成并发布。" : "已检查模块；已有发布版本会保留，新生成的版本已发布。未启用的已有版本可在下方发布。");
  }

  async function handleCreateVersion() {
    if (!selectedModule || selectedModule.worldbookVersionId !== generateDraft.worldbookVersionId) return;
    const input = { ...versionDraft, moduleId: selectedModule.id };
    await mutateModule(() => desktopApi.createWorldSkillVersion(input), "创建版本失败",
      "模块新版本已创建。发布仅更新所选世界版本的模块，不会切换当前分支；阶段草稿需在续章时明确采用。", false);
  }

  async function handlePublishVersion(versionId: number) {
    if (!selectedModule || selectedModule.worldbookVersionId !== generateDraft.worldbookVersionId) return;
    const moduleId = selectedModule.id;
    await mutateModule(() => desktopApi.publishWorldSkillVersion(moduleId, versionId), "发布失败", "模块已发布到所选世界版本，当前分支没有切换。阶段草稿仍需在续章时明确采用。");
  }

  async function handleLoadModuleDetail(moduleId: number) {
    if (submittingRef.current || runtimeBusyRef.current || !scopeIsCurrent()) return;
    const versionId = generateDraft.worldbookVersionId;
    const token = ++requestEpoch.current;
    const current = () => scopeIsCurrent() && requestEpoch.current === token && scopeRef.current === versionId;
    try {
      const detail = await desktopApi.getWorldSkillModuleDetail(moduleId);
      if (!current()) return;
      if (detail.worldbookVersionId !== versionId) throw new Error("模块不属于所选世界版本。");
      setSelectedModule(detail);
      setVersionDraft(worldSkillDraftFromPublished(detail));
    } catch (error) {
      if (current()) setMessage(formatError("加载模块详情失败", error));
    }
  }

  const visibleModules = worldSkills.filter((module) => module.worldbookVersionId === generateDraft.worldbookVersionId);
  const controlsBusy = isSubmitting || isRuntimeBusy;
  const mutationsDisabled = controlsBusy || !runtimeDraft?.isMutable;

  async function handleCopyRuntimeDraft() {
    if (!selectedWorldVersion || !runtimeDraft || submittingRef.current || runtimeBusyRef.current || !scopeIsCurrent()) return;
    const source = selectedWorldVersion;
    const token = ++requestEpoch.current;
    const current = () => scopeIsCurrent() && requestEpoch.current === token && scopeRef.current === source.id;
    submittingRef.current = true; setIsSubmitting(true); setMessage(null);
    try {
      const draft = await desktopApi.createWorldRuntimeDraft({ worldbookId: source.worldbookId, sourceVersionId: source.id });
      if (!current()) return;
      if (draft.worldbookId !== source.worldbookId || draft.sourceVersionId !== source.id || !draft.isRuntimeDraft || !draft.isMutable) throw new Error("新草稿与复制来源不一致。");
      await reloadDashboard();
      if (!current()) return;
      selectWorldVersion(draft.worldbookVersionId);
      setRuntimeDraft(draft);
      setMessage(`已复制为阶段草稿 v${draft.versionNumber}，未调用模型。当前进度没有切换；编辑保存后，可在续章时明确采用。`);
    } catch (error) { if (current()) setMessage(formatError("复制阶段草稿失败", error)); }
    finally { if (current()) { submittingRef.current = false; setIsSubmitting(false); } }
  }

  async function handleSaveRuntimeBlueprint(blueprint: WorldSkillBlueprint) {
    if (!selectedWorldVersion || !runtimeDraft?.isRuntimeDraft || !runtimeDraft.isMutable
      || submittingRef.current || runtimeBusyRef.current || !scopeIsCurrent()) throw new Error("当前版本暂不可编辑，请重新检查。");
    const selected = selectedWorldVersion;
    const token = ++requestEpoch.current;
    const current = () => scopeIsCurrent() && requestEpoch.current === token && scopeRef.current === selected.id;
    submittingRef.current = true; setIsSubmitting(true); setMessage(null);
    try {
      const draft = await desktopApi.saveWorldRuntimeBlueprint({ worldbookId: selected.worldbookId, worldbookVersionId: selected.id, blueprint });
      if (!current()) throw new Error("页面或数据库已变化，请在原世界核对保存结果。");
      if (draft.worldbookId !== selected.worldbookId || draft.worldbookVersionId !== selected.id) throw new Error("保存结果与当前草稿不一致。");
      setRuntimeDraft(draft);
      await reloadDashboard();
    } finally { if (current()) { submittingRef.current = false; setIsSubmitting(false); } }
  }

  async function handleGenerateRuntimeBlueprint(blueprint: WorldSkillBlueprint, direction: string) {
    if (!selectedWorldVersion || !runtimeDraft?.isRuntimeDraft || !runtimeDraft.isMutable
      || submittingRef.current || runtimeBusyRef.current || !scopeIsCurrent()) throw new Error("当前版本暂不可设计，请重新检查。");
    const selected = selectedWorldVersion;
    const token = ++requestEpoch.current;
    const current = () => scopeIsCurrent() && requestEpoch.current === token && scopeRef.current === selected.id;
    submittingRef.current = true; setIsSubmitting(true); setMessage(null);
    try {
      const result = await desktopApi.generateWorldRuntimeBlueprint({ worldbookId: selected.worldbookId, worldbookVersionId: selected.id, direction, currentBlueprint: blueprint });
      if (!current()) throw new Error("页面或数据库已变化，设计结果未填入当前页面，也未保存。");
      return result;
    } finally { if (current()) { submittingRef.current = false; setIsSubmitting(false); } }
  }

  return (
    <div>
      <PageHeader title="世界技能" description="查看本世界玩法，复制阶段草稿，为下一段剧情准备变化。" />
      {message ? <div className="mt-4"><Notice text={message} /></div> : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-[400px_minmax(0,1fr)]">
        <div className="space-y-4">
          <Card>
            <CardLabel>世界与阶段</CardLabel>
            <div className="mt-3 space-y-3">
              <FormSelect
                label="世界版本"
                value={generateDraft.worldbookVersionId ? generateDraft.worldbookVersionId.toString() : ""}
                options={[{ value: "", label: "选择一个世界版本" }, ...worldbookVersions.map((wb) => ({
                  value: wb.id.toString(),
                  label: `${wb.worldbookName} v${wb.versionNumber}${wb.sourceType === "RUNTIME_DRAFT" ? " · 阶段版本" : ""}`,
                }))]}
                onChange={(value) => selectWorldVersion(Number(value) || 0)}
              />
              {runtimeDraft ? <div className="space-y-2 text-xs leading-5 text-[var(--text-muted)]">
                <p>{runtimeDraft.isMutable
                  ? runtimeDraft.isRuntimeDraft ? "阶段草稿 · 尚未采用。编辑和发布不会改变当前进度。" : "此版本尚未用于进度，可配置模块。修改玩法请先复制阶段草稿。"
                  : "此版本的玩法与模块只读。可复制为阶段草稿，为之后的剧情调整，已有剧情与存档会保留。"}</p>
                <SecondaryButton disabled={controlsBusy} onClick={() => void handleCopyRuntimeDraft()}>复制为阶段草稿（不调用模型）</SecondaryButton>
              </div> : selectedWorldVersion ? <p role="status" className="text-xs leading-5 text-[var(--text-muted)]">{runtimeDraftError ?? "正在检查世界版本…"}</p> : null}
              {runtimeDraftError ? <SecondaryButton disabled={controlsBusy} onClick={() => setRuntimeDraftReload(value => value + 1)}>重新检查版本</SecondaryButton> : null}
              <details>
              <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">高级 · 自定义运行模块</summary>
              {selectedWorldVersion ? <WorldRuntimeSetup key={selectedWorldVersion.id}
                worldbookVersionId={selectedWorldVersion.id} scopeKey={`settings:${selectedWorldVersion.id}`}
                worldName={selectedWorldVersion.worldbookName} disabled={isSubmitting} readOnly={!runtimeDraft?.isMutable} onCompleted={reloadDashboard}
                isScopeCurrent={scopeIsCurrent}
                onBusyChange={handleRuntimeBusyChange} />
                : <p className="text-xs leading-5 text-[var(--text-muted)]">选择后会检查已有准备项，不会自动调用模型。</p>}
              <details>
              <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">高级 · 单独生成模块</summary>
              <fieldset disabled={mutationsDisabled} className="mt-2 space-y-3 disabled:opacity-60">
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
              <PrimaryButton disabled={mutationsDisabled || generateDraft.worldbookVersionId === 0} onClick={() => void handleGenerateModule()}>
                {isSubmitting ? "生成中..." : "生成并发布"}
              </PrimaryButton>
              </fieldset>
              </details>
              </details>
            </div>
          </Card>

          <Card>
            <CardLabel>模块列表</CardLabel>
            {isLoading ? (
              <EmptyState text="加载中..." />
            ) : visibleModules.length === 0 ? (
              <EmptyState text={generateDraft.worldbookVersionId ? "这个世界版本还没有模块，可先补齐运行准备。" : "先选择世界版本。"} />
            ) : (
              <div className="mt-3 space-y-1">
                {visibleModules.map((ws) => (
                  <button
                    key={ws.id}
                    type="button"
                    disabled={controlsBusy}
                    onClick={() => void handleLoadModuleDetail(ws.id)}
                    className={`w-full rounded-lg px-3 py-2 text-left text-sm transition ${
                      selectedModule?.id === ws.id
                        ? "bg-[var(--control-active-bg)] text-[var(--control-active-text)]"
                        : "text-[var(--text-secondary)] hover:bg-[var(--control-bg)] disabled:opacity-50"
                    }`}
                  >
                    <div className="font-medium">{ws.moduleKey}</div>
                    <div className="text-xs text-[var(--text-faint)]">{ws.worldbookName ?? "—"} / v{ws.activeVersion ?? "—"}</div>
                  </button>
                ))}
              </div>
            )}
          </Card>
        </div>

        <div className="space-y-4">
          {runtimeDraft ? <Card>
            <CardLabel>{runtimeDraft.isRuntimeDraft ? "阶段玩法" : "世界玩法"} · v{runtimeDraft.versionNumber}</CardLabel>
            <div className="mt-3"><WorldRuntimeDraftEditor key={runtimeDraft.worldbookVersionId} draft={runtimeDraft}
              disabled={controlsBusy} onSave={handleSaveRuntimeBlueprint} onGenerate={handleGenerateRuntimeBlueprint} /></div>
          </Card> : null}
          {selectedModule ? (
            <>
              <Card>
                <CardLabel>模型与版本 — {selectedModule.moduleKey}</CardLabel>
                <fieldset disabled={mutationsDisabled} className="mt-3 space-y-3 disabled:opacity-60">
                  <ModelBindingSelect models={models} value={versionDraft.selectedModelId}
                    onChange={(selectedModelId) => setVersionDraft((current) => ({ ...current, selectedModelId }))} />
                  <p className="text-[11px] leading-5 text-[var(--text-faint)]">已载入此模块的提示词与参数。发布仅更新所选世界版本的模块，不会切换当前分支。</p>
                  <details>
                  <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">高级 · 提示词与输出格式</summary>
                  <div className="mt-2 space-y-3">
                  <FormTextArea label="System Prompt" rows={4} value={versionDraft.systemPrompt ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, systemPrompt: emptyToNull(value) }))} />
                  <FormTextArea label="User Prompt" rows={4} value={versionDraft.userPrompt} onChange={(value) => setVersionDraft((c) => ({ ...c, userPrompt: value }))} />
                  <FormTextArea label="Output Schema" rows={3} value={versionDraft.outputSchema ?? ""} onChange={(value) => setVersionDraft((c) => ({ ...c, outputSchema: emptyToNull(value) }))} />
                  </div>
                  </details>
                  <PrimaryButton disabled={mutationsDisabled} onClick={() => void handleCreateVersion()}>
                    创建版本
                  </PrimaryButton>
                </fieldset>
              </Card>

              {selectedModule.versions && selectedModule.versions.length > 0 ? (
                <Card>
                  <CardLabel>版本历史</CardLabel>
                  <div className="mt-3 space-y-2">
                    {selectedModule.versions.map((ver) => (
                      <div key={ver.id} className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3">
                        <div>
                          <span className="font-mono text-sm">v{ver.version}</span>
                          <span className="ml-2 text-xs text-[var(--text-faint)]">{ver.updatedAt ?? ""}</span>
                        </div>
                        {ver.isPublished && selectedModule.packStatus === "PUBLISHED" ? (
                          <Tag tone="success">此世界版本已发布</Tag>
                        ) : (
                          <SecondaryButton disabled={mutationsDisabled} onClick={() => void handlePublishVersion(ver.id)}>{ver.isPublished ? "发布到此版本" : "发布"}</SecondaryButton>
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

/** 游玩页提示条默认是警示色；这些是操作成功的回执，用中性色，免得读起来像出了问题 */
const PLAY_SUCCESS_MESSAGES = new Set(["存档已保存。", "已从存档开启新时间线。", npcClueRecheckMessage("CONFIRMED")]);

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
  return (
    <article className={`world-creation-message world-creation-message-${role}`}>
      <div className="world-creation-message-title">{title}</div>
      <div className="world-creation-message-content whitespace-pre-wrap">{children}</div>
    </article>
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
