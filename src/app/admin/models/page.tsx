import Link from "next/link";
import { deleteModelAction, saveModelAction, toggleModelAction } from "@/app/actions/admin/model-action";
import { maskSensitive } from "@/lib/crypto";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { formatDateTime } from "@/lib/utils";

type SearchParams = Promise<Record<string, string | string[] | undefined>>;

function readParam(value: string | string[] | undefined) {
  return Array.isArray(value) ? value[0] : value;
}

export default async function AdminModelsPage({ searchParams }: { searchParams: SearchParams }) {
  const params = await searchParams;
  const editId = Number(readParam(params.edit));

  const [models, selectedModel] = isDatabaseConfigured()
    ? await Promise.all([
        prisma.modelConfig.findMany({
          orderBy: [{ isActive: "desc" }, { updatedAt: "desc" }],
          include: {
            _count: {
              select: {
                skills: true,
              },
            },
          },
        }),
        Number.isFinite(editId)
          ? prisma.modelConfig.findUnique({
              where: { id: editId },
            })
          : Promise.resolve(null),
      ])
    : [[], null];

  return (
    <main className="space-y-8">
      <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
        <h1 className="text-2xl font-bold text-slate-900">模型中心</h1>
        <p className="mt-2 text-sm leading-6 text-slate-600">
          这里先打通 Web 端第一版模型 CRUD。密钥会加密存储，后续再补供应商连通性校验和灰度策略。
        </p>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，本页会以空状态展示，表单不会真正写入数据库。
          </div>
        ) : null}
      </section>

      <section className="grid gap-6 lg:grid-cols-[360px_minmax(0,1fr)]">
        <div className="space-y-4 rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
          <div className="flex items-center justify-between">
            <h2 className="text-lg font-semibold text-slate-900">模型列表</h2>
            <Link href="/admin/models" className="text-sm text-blue-600 hover:underline">
              新建
            </Link>
          </div>
          <div className="space-y-3">
            {models.map((model) => (
              <div key={model.id} className="rounded-xl border border-slate-200 p-4">
                <div className="flex items-start justify-between gap-3">
                  <div>
                    <div className="font-medium text-slate-900">{model.name}</div>
                    <div className="mt-1 text-xs text-slate-500">
                      provider: {model.provider || "-"} / API: {model.apiUrl || "-"}
                    </div>
                  </div>
                  <span
                    className={`rounded-full px-2 py-1 text-xs ${
                      model.isActive ? "bg-emerald-100 text-emerald-700" : "bg-slate-200 text-slate-600"
                    }`}
                  >
                    {model.isActive ? "启用" : "停用"}
                  </span>
                  <span
                    className={`rounded-full px-2 py-1 text-xs ${
                      model.modelType === "EMBEDDING"
                        ? "bg-blue-100 text-blue-700"
                        : "bg-purple-100 text-purple-700"
                    }`}
                  >
                    {model.modelType === "EMBEDDING" ? "Embedding" : "Chat"}
                  </span>
                </div>
                <div className="mt-3 text-xs text-slate-500">
                  技能引用数：{model._count.skills} / 更新时间：{formatDateTime(model.updatedAt)}
                </div>
                <div className="mt-3 flex flex-wrap gap-2">
                  <Link
                    href={`/admin/models?edit=${model.id}`}
                    className="rounded-md border border-slate-200 px-3 py-1.5 text-xs text-slate-700 hover:bg-slate-50"
                  >
                    编辑
                  </Link>
                  <form action={toggleModelAction}>
                    <input type="hidden" name="id" value={model.id} />
                    <button
                      type="submit"
                      className="rounded-md border border-slate-200 px-3 py-1.5 text-xs text-slate-700 hover:bg-slate-50"
                    >
                      {model.isActive ? "停用" : "启用"}
                    </button>
                  </form>
                  <form action={deleteModelAction}>
                    <input type="hidden" name="id" value={model.id} />
                    <button
                      type="submit"
                      className="rounded-md border border-rose-200 px-3 py-1.5 text-xs text-rose-700 hover:bg-rose-50"
                    >
                      删除
                    </button>
                  </form>
                </div>
              </div>
            ))}
            {models.length === 0 ? (
              <div className="rounded-xl border border-dashed border-slate-200 p-6 text-sm text-slate-500">
                还没有模型配置，先创建第一条。
              </div>
            ) : null}
          </div>
        </div>

        <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
          <h2 className="text-lg font-semibold text-slate-900">
            {selectedModel ? `编辑模型 #${selectedModel.id}` : "创建模型"}
          </h2>
          <form action={saveModelAction} className="mt-6 grid gap-4 md:grid-cols-2">
            {selectedModel ? <input type="hidden" name="id" value={selectedModel.id} /> : null}

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">模型名称</span>
              <input
                name="name"
                defaultValue={selectedModel?.name ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="例如 qwen3-30b-a3b"
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">模型类型</span>
              <select
                name="modelType"
                defaultValue={selectedModel?.modelType ?? "CHAT"}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
              >
                <option value="CHAT">对话模型 (Chat)</option>
                <option value="EMBEDDING">嵌入模型 (Embedding)</option>
              </select>
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">Provider</span>
              <input
                name="provider"
                defaultValue={selectedModel?.provider ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="例如 openai / deepseek"
              />
            </label>

            <label className="space-y-2 text-sm md:col-span-2">
              <span className="font-medium text-slate-700">API 地址</span>
              <input
                name="apiUrl"
                defaultValue={selectedModel?.apiUrl ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="https://..."
              />
            </label>

            <label className="space-y-2 text-sm md:col-span-2">
              <span className="font-medium text-slate-700">API Key</span>
              {selectedModel?.apiKey ? (
                <span className="ml-2 inline-block rounded bg-slate-100 px-2 py-0.5 font-mono text-xs text-slate-500">
                  当前 Key：{maskSensitive(selectedModel.apiKey)}
                </span>
              ) : null}
              <textarea
                name="apiKey"
                rows={4}
                className="w-full rounded-md border border-slate-200 px-3 py-2 font-mono text-xs"
                placeholder={selectedModel ? "留空则不修改，输入新值覆盖" : "请输入 API Key"}
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">Access Key ID</span>
              {selectedModel?.accessKeyId ? (
                <span className="ml-2 inline-block rounded bg-slate-100 px-2 py-0.5 font-mono text-xs text-slate-500">
                  当前：{maskSensitive(selectedModel.accessKeyId)}
                </span>
              ) : null}
              <input
                name="accessKeyId"
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder={selectedModel ? "留空则不修改" : ""}
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">Secret Access Key</span>
              {selectedModel?.secretAccessKey ? (
                <span className="ml-2 inline-block rounded bg-slate-100 px-2 py-0.5 font-mono text-xs text-slate-500">
                  当前：{maskSensitive(selectedModel.secretAccessKey)}
                </span>
              ) : null}
              <input
                name="secretAccessKey"
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder={selectedModel ? "留空则不修改" : ""}
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">认证方式</span>
              <input
                name="authType"
                defaultValue={selectedModel?.authType ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">调用方式</span>
              <input
                name="callMethod"
                defaultValue={selectedModel?.callMethod ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">模型版本</span>
              <input
                name="modelVersion"
                defaultValue={selectedModel?.modelVersion ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
              />
            </label>

            <label className="space-y-2 text-sm">
              <span className="font-medium text-slate-700">区域</span>
              <input
                name="region"
                defaultValue={selectedModel?.region ?? ""}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
              />
            </label>

            <label className="md:col-span-2 flex items-center gap-3 text-sm text-slate-700">
              <input
                type="checkbox"
                name="isActive"
                defaultChecked={selectedModel ? selectedModel.isActive : true}
              />
              保存后默认启用模型
            </label>

            <div className="flex gap-3 pt-2 md:col-span-2">
              <button
                type="submit"
                className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
              >
                {selectedModel ? "保存修改" : "创建模型"}
              </button>
              {selectedModel ? (
                <Link
                  href="/admin/models"
                  className="rounded-md border border-slate-200 px-4 py-2 text-sm text-slate-700 hover:bg-slate-50"
                >
                  取消编辑
                </Link>
              ) : null}
            </div>
          </form>
        </div>
      </section>
    </main>
  );
}
