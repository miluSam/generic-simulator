import type { Dispatch, ReactNode, SetStateAction } from "react";
import { startTransition, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { desktopApi } from "@app/tauri/api";
import type {
  AppSettings,
  AsyncTaskSummary,
  BranchSummary,
  CreateBranchFromSnapshotInput,
  CreateProjectInput,
  CreateSnapshotInput,
  CreateWorldbookInput,
  CreateSkillTemplateInput,
  CreateSkillVersionInput,
  CreateWorldSkillVersionInput,
  DashboardOverview,
  EvalRunSummary,
  GenerateWorldSkillInput,
  GenerateNarrativeTurnInput,
  InteractiveRelation,
  InteractiveEntitySummary,
  NarrativeNodeSummary,
  NarrativeTurnResult,
  RunProjectEvalInput,
  ModelSummary,
  ProjectSummary,
  RuntimeLogSummary,
  SaveModelInput,
  SectionKey,
  SkillSummary,
  SkillTemplateDetail,
  SimulationStateGraph,
  SnapshotSummary,
  SystemState,
  StreamProgress,
  UpdateSkillTemplateInput,
  WorldbookVersionSummary,
  WorldSkillModuleDetail,
  WorldSkillSummary,
} from "@app/tauri/types";

const workspaceSections: Array<{
  key: SectionKey;
  label: string;
  shortLabel: string;
  icon: string;
  description: string;
}> = [
  { key: "chat", label: "对话", shortLabel: "对话", icon: "聊", description: "默认主页面直接进入剧情对话与推进。" },
  { key: "stateMachine", label: "状态机", shortLabel: "状态", icon: "态", description: "查看人物、地点、任务等交互节点图谱。" },
  { key: "branches", label: "分支", shortLabel: "分支", icon: "枝", description: "查看快照、分支基线与派生结果。" },
];

const settingsSections: Array<{ key: SectionKey; label: string; description: string }> = [
  { key: "overview", label: "总览", description: "桌面主控台与环境状态" },
  { key: "projects", label: "项目与世界", description: "项目创建、世界观初始化与基础资料" },
  { key: "models", label: "模型", description: "本地模型配置的桌面 CRUD" },
  { key: "skills", label: "技能", description: "平台技能模板、版本与发布" },
  { key: "worldSkills", label: "世界技能", description: "世界版本运行模块矩阵" },
  { key: "runtime", label: "运行观测", description: "LLM 日志与本地任务队列" },
  { key: "evals", label: "Eval", description: "回归验收中心" },
  { key: "settings", label: "设置", description: "桌面路径与本地运行配置" },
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

type AppData = {
  systemState: SystemState | null;
  overview: DashboardOverview | null;
  settings: AppSettings | null;
  projects: ProjectSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  models: ModelSummary[];
  skills: SkillSummary[];
  worldSkills: WorldSkillSummary[];
  runtimeLogs: RuntimeLogSummary[];
  asyncTasks: AsyncTaskSummary[];
  evalRuns: EvalRunSummary[];
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
};

const emptyData: AppData = {
  systemState: null,
  overview: null,
  settings: null,
  projects: [],
  worldbookVersions: [],
  models: [],
  skills: [],
  worldSkills: [],
  runtimeLogs: [],
  asyncTasks: [],
  evalRuns: [],
  branches: [],
  snapshots: [],
};

const emptyProjectDraft: CreateProjectInput = {
  name: "",
  genre: "",
  description: null,
  defaultMode: "MIXED",
};

const emptyWorldbookDraft: CreateWorldbookInput = {
  projectId: 0,
  mode: "TEXT_BRIEF",
  templateJson: null,
  worldName: null,
  worldSummary: null,
  worldTone: null,
  worldBackground: null,
  currentLocation: null,
  currentTask: null,
  playableActorName: null,
  playableActorRole: null,
  playableActorBiography: null,
  sourceBrief: null,
  genre: null,
  timeScale: null,
  geographyText: null,
  factionsText: null,
  rulesText: null,
  actorTagsText: null,
};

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
  projectId: 0,
  branchId: null,
  mode: "CHOICE",
  selectedChoice: null,
  customInput: null,
};

const emptySnapshotDraft: CreateSnapshotInput = {
  projectId: 0,
  branchId: null,
  title: "",
  description: null,
};

const emptyBranchFromSnapshotDraft: CreateBranchFromSnapshotInput = {
  snapshotId: 0,
  key: "",
  name: "",
};

const emptyEvalDraft: RunProjectEvalInput = {
  projectId: 0,
  branchId: null,
};

export function App() {
  const [activeSection, setActiveSection] = useState<SectionKey>("chat");
  const [activeSettingsSection, setActiveSettingsSection] = useState<SectionKey>("projects");
  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  const [data, setData] = useState<AppData>(emptyData);
  const [isLoading, setIsLoading] = useState(true);
  const [isSavingSettings, setIsSavingSettings] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [settingsDraft, setSettingsDraft] = useState<AppSettings | null>(null);

  async function loadDashboard() {
    setIsLoading(true);
    setErrorMessage(null);

    try {
      const [
        systemState,
        overview,
        settings,
        projects,
        worldbookVersions,
        models,
        skills,
        worldSkills,
        runtimeLogs,
        asyncTasks,
        evalRuns,
        branches,
        snapshots,
      ] = await Promise.all([
        desktopApi.getSystemState(),
        desktopApi.getDashboardOverview(),
        desktopApi.getAppSettings(),
        desktopApi.listProjects(),
        desktopApi.listWorldbookVersions(),
        desktopApi.listModels(),
        desktopApi.listSkillTemplates(),
        desktopApi.listWorldSkillModules(),
        desktopApi.listRuntimeLogs(),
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
          projects,
          worldbookVersions,
          models,
          skills,
          worldSkills,
          runtimeLogs,
          asyncTasks,
          evalRuns,
          branches,
          snapshots,
        });
        setSettingsDraft(settings);
      });
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "桌面数据加载失败");
    } finally {
      setIsLoading(false);
    }
  }

  useEffect(() => {
    void loadDashboard();
  }, []);

  const activeMeta = useMemo(
    () => workspaceSections.find((section) => section.key === activeSection) ?? workspaceSections[0],
    [activeSection],
  );

  const activeSettingsMeta = useMemo(
    () => settingsSections.find((section) => section.key === activeSettingsSection) ?? settingsSections[0],
    [activeSettingsSection],
  );

  async function handleSaveSettings() {
    if (!settingsDraft) {
      return;
    }

    setIsSavingSettings(true);
    setErrorMessage(null);

    try {
      await desktopApi.saveAppSettings(settingsDraft);
      await loadDashboard();
    } catch (error) {
      setErrorMessage(error instanceof Error ? error.message : "保存设置失败");
    } finally {
      setIsSavingSettings(false);
    }
  }

  function openSettings(section: SectionKey = "projects") {
    setActiveSettingsSection(section);
    setIsSettingsOpen(true);
  }

  return (
    <div className="min-h-screen px-4 py-4 text-slate-900 lg:px-5">
      <div className="mx-auto flex max-w-[1700px] gap-4">
        <aside className="sticky top-4 flex h-[calc(100vh-2rem)] w-[92px] shrink-0 flex-col rounded-[30px] border border-white/70 bg-slate-950/95 p-3 text-white shadow-[0_30px_80px_rgba(15,23,42,0.26)] backdrop-blur">
          <div className="flex h-14 items-center justify-center rounded-[22px] border border-cyan-400/20 bg-gradient-to-br from-cyan-400/20 to-emerald-300/10 text-xl font-semibold text-cyan-100">
            GS
          </div>

          <nav className="mt-4 space-y-2">
            {workspaceSections.map((section) => (
              <button
                key={section.key}
                type="button"
                onClick={() => setActiveSection(section.key)}
                className={`flex w-full flex-col items-center gap-2 rounded-[22px] px-2 py-3 text-center transition ${
                  section.key === activeSection
                    ? "bg-white text-slate-950 shadow-lg"
                    : "bg-white/5 text-slate-200 hover:bg-white/10"
                }`}
                title={section.label}
              >
                <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-black/10 text-base font-semibold">
                  {section.icon}
                </span>
                <span className="text-xs leading-4">{section.shortLabel}</span>
              </button>
            ))}
          </nav>

          <div className="mt-auto rounded-[22px] border border-white/10 bg-white/5 px-3 py-4 text-center">
            <div className="text-[10px] uppercase tracking-[0.24em] text-cyan-200">桌面端</div>
            <div className="mt-2 text-xs leading-5 text-slate-300">主界面优先服务剧情推进。</div>
          </div>
        </aside>

        <main className="min-w-0 flex-1 space-y-4">
          <section className="rounded-[30px] border border-white/70 bg-white/88 px-5 py-5 shadow-[0_24px_70px_rgba(148,163,184,0.18)] backdrop-blur lg:px-6">
            <div className="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
              <div>
                <div className="text-xs uppercase tracking-[0.24em] text-cyan-700">Skill Driven Desktop</div>
                <h1 className="mt-2 text-3xl font-semibold tracking-tight lg:text-[2.1rem]">{activeMeta.label}</h1>
                <p className="mt-3 max-w-3xl text-sm leading-6 text-slate-600">{activeMeta.description}</p>
              </div>
              <div className="flex flex-wrap gap-3">
                <SecondaryButton disabled={isLoading} onClick={() => void loadDashboard()}>
                  {isLoading ? "正在刷新..." : "刷新"}
                </SecondaryButton>
                <PrimaryButton onClick={() => openSettings("projects")}>设置</PrimaryButton>
              </div>
            </div>
            {errorMessage ? (
              <div className="mt-4 rounded-2xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700">
                {errorMessage}
              </div>
            ) : null}
          </section>

          {activeSection === "chat" ? (
            <ChatHomePanel
              projects={data.projects}
              worldbookVersions={data.worldbookVersions}
              branches={data.branches}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
              onOpenSettings={openSettings}
            />
          ) : null}
          {activeSection === "stateMachine" ? (
            <StateMachinePanel projects={data.projects} branches={data.branches} isLoading={isLoading} />
          ) : null}
          {activeSection === "branches" ? (
            <BranchesPanel
              branches={data.branches}
              snapshots={data.snapshots}
              projects={data.projects}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
        </main>
      </div>

      {isSettingsOpen ? (
        <div className="fixed inset-0 z-50 flex justify-end">
          <button
            type="button"
            aria-label="关闭设置"
            className="absolute inset-0 bg-slate-950/35 backdrop-blur-[2px]"
            onClick={() => setIsSettingsOpen(false)}
          />
          <div className="relative h-full w-full max-w-[1360px] p-3 lg:p-4">
            <div className="grid h-full gap-4 rounded-[34px] border border-white/70 bg-white/94 p-4 shadow-[0_30px_80px_rgba(15,23,42,0.22)] backdrop-blur lg:grid-cols-[220px_minmax(0,1fr)] lg:p-5">
              <aside className="flex flex-col rounded-[28px] border border-slate-200 bg-slate-50/80 p-4">
                <div className="flex items-start justify-between gap-3">
                  <div>
                    <div className="text-xs uppercase tracking-[0.22em] text-cyan-700">设置中心</div>
                    <div className="mt-2 text-xl font-semibold text-slate-900">配置与观测</div>
                  </div>
                  <SecondaryButton onClick={() => setIsSettingsOpen(false)}>关闭</SecondaryButton>
                </div>
                <nav className="mt-5 space-y-2">
                  {settingsSections.map((section) => (
                    <button
                      key={section.key}
                      type="button"
                      onClick={() => setActiveSettingsSection(section.key)}
                      className={`w-full rounded-2xl px-4 py-3 text-left transition ${
                        section.key === activeSettingsSection
                          ? "bg-slate-950 text-white shadow-lg"
                          : "bg-white text-slate-700 hover:bg-slate-100"
                      }`}
                    >
                      <div className="text-sm font-medium">{section.label}</div>
                      <div className="mt-1 text-xs leading-5 text-inherit/70">{section.description}</div>
                    </button>
                  ))}
                </nav>
              </aside>

              <div className="min-h-0 overflow-y-auto pr-1">
                <div className="mb-4 rounded-[24px] border border-slate-200 bg-white px-5 py-4">
                  <div className="text-lg font-semibold text-slate-900">{activeSettingsMeta.label}</div>
                  <div className="mt-2 text-sm leading-6 text-slate-600">{activeSettingsMeta.description}</div>
                </div>

                {activeSettingsSection === "overview" ? (
                  <OverviewPanel overview={data.overview} systemState={data.systemState} isLoading={isLoading} />
                ) : null}
                {activeSettingsSection === "projects" ? (
                  <ProjectsPanel
                    projects={data.projects}
                    worldbookVersions={data.worldbookVersions}
                    branches={data.branches}
                    isLoading={isLoading}
                    reloadDashboard={loadDashboard}
                    hideNarrativeSection
                  />
                ) : null}
                {activeSettingsSection === "models" ? (
                  <ModelsPanel models={data.models} isLoading={isLoading} reloadDashboard={loadDashboard} />
                ) : null}
                {activeSettingsSection === "skills" ? (
                  <SkillsPanel
                    skills={data.skills}
                    models={data.models}
                    isLoading={isLoading}
                    reloadDashboard={loadDashboard}
                  />
                ) : null}
                {activeSettingsSection === "worldSkills" ? (
                  <WorldSkillsPanel
                    worldSkills={data.worldSkills}
                    worldbookVersions={data.worldbookVersions}
                    models={data.models}
                    isLoading={isLoading}
                    reloadDashboard={loadDashboard}
                  />
                ) : null}
                {activeSettingsSection === "runtime" ? (
                  <RuntimePanel
                    runtimeLogs={data.runtimeLogs}
                    asyncTasks={data.asyncTasks}
                    isLoading={isLoading}
                    reloadDashboard={loadDashboard}
                  />
                ) : null}
                {activeSettingsSection === "evals" ? (
                  <EvalPanel
                    evalRuns={data.evalRuns}
                    projects={data.projects}
                    branches={data.branches}
                    isLoading={isLoading}
                    reloadDashboard={loadDashboard}
                  />
                ) : null}
                {activeSettingsSection === "settings" ? (
                  <SettingsPanel
                    systemState={data.systemState}
                    settingsDraft={settingsDraft}
                    isSaving={isSavingSettings}
                    onChange={setSettingsDraft}
                    onSave={() => void handleSaveSettings()}
                  />
                ) : null}
              </div>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}

function ChatHomePanel({
  projects,
  worldbookVersions,
  branches,
  isLoading,
  reloadDashboard,
  onOpenSettings,
}: {
  projects: ProjectSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  onOpenSettings: (section?: SectionKey) => void;
}) {
  const [narrativeDraft, setNarrativeDraft] = useState<GenerateNarrativeTurnInput>(emptyNarrativeDraft);
  const [narrativeResult, setNarrativeResult] = useState<NarrativeTurnResult | null>(null);
  const [narrativeNodes, setNarrativeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && narrativeDraft.projectId === 0) {
      setNarrativeDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [narrativeDraft.projectId, projects]);

  useEffect(() => {
    async function loadNodes() {
      if (!narrativeDraft.projectId) {
        setNarrativeNodes([]);
        return;
      }

      try {
        const nodes = await desktopApi.listNarrativeNodes(
          narrativeDraft.projectId,
          narrativeDraft.branchId,
          12,
        );
        setNarrativeNodes(nodes);
      } catch {
        setNarrativeNodes([]);
      }
    }

    void loadNodes();
  }, [narrativeDraft.branchId, narrativeDraft.projectId]);

  const selectedProject = useMemo(
    () => projects.find((project) => project.id === narrativeDraft.projectId) ?? null,
    [narrativeDraft.projectId, projects],
  );
  const selectedWorldbook = useMemo(
    () => worldbookVersions.find((worldbook) => worldbook.projectId === narrativeDraft.projectId) ?? null,
    [narrativeDraft.projectId, worldbookVersions],
  );
  const timelineNodes = useMemo(() => [...narrativeNodes].reverse(), [narrativeNodes]);
  const canEnterNarrative = projects.length > 0 && narrativeDraft.projectId !== 0 && selectedWorldbook !== null;
  const quickChoices = narrativeResult?.choiceSet ?? [];

  async function handleGenerateNarrative() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const result = await desktopApi.generateNarrativeTurn(narrativeDraft);
      setNarrativeResult(result);
      setNarrativeDraft((current) => ({
        ...current,
        branchId: result.branchId,
        selectedChoice: null,
        customInput: null,
      }));
      setMessage("剧情已推进，并写入状态、记忆与日志。");
      await reloadDashboard();
      const nodes = await desktopApi.listNarrativeNodes(narrativeDraft.projectId, result.branchId, 12);
      setNarrativeNodes(nodes);
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "剧情推进失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div className="grid gap-4 xl:grid-cols-[280px_minmax(0,1fr)]">
      <div className="space-y-4">
        <section className="rounded-[28px] border border-white/70 bg-white/90 p-5 shadow-sm">
          <div className="text-lg font-semibold">当前舞台</div>
          <div className="mt-4 space-y-4">
            <FormSelect
              label="项目"
              value={narrativeDraft.projectId ? narrativeDraft.projectId.toString() : ""}
              options={projects.map((project) => ({
                value: project.id.toString(),
                label: `${project.name} / ${project.genre}`,
              }))}
              onChange={(value) =>
                setNarrativeDraft((current) => ({
                  ...current,
                  projectId: Number(value) || 0,
                  branchId: null,
                  selectedChoice: null,
                  customInput: null,
                }))
              }
            />
            <FormSelect
              label="分支"
              value={narrativeDraft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "使用项目当前活动分支" },
                ...branches
                  .filter((branch) => branch.projectId === narrativeDraft.projectId)
                  .map((branch) => ({
                    value: branch.id.toString(),
                    label: `${branch.key} / ${branch.name}`,
                  })),
              ]}
              onChange={(value) =>
                setNarrativeDraft((current) => ({
                  ...current,
                  branchId: value ? Number(value) : null,
                }))
              }
            />
            <div className="grid grid-cols-2 gap-3">
              <button
                type="button"
                onClick={() => setNarrativeDraft((current) => ({ ...current, mode: "CHOICE" }))}
                className={`rounded-2xl px-4 py-3 text-sm transition ${
                  narrativeDraft.mode === "CHOICE"
                    ? "bg-slate-950 text-white"
                    : "border border-slate-200 bg-slate-50 text-slate-700"
                }`}
              >
                选项推进
              </button>
              <button
                type="button"
                onClick={() => setNarrativeDraft((current) => ({ ...current, mode: "DIALOGUE" }))}
                className={`rounded-2xl px-4 py-3 text-sm transition ${
                  narrativeDraft.mode === "DIALOGUE"
                    ? "bg-slate-950 text-white"
                    : "border border-slate-200 bg-slate-50 text-slate-700"
                }`}
              >
                自由输入
              </button>
            </div>
          </div>
        </section>

        <section className="rounded-[28px] border border-white/70 bg-white/90 p-5 shadow-sm">
          <div className="text-lg font-semibold">世界上下文</div>
          <div className="mt-4 space-y-3 text-sm leading-6 text-slate-600">
            <div>
              <div className="text-xs uppercase tracking-[0.18em] text-slate-400">项目</div>
              <div className="mt-1 text-base font-medium text-slate-900">
                {selectedProject?.name ?? "尚未选择项目"}
              </div>
            </div>
            <div>
              <div className="text-xs uppercase tracking-[0.18em] text-slate-400">世界版本</div>
              <div className="mt-1 text-base font-medium text-slate-900">
                {selectedWorldbook
                  ? `${selectedWorldbook.worldbookName} / ${selectedWorldbook.versionName}`
                  : "还没有世界观"}
              </div>
            </div>
            <div className="rounded-2xl border border-dashed border-slate-200 bg-slate-50 px-4 py-4">
              {selectedWorldbook?.summary ?? "先去右上角设置里创建项目和世界观，然后这里就会直接进入剧情。"}
            </div>
            <SecondaryButton onClick={() => onOpenSettings("projects")}>打开项目与世界配置</SecondaryButton>
          </div>
        </section>

        {narrativeResult ? (
          <section className="rounded-[28px] border border-cyan-100 bg-cyan-50/80 p-5 shadow-sm">
            <div className="text-lg font-semibold text-slate-900">最新状态</div>
            <div className="mt-3 space-y-2 text-sm leading-6 text-slate-700">
              <div>场景：{narrativeResult.currentScene}</div>
              <div>任务：{narrativeResult.currentTask}</div>
              <div>时间：{narrativeResult.currentTime}</div>
              <div>异步任务：{narrativeResult.taskIds.length}</div>
            </div>
          </section>
        ) : null}
      </div>

      <div className="space-y-4">
        <section className="rounded-[30px] border border-white/70 bg-white/92 p-5 shadow-sm lg:p-6">
          <div className="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
            <div>
              <div className="text-lg font-semibold">剧情对话</div>
              <p className="mt-2 text-sm leading-6 text-slate-600">
                打开应用先进入这里。配置、模型、技能、世界初始化都收进右上角设置，不再占据主工作区。
              </p>
            </div>
            {message ? <Notice text={message} className="max-w-xl" /> : null}
          </div>

          {!canEnterNarrative ? (
            <div className="mt-5 rounded-[26px] border border-dashed border-slate-200 bg-slate-50 p-8">
              <div className="text-lg font-semibold text-slate-900">还不能开始剧情</div>
              <div className="mt-3 text-sm leading-6 text-slate-600">
                你需要至少有一个项目和一个世界观版本。创建入口已经移到右上角设置里的“项目与世界”。
              </div>
              <div className="mt-5">
                <PrimaryButton onClick={() => onOpenSettings("projects")}>去设置里创建项目与世界</PrimaryButton>
              </div>
            </div>
          ) : (
            <>
              <div className="mt-5 rounded-[26px] border border-slate-200 bg-slate-50/70 p-4">
                <div className="flex flex-wrap gap-2">
                  {quickChoices.length === 0 ? (
                    <span className="rounded-full bg-white px-3 py-2 text-xs text-slate-500">
                      首轮开场可以直接点击“推进剧情”
                    </span>
                  ) : (
                    quickChoices.map((choice) => (
                      <button
                        key={choice.id}
                        type="button"
                        onClick={() =>
                          setNarrativeDraft((current) => ({
                            ...current,
                            mode: "CHOICE",
                            selectedChoice: choice.label,
                            customInput: null,
                          }))
                        }
                        className="rounded-full border border-slate-200 bg-white px-3 py-2 text-left text-xs text-slate-700 transition hover:border-cyan-300 hover:bg-cyan-50"
                      >
                        {choice.label}
                      </button>
                    ))
                  )}
                </div>
              </div>

              <div className="mt-4 space-y-3 rounded-[28px] border border-slate-200 bg-slate-50/60 p-4">
                {timelineNodes.length === 0 ? (
                  <EmptyState text="当前还没有剧情节点。直接开始第一轮推进即可。" />
                ) : (
                  timelineNodes.map((node) => (
                    <div key={node.id} className="rounded-[24px] bg-white px-4 py-4 shadow-sm">
                      <div className="flex flex-wrap items-center gap-3 text-xs text-slate-500">
                        <span className="rounded-full bg-slate-100 px-2 py-1 text-slate-700">#{node.id}</span>
                        <span>{node.mode}</span>
                        <span>{node.currentScene ?? "未标注场景"}</span>
                        <span>{node.currentTask ?? "未标注任务"}</span>
                        <span>{node.createdAt ?? "—"}</span>
                      </div>
                      {node.selectedChoice ? (
                        <div className="mt-3 text-sm font-medium text-cyan-700">动作：{node.selectedChoice}</div>
                      ) : null}
                      {node.inputText ? (
                        <div className="mt-2 text-sm text-slate-500">输入：{node.inputText}</div>
                      ) : null}
                      <div className="mt-3 whitespace-pre-wrap text-sm leading-7 text-slate-700">{node.prosePreview}</div>
                    </div>
                  ))
                )}
              </div>

              <div className="mt-4 rounded-[28px] border border-slate-200 bg-white p-5 shadow-sm">
                <div className="text-sm font-medium text-slate-700">
                  {narrativeDraft.mode === "CHOICE" ? "本轮动作 / 选项" : "自由输入"}
                </div>
                <textarea
                  rows={6}
                  value={
                    narrativeDraft.mode === "CHOICE"
                      ? (narrativeDraft.selectedChoice ?? "")
                      : (narrativeDraft.customInput ?? "")
                  }
                  onChange={(event) => {
                    const nextValue = emptyToNull(event.target.value);
                    if (narrativeDraft.mode === "CHOICE") {
                      setNarrativeDraft((current) => ({
                        ...current,
                        selectedChoice: nextValue,
                        customInput: null,
                      }));
                      return;
                    }

                    setNarrativeDraft((current) => ({
                      ...current,
                      customInput: nextValue,
                      selectedChoice: null,
                    }));
                  }}
                  className="mt-3 w-full rounded-[24px] border border-slate-200 bg-slate-50 px-4 py-4 text-sm outline-none transition focus:border-cyan-400"
                  placeholder={
                    narrativeDraft.mode === "CHOICE"
                      ? "例如：留在主场景继续观察，拆解当前最值得推进的冲突。"
                      : "例如：我先跟关键人物确认谁在故意拖延这件事。"
                  }
                />
                <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
                  <div className="text-xs leading-5 text-slate-500">
                    第一次开场允许留空；后续至少给一条动作或输入。
                  </div>
                  <PrimaryButton
                    disabled={isSubmitting || isLoading || !canEnterNarrative}
                    onClick={() => void handleGenerateNarrative()}
                  >
                    {isSubmitting ? "正在推进..." : "推进剧情"}
                  </PrimaryButton>
                </div>
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}

function OverviewPanel({
  overview,
  systemState,
  isLoading,
}: {
  overview: DashboardOverview | null;
  systemState: SystemState | null;
  isLoading: boolean;
}) {
  const cards = [
    { label: "项目", value: overview?.projectCount ?? 0 },
    { label: "模型", value: overview?.modelCount ?? 0 },
    { label: "平台技能", value: overview?.skillCount ?? 0 },
    { label: "已发布技能版本", value: overview?.publishedSkillVersionCount ?? 0 },
    { label: "世界技能包", value: overview?.worldSkillPackCount ?? 0 },
    { label: "运行日志", value: overview?.runtimeLogCount ?? 0 },
    { label: "异步任务", value: overview?.activeTaskCount ?? 0 },
  ];

  return (
    <div className="space-y-5">
      <section className="grid gap-4 md:grid-cols-2 xl:grid-cols-4">
        {cards.map((card) => (
          <div key={card.label} className="rounded-[26px] border border-white/70 bg-white/90 p-5 shadow-sm">
            <div className="text-sm text-slate-500">{card.label}</div>
            <div className="mt-3 text-3xl font-semibold">{isLoading ? "..." : card.value}</div>
          </div>
        ))}
      </section>

      <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
        <div className="text-lg font-semibold">本地运行状态</div>
        <div className="mt-4 grid gap-4 md:grid-cols-2">
          <StatusLine label="应用数据目录" value={systemState?.appDataDir ?? "未初始化"} />
          <StatusLine label="数据库路径" value={systemState?.databasePath ?? "未初始化"} />
          <StatusLine label="向量目录" value={systemState?.vectorDir ?? "未初始化"} />
          <StatusLine label="日志目录" value={systemState?.logDir ?? "未初始化"} />
          <StatusLine label="设置文件" value={systemState?.settingsPath ?? "未初始化"} />
          <StatusLine
            label="遗留数据库探测"
            value={systemState?.legacyDatabasePath ?? "未检测到，将直接使用桌面数据目录"}
          />
        </div>
      </section>
    </div>
  );
}

function ProjectsPanel({
  projects,
  worldbookVersions,
  branches,
  isLoading,
  reloadDashboard,
  hideNarrativeSection = false,
}: {
  projects: ProjectSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  hideNarrativeSection?: boolean;
}) {
  const [projectDraft, setProjectDraft] = useState<CreateProjectInput>(emptyProjectDraft);
  const [worldbookDraft, setWorldbookDraft] = useState<CreateWorldbookInput>(emptyWorldbookDraft);
  const [narrativeDraft, setNarrativeDraft] = useState<GenerateNarrativeTurnInput>(emptyNarrativeDraft);
  const [narrativeResult, setNarrativeResult] = useState<NarrativeTurnResult | null>(null);
  const [narrativeNodes, setNarrativeNodes] = useState<NarrativeNodeSummary[]>([]);
  const [worldbookStreamingText, setWorldbookStreamingText] = useState("");
  const [worldbookStreamingStatus, setWorldbookStreamingStatus] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && worldbookDraft.projectId === 0) {
      setWorldbookDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [projects, worldbookDraft.projectId]);

  useEffect(() => {
    if (projects.length > 0 && narrativeDraft.projectId === 0) {
      setNarrativeDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [narrativeDraft.projectId, projects]);

  useEffect(() => {
    async function loadNodes() {
      if (!narrativeDraft.projectId) {
        setNarrativeNodes([]);
        return;
      }

      try {
        const nodes = await desktopApi.listNarrativeNodes(
          narrativeDraft.projectId,
          narrativeDraft.branchId,
          8,
        );
        setNarrativeNodes(nodes);
      } catch {
        setNarrativeNodes([]);
      }
    }

    void loadNodes();
  }, [narrativeDraft.branchId, narrativeDraft.projectId]);

  async function handleCreateProject() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const created = await desktopApi.createProject(projectDraft);
      setProjectDraft(emptyProjectDraft);
      setWorldbookDraft((current) => ({
        ...current,
        projectId: current.projectId || created.id,
        genre: current.genre ?? created.genre,
      }));
      setMessage("项目已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建项目失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateWorldbook() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createWorldbook(worldbookDraft);
      setWorldbookDraft((current) => ({
        ...emptyWorldbookDraft,
        projectId: current.projectId,
        mode: current.mode,
      }));
      setMessage("世界观已创建，并写入默认状态与永久记忆。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建世界观失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleGenerateWorldbookTemplate() {
    const sourceBrief = worldbookDraft.sourceBrief?.trim();
    if (!worldbookDraft.projectId || !sourceBrief) {
      setMessage("请先选择项目并填写世界观简述。");
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    setWorldbookStreamingText("");
    setWorldbookStreamingStatus("正在启动桌面端世界生成流...");

    const requestId = `worldbook-${Date.now()}`;
    const progressEventName = `desktop:worldbook:${requestId}`;

    try {
      await new Promise<void>(async (resolve, reject) => {
        const unlisten = await listen<StreamProgress>(progressEventName, (event) => {
          const payload = event.payload;
          if (payload.requestId !== requestId) {
            return;
          }

          if (payload.stage === "started") {
            setWorldbookStreamingStatus("模型已接入，正在生成世界模板...");
            return;
          }

          if (payload.stage === "chunk" && payload.chunk) {
            setWorldbookStreamingText((current) => current + payload.chunk);
            return;
          }

          if (payload.stage === "done" && payload.content) {
            setWorldbookStreamingStatus("世界模板已生成，可直接作为模板 JSON 创建。");
            setWorldbookStreamingText(payload.content);
            setWorldbookDraft((current) => ({
              ...current,
              mode: "TEMPLATE_JSON",
              templateJson: payload.content,
            }));
            void unlisten();
            resolve();
            return;
          }

          if (payload.stage === "error") {
            void unlisten();
            reject(new Error(payload.error || "世界生成失败"));
          }
        });

        try {
          await desktopApi.streamWorldbookGeneration({
            projectId: worldbookDraft.projectId,
            brief: sourceBrief,
            requestId,
            progressEventName,
          });
        } catch (error) {
          void unlisten();
          reject(error);
        }
      });

      setMessage("世界模板草稿已流式生成，并自动切换到模板 JSON 模式。");
    } catch (error) {
      setWorldbookStreamingStatus(null);
      setMessage(error instanceof Error ? error.message : "世界模板生成失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleArchiveProject(projectId: number) {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.archiveProject(projectId);
      setMessage("项目已归档。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "归档项目失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleGenerateNarrative() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const result = await desktopApi.generateNarrativeTurn(narrativeDraft);
      setNarrativeResult(result);
      setNarrativeDraft((current) => ({
        ...current,
        branchId: result.branchId,
        selectedChoice: null,
        customInput: null,
      }));
      setMessage("桌面端剧情推进已写入本地数据库，并尝试触发记忆压缩任务。");
      await reloadDashboard();
      const nodes = await desktopApi.listNarrativeNodes(
        narrativeDraft.projectId,
        result.branchId,
        8,
      );
      setNarrativeNodes(nodes);
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "剧情推进失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <section className="grid gap-5 xl:grid-cols-[400px_minmax(0,1fr)]">
      <div className="space-y-5">
        <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">创建项目</div>
          <p className="mt-2 text-sm leading-6 text-slate-600">
            这部分直接写入本地 SQLite，并自动创建 `main` 默认分支，作为后续世界观、剧情和状态图谱的共同基线。
          </p>
          <div className="mt-5 space-y-4">
            <FormInput
              label="项目名称"
              value={projectDraft.name}
              onChange={(value) => setProjectDraft((current) => ({ ...current, name: value }))}
            />
            <FormInput
              label="题材"
              value={projectDraft.genre}
              onChange={(value) => setProjectDraft((current) => ({ ...current, genre: value }))}
            />
            <FormSelect
              label="默认模式"
              value={projectDraft.defaultMode}
              options={[
                { value: "MIXED", label: "MIXED" },
                { value: "CHOICE", label: "CHOICE" },
                { value: "DIALOGUE", label: "DIALOGUE" },
              ]}
              onChange={(value) => setProjectDraft((current) => ({ ...current, defaultMode: value }))}
            />
            <FormTextArea
              label="描述"
              value={projectDraft.description ?? ""}
              rows={5}
              onChange={(value) =>
                setProjectDraft((current) => ({ ...current, description: emptyToNull(value) }))
              }
            />
            <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateProject()}>
              {isSubmitting ? "正在创建..." : "创建项目"}
            </PrimaryButton>
          </div>
        </section>

        <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">创建世界观</div>
          <p className="mt-2 text-sm leading-6 text-slate-600">
            本轮已经把世界观创建迁到 Rust 命令层，提交后会同时写入世界版本、主控角色、初始状态和两条永久记忆。
          </p>
          <div className="mt-5 space-y-4">
            <FormSelect
              label="所属项目"
              value={worldbookDraft.projectId ? worldbookDraft.projectId.toString() : ""}
              options={projects.map((project) => ({
                value: project.id.toString(),
                label: `${project.name} / ${project.genre}`,
              }))}
              onChange={(value) =>
                setWorldbookDraft((current) => ({ ...current, projectId: Number(value) || 0 }))
              }
            />
            <FormSelect
              label="创建模式"
              value={worldbookDraft.mode}
              options={[
                { value: "TEXT_BRIEF", label: "文本速建" },
                { value: "TEMPLATE_JSON", label: "模板 JSON" },
              ]}
              onChange={(value) => setWorldbookDraft((current) => ({ ...current, mode: value }))}
            />

            {worldbookDraft.mode === "TEMPLATE_JSON" ? (
              <FormTextArea
                label="模板 JSON"
                rows={16}
                value={worldbookDraft.templateJson ?? ""}
                helper="直接粘贴完整世界模板 JSON。"
                onChange={(value) =>
                  setWorldbookDraft((current) => ({ ...current, templateJson: emptyToNull(value) }))
                }
              />
            ) : (
              <>
                <FormInput
                  label="世界名称"
                  value={worldbookDraft.worldName ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, worldName: emptyToNull(value) }))
                  }
                />
                <FormTextArea
                  label="世界简介"
                  rows={4}
                  value={worldbookDraft.worldSummary ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, worldSummary: emptyToNull(value) }))
                  }
                />
                <div className="grid gap-4 md:grid-cols-2">
                  <FormInput
                    label="叙事基调"
                    value={worldbookDraft.worldTone ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, worldTone: emptyToNull(value) }))
                    }
                  />
                  <FormInput
                    label="时间尺度"
                    value={worldbookDraft.timeScale ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, timeScale: emptyToNull(value) }))
                    }
                  />
                </div>
                <FormTextArea
                  label="时代背景"
                  rows={4}
                  value={worldbookDraft.worldBackground ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, worldBackground: emptyToNull(value) }))
                  }
                />
                <div className="grid gap-4 md:grid-cols-2">
                  <FormInput
                    label="初始地点"
                    value={worldbookDraft.currentLocation ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, currentLocation: emptyToNull(value) }))
                    }
                  />
                  <FormInput
                    label="初始任务"
                    value={worldbookDraft.currentTask ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, currentTask: emptyToNull(value) }))
                    }
                  />
                </div>
                <div className="grid gap-4 md:grid-cols-2">
                  <FormInput
                    label="主控角色名称"
                    value={worldbookDraft.playableActorName ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, playableActorName: emptyToNull(value) }))
                    }
                  />
                  <FormInput
                    label="主控角色身份"
                    value={worldbookDraft.playableActorRole ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, playableActorRole: emptyToNull(value) }))
                    }
                  />
                </div>
                <FormTextArea
                  label="主控角色背景"
                  rows={4}
                  value={worldbookDraft.playableActorBiography ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({
                      ...current,
                      playableActorBiography: emptyToNull(value),
                    }))
                  }
                />
                <FormTextArea
                  label="世界观简述"
                  rows={5}
                  value={worldbookDraft.sourceBrief ?? ""}
                  helper="这段会作为 TEXT_BRIEF 的原始定义保留下来。"
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, sourceBrief: emptyToNull(value) }))
                  }
                />
                <div className="space-y-3 rounded-2xl border border-dashed border-slate-200 bg-slate-50 p-4">
                  <div className="text-sm font-medium text-slate-700">桌面流式世界生成</div>
                  <div className="text-xs leading-6 text-slate-500">
                    这一步会调用 Rust 命令层里的世界生成技能，并把模型输出实时回推到桌面前端。生成完成后会自动填入模板 JSON。
                  </div>
                  <PrimaryButton
                    disabled={isSubmitting || !worldbookDraft.projectId || !worldbookDraft.sourceBrief?.trim()}
                    onClick={() => void handleGenerateWorldbookTemplate()}
                  >
                    {isSubmitting ? "正在生成..." : "流式生成模板 JSON 草稿"}
                  </PrimaryButton>
                  {worldbookStreamingStatus ? <Notice text={worldbookStreamingStatus} className="mt-0" /> : null}
                  {worldbookStreamingText ? (
                    <FormTextArea
                      label="流式输出预览"
                      rows={10}
                      value={worldbookStreamingText}
                      onChange={() => undefined}
                    />
                  ) : null}
                </div>
                <div className="grid gap-4 md:grid-cols-2">
                  <FormTextArea
                    label="地理分区"
                    rows={4}
                    value={worldbookDraft.geographyText ?? ""}
                    helper="按换行或逗号拆分。"
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, geographyText: emptyToNull(value) }))
                    }
                  />
                  <FormTextArea
                    label="阵营"
                    rows={4}
                    value={worldbookDraft.factionsText ?? ""}
                    helper="按换行或逗号拆分。"
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, factionsText: emptyToNull(value) }))
                    }
                  />
                </div>
                <div className="grid gap-4 md:grid-cols-2">
                  <FormTextArea
                    label="世界规则"
                    rows={4}
                    value={worldbookDraft.rulesText ?? ""}
                    helper="每行会生成一条中优先级规则。"
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, rulesText: emptyToNull(value) }))
                    }
                  />
                  <FormTextArea
                    label="角色标签"
                    rows={4}
                    value={worldbookDraft.actorTagsText ?? ""}
                    helper="按换行或逗号拆分。"
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, actorTagsText: emptyToNull(value) }))
                    }
                  />
                </div>
              </>
            )}

            <PrimaryButton
              disabled={isSubmitting || projects.length === 0 || worldbookDraft.projectId === 0}
              onClick={() => void handleCreateWorldbook()}
            >
              {isSubmitting ? "正在创建..." : "创建世界观"}
            </PrimaryButton>
            {projects.length === 0 ? <Notice text="请先创建项目，然后再创建世界观。" /> : null}
            {message ? <Notice text={message} /> : null}
          </div>
        </section>

        {hideNarrativeSection ? null : (
          <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
            <div className="text-lg font-semibold">剧情推进测试</div>
            <p className="mt-2 text-sm leading-6 text-slate-600">
              这部分已经迁到 Rust 命令层。当前先用确定性桌面 fallback 生成剧情，再把节点、状态、记忆、日志和压缩任务写入本地库。
            </p>
            <div className="mt-5 space-y-4">
              <FormSelect
                label="项目"
                value={narrativeDraft.projectId ? narrativeDraft.projectId.toString() : ""}
                options={projects.map((project) => ({
                  value: project.id.toString(),
                  label: `${project.name} / ${project.genre}`,
                }))}
                onChange={(value) =>
                  setNarrativeDraft((current) => ({
                    ...current,
                    projectId: Number(value) || 0,
                    branchId: null,
                  }))
                }
              />
              <FormSelect
                label="分支"
                value={narrativeDraft.branchId?.toString() ?? ""}
                options={[
                  { value: "", label: "使用项目当前活动分支" },
                  ...branches
                    .filter((branch) => branch.projectId === narrativeDraft.projectId)
                    .map((branch) => ({
                      value: branch.id.toString(),
                      label: `${branch.key} / ${branch.name}`,
                    })),
                ]}
                onChange={(value) =>
                  setNarrativeDraft((current) => ({
                    ...current,
                    branchId: value ? Number(value) : null,
                  }))
                }
              />
              <FormSelect
                label="推进模式"
                value={narrativeDraft.mode}
                options={[
                  { value: "CHOICE", label: "选项推进" },
                  { value: "DIALOGUE", label: "自由输入" },
                ]}
                onChange={(value) => setNarrativeDraft((current) => ({ ...current, mode: value }))}
              />
              <FormTextArea
                label="选项文本"
                rows={4}
                value={narrativeDraft.selectedChoice ?? ""}
                helper="第一次开场可以留空；后续推进至少填选项文本或自由输入其一。"
                onChange={(value) =>
                  setNarrativeDraft((current) => ({ ...current, selectedChoice: emptyToNull(value) }))
                }
              />
              <FormTextArea
                label="自由输入"
                rows={4}
                value={narrativeDraft.customInput ?? ""}
                onChange={(value) =>
                  setNarrativeDraft((current) => ({ ...current, customInput: emptyToNull(value) }))
                }
              />
              <PrimaryButton
                disabled={isSubmitting || projects.length === 0 || narrativeDraft.projectId === 0}
                onClick={() => void handleGenerateNarrative()}
              >
                {isSubmitting ? "正在推进..." : "写入一轮剧情"}
              </PrimaryButton>
              {narrativeResult ? (
                <div className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                  <div className="text-sm font-medium text-slate-700">
                    分支 #{narrativeResult.branchId} / 节点 #{narrativeResult.nodeId}
                  </div>
                  <div className="mt-2 whitespace-pre-wrap text-sm leading-6 text-slate-700">
                    {narrativeResult.prose}
                  </div>
                  <div className="mt-3 flex flex-wrap gap-4 text-xs text-slate-500">
                    <span>场景：{narrativeResult.currentScene}</span>
                    <span>任务：{narrativeResult.currentTask}</span>
                    <span>时间：{narrativeResult.currentTime}</span>
                    <span>异步任务：{narrativeResult.taskIds.length}</span>
                  </div>
                </div>
              ) : null}
              {message ? <Notice text={message} /> : null}
            </div>
          </section>
        )}
      </div>

      <div className="space-y-5">
        <DataCard title="项目列表" description="桌面端现在已经可以直接创建与归档项目。">
          {isLoading ? (
            <EmptyState text="正在加载项目..." />
          ) : projects.length === 0 ? (
            <EmptyState text="当前没有项目数据。" />
          ) : (
            <div className="space-y-3">
              {projects.map((project) => (
                <div key={project.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                  <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                    <div>
                      <div className="text-lg font-semibold text-slate-900">{project.name}</div>
                      <div className="mt-1 text-sm text-slate-500">
                        {project.genre} / {project.defaultMode} / {project.status}
                      </div>
                      <div className="mt-2 text-sm leading-6 text-slate-600">
                        {project.description || "这个项目还没有填写描述。"}
                      </div>
                    </div>
                    <div className="text-xs text-slate-400">{project.updatedAt ?? "—"}</div>
                  </div>
                  <div className="mt-4 flex flex-wrap gap-4 text-xs text-slate-500">
                    <span>Slug：{project.slug}</span>
                    <span>世界观：{project.worldbookCount}</span>
                    <span>角色：{project.actorCount}</span>
                    <span>叙事节点：{project.narrativeNodeCount}</span>
                  </div>
                  {project.status !== "ARCHIVED" ? (
                    <div className="mt-4">
                      <SecondaryButton disabled={isSubmitting} onClick={() => void handleArchiveProject(project.id)}>
                        归档项目
                      </SecondaryButton>
                    </div>
                  ) : null}
                </div>
              ))}
            </div>
          )}
        </DataCard>

        <DataCard title="世界版本" description="这里展示已经通过桌面命令层创建出来的世界版本。">
          {isLoading ? (
            <EmptyState text="正在加载世界版本..." />
          ) : worldbookVersions.length === 0 ? (
            <EmptyState text="当前还没有世界版本。" />
          ) : (
            <div className="space-y-3">
              {worldbookVersions.map((worldbook) => (
                <div key={worldbook.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                  <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                    <div>
                      <div className="text-lg font-semibold text-slate-900">
                        {worldbook.worldbookName} / {worldbook.versionName} v{worldbook.versionNumber}
                      </div>
                      <div className="mt-1 text-sm text-slate-500">
                        {worldbook.projectName} / {worldbook.sourceType} / 主控角色：
                        {worldbook.playableActorName ?? "未命名"}
                      </div>
                      <div className="mt-2 text-sm leading-6 text-slate-600">
                        {worldbook.summary || "这个世界版本还没有摘要。"}
                      </div>
                    </div>
                    <div className="text-xs text-slate-400">{worldbook.updatedAt ?? "—"}</div>
                  </div>
                  <div className="mt-4 flex flex-wrap gap-4 text-xs text-slate-500">
                    <span>Project ID：{worldbook.projectId}</span>
                    <span>Worldbook ID：{worldbook.worldbookId}</span>
                    <span>已生成模块：{worldbook.moduleCount}</span>
                  </div>
                </div>
              ))}
            </div>
          )}
        </DataCard>

        <DataCard title="最近剧情节点" description="这里展示当前选中项目/分支最近写入的桌面叙事节点。">
          {narrativeNodes.length === 0 ? (
            <EmptyState text="当前没有桌面端叙事节点。" />
          ) : (
            <div className="space-y-3">
              {narrativeNodes.map((node) => (
                <div key={node.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                  <div className="flex flex-wrap items-center gap-3 text-sm">
                    <span className="font-semibold text-slate-900">#{node.id}</span>
                    <Tag tone="neutral">{node.nodeType}</Tag>
                    <span className="text-slate-500">{node.mode}</span>
                    <span className="text-slate-400">{node.createdAt ?? "—"}</span>
                  </div>
                  <div className="mt-2 text-xs text-slate-500">
                    场景：{node.currentScene ?? "—"} / 任务：{node.currentTask ?? "—"}
                  </div>
                  <div className="mt-3 whitespace-pre-wrap text-sm leading-6 text-slate-700">
                    {node.prosePreview}
                  </div>
                </div>
              ))}
            </div>
          )}
        </DataCard>
      </div>
    </section>
  );
}

function StateMachinePanel({
  projects,
  branches,
  isLoading,
}: {
  projects: ProjectSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
}) {
  const [projectId, setProjectId] = useState<number>(projects[0]?.id ?? 0);
  const [branchId, setBranchId] = useState<number | null>(null);
  const [graph, setGraph] = useState<SimulationStateGraph | null>(null);
  const [isFetching, setIsFetching] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && projectId === 0) {
      setProjectId(projects[0]?.id ?? 0);
    }
  }, [projectId, projects]);

  async function handleLoadGraph() {
    if (!projectId) {
      setMessage("请先选择项目。");
      return;
    }

    setIsFetching(true);
    setMessage(null);
    try {
      const nextGraph = await desktopApi.getSimulationStateGraph(projectId, branchId);
      setGraph(nextGraph);
      setMessage("桌面交互状态图谱已刷新。");
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "加载状态机图谱失败");
    } finally {
      setIsFetching(false);
    }
  }

  return (
    <div className="space-y-5">
      <section className="grid gap-5 xl:grid-cols-[360px_minmax(0,1fr)]">
        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">交互状态图谱</div>
          <p className="mt-2 text-sm leading-6 text-slate-600">
            这里展示桌面端正在维护的分支交互实体。现在人物、地点、任务不再只存在于 prose 里，而会被同步成可追踪的状态节点与关系边。
          </p>
          <div className="mt-5 space-y-4">
            <FormSelect
              label="项目"
              value={projectId ? projectId.toString() : ""}
              options={projects.map((project) => ({
                value: project.id.toString(),
                label: `${project.name} / ${project.genre}`,
              }))}
              onChange={(value) => {
                setProjectId(Number(value) || 0);
                setBranchId(null);
              }}
            />
            <FormSelect
              label="分支"
              value={branchId?.toString() ?? ""}
              options={[
                { value: "", label: "使用项目当前活动分支" },
                ...branches
                  .filter((branch) => branch.projectId === projectId)
                  .map((branch) => ({
                    value: branch.id.toString(),
                    label: `${branch.key} / ${branch.name}`,
                  })),
              ]}
              onChange={(value) => setBranchId(value ? Number(value) : null)}
            />
            <PrimaryButton disabled={isFetching || !projectId} onClick={() => void handleLoadGraph()}>
              {isFetching ? "正在加载..." : "读取状态图谱"}
            </PrimaryButton>
            {message ? <Notice text={message} /> : null}
          </div>
        </div>

        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">状态机思路</div>
          <div className="mt-4 space-y-3 text-sm leading-6 text-slate-600">
            <div>实体层：统一收敛为 `WORLD / ACTOR / LOCATION / TASK` 等交互节点。</div>
            <div>快照层：每次世界创建、剧情推进、分支派生都会落一条实体状态快照。</div>
            <div>关系层：角色所在地点、角色当前关注任务、地点承载任务这类边会按分支维护。</div>
            <div>分支隔离：快照派生时不仅复制叙事与记忆，也复制状态图谱，避免分支断层。</div>
          </div>
        </div>
      </section>

      <DataCard
        title="交互实体"
        description="实体图谱是后续深入状态机、任务依赖、地点控制权和人物关系演化的基础。"
      >
        {isLoading || isFetching ? (
          <EmptyState text="正在加载桌面状态图谱..." />
        ) : !graph || graph.entities.length === 0 ? (
          <EmptyState text="当前分支还没有交互实体。先创建世界观并推进剧情一轮。" />
        ) : (
          <div className="space-y-3">
            {graph.entities.map((entity) => (
              <div key={entity.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                  <div>
                    <div className="text-lg font-semibold text-slate-900">
                      {entity.name} <span className="text-sm font-normal text-slate-500">({entity.entityType})</span>
                    </div>
                    <div className="mt-1 text-sm text-slate-500">
                      Key：{entity.entityKey} / 状态：{entity.status} / 最近快照：
                      {entity.lastStateKind ?? "—"}
                    </div>
                    <div className="mt-2 text-sm leading-6 text-slate-700">
                      {entity.summary || "这个实体当前没有额外摘要。"}
                    </div>
                  </div>
                  <Tag tone="neutral">{entity.lastStateLabel || "持续追踪中"}</Tag>
                </div>
              </div>
            ))}
          </div>
        )}
      </DataCard>

      <DataCard
        title="关系边"
        description="这部分展示当前分支里最关键的动态关系，用来支撑真正可交互的剧情状态机。"
      >
        {isLoading || isFetching ? (
          <EmptyState text="正在加载关系边..." />
        ) : !graph || graph.relations.length === 0 ? (
          <EmptyState text="当前分支还没有关系边。" />
        ) : (
          <div className="space-y-3">
            {graph.relations.map((relation) => (
              <RelationCard key={relation.id} relation={relation} entities={graph.entities} />
            ))}
          </div>
        )}
      </DataCard>
    </div>
  );
}

function ModelsPanel({
  models,
  isLoading,
  reloadDashboard,
}: {
  models: ModelSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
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
      setMessage(error instanceof Error ? error.message : "保存模型失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleToggleModel(modelId: number) {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.toggleModel(modelId);
      setMessage("模型状态已切换。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "切换模型状态失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleDeleteModel(modelId: number) {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.deleteModel(modelId);
      if (draft.id === modelId) {
        setDraft(emptyModelDraft);
      }
      setMessage("模型已删除。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "删除模型失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <section className="grid gap-5 xl:grid-cols-[380px_minmax(0,1fr)]">
      <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
        <div className="flex items-center justify-between">
          <div className="text-lg font-semibold">{draft.id ? `编辑模型 #${draft.id}` : "创建模型"}</div>
          {draft.id ? (
            <button
              type="button"
              onClick={() => setDraft(emptyModelDraft)}
              className="text-sm text-cyan-700 hover:underline"
            >
              取消编辑
            </button>
          ) : null}
        </div>
        <div className="mt-5 space-y-4">
          <FormInput label="模型名称" value={draft.name} onChange={(value) => updateDraft(setDraft, "name", value)} />
          <div className="grid gap-4 md:grid-cols-2">
            <FormSelect
              label="模型类型"
              value={draft.modelType}
              options={[
                { value: "CHAT", label: "对话模型 (Chat)" },
                { value: "EMBEDDING", label: "嵌入模型 (Embedding)" },
              ]}
              onChange={(value) => updateDraft(setDraft, "modelType", value)}
            />
            <FormInput label="Provider" value={draft.provider ?? ""} onChange={(value) => updateDraft(setDraft, "provider", emptyToNull(value))} />
          </div>
          <FormInput label="API 地址" value={draft.apiUrl ?? ""} onChange={(value) => updateDraft(setDraft, "apiUrl", emptyToNull(value))} />
          <FormTextArea
            label="API Key"
            rows={4}
            value={draft.apiKey ?? ""}
            onChange={(value) => updateDraft(setDraft, "apiKey", emptyToNull(value))}
            helper="留空则不修改现有值。"
          />
          <div className="grid gap-4 md:grid-cols-2">
            <FormInput
              label="Access Key ID"
              value={draft.accessKeyId ?? ""}
              onChange={(value) => updateDraft(setDraft, "accessKeyId", emptyToNull(value))}
            />
            <FormInput
              label="Secret Access Key"
              value={draft.secretAccessKey ?? ""}
              onChange={(value) => updateDraft(setDraft, "secretAccessKey", emptyToNull(value))}
            />
          </div>
          <div className="grid gap-4 md:grid-cols-2">
            <FormInput label="认证方式" value={draft.authType ?? ""} onChange={(value) => updateDraft(setDraft, "authType", emptyToNull(value))} />
            <FormInput label="调用方式" value={draft.callMethod ?? ""} onChange={(value) => updateDraft(setDraft, "callMethod", emptyToNull(value))} />
          </div>
          <div className="grid gap-4 md:grid-cols-2">
            <FormInput label="模型版本" value={draft.modelVersion ?? ""} onChange={(value) => updateDraft(setDraft, "modelVersion", emptyToNull(value))} />
            <FormInput label="区域" value={draft.region ?? ""} onChange={(value) => updateDraft(setDraft, "region", emptyToNull(value))} />
          </div>
          <FormCheckbox
            label="保存后启用模型"
            checked={draft.isActive}
            onChange={(checked) => updateDraft(setDraft, "isActive", checked)}
          />
          <PrimaryButton disabled={isSubmitting} onClick={() => void handleSaveModel()}>
            {isSubmitting ? "正在保存..." : draft.id ? "保存修改" : "创建模型"}
          </PrimaryButton>
          {message ? <Notice text={message} /> : null}
        </div>
      </div>

      <DataCard title="模型列表" description="这里的保存、启停、删除都已经走本地 Rust 命令，不再依赖 Web。">
        {isLoading ? (
          <EmptyState text="正在加载模型..." />
        ) : models.length === 0 ? (
          <EmptyState text="当前没有模型配置。" />
        ) : (
          <div className="space-y-3">
            {models.map((model) => (
              <div key={model.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                  <div>
                    <div className="text-lg font-semibold text-slate-900">{model.name}</div>
                    <div className="mt-1 text-sm text-slate-500">
                      {model.provider || "未填写 provider"} / {model.modelType} / {model.modelVersion || "未填写版本"}
                    </div>
                    <div className="mt-2 text-xs text-slate-500">
                      API Key {model.hasApiKey ? "已保存" : "未设置"} / AK {model.hasAccessKeyId ? "已保存" : "未设置"} / SK{" "}
                      {model.hasSecretAccessKey ? "已保存" : "未设置"}
                    </div>
                  </div>
                  <div className="flex flex-wrap gap-2">
                    <Tag tone={model.isActive ? "success" : "neutral"}>{model.isActive ? "启用" : "停用"}</Tag>
                  </div>
                </div>
                <div className="mt-4 flex flex-wrap gap-3 text-xs text-slate-500">
                  <span>技能引用：{model.skillRefCount}</span>
                  <span>世界技能引用：{model.worldSkillRefCount}</span>
                  <span>更新时间：{model.updatedAt ?? "—"}</span>
                </div>
                <div className="mt-4 flex flex-wrap gap-2">
                  <SecondaryButton disabled={isSubmitting} onClick={() => loadModelIntoForm(model)}>
                    编辑
                  </SecondaryButton>
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleToggleModel(model.id)}>
                    {model.isActive ? "停用" : "启用"}
                  </SecondaryButton>
                  <DangerButton disabled={isSubmitting} onClick={() => void handleDeleteModel(model.id)}>
                    删除
                  </DangerButton>
                </div>
              </div>
            ))}
          </div>
        )}
      </DataCard>
    </section>
  );
}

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
        if (cancelled) {
          return;
        }
        setSelectedTemplate(detail);
        setTemplateDraft({
          key: detail.key,
          name: detail.name,
          scope: detail.scope,
          description: detail.description,
          category: detail.category,
          selectedModelId: detail.selectedModelId,
        });
        setVersionDraft((current) => ({
          ...current,
          templateId: detail.id,
        }));
      })
      .catch((error) => {
        if (!cancelled) {
          setMessage(error instanceof Error ? error.message : "读取技能详情失败");
        }
      })
      .finally(() => {
        if (!cancelled) {
          setIsDetailLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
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
    setVersionDraft((current) => ({
      ...current,
      templateId: detail.id,
    }));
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
      setMessage(error instanceof Error ? error.message : "创建技能模板失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleUpdateTemplate() {
    if (!selectedTemplate) {
      return;
    }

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
      setMessage("技能模板信息已保存。");
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "更新技能模板失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateVersion() {
    if (!selectedTemplate) {
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.createSkillVersion({
        ...versionDraft,
        templateId: selectedTemplate.id,
      });
      setMessage("技能版本已创建。");
      setVersionDraft({
        ...emptySkillVersionDraft,
        templateId: selectedTemplate.id,
      });
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建技能版本失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handlePublishVersion(versionId: number) {
    if (!selectedTemplate) {
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.publishSkillVersion(selectedTemplate.id, versionId);
      setMessage("技能版本已发布。");
      await reloadDashboard();
      await refreshSkillDetail(selectedTemplate.id);
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "发布技能版本失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <section className="grid gap-5 xl:grid-cols-[360px_minmax(0,1fr)]">
      <div className="space-y-5">
        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">创建平台技能</div>
          <div className="mt-5 space-y-4">
            <FormInput label="技能 Key" value={templateDraft.key} onChange={(value) => setTemplateDraft((current) => ({ ...current, key: value }))} />
            <FormInput label="名称" value={templateDraft.name} onChange={(value) => setTemplateDraft((current) => ({ ...current, name: value }))} />
            <FormSelect
              label="Scope"
              value={templateDraft.scope}
              options={scopeOptions.map((scope) => ({ value: scope, label: scope }))}
              onChange={(value) => setTemplateDraft((current) => ({ ...current, scope: value }))}
            />
            <FormInput
              label="标签"
              value={templateDraft.category ?? ""}
              onChange={(value) => setTemplateDraft((current) => ({ ...current, category: emptyToNull(value) }))}
            />
            <FormSelect
              label="绑定模型"
              value={String(templateDraft.selectedModelId ?? "")}
              options={[
                { value: "", label: "暂不绑定" },
                ...models.map((model) => ({ value: String(model.id), label: model.name })),
              ]}
              onChange={(value) =>
                setTemplateDraft((current) => ({
                  ...current,
                  selectedModelId: value ? Number(value) : null,
                }))
              }
            />
            <FormTextArea
              label="描述"
              rows={4}
              value={templateDraft.description ?? ""}
              onChange={(value) => setTemplateDraft((current) => ({ ...current, description: emptyToNull(value) }))}
            />
            <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateTemplate()}>
              {isSubmitting ? "正在创建..." : "创建模板"}
            </PrimaryButton>
          </div>
        </div>

        <DataCard title="模板列表" description="点击后可以继续管理模板信息、版本和发布状态。">
          {isLoading ? (
            <EmptyState text="正在加载技能模板..." />
          ) : skills.length === 0 ? (
            <EmptyState text="当前没有平台技能。" />
          ) : (
            <div className="space-y-3">
              {skills.map((skill) => (
                <button
                  key={skill.id}
                  type="button"
                  onClick={() => setSelectedTemplateId(skill.id)}
                  className={`w-full rounded-2xl border p-4 text-left transition ${
                    selectedTemplateId === skill.id
                      ? "border-cyan-500 bg-cyan-50"
                      : "border-slate-200 bg-slate-50 hover:border-slate-300"
                  }`}
                >
                  <div className="font-semibold text-slate-900">{skill.name}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    {skill.key} / {skill.scope}
                  </div>
                  <div className="mt-2 text-xs text-slate-500">
                    活动版本：v{skill.activeVersion ?? "—"} / 已发布：{skill.publishedVersionCount} / 模型：
                    {skill.selectedModelName ?? "未绑定"}
                  </div>
                </button>
              ))}
            </div>
          )}
        </DataCard>
      </div>

      <DataCard title="模板详情" description="这里已经接上 Rust 命令，可直接改元数据、创建版本和发布版本。">
        {message ? <Notice className="mb-4" text={message} /> : null}
        {isDetailLoading ? (
          <EmptyState text="正在加载模板详情..." />
        ) : !selectedTemplate ? (
          <EmptyState text="先在左侧选择一个技能模板。" />
        ) : (
          <div className="space-y-6">
            <section className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
              <div className="text-base font-semibold">模板元数据</div>
              <div className="mt-4 grid gap-4 md:grid-cols-2">
                <FormInput
                  label="名称"
                  value={templateDraft.name}
                  onChange={(value) => setTemplateDraft((current) => ({ ...current, name: value }))}
                />
                <FormSelect
                  label="Scope"
                  value={templateDraft.scope}
                  options={scopeOptions.map((scope) => ({ value: scope, label: scope }))}
                  onChange={(value) => setTemplateDraft((current) => ({ ...current, scope: value }))}
                />
                <FormInput
                  label="标签"
                  value={templateDraft.category ?? ""}
                  onChange={(value) => setTemplateDraft((current) => ({ ...current, category: emptyToNull(value) }))}
                />
                <FormSelect
                  label="绑定模型"
                  value={String(templateDraft.selectedModelId ?? "")}
                  options={[
                    { value: "", label: "暂不绑定" },
                    ...models.map((model) => ({ value: String(model.id), label: model.name })),
                  ]}
                  onChange={(value) =>
                    setTemplateDraft((current) => ({
                      ...current,
                      selectedModelId: value ? Number(value) : null,
                    }))
                  }
                />
                <div className="md:col-span-2">
                  <FormTextArea
                    label="描述"
                    rows={3}
                    value={templateDraft.description ?? ""}
                    onChange={(value) => setTemplateDraft((current) => ({ ...current, description: emptyToNull(value) }))}
                  />
                </div>
              </div>
              <div className="mt-4 flex flex-wrap items-center gap-3">
                <SecondaryButton disabled={isSubmitting} onClick={() => void handleUpdateTemplate()}>
                  保存模板信息
                </SecondaryButton>
                <span className="text-xs text-slate-500">当前 Key：{selectedTemplate.key}</span>
              </div>
            </section>

            <section className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
              <div className="text-base font-semibold">新增版本</div>
              <div className="mt-4 space-y-4">
                <FormTextArea
                  label="系统提示词"
                  rows={5}
                  value={versionDraft.systemPrompt ?? ""}
                  onChange={(value) => setVersionDraft((current) => ({ ...current, systemPrompt: emptyToNull(value) }))}
                />
                <FormTextArea
                  label="用户提示词"
                  rows={8}
                  value={versionDraft.userPrompt}
                  onChange={(value) => setVersionDraft((current) => ({ ...current, userPrompt: value }))}
                />
                <div className="grid gap-4 md:grid-cols-3">
                  <FormTextArea
                    label="输入参数 JSON"
                    rows={5}
                    value={versionDraft.inputParams ?? ""}
                    onChange={(value) => setVersionDraft((current) => ({ ...current, inputParams: emptyToNull(value) }))}
                  />
                  <FormTextArea
                    label="模型参数 JSON"
                    rows={5}
                    value={versionDraft.params ?? ""}
                    onChange={(value) => setVersionDraft((current) => ({ ...current, params: emptyToNull(value) }))}
                  />
                  <FormTextArea
                    label="输出结构 JSON"
                    rows={5}
                    value={versionDraft.outputSchema ?? ""}
                    onChange={(value) => setVersionDraft((current) => ({ ...current, outputSchema: emptyToNull(value) }))}
                  />
                </div>
                <div className="grid gap-4 md:grid-cols-4">
                  <FormInput
                    label="Top P"
                    value={versionDraft.topP?.toString() ?? ""}
                    onChange={(value) =>
                      setVersionDraft((current) => ({
                        ...current,
                        topP: value.trim() ? Number(value) : null,
                      }))
                    }
                  />
                  <FormCheckbox
                    label="启用 Thinking"
                    checked={versionDraft.enableThinking}
                    onChange={(checked) => setVersionDraft((current) => ({ ...current, enableThinking: checked }))}
                  />
                  <FormCheckbox
                    label="启用 Search"
                    checked={versionDraft.enableSearch}
                    onChange={(checked) => setVersionDraft((current) => ({ ...current, enableSearch: checked }))}
                  />
                  <FormCheckbox
                    label="启用 Streaming"
                    checked={versionDraft.streaming}
                    onChange={(checked) => setVersionDraft((current) => ({ ...current, streaming: checked }))}
                  />
                </div>
                <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateVersion()}>
                  创建新版本
                </PrimaryButton>
              </div>
            </section>

            <section className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
              <div className="flex items-center justify-between">
                <div className="text-base font-semibold">版本历史</div>
                <span className="text-sm text-slate-500">{selectedTemplate.versions.length} 个版本</span>
              </div>
              <div className="mt-4 space-y-4">
                {selectedTemplate.versions.length === 0 ? (
                  <EmptyState text="当前模板还没有版本。" />
                ) : (
                  selectedTemplate.versions.map((version) => (
                    <div key={version.id} className="rounded-2xl border border-slate-200 bg-white p-4">
                      <div className="flex flex-wrap items-center gap-3">
                        <div className="font-semibold text-slate-900">v{version.version}</div>
                        <Tag tone={version.isPublished ? "success" : "neutral"}>
                          {version.isPublished ? "当前发布" : "未发布"}
                        </Tag>
                        <span className="text-xs text-slate-400">{version.updatedAt ?? "—"}</span>
                      </div>
                      <div className="mt-3 grid gap-3 md:grid-cols-2">
                        <pre className="whitespace-pre-wrap rounded-xl bg-slate-50 p-3 text-xs text-slate-700">
                          {version.systemPrompt || "无系统提示词"}
                        </pre>
                        <pre className="whitespace-pre-wrap rounded-xl bg-slate-50 p-3 text-xs text-slate-700">
                          {version.userPrompt}
                        </pre>
                      </div>
                      {!version.isPublished ? (
                        <div className="mt-3">
                          <SecondaryButton disabled={isSubmitting} onClick={() => void handlePublishVersion(version.id)}>
                            发布该版本
                          </SecondaryButton>
                        </div>
                      ) : null}
                    </div>
                  ))
                )}
              </div>
            </section>
          </div>
        )}
      </DataCard>
    </section>
  );
}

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
  const [message, setMessage] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    if (worldbookVersions.length > 0 && generateDraft.worldbookVersionId === 0) {
      setGenerateDraft((current) => ({
        ...current,
        worldbookVersionId: worldbookVersions[0]?.id ?? 0,
      }));
    }
  }, [generateDraft.worldbookVersionId, worldbookVersions]);

  async function loadModuleDetail(moduleId: number) {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.getWorldSkillModuleDetail(moduleId);
      setSelectedModule(detail);
      setVersionDraft((current) => ({
        ...emptyWorldSkillVersionDraft,
        moduleId: detail.id,
        selectedModelId: detail.versions[0]?.selectedModelId ?? null,
        systemPrompt: detail.versions[0]?.systemPrompt ?? null,
      }));
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "读取世界技能详情失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleGenerateModule() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.generateWorldSkillModule(generateDraft);
      setSelectedModule(detail);
      setVersionDraft((current) => ({
        ...emptyWorldSkillVersionDraft,
        moduleId: detail.id,
        selectedModelId: detail.versions[0]?.selectedModelId ?? null,
        systemPrompt: detail.versions[0]?.systemPrompt ?? null,
      }));
      setMessage("世界技能模块已生成，并自动发布到当前世界版本。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "生成世界技能模块失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCreateVersion() {
    if (!selectedModule) {
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.createWorldSkillVersion({
        ...versionDraft,
        moduleId: selectedModule.id,
      });
      setSelectedModule(detail);
      setVersionDraft((current) => ({
        ...emptyWorldSkillVersionDraft,
        moduleId: detail.id,
        selectedModelId: current.selectedModelId,
      }));
      setMessage("世界技能新版本已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建世界技能版本失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handlePublishVersion(versionId: number) {
    if (!selectedModule) {
      return;
    }

    setIsSubmitting(true);
    setMessage(null);
    try {
      const detail = await desktopApi.publishWorldSkillVersion(selectedModule.id, versionId);
      setSelectedModule(detail);
      setMessage("世界技能版本已发布。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "发布世界技能版本失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <section className="grid gap-5 xl:grid-cols-[420px_minmax(0,1fr)]">
      <div className="space-y-5">
        <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">生成世界技能模块</div>
          <p className="mt-2 text-sm leading-6 text-slate-600">
            这一步已经迁到 Rust 命令层。当前先按桌面 fallback 草稿生成，同时保留元技能来源和发布版本信息。
          </p>
          <div className="mt-5 space-y-4">
            <FormSelect
              label="世界版本"
              value={generateDraft.worldbookVersionId ? generateDraft.worldbookVersionId.toString() : ""}
              options={worldbookVersions.map((worldbook) => ({
                value: worldbook.id.toString(),
                label: `${worldbook.projectName} / ${worldbook.worldbookName} v${worldbook.versionNumber}`,
              }))}
              onChange={(value) =>
                setGenerateDraft((current) => ({
                  ...current,
                  worldbookVersionId: Number(value) || 0,
                }))
              }
            />
            <FormSelect
              label="模块 Key"
              value={generateDraft.moduleKey}
              options={worldSkillModuleOptions.map((moduleKey) => ({
                value: moduleKey,
                label: moduleKey,
              }))}
              onChange={(value) => setGenerateDraft((current) => ({ ...current, moduleKey: value }))}
            />
            <FormCheckbox
              label="即使已有已发布版本也强制再生成一次"
              checked={generateDraft.force}
              onChange={(checked) => setGenerateDraft((current) => ({ ...current, force: checked }))}
            />
            <PrimaryButton
              disabled={isSubmitting || worldbookVersions.length === 0 || generateDraft.worldbookVersionId === 0}
              onClick={() => void handleGenerateModule()}
            >
              {isSubmitting ? "正在生成..." : "生成并发布模块"}
            </PrimaryButton>
            {worldbookVersions.length === 0 ? <Notice text="请先在项目页创建世界观，然后才能生成世界技能模块。" /> : null}
            {message ? <Notice text={message} /> : null}
          </div>
        </section>

        <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">人工建版</div>
          <p className="mt-2 text-sm leading-6 text-slate-600">
            选择右侧某个模块后，可以直接在桌面端新增人工版本，再决定是否发布为活动版本。
          </p>
          {!selectedModule ? (
            <div className="mt-5">
              <EmptyState text="先从右侧列表点开一个模块详情。" />
            </div>
          ) : (
            <div className="mt-5 space-y-4">
              <div className="rounded-2xl border border-slate-200 bg-slate-50 px-4 py-3 text-sm text-slate-700">
                当前模块：{selectedModule.moduleKey} / {selectedModule.worldbookName ?? "未知世界"} / 活动版本：
                {selectedModule.activeVersion ?? "—"}
              </div>
              <FormSelect
                label="绑定模型"
                value={versionDraft.selectedModelId?.toString() ?? ""}
                options={[
                  { value: "", label: "不绑定，沿用 fallback / 后续补模型" },
                  ...models.map((model) => ({
                    value: model.id.toString(),
                    label: `${model.name} / ${model.modelType}`,
                  })),
                ]}
                onChange={(value) =>
                  setVersionDraft((current) => ({
                    ...current,
                    selectedModelId: value ? Number(value) : null,
                  }))
                }
              />
              <FormTextArea
                label="系统提示词"
                rows={5}
                value={versionDraft.systemPrompt ?? ""}
                onChange={(value) =>
                  setVersionDraft((current) => ({ ...current, systemPrompt: emptyToNull(value) }))
                }
              />
              <FormTextArea
                label="用户提示词"
                rows={8}
                value={versionDraft.userPrompt}
                onChange={(value) => setVersionDraft((current) => ({ ...current, userPrompt: value }))}
              />
              <div className="grid gap-4 md:grid-cols-3">
                <FormTextArea
                  label="输入参数 JSON"
                  rows={5}
                  value={versionDraft.inputParams ?? ""}
                  onChange={(value) =>
                    setVersionDraft((current) => ({ ...current, inputParams: emptyToNull(value) }))
                  }
                />
                <FormTextArea
                  label="模型参数 JSON"
                  rows={5}
                  value={versionDraft.params ?? ""}
                  onChange={(value) =>
                    setVersionDraft((current) => ({ ...current, params: emptyToNull(value) }))
                  }
                />
                <FormTextArea
                  label="输出结构 JSON"
                  rows={5}
                  value={versionDraft.outputSchema ?? ""}
                  onChange={(value) =>
                    setVersionDraft((current) => ({ ...current, outputSchema: emptyToNull(value) }))
                  }
                />
              </div>
              <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateVersion()}>
                {isSubmitting ? "正在创建..." : "创建人工版本"}
              </PrimaryButton>
            </div>
          )}
        </section>
      </div>

      <div className="space-y-5">
        <DataCard title="模块列表" description="点击某个模块即可读取版本详情、生成来源和发布状态。">
          {isLoading ? (
            <EmptyState text="正在加载世界技能模块..." />
          ) : worldSkills.length === 0 ? (
            <EmptyState text="当前没有世界技能模块。" />
          ) : (
            <div className="space-y-3">
              {worldSkills.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => void loadModuleDetail(item.id)}
                  className="w-full rounded-2xl border border-slate-200 bg-slate-50 p-4 text-left transition hover:border-cyan-300 hover:bg-cyan-50/40"
                >
                  <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                    <div>
                      <div className="text-lg font-semibold text-slate-900">{item.moduleKey}</div>
                      <div className="mt-1 text-sm text-slate-500">
                        {item.worldbookVersionName
                          ? `${item.worldbookName ?? "未知世界"} / ${item.worldbookVersionName} v${item.worldbookVersionNumber ?? 0}`
                          : "未绑定世界版本"}
                      </div>
                      <div className="mt-2 text-sm leading-6 text-slate-600">
                        包状态：{item.packStatus} / 模块状态：{item.moduleStatus} / 来源：
                        {item.generatedFromMetaSkillKey ?? "人工"}
                      </div>
                    </div>
                    <div className="text-xs text-slate-400">{item.updatedAt ?? "—"}</div>
                  </div>
                  <div className="mt-4 flex flex-wrap gap-4 text-xs text-slate-500">
                    <span>活动版本：{item.activeVersion ?? "—"}</span>
                    <span>模型：{item.selectedModelName ?? "未绑定"}</span>
                    <span>Pack ID：{item.packId}</span>
                  </div>
                </button>
              ))}
            </div>
          )}
        </DataCard>

        <DataCard title="版本详情" description="已发布版本会直接成为桌面运行链路的当前活动技能版本。">
          {!selectedModule ? (
            <EmptyState text="当前还没有选中的模块。" />
          ) : (
            <div className="space-y-4">
              <div className="rounded-2xl border border-slate-200 bg-slate-50 p-4 text-sm text-slate-700">
                <div>模块：{selectedModule.moduleKey}</div>
                <div className="mt-2">
                  世界：{selectedModule.worldbookName ?? "未知世界"} / {selectedModule.worldbookVersionName ?? "未命名"} v
                  {selectedModule.worldbookVersionNumber ?? 0}
                </div>
                <div className="mt-2">
                  状态：{selectedModule.packStatus} / {selectedModule.moduleStatus} / 活动版本：
                  {selectedModule.activeVersion ?? "—"}
                </div>
              </div>

              {selectedModule.versions.length === 0 ? (
                <EmptyState text="当前模块还没有版本。" />
              ) : (
                selectedModule.versions.map((version) => (
                  <div key={version.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                    <div className="flex flex-wrap items-center gap-3">
                      <div className="font-semibold text-slate-900">v{version.version}</div>
                      <Tag tone={version.isPublished ? "success" : "neutral"}>
                        {version.isPublished ? "当前发布" : "未发布"}
                      </Tag>
                      <span className="text-xs text-slate-400">{version.updatedAt ?? "—"}</span>
                    </div>
                    <div className="mt-2 text-xs text-slate-500">
                      模型：{version.selectedModelName ?? "未绑定"} / 来源：
                      {version.generatedFromMetaSkillKey
                        ? `${version.generatedFromMetaSkillKey} v${version.generatedFromMetaSkillVersion ?? "?"}`
                        : "人工版本"}
                    </div>
                    {version.generationError ? (
                      <div className="mt-3 rounded-xl border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-700">
                        生成备注：{version.generationError}
                      </div>
                    ) : null}
                    <div className="mt-3 grid gap-3 md:grid-cols-2">
                      <pre className="whitespace-pre-wrap rounded-xl bg-white p-3 text-xs text-slate-700">
                        {version.systemPrompt || "无系统提示词"}
                      </pre>
                      <pre className="whitespace-pre-wrap rounded-xl bg-white p-3 text-xs text-slate-700">
                        {version.userPrompt}
                      </pre>
                    </div>
                    {!version.isPublished ? (
                      <div className="mt-3">
                        <SecondaryButton disabled={isSubmitting} onClick={() => void handlePublishVersion(version.id)}>
                          发布该版本
                        </SecondaryButton>
                      </div>
                    ) : null}
                  </div>
                ))
              )}
            </div>
          )}
        </DataCard>
      </div>
    </section>
  );
}

function RuntimePanel({
  runtimeLogs,
  asyncTasks,
  isLoading,
  reloadDashboard,
}: {
  runtimeLogs: RuntimeLogSummary[];
  asyncTasks: AsyncTaskSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  async function handleProcessTasks() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      const processed = await desktopApi.processAsyncTasks(20);
      setMessage(`本轮处理了 ${processed} 个本地任务。`);
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "处理本地任务失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div className="space-y-5">
      <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
        <div className="flex flex-col gap-3 xl:flex-row xl:items-center xl:justify-between">
          <div>
            <div className="text-lg font-semibold">本地任务执行器</div>
            <p className="mt-2 text-sm leading-6 text-slate-600">
              记忆压缩已经改成 `AsyncTask` 入队。这里可以手动触发桌面进程消费待处理任务。
            </p>
          </div>
          <PrimaryButton disabled={isSubmitting} onClick={() => void handleProcessTasks()}>
            {isSubmitting ? "正在处理..." : "处理待执行任务"}
          </PrimaryButton>
        </div>
        {message ? <div className="mt-4"><Notice text={message} /></div> : null}
      </section>

      <DataPanel
        title="运行日志"
        description="桌面端继续沿用 LlmCallLog，本轮已补 branchId 字段和本地命令查询入口。"
        isLoading={isLoading}
        emptyText="当前没有运行日志。"
        headers={["时间", "模型", "技能", "延迟", "Tokens", "错误"]}
        rows={runtimeLogs.map((log) => [
          log.createdAt ?? "—",
          log.modelName,
          `${log.skillKey ?? "未知"} v${log.skillVersion ?? "?"}`,
          log.latencyMs ? `${log.latencyMs} ms` : "—",
          `${log.inputTokens ?? 0} / ${log.outputTokens ?? 0}`,
          log.errorType ? `${log.errorType}: ${log.errorMessage ?? ""}` : "正常",
        ])}
      />

      <DataPanel
        title="本地任务队列"
        description="BullMQ/Redis 已从主方案中移除，桌面端改为本地 AsyncTask 表和进程内 worker。"
        isLoading={isLoading}
        emptyText="当前没有异步任务。"
        headers={["任务类型", "状态", "Project/Branch", "重试", "幂等键", "最后错误"]}
        rows={asyncTasks.map((task) => [
          task.taskType,
          task.status,
          `${task.projectId ?? "—"} / ${task.branchId ?? "—"}`,
          task.retryCount.toString(),
          task.dedupeKey,
          task.lastError ?? "—",
        ])}
      />
    </div>
  );
}

function EvalPanel({
  evalRuns,
  projects,
  branches,
  isLoading,
  reloadDashboard,
}: {
  evalRuns: EvalRunSummary[];
  projects: ProjectSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [draft, setDraft] = useState<RunProjectEvalInput>(emptyEvalDraft);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && draft.projectId === 0) {
      setDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [draft.projectId, projects]);

  async function handleRunEval() {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.runProjectEval(draft);
      setMessage("桌面回归验收已执行。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "执行 Eval 失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div className="space-y-5">
      <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
        <div className="text-lg font-semibold">执行桌面回归</div>
        <p className="mt-2 text-sm leading-6 text-slate-600">
          这轮已经补了桌面端本地 Eval 执行。当前会检查世界观、主控角色、分支叙事节点和活动任务这几项基础回归。
        </p>
        <div className="mt-5 grid gap-4 md:grid-cols-2">
          <FormSelect
            label="项目"
            value={draft.projectId ? draft.projectId.toString() : ""}
            options={projects.map((project) => ({
              value: project.id.toString(),
              label: `${project.name} / ${project.genre}`,
            }))}
            onChange={(value) =>
              setDraft((current) => ({ ...current, projectId: Number(value) || 0, branchId: null }))
            }
          />
          <FormSelect
            label="分支"
            value={draft.branchId?.toString() ?? ""}
            options={[
              { value: "", label: "使用项目当前活动分支" },
              ...branches
                .filter((branch) => branch.projectId === draft.projectId)
                .map((branch) => ({
                  value: branch.id.toString(),
                  label: `${branch.key} / ${branch.name}`,
                })),
            ]}
            onChange={(value) =>
              setDraft((current) => ({ ...current, branchId: value ? Number(value) : null }))
            }
          />
        </div>
        <div className="mt-4">
          <PrimaryButton disabled={isSubmitting || projects.length === 0 || draft.projectId === 0} onClick={() => void handleRunEval()}>
            {isSubmitting ? "正在执行..." : "执行回归验收"}
          </PrimaryButton>
        </div>
        {message ? <div className="mt-4"><Notice text={message} /></div> : null}
      </section>

      <DataPanel
        title="Eval 回归验收"
        description="这里展示已经落库的桌面 Eval 运行记录。"
        isLoading={isLoading}
        emptyText="当前没有 Eval 运行记录。"
        headers={["评测集", "目标", "通过", "总数", "状态", "时间"]}
        rows={evalRuns.map((run) => [
          run.suiteName,
          `${run.targetType} / ${run.targetKey}`,
          run.passedCases.toString(),
          run.totalCases.toString(),
          run.status,
          run.createdAt ?? "—",
        ])}
      />
    </div>
  );
}

function BranchesPanel({
  branches,
  snapshots,
  projects,
  isLoading,
  reloadDashboard,
}: {
  branches: BranchSummary[];
  snapshots: SnapshotSummary[];
  projects: ProjectSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [snapshotDraft, setSnapshotDraft] = useState<CreateSnapshotInput>(emptySnapshotDraft);
  const [branchDraft, setBranchDraft] = useState<CreateBranchFromSnapshotInput>(emptyBranchFromSnapshotDraft);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && snapshotDraft.projectId === 0) {
      setSnapshotDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [projects, snapshotDraft.projectId]);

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
      setMessage("剧情快照已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建剧情快照失败");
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
      setMessage("派生分支已创建，并复制了分支状态与记忆基线。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建派生分支失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleSwitchBranch(projectId: number, branchId: number) {
    setIsSubmitting(true);
    setMessage(null);
    try {
      await desktopApi.switchActiveBranch(projectId, branchId);
      setMessage("项目活动分支已切换。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "切换活动分支失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div className="space-y-5">
      <section className="grid gap-5 xl:grid-cols-[380px_380px_minmax(0,1fr)]">
        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">创建剧情快照</div>
          <div className="mt-5 space-y-4">
            <FormSelect
              label="项目"
              value={snapshotDraft.projectId ? snapshotDraft.projectId.toString() : ""}
              options={projects.map((project) => ({
                value: project.id.toString(),
                label: `${project.name} / ${project.genre}`,
              }))}
              onChange={(value) =>
                setSnapshotDraft((current) => ({ ...current, projectId: Number(value) || 0, branchId: null }))
              }
            />
            <FormSelect
              label="分支"
              value={snapshotDraft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "使用项目当前活动分支" },
                ...branches
                  .filter((branch) => branch.projectId === snapshotDraft.projectId)
                  .map((branch) => ({
                    value: branch.id.toString(),
                    label: `${branch.key} / ${branch.name}`,
                  })),
              ]}
              onChange={(value) =>
                setSnapshotDraft((current) => ({ ...current, branchId: value ? Number(value) : null }))
              }
            />
            <FormInput
              label="快照标题"
              value={snapshotDraft.title}
              onChange={(value) => setSnapshotDraft((current) => ({ ...current, title: value }))}
            />
            <FormTextArea
              label="描述"
              rows={4}
              value={snapshotDraft.description ?? ""}
              onChange={(value) =>
                setSnapshotDraft((current) => ({ ...current, description: emptyToNull(value) }))
              }
            />
            <PrimaryButton disabled={isSubmitting || snapshotDraft.projectId === 0} onClick={() => void handleCreateSnapshot()}>
              {isSubmitting ? "正在创建..." : "创建快照"}
            </PrimaryButton>
          </div>
        </div>

        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">从快照派生分支</div>
          <div className="mt-5 space-y-4">
            <FormSelect
              label="源快照"
              value={branchDraft.snapshotId ? branchDraft.snapshotId.toString() : ""}
              options={snapshots.map((snapshot) => ({
                value: snapshot.id.toString(),
                label: `#${snapshot.id} / ${snapshot.title}`,
              }))}
              onChange={(value) =>
                setBranchDraft((current) => ({ ...current, snapshotId: Number(value) || 0 }))
              }
            />
            <FormInput
              label="新分支 Key"
              value={branchDraft.key}
              onChange={(value) => setBranchDraft((current) => ({ ...current, key: value }))}
            />
            <FormInput
              label="新分支名称"
              value={branchDraft.name}
              onChange={(value) => setBranchDraft((current) => ({ ...current, name: value }))}
            />
            <PrimaryButton disabled={isSubmitting || branchDraft.snapshotId === 0} onClick={() => void handleCreateBranch()}>
              {isSubmitting ? "正在派生..." : "派生新分支"}
            </PrimaryButton>
          </div>
        </div>

        <div className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
          <div className="text-lg font-semibold">快照列表</div>
          <div className="mt-4 space-y-3">
            {snapshots.length === 0 ? (
              <EmptyState text="当前没有剧情快照。" />
            ) : (
              snapshots.map((snapshot) => (
                <div key={snapshot.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                  <div className="font-semibold text-slate-900">{snapshot.title}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    项目：{snapshot.projectId} / 分支：{snapshot.branchId} / 节点：{snapshot.sourceNodeId ?? "—"}
                  </div>
                  <div className="mt-2 text-sm leading-6 text-slate-600">
                    {snapshot.description || "这个快照没有补充说明。"}
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
      </section>

      {message ? <Notice text={message} /> : null}

      <DataCard title="剧情分支" description="现在已经可以创建快照、派生分支并切换项目活动分支。">
        {isLoading ? (
          <EmptyState text="正在加载剧情分支..." />
        ) : branches.length === 0 ? (
          <EmptyState text="当前没有剧情分支。" />
        ) : (
          <div className="space-y-3">
            {branches.map((branch) => (
              <div key={branch.id} className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
                <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
                  <div>
                    <div className="text-lg font-semibold text-slate-900">
                      {branch.key} / {branch.name}
                    </div>
                    <div className="mt-1 text-sm text-slate-500">
                      项目：{branch.projectId} / 源快照：{branch.sourceSnapshotId ?? "—"} / 头节点：
                      {branch.headNodeId ?? "—"}
                    </div>
                  </div>
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleSwitchBranch(branch.projectId, branch.id)}>
                    切到该分支
                  </SecondaryButton>
                </div>
              </div>
            ))}
          </div>
        )}
      </DataCard>
    </div>
  );
}

function SettingsPanel({
  systemState,
  settingsDraft,
  isSaving,
  onChange,
  onSave,
}: {
  systemState: SystemState | null;
  settingsDraft: AppSettings | null;
  isSaving: boolean;
  onChange: (value: AppSettings | null) => void;
  onSave: () => void;
}) {
  return (
    <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
      <div className="flex flex-col gap-3 xl:flex-row xl:items-end xl:justify-between">
        <div>
          <div className="text-lg font-semibold">桌面设置</div>
          <p className="mt-2 max-w-3xl text-sm leading-6 text-slate-600">
            这些路径由 Rust 命令层直接读取。保存后会立刻更新桌面状态；如果你切换数据库路径，建议重启应用。
          </p>
        </div>
        <PrimaryButton disabled={!settingsDraft || isSaving} onClick={onSave}>
          {isSaving ? "正在保存..." : "保存设置"}
        </PrimaryButton>
      </div>

      <div className="mt-6 grid gap-4">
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
          label="首次启动时自动复制仓库里的遗留数据库"
          checked={settingsDraft?.copyLegacyDataOnFirstRun ?? false}
          onChange={(checked) =>
            onChange(
              settingsDraft ? { ...settingsDraft, copyLegacyDataOnFirstRun: checked } : null,
            )
          }
        />
        <div className="rounded-2xl border border-dashed border-slate-200 bg-slate-50 px-4 py-4 text-sm text-slate-600">
          当前应用数据目录：{systemState?.appDataDir ?? "未初始化"}
        </div>
      </div>
    </section>
  );
}

function StatusLine({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-2xl border border-slate-200 bg-slate-50 px-4 py-3">
      <div className="text-xs uppercase tracking-[0.18em] text-slate-400">{label}</div>
      <div className="mt-2 break-all text-sm text-slate-700">{value}</div>
    </div>
  );
}

function DataCard({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: ReactNode;
}) {
  return (
    <section className="rounded-[26px] border border-white/70 bg-white/90 p-6 shadow-sm">
      <div className="flex flex-col gap-2">
        <div className="text-lg font-semibold">{title}</div>
        <p className="text-sm leading-6 text-slate-600">{description}</p>
      </div>
      <div className="mt-6">{children}</div>
    </section>
  );
}

function FormInput({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className="space-y-2">
      <div className="text-sm font-medium text-slate-700">{label}</div>
      <input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="w-full rounded-2xl border border-slate-200 bg-white px-4 py-3 text-sm outline-none transition focus:border-cyan-400"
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
    <label className="space-y-2">
      <div className="text-sm font-medium text-slate-700">{label}</div>
      <textarea
        rows={rows}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="w-full rounded-2xl border border-slate-200 bg-white px-4 py-3 text-sm outline-none transition focus:border-cyan-400"
      />
      {helper ? <div className="text-xs text-slate-500">{helper}</div> : null}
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
    <label className="space-y-2">
      <div className="text-sm font-medium text-slate-700">{label}</div>
      <select
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="w-full rounded-2xl border border-slate-200 bg-white px-4 py-3 text-sm outline-none transition focus:border-cyan-400"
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

function FormCheckbox({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="flex items-center gap-3 rounded-2xl border border-slate-200 bg-slate-50 px-4 py-3 text-sm text-slate-700">
      <input type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} />
      {label}
    </label>
  );
}

function PrimaryButton({
  children,
  disabled,
  onClick,
}: {
  children: ReactNode;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-2xl bg-slate-950 px-5 py-3 text-sm font-medium text-white transition hover:bg-slate-800 disabled:cursor-not-allowed disabled:bg-slate-400"
    >
      {children}
    </button>
  );
}

function SecondaryButton({
  children,
  disabled,
  onClick,
}: {
  children: ReactNode;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-2xl border border-slate-200 bg-white px-4 py-2 text-sm text-slate-700 transition hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-60"
    >
      {children}
    </button>
  );
}

function DangerButton({
  children,
  disabled,
  onClick,
}: {
  children: ReactNode;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="rounded-2xl border border-rose-200 bg-rose-50 px-4 py-2 text-sm text-rose-700 transition hover:bg-rose-100 disabled:cursor-not-allowed disabled:opacity-60"
    >
      {children}
    </button>
  );
}

function Tag({ children, tone }: { children: ReactNode; tone: "success" | "neutral" }) {
  const className =
    tone === "success" ? "bg-emerald-100 text-emerald-700" : "bg-slate-200 text-slate-600";
  return <span className={`rounded-full px-2 py-1 text-xs ${className}`}>{children}</span>;
}

function RelationCard({
  relation,
  entities,
}: {
  relation: InteractiveRelation;
  entities: InteractiveEntitySummary[];
}) {
  const fromEntity = entities.find((entity) => entity.id === relation.fromEntityId);
  const toEntity = entities.find((entity) => entity.id === relation.toEntityId);

  return (
    <div className="rounded-2xl border border-slate-200 bg-slate-50 p-4">
      <div className="flex flex-col gap-3 xl:flex-row xl:items-start xl:justify-between">
        <div>
          <div className="text-base font-semibold text-slate-900">
            {fromEntity?.name || `#${relation.fromEntityId}`} → {toEntity?.name || `#${relation.toEntityId}`}
          </div>
          <div className="mt-1 text-sm text-slate-500">
            关系：{relation.relationType} / 状态：{relation.status}
          </div>
          <div className="mt-2 whitespace-pre-wrap text-sm leading-6 text-slate-700">
            {JSON.stringify(relation.payload, null, 2)}
          </div>
        </div>
      </div>
    </div>
  );
}

function Notice({ text, className }: { text: string; className?: string }) {
  return (
    <div className={`rounded-2xl border border-sky-200 bg-sky-50 px-4 py-3 text-sm text-sky-700 ${className ?? ""}`}>
      {text}
    </div>
  );
}

function EmptyState({ text }: { text: string }) {
  return (
    <div className="rounded-2xl border border-dashed border-slate-200 px-4 py-10 text-center text-sm text-slate-500">
      {text}
    </div>
  );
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
    <DataCard title={title} description={description}>
      {isLoading ? (
        <EmptyState text="正在从本地 SQLite 与 Rust 命令层加载数据..." />
      ) : rows.length === 0 ? (
        <EmptyState text={emptyText} />
      ) : (
        <div className="overflow-hidden rounded-2xl border border-slate-200">
          <div
            className="grid bg-slate-50 text-xs uppercase tracking-[0.16em] text-slate-500"
            style={{ gridTemplateColumns: `repeat(${headers.length}, minmax(0, 1fr))` }}
          >
            {headers.map((header) => (
              <div key={header} className="px-4 py-3">
                {header}
              </div>
            ))}
          </div>
          <div>
            {rows.map((row, rowIndex) => (
              <div
                key={`${title}-${rowIndex}`}
                className="grid border-t border-slate-100 text-sm text-slate-700"
                style={{ gridTemplateColumns: `repeat(${headers.length}, minmax(0, 1fr))` }}
              >
                {row.map((cell, cellIndex) => (
                  <div key={`${title}-${rowIndex}-${cellIndex}`} className="whitespace-pre-wrap px-4 py-4 leading-6">
                    {cell}
                  </div>
                ))}
              </div>
            ))}
          </div>
        </div>
      )}
    </DataCard>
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
