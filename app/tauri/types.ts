export type SectionKey =
  | "projects"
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
  projectCount: number;
  modelCount: number;
  skillCount: number;
  publishedSkillVersionCount: number;
  worldSkillPackCount: number;
  worldSkillModuleCount: number;
  runtimeLogCount: number;
  activeTaskCount: number;
};

export type ProjectSummary = {
  id: number;
  name: string;
  slug: string;
  genre: string;
  status: string;
  defaultMode: string;
  description: string | null;
  updatedAt: string | null;
  worldbookCount: number;
  actorCount: number;
  narrativeNodeCount: number;
};

export type CreateProjectInput = {
  name: string;
  genre: string;
  description: string | null;
  defaultMode: string;
};

export type WorldbookVersionSummary = {
  id: number;
  projectId: number;
  projectName: string;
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
  projectId: number;
  mode: string;
  templateJson: string | null;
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
  projectId: number;
  brief: string;
  requestId: string;
  progressEventName: string;
};

export type WorldbuildingDialogueMessage = {
  role: string;
  content: string;
};

export type GenerateWorldbuildingDialogueTurnInput = {
  projectId: number;
  history: WorldbuildingDialogueMessage[];
  userMessage: string;
  currentDraftJson: string | null;
};

export type StreamWorldbuildingDialogueTurnInput = {
  projectId: number;
  history: WorldbuildingDialogueMessage[];
  userMessage: string;
  currentDraftJson: string | null;
  requestId: string;
  progressEventName: string;
};

export type WorldbuildingDialogueTurn = {
  assistantReply: string;
  readyToCreate: boolean;
  missingFields: string[];
  worldDraft: unknown;
};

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
  isActive: boolean;
  hasApiKey: boolean;
  hasAccessKeyId: boolean;
  hasSecretAccessKey: boolean;
  updatedAt: string | null;
  skillRefCount: number;
  worldSkillRefCount: number;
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
  projectId: number | null;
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

export type AsyncTaskSummary = {
  id: number;
  taskType: string;
  status: string;
  projectId: number | null;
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
  projectId: number;
  key: string;
  name: string;
  sourceSnapshotId: number | null;
  headNodeId: number | null;
  createdAt: string | null;
};

export type SnapshotSummary = {
  id: number;
  projectId: number;
  branchId: number;
  sourceNodeId: number | null;
  sourceStateId: number | null;
  title: string;
  description: string | null;
  createdAt: string | null;
};

export type InteractiveEntitySummary = {
  id: number;
  projectId: number;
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
  projectId: number;
  branchId: number;
  entities: InteractiveEntitySummary[];
  relations: InteractiveRelation[];
};

export type CreateSnapshotInput = {
  projectId: number;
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
};

export type NarrativeNodeSummary = {
  id: number;
  projectId: number;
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
};

export type GenerateNarrativeTurnInput = {
  projectId: number;
  branchId: number | null;
  mode: string;
  selectedChoice: string | null;
  customInput: string | null;
};

export type StreamNarrativeGenerationInput = {
  projectId: number;
  branchId: number | null;
  mode: string;
  selectedChoice: string | null;
  customInput: string | null;
  requestId: string;
  progressEventName: string;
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
  usedFallback: boolean;
  modelName: string;
  providerName: string | null;
  errorType: string | null;
  errorMessage: string | null;
};

export type MemoryCompressionInput = {
  projectId: number;
  branchId: number | null;
};

export type RunProjectEvalInput = {
  projectId: number;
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
  projectId: number;
  branchId: number | null;
  title: string;
  content: string;
  actorId: number | null;
  nodeId: number | null;
};

export type PromoteToPermanentMemoryInput = {
  projectId: number;
  memoryId: number;
};

export type MemoryEntrySummary = {
  id: number;
  projectId: number;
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

export type EntityTypeDefinition = {
  key: string;
  name: string;
  description: string | null;
  statuses: string[];
  payloadSchema: unknown | null;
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
};

export type WorldStateSchema = {
  id: number;
  worldbookVersionId: number;
  entityTypes: EntityTypeDefinition[];
  relationTypes: RelationTypeDefinition[];
  createdAt: string | null;
};


