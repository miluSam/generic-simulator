import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { MODEL_CONTINUATION_PROGRESS_EVENT } from "@core/state-machine/model-continuation-progress";
import type {
  MatchCurrentActionInput,
  NpcClueRecheckDto,
  NpcClueRecheckInput,
  NpcClueRecheckResult,
  MatchCurrentActionResult,
  BranchTaskDiagnosticsDto,
  LegacyTaskPlanBase,
  LegacyTaskPlanInput,
  LegacyTaskPlanPreviewDto,
  AppSettings,
  AsyncTaskSummary,
  BranchSummary,
  BranchNpcProfileDto,
  SaveBranchNpcProfileInput,
  BranchWorldKnowledgeDto,
  SaveBranchWorldKnowledgeInput,
  CreatePermanentMemoryInput,
  CreateBranchFromSnapshotInput,
  CreateSnapshotInput,
  CreateWorldbookInput,
  CreateSkillTemplateInput,
  CreateSkillVersionInput,
  CreateWorldSkillVersionInput,
  DashboardOverview,
  GenerateWorldbuildingDialogueTurnInput,
  EvalRunSummary,
  GenerateWorldSkillInput,
  GenerateNarrativeTurnInput,
  MemoryEntrySummary,
  StreamNarrativeGenerationInput,
  StreamWorldbookGenerationInput,
  StreamWorldbuildingDialogueTurnInput,
  MemoryCompressionInput,
  ModelSummary,
  ModelConnectionTestResult,
  NarrativeNodeSummary,
  NarrativeNodePage,
  NarrativeTurnResult,
  NarrativeGenerationStatus,
  StoryContinuationRevisionDto,
  TaskObjectiveSourceDto,
  PlayableActorStatus,
  PromoteToPermanentMemoryInput,
  RuntimeLogSummary,
  TokenUsageSummary,
  RunWorldbookEvalInput,
  SaveModelInput,
  SceneInteractionModel,
  SkillSummary,
  SkillTemplateDetail,
  SimulationStateGraph,
  SnapshotSummary,
  SystemState,
  UpdateSkillTemplateInput,
  WorldbuildingDialogueTurn,
  WorldModelOverview,
  ExportWorldPackageInput,
  ExportWorldPackageResult,
  ImportWorldPackageResult,
  ModelFreeActionDiceEvent,
  ModelFreeActionInput,
  ModelFreeActionResult,
  ModelPlayLockTarget,
  ModelPlayState,
  WorldPackagePayloadInput,
  WorldPackagePreview,
  NovelImportParseResponse,
  NovelImportJobSummary,
  NovelImportJobDetail,
  NovelImportBudgetEstimate,
  NovelImportProgressEvent,
  NovelImportExtractionResult,
  MergedNovelKnowledge,
  NovelEntryConfig,
  NovelSynthesizeResult,
  ModelContinueResult,
  ModelContinuationProgressEvent,
  ModelInputReading,
  RerouteChapterInput,
  WorldbookVersionSummary,
  WorldSkillModuleDetail,
  WorldSkillSummary,
  WorldStateSchema,
  WorldStateSchemaInput,
  WorldRuntimeDraftDetail,
  WorldSkillBlueprint,
} from "@app/tauri/types";

async function desktopInvoke<T>(command: string, payload?: Record<string, unknown>) {
  return invoke<T>(command, payload);
}

export const desktopApi = {
  getStoryContinuationRevision: (worldbookId: number, branchId: number) =>
    desktopInvoke<StoryContinuationRevisionDto | null>("get_story_continuation_revision", { worldbookId, branchId }),
  getNpcClueRecheck: (worldbookId: number, branchId: number, sourceNodeId: number) =>
    desktopInvoke<NpcClueRecheckDto>("get_npc_clue_recheck", { worldbookId, branchId, sourceNodeId }),
  recheckNpcClue: (input: NpcClueRecheckInput) =>
    desktopInvoke<NpcClueRecheckResult>("recheck_npc_clue", { input }),
  matchCurrentAction: (input: MatchCurrentActionInput) =>
    desktopInvoke<MatchCurrentActionResult>("match_current_action", { input }),
  getBranchTaskDiagnostics: (worldbookId: number, branchId: number) =>
    desktopInvoke<BranchTaskDiagnosticsDto>("get_branch_task_diagnostics", { worldbookId, branchId }),
  previewLegacyTaskPlan: (input: LegacyTaskPlanInput) =>
    desktopInvoke<LegacyTaskPlanPreviewDto>("preview_legacy_task_plan", { input }),
  proposeLegacyTaskPlan: (input: LegacyTaskPlanBase & { direction?: string | null }) =>
    desktopInvoke<LegacyTaskPlanPreviewDto>("propose_legacy_task_plan", { input }),
  applyLegacyTaskPlan: (input: LegacyTaskPlanInput, previewRevision: string) =>
    desktopInvoke<BranchTaskDiagnosticsDto>("apply_legacy_task_plan", { input, previewRevision }),
  getSystemState: () => desktopInvoke<SystemState>("get_system_state"),
  getDashboardOverview: () => desktopInvoke<DashboardOverview>("get_dashboard_overview"),
  getAppSettings: () => desktopInvoke<AppSettings>("get_app_settings"),
  saveAppSettings: (settings: AppSettings) => desktopInvoke<void>("save_app_settings", { settings }),
  listWorldbookVersions: () => desktopInvoke<WorldbookVersionSummary[]>("list_worldbook_versions"),
  getWorldRuntimeDraft: (input: { worldbookId: number; worldbookVersionId: number }) =>
    desktopInvoke<WorldRuntimeDraftDetail>("get_world_runtime_draft", input),
  createWorldRuntimeDraft: (input: { worldbookId: number; sourceVersionId: number }) =>
    desktopInvoke<WorldRuntimeDraftDetail>("create_world_runtime_draft", input),
  saveWorldRuntimeBlueprint: (input: { worldbookId: number; worldbookVersionId: number; blueprint: WorldSkillBlueprint }) =>
    desktopInvoke<WorldRuntimeDraftDetail>("save_world_runtime_blueprint", input),
  generateWorldRuntimeBlueprint: (input: { worldbookId: number; worldbookVersionId: number; direction: string; currentBlueprint: WorldSkillBlueprint }) =>
    desktopInvoke<WorldSkillBlueprint>("generate_world_runtime_blueprint", input),
  createWorldbook: (input: CreateWorldbookInput) =>
    desktopInvoke<WorldbookVersionSummary>("create_worldbook", { input }),
  deleteWorldbook: (worldbookId: number) =>
    desktopInvoke<void>("delete_worldbook", { worldbookId }),
  streamWorldbookGeneration: (input: StreamWorldbookGenerationInput) =>
    desktopInvoke<string>("stream_worldbook_generation", { input }),
  generateWorldbuildingDialogueTurn: (input: GenerateWorldbuildingDialogueTurnInput) =>
    desktopInvoke<WorldbuildingDialogueTurn>("generate_worldbuilding_dialogue_turn", { input }),
  streamWorldbuildingDialogueTurn: (input: StreamWorldbuildingDialogueTurnInput) =>
    desktopInvoke<string>("stream_worldbuilding_dialogue_turn", { input }),
  /** 后台预备下一章（默认路线）；成功时返回 true，不提交剧情 */
  prepareStoryContinuation: (worldbookId: number, branchId: number) =>
    desktopInvoke<boolean>("prepare_story_continuation", { input: { worldbookId, branchId, mode: "CONTINUE_STORY",
      selectedChoice: null, customInput: null, actionId: null, targetEntityType: null, targetEntityKey: null, interactionMode: null } }),
  preparedStoryContinuationReady: (worldbookId: number, branchId: number) =>
    desktopInvoke<boolean>("prepared_story_continuation_ready", { worldbookId, branchId }),
  getWorldModelOverview: (worldbookId: number) =>
    desktopInvoke<WorldModelOverview | null>("get_world_model_overview", { worldbookId }),
  getModelPlayState: (worldbookId: number) =>
    desktopInvoke<ModelPlayState>("get_model_play_state", { worldbookId }),
  /** 玩家写的话怎么读（以当前步骤为准）；只给读法，确认后才执行 */
  interpretPlayerInput: (worldbookId: number, text: string) =>
    desktopInvoke<ModelInputReading>("interpret_player_input", { worldbookId, text }),
  modelPlayTurn: (input: { worldbookId: number; actionId?: string | null; text?: string | null; expectedEvents: number }) =>
    desktopInvoke<ModelPlayState>("model_play_turn", { input }),
  modelAdjudicateFreeAction: (input: ModelFreeActionInput) =>
    desktopInvoke<ModelFreeActionResult>("model_adjudicate_free_action", { input }),
  listenModelFreeActionDiceRolled: (receive: (payload: ModelFreeActionDiceEvent) => void) =>
    listen<ModelFreeActionDiceEvent>("model-free-action-dice-rolled", (event) => receive(event.payload)),
  modelToggleFieldLock: (input: { worldbookId: number; target: ModelPlayLockTarget; locked: boolean }) =>
    desktopInvoke<ModelPlayState>("model_toggle_field_lock", { input }),
  exportWorldPackage: (input: ExportWorldPackageInput) =>
    desktopInvoke<ExportWorldPackageResult>("export_world_package", { input }),
  previewWorldPackage: (input: WorldPackagePayloadInput) =>
    desktopInvoke<WorldPackagePreview>("preview_world_package", { input }),
  importWorldPackage: (input: WorldPackagePayloadInput) =>
    desktopInvoke<ImportWorldPackageResult>("import_world_package", { input }),
  /** 原始二进制 IPC 上传 TXT/EPUB（零 Base64 膨胀，适配 20–30MB 超长网文） */
  novelImportParseBytes: (fileName: string, bytes: ArrayBuffer | Uint8Array) =>
    invoke<NovelImportParseResponse>("novel_import_parse_bytes", bytes, {
      headers: { "x-file-name": encodeURIComponent(fileName) },
    }),
  novelImportParsePath: (filePath: string) =>
    desktopInvoke<NovelImportParseResponse>("novel_import_parse_path", { filePath }),
  novelImportListJobs: () =>
    desktopInvoke<NovelImportJobSummary[]>("novel_import_list_jobs"),
  novelImportGetJob: (jobId: number) =>
    desktopInvoke<NovelImportJobDetail>("novel_import_get_job", { jobId }),
  novelImportEstimateBudget: (input: { jobId: number; selectedChapters: number[] }) =>
    desktopInvoke<NovelImportBudgetEstimate>("novel_import_estimate_budget", { input }),
  novelImportStartExtraction: (input: {
    jobId: number;
    selectedChapters: number[];
    entryChapterIndex?: number | null;
    confirmedBudgetTokens?: number | null;
  }) => desktopInvoke<NovelImportExtractionResult>("novel_import_start_extraction", { input }),
  novelImportRaiseBudget: (input: { jobId: number; newMaxTokenBudget: number }) =>
    desktopInvoke<NovelImportJobSummary>("novel_import_raise_budget", { input }),
  novelImportUpdateStagedKnowledge: (input: { jobId: number; knowledge: MergedNovelKnowledge }) =>
    desktopInvoke<MergedNovelKnowledge>("novel_import_update_staged_knowledge", { input }),
  novelImportSynthesizeWorld: (input: { jobId: number; entryConfig: NovelEntryConfig }) =>
    desktopInvoke<NovelSynthesizeResult>("novel_import_synthesize_world", { input }),
  novelImportClearCache: (jobId?: number | null) =>
    desktopInvoke<{ deletedJobs: number }>("novel_import_clear_cache", { jobId: jobId ?? null }),
  listenNovelImportProgress: (receive: (payload: NovelImportProgressEvent) => void) =>
    listen<NovelImportProgressEvent>("novel-import-progress", (event) => receive(event.payload)),
  /** 上一章结束后续写下一章（作者、本地检查、核验都通过才保存）；direction 是玩家希望的方向 */
  modelContinueChapter: (input: { worldbookId: number; direction?: string | null; previousProblems?: string[]; expectedEvents: number }) =>
    desktopInvoke<ModelContinueResult>("model_continue_chapter", { input }),
  /** 章节中途按玩家想法改写本章剩余步骤与走向（作者、本地检查、核验通过才替换当前章并结算） */
  modelRerouteChapter: (input: RerouteChapterInput) =>
    desktopInvoke<ModelContinueResult>("model_reroute_chapter", { input }),
  /** 监听新模型续章/中途改道的分阶段进度事件 */
  listenModelContinuationProgress: (receive: (payload: ModelContinuationProgressEvent) => void) =>
    listen<ModelContinuationProgressEvent>(MODEL_CONTINUATION_PROGRESS_EVENT, (event) => receive(event.payload)),
  /** 只对原草案重新核验一次（核验没能完成时用），不重新设计或改写草案 */
  retryWorldbuildingReview: (draftJson: string) =>
    desktopInvoke<WorldbuildingDialogueTurn>("retry_worldbuilding_review", { draftJson }),
  listModels: () => desktopInvoke<ModelSummary[]>("list_models"),
  saveModel: (input: SaveModelInput) => desktopInvoke<ModelSummary>("save_model", { input }),
  setDefaultChatModel: (modelId: number) => desktopInvoke<ModelSummary>("set_default_chat_model", { modelId }),
  testModelConnection: (modelId: number) => desktopInvoke<ModelConnectionTestResult>("test_model_connection", { modelId }),
  toggleModel: (modelId: number) => desktopInvoke<void>("toggle_model", { modelId }),
  deleteModel: (modelId: number) => desktopInvoke<void>("delete_model", { modelId }),
  listSkillTemplates: () => desktopInvoke<SkillSummary[]>("list_skill_templates"),
  getSkillTemplateDetail: (templateId: number) =>
    desktopInvoke<SkillTemplateDetail>("get_skill_template_detail", { templateId }),
  createSkillTemplate: (input: CreateSkillTemplateInput) =>
    desktopInvoke<SkillTemplateDetail>("create_skill_template", { input }),
  updateSkillTemplate: (input: UpdateSkillTemplateInput) =>
    desktopInvoke<SkillTemplateDetail>("update_skill_template", { input }),
  createSkillVersion: (input: CreateSkillVersionInput) =>
    desktopInvoke<SkillTemplateDetail>("create_skill_version", { input }),
  publishSkillVersion: (templateId: number, versionId: number) =>
    desktopInvoke<SkillTemplateDetail>("publish_skill_version", { templateId, versionId }),
  listWorldSkillModules: () => desktopInvoke<WorldSkillSummary[]>("list_world_skill_modules"),
  getWorldSkillModuleDetail: (moduleId: number) =>
    desktopInvoke<WorldSkillModuleDetail>("get_world_skill_module_detail", { moduleId }),
  generateWorldSkillModule: (input: GenerateWorldSkillInput) =>
    desktopInvoke<WorldSkillModuleDetail>("generate_world_skill_module", { input }),
  createWorldSkillVersion: (input: CreateWorldSkillVersionInput) =>
    desktopInvoke<WorldSkillModuleDetail>("create_world_skill_version", { input }),
  publishWorldSkillVersion: (moduleId: number, versionId: number) =>
    desktopInvoke<WorldSkillModuleDetail>("publish_world_skill_version", { moduleId, versionId }),
  listNarrativeNodes: (worldbookId: number, branchId?: number | null, limit = 12) =>
    desktopInvoke<NarrativeNodeSummary[]>("list_narrative_nodes", { worldbookId, branchId, limit }),
  listNarrativeNodePage: (worldbookId: number, branchId: number | null, beforeNodeId: number | null = null, limit = 50) =>
    desktopInvoke<NarrativeNodePage>("list_narrative_node_page", { worldbookId, branchId, beforeNodeId, limit }),
  getTaskObjectiveSource: (worldbookId: number, branchId: number, taskKey: string, objectiveId: string) =>
    desktopInvoke<TaskObjectiveSourceDto>("get_task_objective_source", { worldbookId, branchId, taskKey, objectiveId }),
  generateNarrativeTurn: (input: GenerateNarrativeTurnInput) =>
    desktopInvoke<NarrativeTurnResult>("generate_narrative_turn", { input }),
  streamNarrativeTurn: (input: StreamNarrativeGenerationInput) =>
    desktopInvoke<string>("stream_narrative_turn", { input }),
  getNarrativeGenerationStatus: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<NarrativeGenerationStatus>("get_narrative_generation_status", { worldbookId, branchId: branchId ?? null }),
  getPlayableActorStatus: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<PlayableActorStatus>("get_playable_actor_status", { worldbookId, branchId: branchId ?? null }),
  enqueueMemoryCompressionTask: (input: MemoryCompressionInput) =>
    desktopInvoke<AsyncTaskSummary | null>("enqueue_memory_compression_task", { input }),
  processAsyncTasks: (limit = 10) => desktopInvoke<number>("process_async_tasks", { limit }),
  listRuntimeLogs: (limit = 30) => desktopInvoke<RuntimeLogSummary[]>("list_runtime_logs", { limit }),
  getTokenUsageSummary: () => desktopInvoke<TokenUsageSummary>("get_token_usage_summary"),
  listAsyncTasks: (limit = 30) => desktopInvoke<AsyncTaskSummary[]>("list_async_tasks", { limit }),
  listEvalRuns: (limit = 20) => desktopInvoke<EvalRunSummary[]>("list_eval_runs", { limit }),
  runWorldbookEval: (input: RunWorldbookEvalInput) =>
    desktopInvoke<EvalRunSummary>("run_worldbook_eval", { input }),
  listBranches: () => desktopInvoke<BranchSummary[]>("list_branches"),
  listSnapshots: () => desktopInvoke<SnapshotSummary[]>("list_snapshots"),
  createSnapshot: (input: CreateSnapshotInput) =>
    desktopInvoke<SnapshotSummary>("create_snapshot", { input }),
  createBranchFromSnapshot: (input: CreateBranchFromSnapshotInput) =>
    desktopInvoke<BranchSummary>("create_branch_from_snapshot", { input }),
  switchActiveBranch: (worldbookId: number, branchId: number) =>
    desktopInvoke<BranchSummary>("switch_active_branch", { worldbookId, branchId }),
  getSimulationStateGraph: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<SimulationStateGraph>("get_simulation_state_graph", { worldbookId, branchId }),
  getAuthoringStateGraph: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<SimulationStateGraph>("get_simulation_state_graph", { worldbookId, branchId, includeAuthoringDetails: true }),
  getBranchNpcProfile: (worldbookId: number, branchId: number, entityKey: string) =>
    desktopInvoke<BranchNpcProfileDto>("get_branch_npc_profile", { worldbookId, branchId, entityKey }),
  saveBranchNpcProfile: (input: SaveBranchNpcProfileInput) =>
    desktopInvoke<BranchNpcProfileDto>("save_branch_npc_profile", { input }),
  getBranchWorldKnowledge: (worldbookId: number, branchId: number) =>
    desktopInvoke<BranchWorldKnowledgeDto>("get_branch_world_knowledge", { worldbookId, branchId }),
  saveBranchWorldKnowledge: (input: SaveBranchWorldKnowledgeInput) =>
    desktopInvoke<BranchWorldKnowledgeDto>("save_branch_world_knowledge", { input }),
  getSceneInteractions: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<SceneInteractionModel>("get_scene_interactions", { input: { worldbookId, branchId } }),
  // 永久记忆
  createPermanentMemory: (input: CreatePermanentMemoryInput) =>
    desktopInvoke<MemoryEntrySummary>("create_permanent_memory", { input }),
  promoteToPermanentMemory: (input: PromoteToPermanentMemoryInput) =>
    desktopInvoke<MemoryEntrySummary>("promote_to_permanent_memory", { input }),
  listPermanentMemories: (worldbookId: number, branchId?: number | null) =>
    desktopInvoke<MemoryEntrySummary[]>("list_permanent_memories", { worldbookId, branchId }),
  // 世界状态 Schema
  saveWorldStateSchema: (input: WorldStateSchemaInput) =>
    desktopInvoke<WorldStateSchema>("save_world_state_schema", { input }),
  getWorldStateSchema: (worldbookVersionId: number) =>
    desktopInvoke<WorldStateSchema>("get_world_state_schema_by_version", { worldbookVersionId }),
};
