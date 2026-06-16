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

// ─── Navigation Structure ───

const navSections: Array<{
  key: SectionKey;
  label: string;
  icon: string;
  group: "main" | "config" | "system";
}> = [
  { key: "chat", label: "剧情", icon: "💬", group: "main" },
  { key: "projects", label: "世界", icon: "🌍", group: "main" },
  { key: "stateMachine", label: "状态", icon: "⚙️", group: "main" },
  { key: "branches", label: "分支", icon: "🌿", group: "main" },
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

// ─── App Data ───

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

// ─── Draft Defaults ───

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

// ─── Root App ───

export function App() {
  const [activeSection, setActiveSection] = useState<SectionKey>("chat");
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

  const mainGroup = navSections.filter((s) => s.group === "main");
  const configGroup = navSections.filter((s) => s.group === "config");
  const systemGroup = navSections.filter((s) => s.group === "system");

  return (
    <div className="flex h-screen overflow-hidden bg-gradient-to-br from-slate-50 via-white to-slate-100 text-slate-900">
      {/* ─── Sidebar ─── */}
      <aside className="flex h-full w-[220px] shrink-0 flex-col border-r border-slate-200/80 bg-white/80 backdrop-blur-sm">
        <div className="flex h-16 items-center gap-3 border-b border-slate-100 px-5">
          <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-500 to-cyan-500 text-sm font-bold text-white shadow-sm">
            GS
          </div>
          <div>
            <div className="text-sm font-semibold text-slate-900">通用模拟器</div>
            <div className="text-[11px] text-slate-400">Skill-Driven Desktop</div>
          </div>
        </div>

        <nav className="flex-1 overflow-y-auto px-3 py-4">
          <NavGroup label="核心" items={mainGroup} active={activeSection} onSelect={setActiveSection} />
          <NavGroup label="配置" items={configGroup} active={activeSection} onSelect={setActiveSection} />
          <NavGroup label="系统" items={systemGroup} active={activeSection} onSelect={setActiveSection} />
        </nav>

        <div className="border-t border-slate-100 px-4 py-3">
          <button
            type="button"
            disabled={isLoading}
            onClick={() => void loadDashboard()}
            className="w-full rounded-lg bg-slate-100 px-3 py-2 text-xs font-medium text-slate-600 transition hover:bg-slate-200 disabled:opacity-50"
          >
            {isLoading ? "加载中..." : "刷新数据"}
          </button>
        </div>
      </aside>

      {/* ─── Main Content ─── */}
      <main className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-[1400px] px-6 py-6">
          {errorMessage ? (
            <div className="mb-4 rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-700">
              {errorMessage}
            </div>
          ) : null}

          {activeSection === "chat" ? (
            <ChatPanel
              projects={data.projects}
              worldbookVersions={data.worldbookVersions}
              branches={data.branches}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
              onNavigate={setActiveSection}
            />
          ) : null}
          {activeSection === "projects" ? (
            <ProjectsPanel
              projects={data.projects}
              worldbookVersions={data.worldbookVersions}
              branches={data.branches}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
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
          {activeSection === "models" ? (
            <ModelsPanel models={data.models} isLoading={isLoading} reloadDashboard={loadDashboard} />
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
              asyncTasks={data.asyncTasks}
              isLoading={isLoading}
              reloadDashboard={loadDashboard}
            />
          ) : null}
          {activeSection === "evals" ? (
            <EvalPanel
              evalRuns={data.evalRuns}
              projects={data.projects}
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
            />
          ) : null}
        </div>
      </main>
    </div>
  );
}

// ─── Navigation Group ───

function NavGroup({
  label,
  items,
  active,
  onSelect,
}: {
  label: string;
  items: typeof navSections;
  active: SectionKey;
  onSelect: (key: SectionKey) => void;
}) {
  return (
    <div className="mb-5">
      <div className="mb-2 px-2 text-[10px] font-semibold uppercase tracking-widest text-slate-400">{label}</div>
      <div className="space-y-0.5">
        {items.map((item) => (
          <button
            key={item.key}
            type="button"
            onClick={() => onSelect(item.key)}
            className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition ${
              item.key === active
                ? "bg-indigo-50 font-medium text-indigo-700"
                : "text-slate-600 hover:bg-slate-50 hover:text-slate-900"
            }`}
          >
            <span className="text-base">{item.icon}</span>
            <span>{item.label}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

// ─── Chat / Narrative Panel ───

function ChatPanel({
  projects,
  worldbookVersions,
  branches,
  isLoading,
  reloadDashboard,
  onNavigate,
}: {
  projects: ProjectSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
  onNavigate: (section: SectionKey) => void;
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
      setMessage("剧情已推进");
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
    <div>
      <PageHeader title="剧情对话" description="在这里推进世界的叙事时间线。选择动作或自由输入来推动剧情发展。" />

      {!canEnterNarrative ? (
        <div className="mt-6 rounded-2xl border border-dashed border-slate-300 bg-white p-10 text-center">
          <div className="mx-auto max-w-md">
            <div className="text-4xl">🌟</div>
            <h3 className="mt-4 text-lg font-semibold text-slate-900">开始你的第一个故事</h3>
            <p className="mt-2 text-sm leading-6 text-slate-500">
              {projects.length === 0
                ? "你需要先创建一个项目和世界观，然后就可以开始推进剧情了。"
                : "当前项目还没有世界观。去「世界」页面创建世界观后即可开始。"}
            </p>
            <div className="mt-6">
              <PrimaryButton onClick={() => onNavigate("projects")}>
                {projects.length === 0 ? "创建项目与世界" : "去创建世界观"}
              </PrimaryButton>
            </div>
          </div>
        </div>
      ) : (
        <div className="mt-6 grid gap-6 xl:grid-cols-[320px_minmax(0,1fr)]">
          {/* Left: Context & Controls */}
          <div className="space-y-4">
            <Card>
              <CardLabel>当前舞台</CardLabel>
              <div className="mt-3 space-y-3">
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
                    { value: "", label: "当前活动分支" },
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
              </div>
            </Card>

            <Card>
              <CardLabel>推进模式</CardLabel>
              <div className="mt-3 grid grid-cols-2 gap-2">
                <ModeButton
                  active={narrativeDraft.mode === "CHOICE"}
                  onClick={() => setNarrativeDraft((current) => ({ ...current, mode: "CHOICE" }))}
                >
                  选项推进
                </ModeButton>
                <ModeButton
                  active={narrativeDraft.mode === "DIALOGUE"}
                  onClick={() => setNarrativeDraft((current) => ({ ...current, mode: "DIALOGUE" }))}
                >
                  自由输入
                </ModeButton>
              </div>
            </Card>

            <Card className="bg-gradient-to-br from-slate-50 to-indigo-50/30">
              <CardLabel>世界信息</CardLabel>
              <div className="mt-3 space-y-2 text-sm">
                <InfoRow label="项目" value={selectedProject?.name ?? "—"} />
                <InfoRow
                  label="世界"
                  value={
                    selectedWorldbook
                      ? `${selectedWorldbook.worldbookName} v${selectedWorldbook.versionNumber}`
                      : "—"
                  }
                />
              </div>
              {selectedWorldbook?.summary ? (
                <p className="mt-3 rounded-lg bg-white/60 px-3 py-2 text-xs leading-5 text-slate-600">
                  {selectedWorldbook.summary}
                </p>
              ) : null}
            </Card>

            {narrativeResult ? (
              <Card className="border-indigo-100 bg-indigo-50/50">
                <CardLabel>最新状态</CardLabel>
                <div className="mt-3 space-y-1.5 text-sm text-slate-700">
                  <InfoRow label="场景" value={narrativeResult.currentScene} />
                  <InfoRow label="任务" value={narrativeResult.currentTask} />
                  <InfoRow label="时间" value={narrativeResult.currentTime} />
                </div>
              </Card>
            ) : null}
          </div>

          {/* Right: Timeline & Input */}
          <div className="space-y-4">
            {/* Quick choices */}
            {quickChoices.length > 0 ? (
              <div className="flex flex-wrap gap-2 rounded-xl border border-slate-200 bg-white p-4">
                {quickChoices.map((choice) => (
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
                    className={`rounded-full border px-3 py-1.5 text-xs transition ${
                      narrativeDraft.selectedChoice === choice.label
                        ? "border-indigo-300 bg-indigo-50 text-indigo-700"
                        : "border-slate-200 bg-white text-slate-600 hover:border-indigo-200 hover:bg-indigo-50/50"
                    }`}
                  >
                    {choice.label}
                  </button>
                ))}
              </div>
            ) : null}

            {/* Narrative timeline */}
            <div className="rounded-2xl border border-slate-200 bg-white p-5">
              <div className="mb-4 text-sm font-medium text-slate-500">剧情时间线</div>
              {timelineNodes.length === 0 ? (
                <EmptyState text="还没有剧情节点。点击「推进剧情」开始第一轮。" />
              ) : (
                <div className="space-y-4 overflow-y-auto" style={{ maxHeight: "420px" }}>
                  {timelineNodes.map((node) => (
                    <div key={node.id} className="group relative rounded-xl bg-slate-50 p-4 transition hover:bg-slate-100/80">
                      <div className="flex flex-wrap items-center gap-2 text-xs text-slate-400">
                        <span className="rounded bg-slate-200 px-1.5 py-0.5 font-mono text-slate-600">#{node.id}</span>
                        <span className="rounded bg-indigo-100 px-1.5 py-0.5 text-indigo-600">{node.mode}</span>
                        {node.currentScene ? <span>{node.currentScene}</span> : null}
                        <span className="ml-auto">{node.createdAt ?? ""}</span>
                      </div>
                      {node.selectedChoice ? (
                        <div className="mt-2 text-sm font-medium text-indigo-700">→ {node.selectedChoice}</div>
                      ) : null}
                      {node.inputText ? (
                        <div className="mt-1.5 text-sm text-slate-500">✏️ {node.inputText}</div>
                      ) : null}
                      <div className="mt-2 whitespace-pre-wrap text-sm leading-7 text-slate-700">{node.prosePreview}</div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Input area */}
            <div className="rounded-2xl border border-slate-200 bg-white p-5">
              <div className="text-sm font-medium text-slate-700">
                {narrativeDraft.mode === "CHOICE" ? "本轮动作 / 选项" : "自由输入"}
              </div>
              <textarea
                rows={4}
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
                className="mt-3 w-full rounded-xl border border-slate-200 bg-slate-50 px-4 py-3 text-sm outline-none transition focus:border-indigo-400 focus:ring-1 focus:ring-indigo-100"
                placeholder={
                  narrativeDraft.mode === "CHOICE"
                    ? "例如：留在主场景继续观察..."
                    : "例如：我先跟关键人物确认情况..."
                }
              />
              <div className="mt-4 flex items-center justify-between">
                <div className="text-xs text-slate-400">
                  {timelineNodes.length === 0 ? "首轮可留空直接开始" : "输入动作或选择后推进"}
                </div>
                <PrimaryButton
                  disabled={isSubmitting || isLoading || !canEnterNarrative}
                  onClick={() => void handleGenerateNarrative()}
                >
                  {isSubmitting ? "推进中..." : "推进剧情"}
                </PrimaryButton>
              </div>
              {message ? <div className="mt-3"><Notice text={message} /></div> : null}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

// ─── Projects & Worldbook Panel ───

function ProjectsPanel({
  projects,
  worldbookVersions,
  branches,
  isLoading,
  reloadDashboard,
}: {
  projects: ProjectSummary[];
  worldbookVersions: WorldbookVersionSummary[];
  branches: BranchSummary[];
  isLoading: boolean;
  reloadDashboard: () => Promise<void>;
}) {
  const [projectDraft, setProjectDraft] = useState<CreateProjectInput>(emptyProjectDraft);
  const [worldbookDraft, setWorldbookDraft] = useState<CreateWorldbookInput>(emptyWorldbookDraft);
  const [worldbookStreamingText, setWorldbookStreamingText] = useState("");
  const [worldbookStreamingStatus, setWorldbookStreamingStatus] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (projects.length > 0 && worldbookDraft.projectId === 0) {
      setWorldbookDraft((current) => ({ ...current, projectId: projects[0]?.id ?? 0 }));
    }
  }, [projects, worldbookDraft.projectId]);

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
    setWorldbookStreamingStatus("正在启动世界生成流...");

    const requestId = `worldbook-${Date.now()}`;

    try {
      const progressEventName = `desktop:worldbook:${requestId}`;

      await new Promise<void>(async (resolve, reject) => {
        const unlisten = await listen<StreamProgress>(progressEventName, (event) => {
          const payload = event.payload;
          if (payload.requestId !== requestId) {
            return;
          }

          if (payload.stage === "started") {
            setWorldbookStreamingStatus("模型已接入，正在生成...");
            return;
          }

          if (payload.stage === "chunk" && payload.chunk) {
            setWorldbookStreamingText((current) => current + payload.chunk);
            return;
          }

          if (payload.stage === "complete") {
            setWorldbookStreamingStatus("生成完成。");
            resolve();
            unlisten();
            return;
          }

          if (payload.stage === "error") {
            reject(new Error(payload.error ?? "流式生成失败"));
            unlisten();
          }
        });

        await desktopApi.streamWorldbookGeneration({
          projectId: worldbookDraft.projectId,
          brief: sourceBrief,
          requestId,
          progressEventName,
        });
      });
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "世界生成失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div>
      <PageHeader title="项目与世界" description="创建项目、配置世界观、管理世界版本。项目是剧情的容器，世界观定义了故事的规则。" />

      {message ? <div className="mt-4"><Notice text={message} /></div> : null}

      <div className="mt-6 grid gap-6 xl:grid-cols-2">
        {/* Create Project */}
        <Card>
          <CardLabel>创建新项目</CardLabel>
          <p className="mt-1 text-xs text-slate-500">创建后自动生成 main 分支作为剧情基线。</p>
          <div className="mt-4 space-y-3">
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
              rows={3}
              onChange={(value) =>
                setProjectDraft((current) => ({ ...current, description: emptyToNull(value) }))
              }
            />
            <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateProject()}>
              {isSubmitting ? "创建中..." : "创建项目"}
            </PrimaryButton>
          </div>
        </Card>

        {/* Create Worldbook */}
        <Card>
          <CardLabel>创建世界观</CardLabel>
          <p className="mt-1 text-xs text-slate-500">提交后自动写入世界版本、主控角色、初始状态和永久记忆。</p>
          <div className="mt-4 space-y-3">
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
                rows={12}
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
                  rows={3}
                  value={worldbookDraft.worldSummary ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, worldSummary: emptyToNull(value) }))
                  }
                />
                <div className="grid gap-3 md:grid-cols-2">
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
                  label="主控角色简介"
                  rows={2}
                  value={worldbookDraft.playableActorBiography ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, playableActorBiography: emptyToNull(value) }))
                  }
                />
                <div className="grid gap-3 md:grid-cols-2">
                  <FormInput
                    label="角色名"
                    value={worldbookDraft.playableActorName ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, playableActorName: emptyToNull(value) }))
                    }
                  />
                  <FormInput
                    label="角色身份"
                    value={worldbookDraft.playableActorRole ?? ""}
                    onChange={(value) =>
                      setWorldbookDraft((current) => ({ ...current, playableActorRole: emptyToNull(value) }))
                    }
                  />
                </div>
                <FormTextArea
                  label="AI 生成简述（选填，填入后可自动生成世界模板）"
                  rows={3}
                  value={worldbookDraft.sourceBrief ?? ""}
                  onChange={(value) =>
                    setWorldbookDraft((current) => ({ ...current, sourceBrief: emptyToNull(value) }))
                  }
                />
              </>
            )}

            <div className="flex flex-wrap gap-2">
              <PrimaryButton disabled={isSubmitting} onClick={() => void handleCreateWorldbook()}>
                {isSubmitting ? "创建中..." : "创建世界观"}
              </PrimaryButton>
              {worldbookDraft.mode === "TEXT_BRIEF" && worldbookDraft.sourceBrief?.trim() ? (
                <SecondaryButton disabled={isSubmitting} onClick={() => void handleGenerateWorldbookTemplate()}>
                  {isSubmitting ? "生成中..." : "AI 生成模板"}
                </SecondaryButton>
              ) : null}
            </div>
          </div>
        </Card>
      </div>

      {/* Streaming output */}
      {worldbookStreamingStatus ? (
        <Card className="mt-6">
          <CardLabel>世界模板生成</CardLabel>
          <div className="mt-2 text-xs text-indigo-600">{worldbookStreamingStatus}</div>
          {worldbookStreamingText ? (
            <pre className="mt-3 max-h-[400px] overflow-auto rounded-lg bg-slate-900 p-4 text-xs leading-6 text-slate-200">
              {worldbookStreamingText}
            </pre>
          ) : null}
        </Card>
      ) : null}

      {/* Existing projects & worldbooks */}
      <div className="mt-6 grid gap-6 xl:grid-cols-2">
        <Card>
          <CardLabel>已有项目</CardLabel>
          {projects.length === 0 ? (
            <EmptyState text="还没有项目。" />
          ) : (
            <div className="mt-3 space-y-2">
              {projects.map((project) => (
                <div key={project.id} className="rounded-lg border border-slate-100 bg-slate-50 px-4 py-3">
                  <div className="font-medium text-slate-900">{project.name}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    {project.genre} / {project.defaultMode} / 更新于 {project.updatedAt ?? "—"}
                  </div>
                </div>
              ))}
            </div>
          )}
        </Card>

        <Card>
          <CardLabel>世界版本</CardLabel>
          {worldbookVersions.length === 0 ? (
            <EmptyState text="还没有世界版本。" />
          ) : (
            <div className="mt-3 space-y-2">
              {worldbookVersions.map((wb) => (
                <div key={wb.id} className="rounded-lg border border-slate-100 bg-slate-50 px-4 py-3">
                  <div className="font-medium text-slate-900">{wb.worldbookName} v{wb.versionNumber}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    {wb.projectName} / {wb.summary?.slice(0, 60) ?? "无摘要"}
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

// ─── State Machine Panel ───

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
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "加载状态机图谱失败");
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
                { value: "", label: "当前活动分支" },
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
              {isFetching ? "加载中..." : "读取图谱"}
            </PrimaryButton>
            {message ? <Notice text={message} /> : null}
          </div>
        </Card>

        <div className="space-y-4">
          <Card>
            <CardLabel>交互实体</CardLabel>
            {isLoading || isFetching ? (
              <EmptyState text="正在加载..." />
            ) : !graph || graph.entities.length === 0 ? (
              <EmptyState text="当前分支还没有交互实体。先推进剧情一轮。" />
            ) : (
              <div className="mt-3 space-y-2">
                {graph.entities.map((entity) => (
                  <div key={entity.id} className="rounded-xl border border-slate-100 bg-slate-50 p-4">
                    <div className="flex items-start justify-between">
                      <div>
                        <div className="font-medium text-slate-900">
                          {entity.name}{" "}
                          <span className="text-xs font-normal text-slate-400">({entity.entityType})</span>
                        </div>
                        <div className="mt-1 text-xs text-slate-500">
                          {entity.entityKey} / {entity.status}
                        </div>
                      </div>
                      <Tag tone="neutral">{entity.lastStateLabel || "追踪中"}</Tag>
                    </div>
                    {entity.summary ? (
                      <p className="mt-2 text-sm leading-6 text-slate-600">{entity.summary}</p>
                    ) : null}
                  </div>
                ))}
              </div>
            )}
          </Card>

          <Card>
            <CardLabel>关系边</CardLabel>
            {!graph || graph.relations.length === 0 ? (
              <EmptyState text="当前分支还没有关系边。" />
            ) : (
              <div className="mt-3 space-y-2">
                {graph.relations.map((relation) => (
                  <RelationCard key={relation.id} relation={relation} entities={graph.entities} />
                ))}
              </div>
            )}
          </Card>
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
    try {
      await desktopApi.toggleModel(modelId);
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "切换模型状态失败");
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
      setMessage(error instanceof Error ? error.message : "删除模型失败");
    }
  }

  return (
    <div>
      <PageHeader title="模型配置" description="管理 LLM 模型的 API 地址、密钥与调用方式。支持 OpenAI 兼容协议。" />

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
                label="类型"
                value={draft.modelType}
                options={[
                  { value: "CHAT", label: "对话 (Chat)" },
                  { value: "EMBEDDING", label: "嵌入 (Embedding)" },
                ]}
                onChange={(value) => updateDraft(setDraft, "modelType", value)}
              />
              <FormInput label="Provider" value={draft.provider ?? ""} onChange={(value) => updateDraft(setDraft, "provider", emptyToNull(value))} />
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
                        {model.provider || "—"} / {model.modelType} / {model.modelVersion || "—"}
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
        if (!cancelled) setMessage(error instanceof Error ? error.message : "读取技能详情失败");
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
      setMessage(error instanceof Error ? error.message : "创建技能模板失败");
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
      setMessage(error instanceof Error ? error.message : "更新失败");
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
      setMessage(error instanceof Error ? error.message : "创建版本失败");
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
      setMessage(error instanceof Error ? error.message : "发布失败");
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
      setMessage(error instanceof Error ? error.message : "生成失败");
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
      setMessage(error instanceof Error ? error.message : "创建版本失败");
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
      setMessage(error instanceof Error ? error.message : "发布失败");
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
      setMessage(error instanceof Error ? error.message : "加载模块详情失败");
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
                  label: `${wb.projectName} / ${wb.worldbookName} v${wb.versionNumber}`,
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
      const result = await desktopApi.processAsyncTasks();
      setMessage(`处理完成，${result} 个任务已执行。`);
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "处理任务失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <div>
      <PageHeader title="运行观测" description="查看 LLM 调用日志和本地异步任务队列。" />

      <div className="mt-6 space-y-6">
        <Card>
          <div className="flex items-center justify-between">
            <CardLabel>异步任务执行器</CardLabel>
            <PrimaryButton disabled={isSubmitting} onClick={() => void handleProcessTasks()}>
              {isSubmitting ? "处理中..." : "处理任务"}
            </PrimaryButton>
          </div>
          {message ? <div className="mt-3"><Notice text={message} /></div> : null}
        </Card>

        <DataPanel
          title="运行日志"
          description="LLM 调用记录"
          isLoading={isLoading}
          emptyText="暂无日志"
          headers={["时间", "模型", "技能", "延迟", "Tokens", "状态"]}
          rows={runtimeLogs.map((log) => [
            log.createdAt ?? "—",
            log.modelName,
            `${log.skillKey ?? "?"} v${log.skillVersion ?? "?"}`,
            log.latencyMs ? `${log.latencyMs}ms` : "—",
            `${log.inputTokens ?? 0}/${log.outputTokens ?? 0}`,
            log.errorType ? `${log.errorType}` : "正常",
          ])}
        />

        <DataPanel
          title="任务队列"
          description="本地异步任务"
          isLoading={isLoading}
          emptyText="暂无任务"
          headers={["类型", "状态", "项目/分支", "重试", "错误"]}
          rows={asyncTasks.map((task) => [
            task.taskType,
            task.status,
            `${task.projectId ?? "—"}/${task.branchId ?? "—"}`,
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
      setMessage("回归验收已执行。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "执行 Eval 失败");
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
              label="项目"
              value={draft.projectId ? draft.projectId.toString() : ""}
              options={projects.map((p) => ({ value: p.id.toString(), label: `${p.name} / ${p.genre}` }))}
              onChange={(value) => setDraft((c) => ({ ...c, projectId: Number(value) || 0, branchId: null }))}
            />
            <FormSelect
              label="分支"
              value={draft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "当前活动分支" },
                ...branches.filter((b) => b.projectId === draft.projectId).map((b) => ({
                  value: b.id.toString(),
                  label: `${b.key} / ${b.name}`,
                })),
              ]}
              onChange={(value) => setDraft((c) => ({ ...c, branchId: value ? Number(value) : null }))}
            />
          </div>
          <div className="mt-4">
            <PrimaryButton disabled={isSubmitting || draft.projectId === 0} onClick={() => void handleRunEval()}>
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
            run.createdAt ?? "—",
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
      setMessage("快照已创建。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "创建快照失败");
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
      setMessage(error instanceof Error ? error.message : "创建分支失败");
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleSwitchBranch(projectId: number, branchId: number) {
    setIsSubmitting(true);
    try {
      await desktopApi.switchActiveBranch(projectId, branchId);
      setMessage("已切换活动分支。");
      await reloadDashboard();
    } catch (error) {
      setMessage(error instanceof Error ? error.message : "切换失败");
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
              label="项目"
              value={snapshotDraft.projectId ? snapshotDraft.projectId.toString() : ""}
              options={projects.map((p) => ({ value: p.id.toString(), label: p.name }))}
              onChange={(value) => setSnapshotDraft((c) => ({ ...c, projectId: Number(value) || 0, branchId: null }))}
            />
            <FormSelect
              label="分支"
              value={snapshotDraft.branchId?.toString() ?? ""}
              options={[
                { value: "", label: "当前活动分支" },
                ...branches.filter((b) => b.projectId === snapshotDraft.projectId).map((b) => ({
                  value: b.id.toString(),
                  label: `${b.key} / ${b.name}`,
                })),
              ]}
              onChange={(value) => setSnapshotDraft((c) => ({ ...c, branchId: value ? Number(value) : null }))}
            />
            <FormInput label="标题" value={snapshotDraft.title} onChange={(value) => setSnapshotDraft((c) => ({ ...c, title: value }))} />
            <FormTextArea label="描述" rows={2} value={snapshotDraft.description ?? ""} onChange={(value) => setSnapshotDraft((c) => ({ ...c, description: emptyToNull(value) }))} />
            <PrimaryButton disabled={isSubmitting || snapshotDraft.projectId === 0} onClick={() => void handleCreateSnapshot()}>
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
                  <div className="text-xs text-slate-400">项目 {s.projectId} / 分支 {s.branchId}</div>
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
                      项目 {branch.projectId} / 源快照 {branch.sourceSnapshotId ?? "—"} / 头节点 {branch.headNodeId ?? "—"}
                    </div>
                  </div>
                  <SecondaryButton disabled={isSubmitting} onClick={() => void handleSwitchBranch(branch.projectId, branch.id)}>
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
}: {
  systemState: SystemState | null;
  overview: DashboardOverview | null;
  settingsDraft: AppSettings | null;
  isSaving: boolean;
  onChange: (value: AppSettings | null) => void;
  onSave: () => void;
  isLoading: boolean;
}) {
  const cards = [
    { label: "项目", value: overview?.projectCount ?? 0 },
    { label: "模型", value: overview?.modelCount ?? 0 },
    { label: "平台技能", value: overview?.skillCount ?? 0 },
    { label: "已发布技能", value: overview?.publishedSkillVersionCount ?? 0 },
    { label: "世界技能包", value: overview?.worldSkillPackCount ?? 0 },
    { label: "运行日志", value: overview?.runtimeLogCount ?? 0 },
  ];

  return (
    <div>
      <PageHeader title="系统设置" description="查看环境状态与配置本地运行路径。" />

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
              label="首次启动复制遗留数据库"
              checked={settingsDraft?.copyLegacyDataOnFirstRun ?? false}
              onChange={(checked) =>
                onChange(settingsDraft ? { ...settingsDraft, copyLegacyDataOnFirstRun: checked } : null)
              }
            />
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
            <StatusLine label="日志目录" value={systemState?.logDir ?? "未初始化"} />
            <StatusLine label="设置文件" value={systemState?.settingsPath ?? "未初始化"} />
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
      <h1 className="text-2xl font-bold tracking-tight text-slate-900">{title}</h1>
      <p className="mt-1 text-sm text-slate-500">{description}</p>
    </div>
  );
}

function Card({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={`rounded-xl border border-slate-200 bg-white p-5 shadow-sm ${className ?? ""}`}>
      {children}
    </div>
  );
}

function CardLabel({ children }: { children: ReactNode }) {
  return <div className="text-sm font-semibold text-slate-800">{children}</div>;
}

function ModeButton({ children, active, onClick }: { children: ReactNode; active: boolean; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`rounded-lg px-3 py-2 text-xs font-medium transition ${
        active
          ? "bg-indigo-600 text-white shadow-sm"
          : "bg-slate-100 text-slate-600 hover:bg-slate-200"
      }`}
    >
      {children}
    </button>
  );
}

function InfoRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-2">
      <span className="text-xs text-slate-400">{label}</span>
      <span className="text-right text-sm font-medium text-slate-700">{value}</span>
    </div>
  );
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

function FormInput({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return (
    <label className="block space-y-1">
      <div className="text-xs font-medium text-slate-600">{label}</div>
      <input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none transition focus:border-indigo-400 focus:ring-1 focus:ring-indigo-100"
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
      <div className="text-xs font-medium text-slate-600">{label}</div>
      <textarea
        rows={rows}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none transition focus:border-indigo-400 focus:ring-1 focus:ring-indigo-100"
      />
      {helper ? <div className="text-[11px] text-slate-400">{helper}</div> : null}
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
      <div className="text-xs font-medium text-slate-600">{label}</div>
      <select
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none transition focus:border-indigo-400"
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
    <label className="flex items-center gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 text-xs text-slate-700">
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
      className="rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs text-slate-600 transition hover:bg-slate-50 disabled:opacity-50"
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

function Tag({ children, tone }: { children: ReactNode; tone: "success" | "neutral" }) {
  const cls = tone === "success" ? "bg-emerald-100 text-emerald-700" : "bg-slate-200 text-slate-600";
  return <span className={`rounded px-2 py-0.5 text-[11px] font-medium ${cls}`}>{children}</span>;
}

function Notice({ text, className }: { text: string; className?: string }) {
  return (
    <div className={`rounded-lg border border-sky-200 bg-sky-50 px-3 py-2 text-xs text-sky-700 ${className ?? ""}`}>
      {text}
    </div>
  );
}

function EmptyState({ text }: { text: string }) {
  return (
    <div className="rounded-lg border border-dashed border-slate-200 px-4 py-8 text-center text-xs text-slate-400">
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
