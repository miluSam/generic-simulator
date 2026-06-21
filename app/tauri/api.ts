import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  AsyncTaskSummary,
  BranchSummary,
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
  NarrativeNodeSummary,
  NarrativeTurnResult,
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
  WorldbookVersionSummary,
  WorldSkillModuleDetail,
  WorldSkillSummary,
  WorldStateSchema,
  WorldStateSchemaInput,
} from "@app/tauri/types";

async function desktopInvoke<T>(command: string, payload?: Record<string, unknown>) {
  return invoke<T>(command, payload);
}

export const desktopApi = {
  getSystemState: () => desktopInvoke<SystemState>("get_system_state"),
  getDashboardOverview: () => desktopInvoke<DashboardOverview>("get_dashboard_overview"),
  getAppSettings: () => desktopInvoke<AppSettings>("get_app_settings"),
  saveAppSettings: (settings: AppSettings) => desktopInvoke<void>("save_app_settings", { settings }),
  listWorldbookVersions: () => desktopInvoke<WorldbookVersionSummary[]>("list_worldbook_versions"),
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
  listModels: () => desktopInvoke<ModelSummary[]>("list_models"),
  saveModel: (input: SaveModelInput) => desktopInvoke<ModelSummary>("save_model", { input }),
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
  generateNarrativeTurn: (input: GenerateNarrativeTurnInput) =>
    desktopInvoke<NarrativeTurnResult>("generate_narrative_turn", { input }),
  streamNarrativeTurn: (input: StreamNarrativeGenerationInput) =>
    desktopInvoke<string>("stream_narrative_turn", { input }),
  getPlayableActorStatus: (worldbookId: number) =>
    desktopInvoke<Record<string, unknown>>("get_playable_actor_status", { worldbookId }),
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
