import Link from "next/link";
import { SkillScope } from "@/generated/prisma";
import {
  createSkillTemplateAction,
  createSkillVersionAction,
  publishSkillVersionAction,
  seedRuntimeSkillDefaultsAction,
  updateSkillTemplateAction,
} from "@/app/actions/admin/skill-action";
import { syncLocalSkillModelBindingsFromConfigService } from "@/lib/config-service-binding";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { formatDateTime } from "@/lib/utils";

type SearchParams = Promise<Record<string, string | string[] | undefined>>;

function readParam(value: string | string[] | undefined) {
  return Array.isArray(value) ? value[0] : value;
}

export default async function AdminSkillsPage({ searchParams }: { searchParams: SearchParams }) {
  const params = await searchParams;
  const selectedTemplateId = Number(readParam(params.templateId));

  if (isDatabaseConfigured()) {
    await syncLocalSkillModelBindingsFromConfigService();
  }

  const [templates, models, selectedTemplate] = isDatabaseConfigured()
    ? await Promise.all([
        prisma.skillTemplate.findMany({
          orderBy: [{ updatedAt: "desc" }],
          include: {
            selectedModel: true,
          },
        }),
        prisma.modelConfig.findMany({
          where: { isActive: true },
          orderBy: [{ name: "asc" }],
        }),
        Number.isFinite(selectedTemplateId)
          ? prisma.skillTemplate.findUnique({
              where: { id: selectedTemplateId },
              include: {
                selectedModel: true,
                versions: {
                  orderBy: [{ version: "desc" }],
                },
              },
            })
          : Promise.resolve(null),
      ])
    : [[], [], null];

  return (
    <main className="space-y-8">
      <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
        <h1 className="text-2xl font-bold text-slate-900">平台元技能中心</h1>
        <p className="mt-2 text-sm leading-6 text-slate-600">
          这里管理的是平台自身的元技能。它们不直接产出剧情，而是负责为某个世界版本生成可运行的世界技能模块。
        </p>
        <form action={seedRuntimeSkillDefaultsAction} className="mt-4">
          <button
            type="submit"
            className="rounded-md border border-slate-200 px-4 py-2 text-sm text-slate-700 hover:bg-slate-50"
          >
            初始化默认平台技能
          </button>
        </form>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，本页会以空状态展示。配置数据库后，模板与版本信息会真实落库。
          </div>
        ) : null}
      </section>

      <section className="grid gap-6 xl:grid-cols-[360px_minmax(0,1fr)]">
        <div className="space-y-6">
          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
            <h2 className="text-lg font-semibold text-slate-900">创建平台技能</h2>
            <form action={createSkillTemplateAction} className="mt-4 space-y-4">
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">技能 Key</span>
                <input
                  name="key"
                  className="w-full rounded-md border border-slate-200 px-3 py-2"
                  placeholder="例如 narrative_writer_v1"
                />
              </label>
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">名称</span>
                <input
                  name="name"
                  className="w-full rounded-md border border-slate-200 px-3 py-2"
                  placeholder="例如 正文生成技能"
                />
              </label>
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">分类</span>
                <select name="scope" className="w-full rounded-md border border-slate-200 px-3 py-2">
                  {Object.values(SkillScope).map((scope) => (
                    <option key={scope} value={scope}>
                      {scope}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">标签</span>
                <input
                  name="category"
                  className="w-full rounded-md border border-slate-200 px-3 py-2"
                  placeholder="例如 story_generation / memory"
                />
              </label>
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">模型</span>
                <select
                  name="selectedModelId"
                  className="w-full rounded-md border border-slate-200 px-3 py-2"
                  defaultValue=""
                >
                  <option value="">暂不绑定</option>
                  {models.map((model) => (
                    <option key={model.id} value={model.id}>
                      {model.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block space-y-2 text-sm">
                <span className="font-medium text-slate-700">描述</span>
                <textarea
                  name="description"
                  rows={4}
                  className="w-full rounded-md border border-slate-200 px-3 py-2"
                />
              </label>
              <button
                type="submit"
                className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
              >
                创建模板
              </button>
            </form>
          </div>

          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold text-slate-900">模板列表</h2>
              <span className="text-sm text-slate-500">{templates.length} 个平台元技能</span>
            </div>
            <div className="mt-4 space-y-3">
              {templates.map((template) => (
                <Link
                  key={template.id}
                  href={`/admin/skills?templateId=${template.id}`}
                  className={`block rounded-xl border p-4 transition ${
                    selectedTemplate?.id === template.id
                      ? "border-blue-500 bg-blue-50"
                      : "border-slate-200 hover:border-slate-300 hover:bg-slate-50"
                  }`}
                >
                  <div className="font-medium text-slate-900">{template.name}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    key: {template.key} / scope: {template.scope}
                    {template.category ? ` / ${template.category}` : ""}
                  </div>
                  <div className="mt-1 text-xs text-slate-500">
                    模型：{template.selectedModel?.name || "未绑定"} / 当前发布：v
                    {template.activeVersion ?? "-"}
                  </div>
                </Link>
              ))}
              {templates.length === 0 ? (
                <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm text-slate-500">
                  还没有平台技能模板。
                </div>
              ) : null}
            </div>
          </div>
        </div>

        <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
          {selectedTemplate ? (
            <div className="space-y-8">
              <section>
                <h2 className="text-lg font-semibold text-slate-900">模板元数据</h2>
                <form action={updateSkillTemplateAction} className="mt-4 grid gap-4 md:grid-cols-2">
                  <input type="hidden" name="templateId" value={selectedTemplate.id} />
                  <label className="space-y-2 text-sm">
                    <span className="font-medium text-slate-700">名称</span>
                    <input
                      name="name"
                      defaultValue={selectedTemplate.name}
                      className="w-full rounded-md border border-slate-200 px-3 py-2"
                    />
                  </label>
                  <label className="space-y-2 text-sm">
                    <span className="font-medium text-slate-700">分类</span>
                    <select
                      name="scope"
                      defaultValue={selectedTemplate.scope}
                      className="w-full rounded-md border border-slate-200 px-3 py-2"
                    >
                      {Object.values(SkillScope).map((scope) => (
                        <option key={scope} value={scope}>
                          {scope}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="space-y-2 text-sm">
                    <span className="font-medium text-slate-700">标签</span>
                    <input
                      name="category"
                      defaultValue={selectedTemplate.category ?? ""}
                      className="w-full rounded-md border border-slate-200 px-3 py-2"
                    />
                  </label>
                  <label className="space-y-2 text-sm md:col-span-2">
                    <span className="font-medium text-slate-700">模型</span>
                    <select
                      name="selectedModelId"
                      defaultValue={selectedTemplate.selectedModelId ?? ""}
                      className="w-full rounded-md border border-slate-200 px-3 py-2"
                    >
                      <option value="">暂不绑定</option>
                      {models.map((model) => (
                        <option key={model.id} value={model.id}>
                          {model.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="space-y-2 text-sm md:col-span-2">
                    <span className="font-medium text-slate-700">描述</span>
                    <textarea
                      name="description"
                      defaultValue={selectedTemplate.description ?? ""}
                      rows={3}
                      className="w-full rounded-md border border-slate-200 px-3 py-2"
                    />
                  </label>
                  <div className="md:col-span-2">
                    <button
                      type="submit"
                      className="rounded-md border border-slate-200 px-4 py-2 text-sm text-slate-700 hover:bg-slate-50"
                    >
                      保存模板信息
                    </button>
                  </div>
                </form>
              </section>

              <section>
                <h2 className="text-lg font-semibold text-slate-900">新增版本</h2>
                <form action={createSkillVersionAction} className="mt-4 space-y-4">
                  <input type="hidden" name="templateId" value={selectedTemplate.id} />
                  <label className="block space-y-2 text-sm">
                    <span className="font-medium text-slate-700">系统提示词</span>
                    <textarea
                      name="systemPrompt"
                      rows={6}
                      className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                    />
                  </label>
                  <label className="block space-y-2 text-sm">
                    <span className="font-medium text-slate-700">用户提示词</span>
                    <textarea
                      name="userPrompt"
                      rows={10}
                      className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                    />
                  </label>
                  <div className="grid gap-4 md:grid-cols-3">
                    <label className="space-y-2 text-sm">
                      <span className="font-medium text-slate-700">输入参数 JSON</span>
                      <textarea
                        name="inputParams"
                        rows={5}
                        className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                      />
                    </label>
                    <label className="space-y-2 text-sm">
                      <span className="font-medium text-slate-700">模型参数 JSON</span>
                      <textarea
                        name="params"
                        rows={5}
                        className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                      />
                    </label>
                    <label className="space-y-2 text-sm">
                      <span className="font-medium text-slate-700">输出结构 JSON</span>
                      <textarea
                        name="outputSchema"
                        rows={5}
                        className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                      />
                    </label>
                  </div>
                  <div className="grid gap-4 md:grid-cols-4">
                    <label className="space-y-2 text-sm">
                      <span className="font-medium text-slate-700">Top P</span>
                      <input
                        name="topP"
                        className="w-full rounded-md border border-slate-200 px-3 py-2"
                        placeholder="例如 0.8"
                      />
                    </label>
                    <label className="flex items-center gap-2 self-end text-sm text-slate-700">
                      <input type="checkbox" name="enableThinking" />
                      启用 Thinking
                    </label>
                    <label className="flex items-center gap-2 self-end text-sm text-slate-700">
                      <input type="checkbox" name="enableSearch" />
                      启用 Search
                    </label>
                    <label className="flex items-center gap-2 self-end text-sm text-slate-700">
                      <input type="checkbox" name="streaming" />
                      启用 Streaming
                    </label>
                  </div>
                  <button
                    type="submit"
                    className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
                  >
                    创建新版本
                  </button>
                </form>
              </section>

              <section>
                <div className="flex items-center justify-between">
                  <h2 className="text-lg font-semibold text-slate-900">版本历史</h2>
                  <span className="text-sm text-slate-500">{selectedTemplate.versions.length} 个版本</span>
                </div>
                <div className="mt-4 space-y-4">
                  {selectedTemplate.versions.map((version) => (
                    <div key={version.id} className="rounded-xl border border-slate-200 p-4">
                      <div className="flex flex-wrap items-center gap-3">
                        <div className="font-medium text-slate-900">v{version.version}</div>
                        <span
                          className={`rounded-full px-2 py-1 text-xs ${
                            version.isPublished
                              ? "bg-emerald-100 text-emerald-700"
                              : "bg-slate-200 text-slate-600"
                          }`}
                        >
                          {version.isPublished ? "当前发布" : "未发布"}
                        </span>
                        <div className="text-xs text-slate-500">
                          更新时间：{formatDateTime(version.updatedAt)}
                        </div>
                      </div>
                      <div className="mt-3 grid gap-3 md:grid-cols-2">
                        <pre className="whitespace-pre-wrap rounded-lg bg-slate-50 p-3 text-xs text-slate-700">
                          {version.systemPrompt || "无系统提示词"}
                        </pre>
                        <pre className="whitespace-pre-wrap rounded-lg bg-slate-50 p-3 text-xs text-slate-700">
                          {version.userPrompt}
                        </pre>
                      </div>
                      {!version.isPublished ? (
                        <form action={publishSkillVersionAction} className="mt-3">
                          <input type="hidden" name="templateId" value={selectedTemplate.id} />
                          <input type="hidden" name="versionId" value={version.id} />
                          <button
                            type="submit"
                            className="rounded-md border border-slate-200 px-3 py-1.5 text-sm text-slate-700 hover:bg-slate-50"
                          >
                            发布该版本
                          </button>
                        </form>
                      ) : null}
                    </div>
                  ))}
                  {selectedTemplate.versions.length === 0 ? (
                    <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm text-slate-500">
                      当前模板还没有版本。
                    </div>
                  ) : null}
                </div>
              </section>
            </div>
          ) : (
            <div className="rounded-xl border border-dashed border-slate-200 p-8 text-sm leading-6 text-slate-500">
              先在左侧选择一个技能模板，就可以开始管理它的模型绑定、版本和发布状态。
            </div>
          )}
        </div>
      </section>
    </main>
  );
}
