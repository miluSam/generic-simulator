import type { ActorStatusDisplay } from "../../core/state-machine/actor-status-view";

export type CurrentPlayerResources = {
  version: 1;
  worldbookId: number;
  branchId: number;
  playerEntityKey: string;
  /** CURRENT is the branch ACTOR attributes; LEGACY is an explicitly marked instance fallback. */
  source: "CURRENT" | "LEGACY" | "UNAVAILABLE";
  attributes: Record<string, string | number | boolean | null>;
};

export type PlayableActorStatus = {
  display?: ActorStatusDisplay | null;
  currentPlayerResources?: CurrentPlayerResources | null;
  /** Historical world-resource data, not current player attributes or usable inventory. */
  legacyResourceState?: unknown;
  /** Compatibility alias of legacyResourceState; never use as current player resources. */
  resourceState?: unknown;
  resourceStateSource?: "LEGACY_WORLD_RESOURCES";
  resourceStateUsage?: string;
};

export type SectionKey =
  | "worldPlay"
  | "overview"
  | "stateMachine"
  | "models"
  | "skills"
  | "worldSkills"
  | "runtime"
  | "evals"
  | "branches"
  | "settings";

export type SystemState = {
  productName: string;
  appDataDir: string;
  databasePath: string;
  vectorDir: string;
  vectorModelKey: string;
  vectorModelDimension: number;
  vectorModelDir: string;
  vectorModelReady: boolean;
  logDir: string;
  settingsPath: string;
  cleanUninstallScriptPath: string;
  databaseExists: boolean;
  vectorDirExists: boolean;
  legacyDatabasePath: string | null;
  needsOnboarding: boolean;
};

export type DashboardOverview = {
  worldbookCount: number;
  modelCount: number;
  skillCount: number;
  publishedSkillVersionCount: number;
  worldSkillPackCount: number;
  worldSkillModuleCount: number;
  runtimeLogCount: number;
  activeTaskCount: number;
};

export type WorldbookVersionSummary = {
  id: number;
  worldbookId: number;
  worldbookName: string;
  versionNumber: number;
  versionName: string;
  sourceType: string;
  summary: string | null;
  playableActorName: string | null;
  moduleCount: number;
  updatedAt: string | null;
};

export type CreateWorldbookInput = {
  mode: string;
  templateJson: string | null;
  authoringReviewId?: number | null;
  worldName: string | null;
  worldSummary: string | null;
  worldTone: string | null;
  worldBackground: string | null;
  currentLocation: string | null;
  currentTask: string | null;
  playableActorName: string | null;
  playableActorRole: string | null;
  playableActorBiography: string | null;
  sourceBrief: string | null;
  genre: string | null;
  timeScale: string | null;
  geographyText: string | null;
  factionsText: string | null;
  rulesText: string | null;
  actorTagsText: string | null;
};

export type StreamWorldbookGenerationInput = {
  brief: string;
  requestId: string;
  progressEventName: string;
};

export type WorldbuildingDialogueMessage = {
  role: string;
  content: string;
};

/** Authoring data only; the host still validates actions and creation approval. */
export type WorldSkillBlueprint = {
  version: 1;
  name: string;
  experience: string;
  narrativeGuidance: string[];
  npcGuidance: string[];
  progressionGuidance: string[];
  stageDirections: string[];
  actionTemplates: unknown[];
  payloadSchema: Record<string, unknown>;
};

export type WorldRuntimeDraftDetail = {
  worldbookId: number;
  worldbookVersionId: number;
  versionNumber: number;
  sourceVersionId: number | null;
  isRuntimeDraft: boolean;
  isMutable: boolean;
  blueprint: WorldSkillBlueprint | null;
};

export type GenerateWorldbuildingDialogueTurnInput = {
  history: WorldbuildingDialogueMessage[];
  userMessage: string;
  currentDraftJson: string | null;
};

export type EnabledModulesMask = {
  attributes: boolean;
  vitals: boolean;
  progression: boolean;
  abilities: boolean;
  economy: boolean;
  dice: boolean;
  sheets: boolean;
};

export type WorldPackageKind = "WORLD_SEED" | "SAVE_ARCHIVE";
export type WorldPackageFileFormat = "JSON" | "ZIP";

export type WorldPackageManifest = {
  title: string;
  genre: string;
  summary: string;
  authorNote?: string;
  modelVersion: number;
  requiredModules: string[];
  directorEnabled: boolean;
};

export type ExportWorldPackageInput = {
  worldbookId: number;
  packageKind: WorldPackageKind;
  fileFormat: WorldPackageFileFormat;
  authorNote?: string | null;
};

export type ExportWorldPackageResult = {
  fileName: string;
  fileFormat: WorldPackageFileFormat;
  packageKind: WorldPackageKind;
  contentSha256: string;
  byteSize: number;
  manifest: WorldPackageManifest;
  contentBase64: string;
};

export type WorldPackagePayloadInput = {
  fileName: string;
  contentBase64: string;
};

export type WorldPackagePreflightIssue = {
  severity: string;
  field: string;
  message: string;
};

export type WorldPackagePreview = {
  valid: boolean;
  packageKind?: WorldPackageKind | null;
  schemaVersion?: number | null;
  contentSha256?: string | null;
  manifest?: WorldPackageManifest | null;
  chapterCount: number;
  turnCount: number;
  eventCount: number;
  resolvedTitle?: string | null;
  preflight: { ok: boolean; issues: WorldPackagePreflightIssue[] };
  errors: string[];
};

export type ImportWorldPackageResult = {
  worldbookId: number;
  versionId: number;
  branchId: number;
  title: string;
  packageKind: WorldPackageKind;
  chapterCount: number;
  turnCount: number;
  eventCount: number;
};

// ---------- Phase F: TXT / EPUB 小说拆解与 6 表暂存合成 ----------

export type NovelImportTocEntry = {
  index: number;
  title: string;
  volume?: string | null;
  charCount: number;
};

export type NovelImportRangeRiskTier = "GREEN" | "YELLOW" | "ORANGE" | "RED_BLOCKED";

export type NovelImportBudgetEstimate = {
  selectedChapterCount: number;
  selectedChars: number;
  chunkCount: number;
  estimatedLlmCalls: number;
  estInputTokens: number;
  estOutputTokens: number;
  estTotalTokens: number;
  recommendedBudgetTokens: number;
  estimatedSeconds: number;
  riskTier: NovelImportRangeRiskTier;
  riskMessage: string;
  blocked: boolean;
};

export type NovelImportParseResponse = {
  jobId: number;
  resumedExistingJob: boolean;
  sourceFileName: string;
  sourceFormat: "TXT" | "EPUB" | string;
  sourceEncoding: string;
  sourceSha256: string;
  title: string;
  author?: string | null;
  totalChars: number;
  toc: NovelImportTocEntry[];
  defaultSelectedChapters: number[];
  defaultBudget: NovelImportBudgetEstimate;
  status: string;
  completedChunks: number;
  totalChunks: number;
};

export type NovelImportJobSummary = {
  id: number;
  sourceFileName: string;
  sourceFormat: string;
  sourceEncoding: string;
  sourceSha256: string;
  totalChars: number;
  status: string;
  maxTokenBudget: number;
  usedInputTokens: number;
  usedOutputTokens: number;
  completedChunks: number;
  totalChunks: number;
  hasMergedKnowledge: boolean;
  createdWorldbookId?: number | null;
  lastError?: string | null;
  updatedAt: string;
};

export type NovelSecretIdentityMention = {
  alias: string;
  revealChapterIndex?: number | null;
  evidenceQuote: string;
  isCovertDisguise: boolean;
};

export type NovelStagedCharacter = {
  id: string;
  name: string;
  role: string;
  description: string;
  publicAliases: string[];
  secretIdentities: NovelSecretIdentityMention[];
  agenda: string;
  initialLocation?: string | null;
  isProtagonistCandidate: boolean;
  included: boolean;
  locked: boolean;
};

export type NovelStagedLocation = {
  id: string;
  name: string;
  description: string;
  connectedTo: string[];
  included: boolean;
  locked: boolean;
};

export type NovelStagedPowerModule = {
  genrePreset: string;
  recommendedModules: EnabledModulesMask;
  tiers: string[];
  abilities: string[];
  currencies: string[];
  vitals: string[];
  included: boolean;
  locked: boolean;
};

export type NovelStagedItem = {
  id: string;
  name: string;
  description: string;
  holderOrLocation?: string | null;
  category: string;
  included: boolean;
  locked: boolean;
};

export type NovelStagedPlotArc = {
  id: string;
  title: string;
  chapterIndex: number;
  summary: string;
  phase: "BACKGROUND" | "DIRECTOR_ARC" | string;
  involvedActors: string[];
  included: boolean;
  locked: boolean;
};

export type NovelStagedCustomSheetRow = {
  id: string;
  sheetKey: string;
  sheetTitle: string;
  cells: Record<string, string>;
  included: boolean;
  locked: boolean;
};

export type MergedNovelKnowledge = {
  bookTitle: string;
  summary: string;
  entryChapterIndex: number;
  characters: NovelStagedCharacter[];
  locations: NovelStagedLocation[];
  powerSystem: NovelStagedPowerModule;
  items: NovelStagedItem[];
  plotArcs: NovelStagedPlotArc[];
  customSheets: NovelStagedCustomSheetRow[];
};

export type NovelEntryPerspectiveMode =
  | "CANON_PROTAGONIST"
  | "CANON_SUPPORTING"
  | "ORIGINAL_CHARACTER";

export type NovelOriginalCharacterSpec = {
  name: string;
  role: string;
  biography: string;
  motivation: string;
  startingPerk: string;
};

export type NovelEntryConfig = {
  mode: NovelEntryPerspectiveMode;
  selectedCharacterId?: string | null;
  originalCharacter?: NovelOriginalCharacterSpec | null;
  enabledModules: EnabledModulesMask;
  enableDirector: boolean;
  enableAiDirector: boolean;
  customWorldName?: string | null;
};

export type NovelImportJobDetail = {
  summary: NovelImportJobSummary;
  toc: NovelImportTocEntry[];
  selectedChapters: number[];
  entryConfig?: NovelEntryConfig | null;
  mergedKnowledge?: MergedNovelKnowledge | null;
  hasParsedSourceInMemory: boolean;
};

export type NovelImportProgressEvent = {
  jobId: number;
  status: string;
  completedChunks?: number;
  totalChunks?: number;
  currentChunkLabel?: string | null;
  usedInputTokens?: number;
  usedOutputTokens?: number;
  maxTokenBudget?: number;
  message: string;
};

export type NovelImportExtractionResult = {
  jobId: number;
  status: string;
  completedChunks: number;
  totalChunks: number;
  llmCallsMade: number;
  usedInputTokens: number;
  usedOutputTokens: number;
  maxTokenBudget: number;
  pausedForBudget: boolean;
  mergedKnowledge?: MergedNovelKnowledge | null;
  lastError?: string | null;
};

export type NovelSynthesizeResult = {
  created: boolean;
  worldbookId?: number | null;
  versionId?: number | null;
  branchId?: number | null;
  title?: string | null;
  initialLocksApplied: number;
  autoFixRounds: number;
  reviewRepaired: number;
  issues?: string[];
  draft?: unknown;
};

export type StreamWorldbuildingDialogueTurnInput = {
  history: WorldbuildingDialogueMessage[];
  userMessage: string;
  currentDraftJson: string | null;
  requestId: string;
  progressEventName: string;
  /** 用新模型建世界（开发中，默认关） */
  worldModel?: boolean;
  /** 本次共创启用的可插拔玩法模块掩码（全关时不传，保持零提示词膨胀） */
  enabledModules?: EnabledModulesMask | null;
  /** 本次共创选中的题材预设标识（如 XIANXIA_CULTIVATION / ELDRITCH_HORROR / MYSTERY_DETECTIVE） */
  genrePreset?: string | null;
};

/** 新模型世界的公开概览（游玩接入前在游戏页显示） */
export type WorldModelOverview = {
  name: string;
  summary: string;
  player: string;
  location: string;
  chapter: { title: string; opening: string; question?: string | null; status: string; steps: string[] };
  locations: { name: string; description: string }[];
  people: { name: string; role?: string | null; location?: string | null }[];
};

/** 新模型游玩：结果卡的一行（由事件生成，是这一轮的权威事实） */
export type ModelPlayDiceModifier = {
  label: string;
  value: number;
};

export type ModelPlayDiceDetail = {
  actionSummary: string;
  system: "D20_MODIFIER" | "D100_PERCENTILE" | "NARRATIVE_2D6" | string;
  diceExpr: string;
  rngNonce: string;
  rawRolls: number[];
  keptRoll: number;
  modifiers: ModelPlayDiceModifier[];
  total: number;
  target: number;
  difficulty: "EASY" | "NORMAL" | "HARD" | "EXTREME" | string;
  difficultyLabel: string;
  outcome: "CRITICAL_SUCCESS" | "SUCCESS" | "PARTIAL_SUCCESS" | "FAILURE" | "CRITICAL_FAILURE" | string;
  outcomeLabel: string;
};

export type ModelPlayResultLine = {
  kind:
    | "ARRIVED"
    | "CHANGED"
    | "OBSERVED"
    | "SEEN"
    | "ITEM"
    | "MATERIAL"
    | "STATEMENT"
    | "RESOURCE"
    | "UNLOCKED"
    | "TIME"
    | "FAILED"
    | "STEP"
    | "NOTE"
    | "MOOD"
    | "WITHHELD"
    | "DICE_CHECK"
    | "FREE_ACTION"
    | "DIRECTOR_CLOCK"
    | "ACTOR_SPOTTED"
    | "ACTOR_LEFT"
    | "ACTOR_MISSING"
    | "RUMOR"
    | string;
  text: string;
  title?: string;
  speaker?: string;
  dice?: ModelPlayDiceDetail;
};

export type ModelPlayAction = {
  id: string;
  label: string;
  verb: string;
  target?: string | null;
  targetName?: string | null;
  available: boolean;
  reason?: string | null;
};

export type ModelPlayTurn = {
  id: number;
  seq: number;
  inputText?: string | null;
  actionId?: string | null;
  actionLabel?: string | null;
  narration?: string | null;
  result: ModelPlayResultLine[];
};

export type ModelPlayState = {
  worldbookId: number;
  branchId: number;
  name: string;
  summary: string;
  player: string;
  location: { name?: string | null; description?: string | null };
  resources: Record<string, number>;
  held: string[];
  /** 此刻的时间段（启用时间的世界才有） */
  time?: string | null;
  /** 在场的人和他此刻的样子（一个词，不显示数字） */
  people?: { name: string; mood: string }[];
  chapter: {
    /** 第几章 */
    number: number;
    title: string;
    opening: string;
    question?: string | null;
    steps: { description: string; done: boolean }[];
    current?: number | null;
    finished: boolean;
    closing?: {
      resolution: string;
      nextHook?: string | null;
      answer?: { status: string; values: { label: string; value: string }[]; remainingUnknowns?: string[] } | null;
    } | null;
  };
  actions: ModelPlayAction[];
  turns: ModelPlayTurn[];
  eventCount: number;
  /** 之前各章：标题与收尾 */
  earlierChapters: { title: string; resolution: string }[];
  /** 玩家角色详情（仅含已知状态槽） */
  playerDetail?: ModelPlayPlayerDetail;
  /** 随身物品详情、已知状态槽与可执行动作 */
  inventory?: ModelPlayInventoryItem[];
  /** 在场及已识人物列表（含跨章节私聊记录与关系数值，不含未揭示私密设定） */
  npcs?: ModelPlayNpcDetail[];
  /** 当前地点物件、地上可见物品与出口 */
  sceneDetail?: ModelPlaySceneDetail;
  /** 全分支已收集材料与已听陈述档案 */
  journal?: ModelPlayJournal;
  /** 可插拔玩法模块运行时视图（未启用模块的世界完全省略该键，零界面噪音） */
  modules?: ModelPlayModules | null;
  /** 已感知的幕后局势钟（未启用导演或无公开钟时完全省略，零界面噪音） */
  directorClocks?: ModelPlayDirectorClock[];
  /** 已听闻的局势风声与传闻（无传闻时完全省略） */
  rumors?: ModelPlayRumor[];
};

export type ModelPlayDirectorClock = {
  id: string;
  title: string;
  current: number;
  max: number;
  public: boolean;
  halted: boolean;
};

export type ModelPlayRumor = {
  arc: string;
  atSegment: number;
  text: string;
  source: string;
};

export type ModelPlayActorCertainty = "SEEN" | "RUMORED" | "MISSING";

export type ModelPlayLockTarget =
  | { type: "ATTRIBUTE"; key: string }
  | { type: "SLOT"; entity: string; slot: string }
  | { type: "SHEET_ROW"; sheet: string; rowId: string }
  | { type: "SHEET_CELL"; sheet: string; rowId: string; column: string };

export type ModelPlayAttributeItem = {
  key: string;
  name: string;
  description: string;
  base: number;
  bonus: number;
  effective: number;
  min: number;
  max: number;
  locked: boolean;
};

export type ModelPlayVitalStyle = "HEALTH" | "MANA" | "SANITY" | "STAMINA" | "CORRUPTION";

export type ModelPlayVitalBand = {
  id: string;
  label: string;
  checkModifier: number;
  isDefault: boolean;
};

export type ModelPlayVitalItem = {
  key: string;
  label: string;
  style: ModelPlayVitalStyle;
  value: number;
  min: number;
  max: number;
  baseMax: number;
  band: ModelPlayVitalBand | null;
};

export type ModelPlayProgression = {
  label: string;
  currentKey: string;
  currentName: string;
  currentRank: number;
  nextTier: { key: string; name: string; rank: number } | null;
};

export type ModelPlayAbilityItem = {
  key: string;
  name: string;
  category: string;
  description: string;
  level: number;
  maxLevel: number;
  cost: { key: string; label: string; amount: number }[];
  scalingAttribute: string | null;
  scalingAttributeName: string | null;
  checkBonus: number;
};

export type ModelPlayCurrencyItem = {
  key: string;
  name: string;
  amount: number;
  formatted: string;
};

export type ModelPlayStatusTag = {
  key: string;
  label: string;
  polarity?: "BUFF" | "DEBUFF" | "NEUTRAL";
  checkModifier: number;
  remainingTurns?: number | null;
  source?: string;
};

export type ModelPlaySheetColumn = {
  key: string;
  label: string;
  kind: "TEXT" | "NUMBER" | "ENUM";
  options: string[];
};

export type ModelPlaySheetRow = {
  id: string;
  locked: boolean;
  cells: Record<string, string>;
  lockedColumns: string[];
};

export type ModelPlaySheet = {
  key: string;
  title: string;
  columns: ModelPlaySheetColumn[];
  rows: ModelPlaySheetRow[];
};

export type ModelPlayModules = {
  attributes?: { items: ModelPlayAttributeItem[] };
  vitals?: { items: ModelPlayVitalItem[] };
  progression?: ModelPlayProgression;
  abilities?: { label: string; items: ModelPlayAbilityItem[] };
  economy?: { currencies: ModelPlayCurrencyItem[] };
  dice?: { system: string; modifierFormula: string; allowAdvantage: boolean };
  sheets?: { items: ModelPlaySheet[] };
  statusTags?: ModelPlayStatusTag[];
  lockedFields?: ModelPlayLockTarget[];
};

export type ModelPlaySlot = { slot: string; value: string };

export type ModelPlayPlayerDetail = {
  key: string;
  name: string;
  role: string | null;
  description: string;
  motivation: string;
  slots: ModelPlaySlot[];
};

export type ModelPlayInventoryItem = {
  key: string;
  name: string;
  description: string;
  slots: ModelPlaySlot[];
  actions: ModelPlayAction[];
};

export type ModelPlayNpcStatement = { id: string; text: string };

export type ModelPlayNpcChatEntry = {
  id: number;
  chapterSeq: number;
  inputText: string | null;
  actionLabel: string | null;
  narration: string | null;
  statements: string[];
  moodChanges: string[];
};

export type ModelPlayNpcDetail = {
  key: string;
  name: string;
  role: string | null;
  description: string;
  present: boolean;
  locationName: string | null;
  mood: string;
  trust: number;
  affinity: number;
  warmth: number;
  anger: number;
  fear: number;
  talked: boolean;
  talkActionId: string | null;
  canTalkNow: boolean;
  goActionId: string | null;
  goActionLabel: string | null;
  withheldHint: boolean;
  heardStatements: ModelPlayNpcStatement[];
  chatHistory: ModelPlayNpcChatEntry[];
  /** 导演认知迷雾下的人物位置把握程度（未启用导演时省略） */
  intelCertainty?: ModelPlayActorCertainty;
  intelHint?: string | null;
  missingTrace?: string | null;
};

export type ModelPlayContainedItem = {
  key: string;
  name: string;
  description: string;
};

export type ModelPlaySceneObject = {
  key: string;
  name: string;
  description: string;
  slots: ModelPlaySlot[];
  actions: ModelPlayAction[];
};

export type ModelPlaySceneFixture = ModelPlaySceneObject & {
  containedItems: ModelPlayContainedItem[];
};

export type ModelPlaySceneExit = {
  key: string;
  name: string;
  description: string;
  visited: boolean;
  locked: boolean;
  actionId: string | null;
  actionLabel: string | null;
  available: boolean;
  reason: string | null;
};

export type ModelPlaySceneDetail = {
  key: string;
  name: string;
  description: string;
  fixtures: ModelPlaySceneFixture[];
  groundItems: ModelPlaySceneObject[];
  exits: ModelPlaySceneExit[];
  /** 当前地点遗留的可观察痕迹（无痕迹时省略） */
  locationTraces?: string[];
};

export type ModelPlayJournal = {
  materials: { id: string; title: string; text: string }[];
  statements: { id: string; speakerKey: string; speakerName: string; text: string }[];
};

/** 输入理解（第 6 阶段）：玩家写的一句话怎么读，以当前步骤为准 */
export type ModelInputAction = { id: string; label: string; available: boolean; reason?: string | null };
export type ModelInputReading =
  | { kind: "STEP"; action: ModelInputAction }
  | { kind: "ACTION"; action: ModelInputAction }
  | { kind: "AMBIGUOUS"; actions: ModelInputAction[] }
  | { kind: "BLOCKED"; reason: string; action?: ModelInputAction }
  | { kind: "FREE_ACTION"; ability?: string | null; abilityName?: string | null; usesDice?: boolean }
  | { kind: "REROUTE_SUGGESTED" }
  | { kind: "NARRATION" };

export type ModelFreeActionInput = {
  worldbookId: number;
  text: string;
  expectedEvents: number;
  abilityHint?: string | null;
};

export type ModelFreeActionDiceEvent = {
  worldId: number;
  actionSummary: string;
  dice: ModelPlayDiceDetail;
};

export type ModelFreeActionResult =
  | { settled: true; verdict: string; actionSummary: string; outcome?: string | null; state: ModelPlayState }
  | { settled: false; verdict: "REJECT_IMPOSSIBLE" | "NEEDS_REROUTE" | string; actionSummary: string; reason: string };

/** 续章或中途改道的结果：成了就是新的一章；没成就给出问题，世界不变 */
export type ModelContinueResult =
  | { continued: true; state: ModelPlayState; autoFixes?: number; repaired?: number }
  | { continued: false; problems: string[]; note: string; forAuthor: string[] };

/** 章节中途按玩家想法动态改道入参（model_reroute_chapter） */
export type RerouteChapterInput = {
  worldbookId: number;
  playerIntent: string;
  previousProblems?: string[];
  expectedEvents: number;
};

/** 新模型续章的实时分阶段进度事件（model-world-continuation-progress） */
export type ModelContinuationProgressStage =
  | "authoring"
  | "local_check"
  | "local_fix"
  | "reviewing"
  | "repairing"
  | "rechecking"
  | "saving";

export type ModelContinuationProgressEvent = {
  worldId: number;
  stage: ModelContinuationProgressStage | string;
  label: string;
  round?: number | null;
};

export type WorldbuildingDialogueTurn = {
  assistantReply: string;
  readyToCreate: boolean;
  missingFields: string[];
  worldDraft: unknown;
  authoringReviewId?: number | null;
};

export type ModelNetworkMode = "DEFAULT" | "DIRECT";
export type ModelThinkingMode = "DEFAULT" | "OFF" | "LOW" | "MEDIUM" | "HIGH";

export type ModelSummary = {
  id: number;
  name: string;
  provider: string | null;
  apiUrl: string | null;
  authType: string | null;
  callMethod: string | null;
  modelVersion: string | null;
  region: string | null;
  modelType: string;
  networkMode: ModelNetworkMode;
  maxTokens?: number | null;
  thinkingMode?: ModelThinkingMode;
  isActive: boolean;
  isDefaultChat: boolean;
  hasApiKey: boolean;
  hasAccessKeyId: boolean;
  hasSecretAccessKey: boolean;
  updatedAt: string | null;
  skillRefCount: number;
  worldSkillRefCount: number;
};

export type ModelConnectionTestResult = {
  modelId: number;
  modelName: string;
  latencyMs: number;
  message: string;
};

export type SaveModelInput = {
  id: number | null;
  name: string;
  provider: string | null;
  apiUrl: string | null;
  apiKey: string | null;
  accessKeyId: string | null;
  secretAccessKey: string | null;
  authType: string | null;
  callMethod: string | null;
  modelVersion: string | null;
  region: string | null;
  modelType: string;
  networkMode?: ModelNetworkMode;
  maxTokens?: number | null;
  thinkingMode?: ModelThinkingMode;
  isActive: boolean;
};

export type SkillSummary = {
  id: number;
  key: string;
  name: string;
  scope: string;
  category: string | null;
  activeVersion: number | null;
  publishedVersionCount: number;
  selectedModelName: string | null;
  updatedAt: string | null;
};

export type SkillVersionDetail = {
  id: number;
  version: number;
  systemPrompt: string | null;
  userPrompt: string;
  inputParams: string | null;
  params: string | null;
  outputSchema: string | null;
  enableThinking: boolean;
  enableSearch: boolean;
  streaming: boolean;
  topP: number | null;
  isPublished: boolean;
  updatedAt: string | null;
};

export type SkillTemplateDetail = {
  id: number;
  key: string;
  name: string;
  scope: string;
  description: string | null;
  category: string | null;
  activeVersion: number | null;
  selectedModelId: number | null;
  selectedModelName: string | null;
  versions: SkillVersionDetail[];
};

export type CreateSkillTemplateInput = {
  key: string;
  name: string;
  scope: string;
  description: string | null;
  category: string | null;
  selectedModelId: number | null;
};

export type UpdateSkillTemplateInput = {
  templateId: number;
  name: string;
  scope: string;
  description: string | null;
  category: string | null;
  selectedModelId: number | null;
};

export type CreateSkillVersionInput = {
  templateId: number;
  systemPrompt: string | null;
  userPrompt: string;
  inputParams: string | null;
  params: string | null;
  outputSchema: string | null;
  enableThinking: boolean;
  enableSearch: boolean;
  streaming: boolean;
  topP: number | null;
};

export type WorldSkillSummary = {
  id: number;
  packId: number;
  worldbookVersionId: number | null;
  moduleKey: string;
  moduleStatus: string;
  packStatus: string;
  activeVersion: number | null;
  selectedModelName: string | null;
  generatedFromMetaSkillKey: string | null;
  worldbookName: string | null;
  worldbookVersionName: string | null;
  worldbookVersionNumber: number | null;
  updatedAt: string | null;
};

export type WorldSkillVersionDetail = {
  id: number;
  version: number;
  systemPrompt: string | null;
  userPrompt: string;
  inputParams: string | null;
  params: string | null;
  outputSchema: string | null;
  selectedModelId: number | null;
  selectedModelName: string | null;
  generatedFromMetaSkillKey: string | null;
  generatedFromMetaSkillVersion: number | null;
  generationError: string | null;
  isPublished: boolean;
  updatedAt: string | null;
};

export type WorldSkillModuleDetail = {
  id: number;
  packId: number;
  worldbookVersionId: number;
  moduleKey: string;
  moduleStatus: string;
  packStatus: string;
  activeVersion: number | null;
  worldbookName: string | null;
  worldbookVersionName: string | null;
  worldbookVersionNumber: number | null;
  versions: WorldSkillVersionDetail[];
};

export type GenerateWorldSkillInput = {
  worldbookVersionId: number;
  moduleKey: string;
  force: boolean;
};

export type CreateWorldSkillVersionInput = {
  moduleId: number;
  selectedModelId: number | null;
  systemPrompt: string | null;
  userPrompt: string;
  inputParams: string | null;
  params: string | null;
  outputSchema: string | null;
};

export type RuntimeLogSummary = {
  id: number;
  createdAt: string | null;
  worldbookId: number | null;
  modelName: string;
  providerName: string | null;
  skillKey: string | null;
  skillVersion: number | null;
  latencyMs: number | null;
  inputTokens: number | null;
  outputTokens: number | null;
  errorType: string | null;
  errorMessage: string | null;
  branchId: number | null;
};

export type TokenUsageByModel = {
  modelName: string;
  providerName: string | null;
  callCount: number;
  inputTokens: number;
  outputTokens: number;
  totalTokens: number;
};

export type TokenUsageSummary = {
  callCount: number;
  successCount: number;
  errorCount: number;
  inputTokens: number;
  outputTokens: number;
  totalTokens: number;
  avgLatencyMs: number | null;
  lastCallAt: string | null;
  byModel: TokenUsageByModel[];
};

export type AsyncTaskSummary = {
  id: number;
  taskType: string;
  status: string;
  worldbookId: number | null;
  branchId: number | null;
  actorId: number | null;
  worldbookVersionId: number | null;
  retryCount: number;
  dedupeKey: string;
  lastError: string | null;
  createdAt: string | null;
  startedAt: string | null;
  finishedAt: string | null;
};

export type EvalRunSummary = {
  id: number;
  suiteName: string;
  targetType: string;
  targetKey: string;
  totalCases: number;
  passedCases: number;
  status: string;
  createdAt: string | null;
};

export type BranchSummary = {
  id: number;
  worldbookId: number;
  key: string;
  name: string;
  sourceSnapshotId: number | null;
  headNodeId: number | null;
  createdAt: string | null;
};

export type SnapshotSummary = {
  id: number;
  worldbookId: number;
  branchId: number;
  sourceNodeId: number | null;
  sourceStateId: number | null;
  title: string;
  description: string | null;
  createdAt: string | null;
};

export type InteractiveEntitySummary = {
  id: number;
  worldbookId: number;
  branchId: number;
  entityType: string;
  entityKey: string;
  name: string;
  summary: string | null;
  status: string;
  payload: unknown;
  lastStateKind: string | null;
  lastStateLabel: string | null;
  updatedAt: string | null;
};

export type InteractiveRelation = {
  id: number;
  fromEntityId: number;
  toEntityId: number;
  relationType: string;
  status: string;
  payload: unknown;
  updatedAt: string | null;
};

export type SimulationStateGraph = {
  worldbookId: number;
  branchId: number;
  entities: InteractiveEntitySummary[];
  relations: InteractiveRelation[];
};

export type BranchNpcProfileFields = {
  personality: string;
  speechStyle: string;
  agenda: string;
  reactivity: number;
  forgiveness: number;
  knownFacts: string[];
};

export type BranchNpcProfileDto = {
  worldbookId: number;
  branchId: number;
  worldName: string;
  branchName: string;
  entityKey: string;
  npcName: string;
  revision: string;
  expectedHeadNodeId: number | null;
  fields: BranchNpcProfileFields;
  lockedFactIndices: number[];
  readOnlyFields: string[];
  readOnlyReasons: string[];
};

export type SaveBranchNpcProfileInput = {
  worldbookId: number;
  branchId: number;
  entityKey: string;
  revision: string;
  expectedHeadNodeId: number | null;
  fields: BranchNpcProfileFields;
};

export type WorldKnowledgeEntry = {
  id: string;
  title: string;
  content: string;
  keywords: string[];
  enabled: boolean;
  activation: "ALWAYS" | "KEYWORD";
  audience: "PUBLIC" | "NPC";
  npcEntityKeys: string[];
  priority: number;
};

export type BranchWorldKnowledgeDto = {
  worldbookId: number;
  branchId: number;
  worldName: string;
  branchName: string;
  revision: string;
  expectedHeadNodeId: number | null;
  entries: WorldKnowledgeEntry[];
  npcOptions: { entityKey: string; name: string }[];
  readOnly: boolean;
  readOnlyReason: string | null;
};

export type SaveBranchWorldKnowledgeInput = {
  worldbookId: number;
  branchId: number;
  revision: string;
  expectedHeadNodeId: number | null;
  entries: WorldKnowledgeEntry[];
};

export type CreateSnapshotInput = {
  worldbookId: number;
  branchId: number | null;
  title: string;
  description: string | null;
};

export type CreateBranchFromSnapshotInput = {
  snapshotId: number;
  key: string;
  name: string;
};

export type NarrativeChoice = {
  id: string;
  label: string;
  intent: string;
  difficulty: string;
  available: boolean;
  reasons: string[];
};

export type InteractionMode = "FREE_ROAM" | "STORY_LOCKED" | "DIALOGUE" | "EVENT_LOCKED";

export type InteractionTargetType = "ACTOR" | "LOCATION" | "TASK" | "ITEM" | "SELF";

export type InteractionEntity = {
  entityType: string;
  entityKey: string;
  name: string;
  summary: string | null;
  status: string;
  payload: unknown;
};

export type InteractionAction = {
  id: string;
  label: string;
  intent: string;
  difficulty: string;
  kind: string;
  available: boolean;
  reasons: string[];
};

export type InteractionActionGroup = {
  targetType: InteractionTargetType;
  targetKey: string | null;
  targetName: string;
  actions: InteractionAction[];
};

export type SceneInteractionModel = {
  worldbookId: number;
  branchId: number;
  mode: InteractionMode;
  location: InteractionEntity | null;
  visibleActors: InteractionEntity[];
  activeEvents: InteractionEntity[];
  exits: InteractionEntity[];
  usableItems: InteractionEntity[];
  freeInputAllowed: boolean;
  lockedReason: string | null;
  actionGroups: InteractionActionGroup[];
};

export type NarrativeTurnOutcome = "COMPLETED" | "NOT_EXECUTED";

export type NpcClueRecheckDto = {
  worldbookId: number; branchId: number; sourceNodeId: number; expectedHeadNodeId: number;
  revision: string; npcName: string; taskName: string; objectiveText: string; npcReply: string;
  available: boolean; reason: string | null;
};
export type NpcClueRecheckInput = {
  worldbookId: number; branchId: number; sourceNodeId: number; expectedHeadNodeId: number; revision: string;
};
export type NpcClueRecheckResult = {
  worldbookId: number; branchId: number; sourceNodeId: number;
  status: "CONFIRMED" | "NOT_CONFIRMED" | "UNAVAILABLE";
  nodeId: number | null; message: string; progress: NarrativeProgress | null;
};

export type TaskObjectiveSourceDto = {
  worldbookId: number;
  branchId: number;
  taskKey: string;
  objectiveId: string;
  kind: "INSPECT" | "TALK";
  targetKey: string;
  sourceNodeId: number;
  sourceKind: "BRANCH_NODE" | "FROZEN_SNAPSHOT" | "SAVED_EXCERPT" | "UNAVAILABLE";
  text: string | null;
  claimScope: "GENERATED_NARRATIVE_CLAIM" | "NPC_SAID" | "ACTION_EVIDENCE";
  evidenceText: string;
  evidenceClaimScope: "NPC_SAID" | "ACTION_EVIDENCE";
  npcReply: string | null;
  createdAt: string | null;
  message: string | null;
};

export type NarrativeNodeSummary = {
  id: number;
  worldbookId: number;
  branchId: number | null;
  nodeType: string;
  mode: string;
  currentScene: string | null;
  currentTask: string | null;
  prosePreview: string;
  selectedChoice: string | null;
  inputText: string | null;
  choiceSet: NarrativeChoice[];
  createdAt: string | null;
  progress?: NarrativeProgress | null;
  /** Older backends may omit this; missing does not prove execution. */
  outcome?: NarrativeTurnOutcome | null;
};

export type NarrativeNodePage = {
  worldbookId: number;
  branchId: number;
  nodes: NarrativeNodeSummary[];
  nextBeforeNodeId: number | null;
};

export type NarrativeProgress = {
  summary: string;
  changes: { kind: string; label: string }[];
  currentObjective?: string | null;
};

export type GenerateNarrativeTurnInput = {
  worldbookId: number;
  branchId: number | null;
  openingMode?: "AUTHOR" | "AI";
  mode: string;
  selectedChoice: string | null;
  customInput: string | null;
  targetEntityType?: InteractionTargetType | null;
  targetEntityKey?: string | null;
  actionId?: string | null;
  interactionMode?: InteractionMode | null;
  intentMatchConfirmation?: { revision: string };
  continuationRevisionCallId?: number | null;
  continuationWorldbookVersionId?: number | null;
};

export type StreamNarrativeGenerationInput = {
  worldbookId: number;
  branchId: number | null;
  openingMode?: "AUTHOR" | "AI";
  mode: string;
  selectedChoice: string | null;
  customInput: string | null;
  targetEntityType?: InteractionTargetType | null;
  targetEntityKey?: string | null;
  actionId?: string | null;
  interactionMode?: InteractionMode | null;
  intentMatchConfirmation?: { revision: string };
  continuationRevisionCallId?: number | null;
  continuationWorldbookVersionId?: number | null;
  requestId: string;
  progressEventName: string;
};

export type MatchCurrentActionInput = {
  worldbookId: number; branchId: number; expectedHeadNodeId: number; inputText: string;
};
export type MatchedActionCandidate = {
  actionId: string; kind: string; intent: string; label: string;
  targetEntityType: InteractionTargetType; targetEntityKey: string | null; targetName: string; costs: string[];
};
export type MatchCurrentActionResult = MatchCurrentActionInput & {
  revision: string; status: "MATCHED" | "AMBIGUOUS" | "NO_MATCH"; message: string;
  candidate: MatchedActionCandidate | null;
};

export type NarrativeTurnResult = {
  nodeId: number;
  branchId: number;
  prose: string;
  summary: string;
  currentScene: string;
  currentTask: string;
  currentTime: string;
  choiceSet: NarrativeChoice[];
  taskIds: number[];
  modelName: string;
  providerName: string | null;
  errorType: string | null;
  errorMessage: string | null;
  progress?: NarrativeProgress | null;
  outcome?: NarrativeTurnOutcome | null;
};

export type StoryContinuationRevisionDto = {
  reviewCallId: number;
  worldbookId: number;
  branchId: number;
  worldbookVersionId: number | null;
  sourceNodeId: number;
  canRevise: boolean;
  candidateKind?: "AUTHORING_REVIEW_REJECTED" | "STRUCTURE_REJECTED";
  issueCodes: string[];
  createdAt: string;
};

export type NarrativeGenerationFailureKind = "MODEL_OUTPUT_INVALID" | "FACT_REVIEW_REJECTED" | "FACT_REVIEW_LOW_CONFIDENCE" | "FACT_REVIEW_UNAVAILABLE"
  | "AUTHORING_REVIEW_REJECTED" | "AUTHORING_REVIEW_UNAVAILABLE" | "CONTINUATION_STRUCTURE_REJECTED" | "UNKNOWN";

export type NarrativeGenerationStatus = {
  worldbookId: number;
  branchId: number;
  running: boolean;
  requestId: string | null;
  startedAtMs: number | null;
  stage: "IDLE" | "GENERATING" | "STREAMING" | "SUCCEEDED" | "FAILED";
  resultNodeId: number | null;
  failureKind: NarrativeGenerationFailureKind | null;
  /** Present only for a committed SUCCEEDED receipt. */
  outcome?: NarrativeTurnOutcome | null;
};

export type MemoryCompressionInput = {
  worldbookId: number;
  branchId: number | null;
};

export type RunWorldbookEvalInput = {
  worldbookId: number;
  branchId: number | null;
};

export type AppSettings = {
  databasePath: string;
  vectorDir: string;
  logDir: string;
  copyLegacyDataOnFirstRun: boolean;
  vectorModelKey: string;
  vectorModelDimension: number;
  hasCompletedOnboarding: boolean;
};

export type StreamProgress = {
  requestId: string;
  stage: string;
  chunk: string | null;
  content: string | null;
  error: string | null;
};

// ─── 永久记忆类型 ───

export type CreatePermanentMemoryInput = {
  worldbookId: number;
  branchId: number | null;
  title: string;
  content: string;
  actorId: number | null;
  nodeId: number | null;
};

export type PromoteToPermanentMemoryInput = {
  worldbookId: number;
  memoryId: number;
};

export type MemoryEntrySummary = {
  id: number;
  worldbookId: number;
  branchId: number | null;
  memoryType: string;
  memoryKey: string;
  content: unknown;
  importance: number;
  isCompressed: boolean;
  isPermanent: boolean;
  createdAt: string | null;
};

// ─── 世界状态 Schema 类型 ───

export type PayloadSchemaAttribute = {
  key: string;
  name: string;
  type: "number" | "text" | "enum" | "boolean";
  min?: number;
  max?: number;
  default?: string | number | boolean;
  values?: string[];
};

export type PayloadSchema = {
  attributes?: PayloadSchemaAttribute[];
  tags?: string[];
  inventoryEnabled?: boolean;
  inventorySlots?: number;
};

export type EntityTypeDefinition = {
  key: string;
  name: string;
  description: string | null;
  statuses: string[];
  payloadSchema: PayloadSchema | null;
};

export type RelationTypeDefinition = {
  key: string;
  name: string;
  description: string | null;
  fromEntityType: string | null;
  toEntityType: string | null;
};

export type WorldStateSchemaInput = {
  worldbookVersionId: number;
  entityTypes: EntityTypeDefinition[];
  relationTypes: RelationTypeDefinition[];
  transitionRules?: TransitionRules;
};

export type WorldStateSchema = {
  id: number;
  worldbookVersionId: number;
  entityTypes: EntityTypeDefinition[];
  relationTypes: RelationTypeDefinition[];
  transitionRules: TransitionRules;
  createdAt: string | null;
};

// ─── 动态状态机：动作模板体系 ───

export type TransitionRules = {
  actionTemplates: ActionTemplate[];
};

export type ActionTemplate = {
  id: string;
  name: string;
  intent: string;
  kind: "SELF" | "INTERACT" | "LOCATION" | "ITEM";
  preconditions: Precondition[];
  labelTemplate: string;
  difficulty: string;
  effects: ActionEffect[];
  isDialogueAction: boolean;
  targetEntityType?: string;
};

export type Precondition = {
  type:
    | "PLAYER_FREE"
    | "PLAYER_STATUS_IS"
    | "PLAYER_STATUS_NOT"
    | "PLAYER_RESOURCE_GTE"
    | "PLAYER_ATTRIBUTE_IS"
    | "PLAYER_HAS_ITEM"
    | "TARGET_ITEM_IS"
    | "SAME_LOCATION"
    | "TARGET_VISIBLE"
    | "TARGET_STATUS_IS"
    | "TARGET_STATUS_NOT"
    | "TARGET_HAS_TAG"
    | "LOCATION_REACHABLE"
    | "LOCATION_STATUS_IS"
    | "LOCATION_STATUS_NOT"
    | "LOCATION_HAS_TAG";
  status?: string;
  tag?: string;
  resource?: string;
  value?: number;
  attribute?: string;
  itemKey?: string;
  desc?: string;
};

export type ActionEffect = {
  type: "CONSUME_RESOURCE" | "RESTORE_RESOURCE";
  resource?: string;
  amount?: number;
};


export type BranchTaskDiagnostic = {
  taskKey: string; name: string; status: string; summary: string | null;
  contractState: "LEGACY_UNMANAGED" | "MANAGED_PENDING" | "MANAGED_COMPLETE" | "INVALID";
  repairable: boolean; reason: string | null; completed: number; total: number;
};
export type BranchTaskDiagnosticsDto = {
  worldbookId: number; branchId: number; worldName: string; branchName: string;
  revision: string; expectedHeadNodeId: number | null; currentTaskName: string;
  readOnly: boolean; readOnlyReason: string | null;
  continuation: { allowed: boolean; blockers: string[] };
  tasks: BranchTaskDiagnostic[];
  targets: { entityKey: string; name: string; entityType: "ACTOR" | "LOCATION"; knownFacts: string[] }[];
  toolActions: { locationKey: string; actionId: string; itemKey: string; itemName: string; label: string }[];
};
export type LegacyTaskPlan = {
  chapter: { question: string; resolution: string; nextHook: string };
  objectives: { id: string; kind: "TALK" | "TRAVEL" | "INSPECT"; targetKey: string; description: string;
    requiredReplyText?: string | null; authoredFinding?: { id: string; title: string; content: string };
    toolAction?: { actionId: string; itemKey: string } }[];
};
export type LegacyTaskPlanBase = {
  worldbookId: number; branchId: number; taskKey: string; revision: string;
  expectedHeadNodeId: number | null; activate: boolean;
};
export type LegacyTaskPlanInput = LegacyTaskPlanBase & { plan: LegacyTaskPlan };
export type LegacyTaskPlanPreviewDto = LegacyTaskPlanInput & {
  taskName: string; previewRevision: string; checks: string[]; warnings: string[];
  steps: { objectiveId: string; actionId: string; actionLabel: string; costs: string[] }[];
};

