import Link from "next/link";
import {
  createWorldSkillModuleVersionAction,
  generateWorldSkillModuleAction,
  publishWorldSkillModuleVersionAction,
} from "@/app/actions/admin/world-skill-action";
import { syncLocalSkillModelBindingsFromConfigService } from "@/lib/config-service-binding";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { formatDateTime } from "@/lib/utils";
import { listWorldSkillPackMatrix } from "@/lib/world-skill/service";

type SearchParams = Promise<Record<string, string | string[] | undefined>>;

function readParam(value: string | string[] | undefined) {
  return Array.isArray(value) ? value[0] : value;
}

export default async function AdminWorldSkillsPage({
  searchParams,
}: {
  searchParams: SearchParams;
}) {
  const params = await searchParams;
  const selectedWorldbookVersionId = Number(readParam(params.worldbookVersionId));
  const selectedModuleId = Number(readParam(params.moduleId));

  if (isDatabaseConfigured()) {
    await syncLocalSkillModelBindingsFromConfigService();
  }

  const [worldbookVersions, models] = isDatabaseConfigured()
    ? await Promise.all([
        prisma.worldbookVersion.findMany({
          orderBy: [{ updatedAt: "desc" }],
          take: 20,
          include: {
            worldbook: {
              include: {
                project: true,
              },
            },
          },
        }),
        prisma.modelConfig.findMany({
          where: { isActive: true },
          orderBy: [{ name: "asc" }],
        }),
      ])
    : [[], []];

  const selectedVersion =
    worldbookVersions.find((version) => version.id === selectedWorldbookVersionId) ??
    worldbookVersions[0] ??
    null;
  const matrix = selectedVersion
    ? await listWorldSkillPackMatrix(selectedVersion.id)
    : { pack: null, moduleKeys: [] };
  const selectedModule =
    matrix.pack?.modules.find((item) => item.id === selectedModuleId) ??
    matrix.pack?.modules[0] ??
    null;

  return (
    <main className="space-y-8">
      <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
        <h1 className="text-2xl font-bold text-slate-900">世界技能包中心</h1>
        <p className="mt-2 text-sm leading-6 text-slate-600">
          这里展示每个世界发布版本绑定的整套运行时技能模块。平台元技能负责生成它们，运行期真正消费的是这里发布的世界技能。
        </p>
      </section>

      <section className="grid gap-6 xl:grid-cols-[360px_minmax(0,1fr)]">
        <div className="space-y-6">
          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
            <div className="flex items-center justify-between">
              <h2 className="text-lg font-semibold text-slate-900">世界版本列表</h2>
              <span className="text-sm text-slate-500">{worldbookVersions.length} 个版本</span>
            </div>
            <div className="mt-4 space-y-3">
              {worldbookVersions.map((version) => (
                <Link
                  key={version.id}
                  href={`/admin/world-skills?worldbookVersionId=${version.id}`}
                  className={`block rounded-xl border p-4 transition ${
                    selectedVersion?.id === version.id
                      ? "border-blue-500 bg-blue-50"
                      : "border-slate-200 hover:border-slate-300 hover:bg-slate-50"
                  }`}
                >
                  <div className="font-medium text-slate-900">{version.name}</div>
                  <div className="mt-1 text-xs text-slate-500">
                    项目：{version.worldbook.project.name} / 世界：{version.worldbook.name} / v
                    {version.version}
                  </div>
                  <div className="mt-1 text-xs text-slate-500">
                    更新时间：{formatDateTime(version.updatedAt)}
                  </div>
                </Link>
              ))}
              {worldbookVersions.length === 0 ? (
                <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm text-slate-500">
                  还没有世界版本。先创建一个世界观。
                </div>
              ) : null}
            </div>
          </div>
        </div>

        <div className="space-y-6">
          {selectedVersion ? (
            <>
              <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
                <div className="flex items-center justify-between">
                  <div>
                    <h2 className="text-lg font-semibold text-slate-900">
                      {selectedVersion.name} 的运行模块矩阵
                    </h2>
                    <p className="mt-1 text-sm text-slate-500">
                      当前技能包状态：{matrix.pack?.status || "未生成"} / 世界版本：v
                      {selectedVersion.version}
                    </p>
                  </div>
                </div>

                <div className="mt-6 grid gap-3 md:grid-cols-2 xl:grid-cols-3">
                  {matrix.moduleKeys.map((moduleKey) => {
                    const moduleRow =
                      matrix.pack?.modules.find((item) => item.moduleKey === moduleKey) ?? null;
                    const latestVersion = moduleRow?.versions[0] ?? null;

                    return (
                      <div key={moduleKey} className="rounded-xl border border-slate-200 p-4">
                        <div className="font-medium text-slate-900">{moduleKey}</div>
                        <div className="mt-1 text-xs text-slate-500">
                          状态：{moduleRow?.status || "未生成"} / 当前版本：
                          {moduleRow?.activeVersion ?? "-"}
                        </div>
                        <div className="mt-1 text-xs text-slate-500">
                          模型：{latestVersion?.selectedModel?.name || "未绑定"} / 来源：
                          {latestVersion?.generatedFromMetaSkillKey || "人工"}
                        </div>
                        <div className="mt-3 flex flex-wrap gap-2">
                          <form action={generateWorldSkillModuleAction}>
                            <input
                              type="hidden"
                              name="worldbookVersionId"
                              value={selectedVersion.id}
                            />
                            <input type="hidden" name="moduleKey" value={moduleKey} />
                            <button
                              type="submit"
                              className="rounded-md border border-slate-200 px-3 py-1.5 text-xs text-slate-700 hover:bg-slate-50"
                            >
                              {moduleRow ? "补生成" : "生成"}
                            </button>
                          </form>
                          {moduleRow ? (
                            <>
                              <form action={generateWorldSkillModuleAction}>
                                <input
                                  type="hidden"
                                  name="worldbookVersionId"
                                  value={selectedVersion.id}
                                />
                                <input type="hidden" name="moduleKey" value={moduleKey} />
                                <input type="hidden" name="force" value="true" />
                                <button
                                  type="submit"
                                  className="rounded-md border border-slate-200 px-3 py-1.5 text-xs text-slate-700 hover:bg-slate-50"
                                >
                                  重新生成
                                </button>
                              </form>
                              <Link
                                href={`/admin/world-skills?worldbookVersionId=${selectedVersion.id}&moduleId=${moduleRow.id}`}
                                className="rounded-md border border-slate-200 px-3 py-1.5 text-xs text-slate-700 hover:bg-slate-50"
                              >
                                查看
                              </Link>
                            </>
                          ) : null}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>

              <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
                {selectedModule ? (
                  <div className="space-y-8">
                    <div>
                      <h2 className="text-lg font-semibold text-slate-900">
                        模块详情：{selectedModule.moduleKey}
                      </h2>
                      <p className="mt-1 text-sm text-slate-500">
                        状态：{selectedModule.status} / 当前发布版本：v
                        {selectedModule.activeVersion ?? "-"}
                      </p>
                    </div>

                    <form action={createWorldSkillModuleVersionAction} className="space-y-4">
                      <input type="hidden" name="moduleId" value={selectedModule.id} />
                      <div className="grid gap-4 md:grid-cols-2">
                        <label className="space-y-2 text-sm md:col-span-2">
                          <span className="font-medium text-slate-700">模型</span>
                          <select
                            name="selectedModelId"
                            defaultValue={selectedModule.versions[0]?.selectedModelId ?? ""}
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
                        <label className="space-y-2 text-sm">
                          <span className="font-medium text-slate-700">系统提示词</span>
                          <textarea
                            name="systemPrompt"
                            rows={8}
                            defaultValue={selectedModule.versions[0]?.systemPrompt ?? ""}
                            className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-2 text-sm">
                          <span className="font-medium text-slate-700">用户提示词</span>
                          <textarea
                            name="userPrompt"
                            rows={8}
                            defaultValue={selectedModule.versions[0]?.userPrompt ?? ""}
                            className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-2 text-sm">
                          <span className="font-medium text-slate-700">输入参数 JSON</span>
                          <textarea
                            name="inputParams"
                            rows={5}
                            defaultValue={
                              selectedModule.versions[0]?.inputParams
                                ? JSON.stringify(selectedModule.versions[0]?.inputParams, null, 2)
                                : ""
                            }
                            className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-2 text-sm">
                          <span className="font-medium text-slate-700">模型参数 JSON</span>
                          <textarea
                            name="params"
                            rows={5}
                            defaultValue={
                              selectedModule.versions[0]?.params
                                ? JSON.stringify(selectedModule.versions[0]?.params, null, 2)
                                : ""
                            }
                            className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                          />
                        </label>
                        <label className="space-y-2 text-sm md:col-span-2">
                          <span className="font-medium text-slate-700">输出结构 JSON</span>
                          <textarea
                            name="outputSchema"
                            rows={6}
                            defaultValue={
                              selectedModule.versions[0]?.outputSchema
                                ? JSON.stringify(selectedModule.versions[0]?.outputSchema, null, 2)
                                : ""
                            }
                            className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                          />
                        </label>
                      </div>
                      <button
                        type="submit"
                        className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
                      >
                        另存为新版本
                      </button>
                    </form>

                    <div className="space-y-4">
                      <h3 className="text-base font-semibold text-slate-900">模块版本历史</h3>
                      {selectedModule.versions.map((version) => (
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
                              {version.isPublished ? "当前发布" : "草稿"}
                            </span>
                            <div className="text-xs text-slate-500">
                              模型：{version.selectedModel?.name || "未绑定"} / 来源：
                              {version.generatedFromMetaSkillKey || "人工"}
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
                            <form action={publishWorldSkillModuleVersionAction} className="mt-3">
                              <input type="hidden" name="moduleId" value={selectedModule.id} />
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
                    </div>
                  </div>
                ) : (
                  <div className="rounded-xl border border-dashed border-slate-200 p-8 text-sm leading-6 text-slate-500">
                    先选择一个模块，就可以查看它的生成来源、版本历史和人工编辑内容。
                  </div>
                )}
              </section>
            </>
          ) : (
            <section className="rounded-2xl border border-dashed border-slate-200 bg-white p-8 text-sm leading-6 text-slate-500 shadow-sm">
              还没有世界版本可供查看。
            </section>
          )}
        </div>
      </section>
    </main>
  );
}
