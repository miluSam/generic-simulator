import { notFound } from "next/navigation";
import { advanceNarrativeAction, startNarrativeAction } from "@/app/actions/narrative/action";
import { createWorldbookAction, generateWorldbookFromDialogueAction } from "@/app/actions/worldbook/action";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { formatDateTime } from "@/lib/utils";

export const dynamic = "force-dynamic";

export default async function ProjectDetailPage({ params }: { params: Promise<{ slug: string }> }) {
  const { slug: rawSlug } = await params;
  const slug = decodeURIComponent(rawSlug);

  if (!isDatabaseConfigured()) {
    return (
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col gap-6 px-6 py-10">
        <section className="rounded-2xl border border-amber-200 bg-amber-50 p-8 text-sm leading-7 text-amber-800">
          当前未配置 `DATABASE_URL`，所以项目详情页无法读取真实数据。
          先配置数据库并执行 `prisma generate / prisma db push`，这里就会展示项目、世界观和叙事节点。
        </section>
      </main>
    );
  }

  const project = await prisma.simulationProject.findUnique({
    where: { slug },
    include: {
      worldbooks: {
        orderBy: { updatedAt: "desc" },
        take: 3,
      },
      actors: {
        orderBy: [{ isPlayable: "desc" }, { updatedAt: "desc" }],
        take: 6,
      },
      memories: {
        orderBy: [{ importance: "desc" }, { updatedAt: "desc" }],
        take: 6,
      },
      states: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      narrativeNodes: {
        orderBy: { createdAt: "desc" },
        take: 8,
        include: {
          actor: true,
          segment: true,
        },
      },
      _count: {
        select: {
          worldbooks: true,
          actors: true,
          narrativeNodes: true,
          memories: true,
        },
      },
    },
  });

  if (!project) {
    notFound();
  }

  const currentNode = project.narrativeNodes[0] ?? null;
  const hasPlayableSetup = project.worldbooks.length > 0 && project.actors.some((actor) => actor.isPlayable) && project.states.length > 0;
  const supportsChoice = project.defaultMode !== "DIALOGUE";
  const supportsDialogue = project.defaultMode !== "CHOICE";

  return (
    <main className="mx-auto flex min-h-screen max-w-7xl flex-col gap-8 px-6 py-10">
      <section className="rounded-2xl border border-blue-200 bg-blue-50 p-4">
        <div className="flex items-center justify-between">
          <div className="text-sm text-blue-700">
            🎮 新的聊天界面已上线！在聊天框中直接推进剧情，体验更流畅的酒馆风格交互。
          </div>
          <a
            href={`/projects/${project.slug}/chat`}
            className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-500 transition-colors"
          >
            进入聊天模式
          </a>
        </div>
      </section>

      <section className="rounded-2xl border border-slate-200 bg-white p-8 shadow-sm">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-start lg:justify-between">
          <div className="max-w-4xl">
            <div className="text-sm font-medium text-blue-600">项目详情</div>
            <h1 className="mt-2 text-3xl font-bold text-slate-900">{project.name}</h1>
            <p className="mt-3 text-sm leading-6 text-slate-600">
              题材：{project.genre} / 状态：{project.status} / 默认推进模式：{project.defaultMode}
            </p>
            <p className="mt-4 text-sm leading-7 text-slate-600">
              {project.description || "这个项目还没有补充描述。下一步优先去创建世界观、主控角色和首个开局节点。"}
            </p>
          </div>
          <div className="rounded-xl bg-slate-50 px-5 py-4 text-sm text-slate-600">
            <div>创建时间：{formatDateTime(project.createdAt)}</div>
            <div>更新时间：{formatDateTime(project.updatedAt)}</div>
            <div>Slug：{project.slug}</div>
          </div>
        </div>
      </section>

      <section className="grid gap-4 md:grid-cols-4">
        <MetricCard label="世界观" value={project._count.worldbooks} />
        <MetricCard label="角色" value={project._count.actors} />
        <MetricCard label="叙事节点" value={project._count.narrativeNodes} />
        <MetricCard label="记忆条目" value={project._count.memories} />
      </section>

      <section className="grid gap-6 xl:grid-cols-[minmax(0,1.2fr)_minmax(0,0.8fr)]">
        <Panel title="开始体验">
          {currentNode ? (
            <div className="space-y-5">
              <div className="rounded-2xl border border-slate-200 bg-slate-50 p-5">
                <div className="flex flex-wrap items-center gap-3 text-xs text-slate-500">
                  <span>当前节点：#{currentNode.id}</span>
                  <span>{currentNode.nodeType}</span>
                  <span>{currentNode.mode}</span>
                  <span>{formatDateTime(currentNode.createdAt)}</span>
                </div>
                <div className="mt-4 whitespace-pre-wrap text-sm leading-8 text-slate-700">
                  {currentNode.segment?.prose || "当前节点还没有正文。"}
                </div>
              </div>

              {supportsChoice && Array.isArray(currentNode.choiceSet) && currentNode.choiceSet.length > 0 ? (
                <div className="space-y-3">
                  <div className="text-sm font-medium text-slate-700">选择模式</div>
                  {currentNode.choiceSet.map((choice, index) => {
                    const option = isChoiceOption(choice) ? choice : null;
                    if (!option) {
                      return null;
                    }

                    return (
                      <form key={`${currentNode.id}-${option.id}-${index}`} action={advanceNarrativeAction}>
                        <input type="hidden" name="projectId" value={project.id} />
                        <input type="hidden" name="parentNodeId" value={currentNode.id} />
                        <input type="hidden" name="mode" value="CHOICE" />
                        <input type="hidden" name="selectedChoice" value={option.label} />
                        <button
                          type="submit"
                          className="w-full rounded-xl border border-slate-200 px-4 py-3 text-left text-sm leading-6 text-slate-700 hover:bg-slate-50"
                        >
                          <div className="font-medium text-slate-900">{option.label}</div>
                          <div className="mt-1 text-xs text-slate-500">
                            倾向：{option.intent} / 难度：{option.difficulty}
                          </div>
                        </button>
                      </form>
                    );
                  })}
                </div>
              ) : null}

              {supportsDialogue ? (
                <form action={advanceNarrativeAction} className="space-y-3 rounded-2xl border border-slate-200 p-5">
                  <input type="hidden" name="projectId" value={project.id} />
                  <input type="hidden" name="parentNodeId" value={currentNode.id} />
                  <input type="hidden" name="mode" value="DIALOGUE" />
                  <div className="text-sm font-medium text-slate-700">对话 / 自定义输入</div>
                  <textarea
                    name="customInput"
                    rows={4}
                    className="w-full rounded-md border border-slate-200 px-3 py-2"
                    placeholder="例如：我先试探对方是否知道失踪账本的去向，再观察他的反应。"
                  />
                  <button
                    type="submit"
                    className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
                  >
                    推进剧情
                  </button>
                </form>
              ) : null}
            </div>
          ) : (
            <div className="space-y-4">
              <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm leading-7 text-slate-500">
                现在已经能建世界，但还没有开场剧情。点一下“生成开场”就会创建第一段正文、首组选项、初始状态记忆。
              </div>
              <form action={startNarrativeAction}>
                <input type="hidden" name="projectId" value={project.id} />
                <button
                  type="submit"
                  disabled={!hasPlayableSetup}
                  className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800 disabled:cursor-not-allowed disabled:bg-slate-300"
                >
                  生成开场
                </button>
              </form>
              {!hasPlayableSetup ? (
                <div className="text-xs leading-6 text-amber-700">
                  还不能开始，因为项目至少需要 1 条世界观、1 个主控角色和 1 条初始状态。
                </div>
              ) : null}
            </div>
          )}
        </Panel>

        <Panel title="当前状态">
          {project.states.length > 0 ? (
            project.states.map((state) => (
              <div key={state.id} className="rounded-xl border border-slate-200 p-4">
                <div className="font-medium text-slate-900">{state.currentScene || "未设置当前场景"}</div>
                <div className="mt-1 text-xs text-slate-500">
                  当前任务：{state.currentTask || "未设置"} / 时间尺度：{state.currentTime || "未设置"}
                </div>
                <div className="mt-2 text-xs leading-6 text-slate-500">
                  更新时间：{formatDateTime(state.updatedAt)}
                </div>
              </div>
            ))
          ) : (
            <EmptyHint text="还没有初始状态。创建世界观时会自动落一条开场状态，后面叙事推进就从这里起步。" />
          )}
        </Panel>
      </section>

      <section className="grid gap-6 xl:grid-cols-[minmax(0,1.2fr)_minmax(0,0.8fr)]">
        <Panel title="世界观工作台">
          <div className="grid gap-6 xl:grid-cols-2">
            <form action={generateWorldbookFromDialogueAction} className="space-y-4 rounded-2xl border border-slate-200 p-5">
              <input type="hidden" name="projectId" value={project.id} />
              <div>
                <h3 className="text-base font-semibold text-slate-900">对话生成世界观</h3>
                <p className="mt-1 text-sm leading-6 text-slate-500">
                  这里开始真正接 Prompt + 模型运行时。你给一段自然语言设定，它会生成标准模板后再落库。
                </p>
              </div>
              <TextAreaField
                label="自然语言设定"
                name="brief"
                rows={12}
                placeholder="例如：我想做一个近未来金融悬疑模拟器，主角是审计署年轻监察官，姐姐失踪后他被迫调查一家财团和港口黑市之间的账本流向。"
              />
              <button
                type="submit"
                className="rounded-md bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-500"
              >
                生成并落库
              </button>
            </form>

            <form action={createWorldbookAction} className="space-y-4 rounded-2xl border border-slate-200 p-5">
              <input type="hidden" name="projectId" value={project.id} />
              <input type="hidden" name="mode" value="TEXT_BRIEF" />
              <div>
                <h3 className="text-base font-semibold text-slate-900">文本快速建世界</h3>
                <p className="mt-1 text-sm leading-6 text-slate-500">
                  先用结构化文本把世界观、主控角色和开场状态落库。后面接 LLM 时，这里会升级成“对话生成世界观”。
                </p>
              </div>
              <FormField label="世界名称" name="worldName" placeholder="例如：雾港财团城" />
              <FormField label="题材类型" name="genre" placeholder="例如：赛博都市 / 宫廷权谋 / 末日生存" />
              <FormField label="世界简介" name="worldSummary" placeholder="一句话说明这个世界最核心的冲突" />
              <FormField label="叙事基调" name="worldTone" placeholder="例如：压抑、现实、悬疑" />
              <FormField label="时代背景" name="worldBackground" placeholder="例如：近未来沿海巨型都市" />
              <FormField label="时间尺度" name="timeScale" placeholder="例如：按天推进 / 按事件推进" />
              <FormField label="初始地点" name="currentLocation" placeholder="例如：雾港上城区审计署" />
              <FormField label="初始任务" name="currentTask" placeholder="例如：查清失踪账本流向" />
              <FormField label="主控角色名称" name="playableActorName" placeholder="例如：沈砚" />
              <FormField label="主控角色身份" name="playableActorRole" placeholder="例如：监察官 / 王府庶子 / 幸存者" />
              <TextAreaField
                label="主控角色背景"
                name="playableActorBiography"
                rows={3}
                placeholder="写清楚角色处境、能力与目标"
              />
              <TextAreaField
                label="地区 / 场景"
                name="geographyText"
                rows={2}
                placeholder="可用逗号或换行分隔，例如：上城区, 旧码头, 地下黑市"
              />
              <TextAreaField
                label="阵营"
                name="factionsText"
                rows={2}
                placeholder="可用逗号或换行分隔，例如：审计署, 财团董事会, 黑市中介"
              />
              <TextAreaField
                label="世界规则"
                name="rulesText"
                rows={3}
                placeholder="可用逗号或换行分隔，例如：任何官方行动都需要授权链；现金流决定角色行动上限"
              />
              <TextAreaField
                label="角色标签"
                name="actorTagsText"
                rows={2}
                placeholder="例如：理性, 守规矩, 对姐姐失踪耿耿于怀"
              />
              <TextAreaField
                label="原始设定说明"
                name="sourceBrief"
                rows={6}
                placeholder="这里可以直接粘贴你对世界观的自由描述。先原样保存，后面接 LLM 做抽取与补全。"
              />
              <button
                type="submit"
                className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
              >
                创建世界观
              </button>
            </form>

            <form action={createWorldbookAction} className="space-y-4 rounded-2xl border border-slate-200 p-5">
              <input type="hidden" name="projectId" value={project.id} />
              <input type="hidden" name="mode" value="TEMPLATE_JSON" />
              <div>
                <h3 className="text-base font-semibold text-slate-900">模板 JSON 导入</h3>
                <p className="mt-1 text-sm leading-6 text-slate-500">
                  适合批量导入规范化模板。后面可以继续补“上传文件并自动解析模板”的入口。
                </p>
              </div>
              <TextAreaField
                label="模板 JSON"
                name="templateJson"
                rows={22}
                placeholder={`{\n  "meta": { "templateVersion": "1.0.0", "genre": "现代悬疑" },\n  "world": { ... },\n  "playableActor": { ... },\n  "initialState": { ... }\n}`}
              />
              <button
                type="submit"
                className="rounded-md border border-slate-200 px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
              >
                导入模板
              </button>
              <div className="rounded-xl bg-slate-50 p-4 text-xs leading-6 text-slate-500">
                当前会自动创建：1 条世界观、1 个主控角色、N 个配角、1 条初始模拟状态。
              </div>
            </form>
          </div>
        </Panel>

        <Panel title="当前记忆">
          {project.memories.length > 0 ? (
            project.memories.map((memory) => (
              <div key={memory.id} className="rounded-xl border border-slate-200 p-4">
                <div className="flex items-center justify-between gap-3">
                  <div className="font-medium text-slate-900">{memory.type}</div>
                  <div className="text-xs text-slate-500">优先级：{memory.importance}</div>
                </div>
                <div className="mt-1 text-xs text-slate-500">{memory.memoryKey}</div>
                <pre className="mt-3 overflow-x-auto whitespace-pre-wrap text-xs leading-6 text-slate-600">
                  {JSON.stringify(memory.content, null, 2)}
                </pre>
              </div>
            ))
          ) : (
            <EmptyHint text="还没有记忆条目。剧情生成后，这里会先展示 STORY_STATE、TASK、LOCATION 和 RECENT_CONTEXT。" />
          )}
        </Panel>
      </section>

      <section className="grid gap-6 xl:grid-cols-3">
        <Panel title="最近世界观">
          {project.worldbooks.length > 0 ? (
            project.worldbooks.map((worldbook) => (
              <div key={worldbook.id} className="rounded-xl border border-slate-200 p-4">
                <div className="font-medium text-slate-900">{worldbook.name}</div>
                <div className="mt-1 text-xs text-slate-500">
                  来源：{worldbook.sourceType} / 更新时间：{formatDateTime(worldbook.updatedAt)}
                </div>
                <p className="mt-2 text-sm leading-6 text-slate-600">{worldbook.summary || "暂无摘要"}</p>
              </div>
            ))
          ) : (
            <EmptyHint text="还没有世界观。下一步应优先接入模板导入或对话生成世界观。" />
          )}
        </Panel>

        <Panel title="角色">
          {project.actors.length > 0 ? (
            project.actors.map((actor) => (
              <div key={actor.id} className="rounded-xl border border-slate-200 p-4">
                <div className="flex items-center justify-between gap-3">
                  <div className="font-medium text-slate-900">{actor.name}</div>
                  {actor.isPlayable ? (
                    <span className="rounded-full bg-violet-100 px-2 py-1 text-xs text-violet-700">主控</span>
                  ) : null}
                </div>
                <div className="mt-1 text-xs text-slate-500">{actor.role || "未设置身份"}</div>
                <p className="mt-2 text-sm leading-6 text-slate-600">{actor.biography || "暂无背景简介"}</p>
              </div>
            ))
          ) : (
            <EmptyHint text="还没有角色。世界观落库后需要明确主控角色与关键配角。" />
          )}
        </Panel>

        <Panel title="最近推进">
          {project.narrativeNodes.length > 0 ? (
            project.narrativeNodes.map((node) => (
              <div key={node.id} className="rounded-xl border border-slate-200 p-4">
                <div className="font-medium text-slate-900">
                  {node.nodeType} / {node.mode}
                </div>
                <div className="mt-1 text-xs text-slate-500">
                  状态：{node.status} / 时间：{formatDateTime(node.createdAt)}
                </div>
                <p className="mt-2 text-sm leading-6 text-slate-600">
                  {node.inputText || node.selectedChoice || "这一轮还没有记录输入摘要。"}
                </p>
              </div>
            ))
          ) : (
            <EmptyHint text="还没有叙事节点。等世界观与角色准备好后，这里会成为剧情推进主链路的核心观察点。" />
          )}
        </Panel>
      </section>
    </main>
  );
}

function MetricCard({ label, value }: { label: string; value: number }) {
  return (
    <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
      <div className="text-sm text-slate-500">{label}</div>
      <div className="mt-2 text-3xl font-bold text-slate-900">{value}</div>
    </div>
  );
}

function Panel({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="space-y-4 rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
      <h2 className="text-lg font-semibold text-slate-900">{title}</h2>
      <div className="space-y-3">{children}</div>
    </section>
  );
}

function EmptyHint({ text }: { text: string }) {
  return <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm leading-6 text-slate-500">{text}</div>;
}

function FormField({ label, name, placeholder }: { label: string; name: string; placeholder: string }) {
  return (
    <label className="block space-y-2 text-sm">
      <span className="font-medium text-slate-700">{label}</span>
      <input
        name={name}
        className="w-full rounded-md border border-slate-200 px-3 py-2"
        placeholder={placeholder}
      />
    </label>
  );
}

function TextAreaField({
  label,
  name,
  rows,
  placeholder,
}: {
  label: string;
  name: string;
  rows: number;
  placeholder: string;
}) {
  return (
    <label className="block space-y-2 text-sm">
      <span className="font-medium text-slate-700">{label}</span>
      <textarea
        name={name}
        rows={rows}
        className="w-full rounded-md border border-slate-200 px-3 py-2"
        placeholder={placeholder}
      />
    </label>
  );
}

function isChoiceOption(
  value: unknown,
): value is { id: string; label: string; intent: string; difficulty: string } {
  return (
    typeof value === "object" &&
    value !== null &&
    "id" in value &&
    "label" in value &&
    "intent" in value &&
    "difficulty" in value
  );
}
