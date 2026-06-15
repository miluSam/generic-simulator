import { reindexProjectMemories, deleteMemoryVectors } from "@/app/actions/admin/memory-action";
import { searchSimilarKnowledge } from "@/lib/vector/knowledge-service";
import { searchSimilarMemories } from "@/lib/vector/memory-service";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { formatDateTime } from "@/lib/utils";

export const dynamic = "force-dynamic";

type SearchParams = Promise<Record<string, string | string[] | undefined>>;

function readParam(value: string | string[] | undefined) {
  return Array.isArray(value) ? value[0] : value;
}

export default async function AdminMemoriesPage({ searchParams }: { searchParams: SearchParams }) {
  const params = await searchParams;
  const tab = readParam(params.tab) ?? "memories";
  const projectId = Number(readParam(params.projectId)) || 0;
  const query = readParam(params.query) ?? "";

  const projects = isDatabaseConfigured()
    ? await prisma.simulationProject.findMany({ orderBy: { updatedAt: "desc" } })
    : [];

  return (
    <main className="space-y-8">
      <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
        <h1 className="text-2xl font-bold text-slate-900">记忆中心</h1>
        <p className="mt-2 text-sm leading-6 text-slate-600">
          查看结构化记忆、向量语义检索、世界知识索引与向量管理。
        </p>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，本页会以空状态展示。
          </div>
        ) : null}
      </section>

      {/* Tab 导航 */}
      <div className="flex gap-2 border-b border-slate-200 pb-2">
        {[
          { key: "memories", label: "记忆列表" },
          { key: "search", label: "向量搜索" },
          { key: "knowledge", label: "世界知识" },
        ].map((t) => (
          <a
            key={t.key}
            href={`/admin/memories?tab=${t.key}&projectId=${projectId || ""}`}
            className={`rounded-md px-4 py-2 text-sm transition ${
              tab === t.key
                ? "bg-slate-900 text-white"
                : "text-slate-600 hover:bg-slate-100"
            }`}
          >
            {t.label}
          </a>
        ))}
      </div>

      {/* 项目选择器 */}
      <form className="flex items-center gap-4" method="get" action="/admin/memories">
        <input type="hidden" name="tab" value={tab} />
        <label className="text-sm font-medium text-slate-700">选择项目：</label>
        <select
          name="projectId"
          defaultValue={projectId || ""}
          className="rounded-md border border-slate-200 px-3 py-2 text-sm"
        >
          <option value="">-- 选择项目 --</option>
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name} (#{p.id})
            </option>
          ))}
        </select>
        <button type="submit" className="rounded-md border border-slate-200 px-3 py-2 text-sm hover:bg-slate-50">
          切换
        </button>
      </form>

      {/* Tab 内容 */}
      {tab === "memories" && <MemoriesTab projectId={projectId} />}
      {tab === "search" && <SearchTab projectId={projectId} query={query} />}
      {tab === "knowledge" && <KnowledgeTab projectId={projectId} query={query} />}
    </main>
  );
}

// ── Tab 1: 记忆列表 ──

async function MemoriesTab({ projectId }: { projectId: number }) {
  if (!projectId) {
    return (
      <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
        请先选择一个项目
      </div>
    );
  }

  const [memories, memoryCount] = await Promise.all([
    prisma.memoryEntry.findMany({
      where: { projectId },
      orderBy: [{ importance: "desc" }, { updatedAt: "desc" }],
      take: 50,
    }),
    prisma.memoryEntry.count({ where: { projectId } }),
  ]);

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between">
        <h2 className="text-lg font-semibold text-slate-900">
          记忆列表（{memoryCount} 条，显示前 50 条）
        </h2>
        <div className="flex gap-2">
          <form action={reindexProjectMemories}>
            <input type="hidden" name="projectId" value={projectId} />
            <button
              type="submit"
              className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
            >
              全部重建索引
            </button>
          </form>
          <form action={deleteMemoryVectors}>
            <input type="hidden" name="projectId" value={projectId} />
            <button
              type="submit"
              className="rounded-md border border-rose-200 px-4 py-2 text-sm text-rose-700 hover:bg-rose-50"
            >
              清除向量
            </button>
          </form>
        </div>
      </div>

      <div className="overflow-x-auto rounded-xl border border-slate-200">
        <table className="min-w-full text-sm">
          <thead className="bg-slate-50 text-left">
            <tr>
              <th className="px-4 py-3 font-medium text-slate-700">ID</th>
              <th className="px-4 py-3 font-medium text-slate-700">类型</th>
              <th className="px-4 py-3 font-medium text-slate-700">Key</th>
              <th className="px-4 py-3 font-medium text-slate-700">重要性</th>
              <th className="px-4 py-3 font-medium text-slate-700">永久</th>
              <th className="px-4 py-3 font-medium text-slate-700">已压缩</th>
              <th className="px-4 py-3 font-medium text-slate-700">内容预览</th>
              <th className="px-4 py-3 font-medium text-slate-700">更新时间</th>
            </tr>
          </thead>
          <tbody>
            {memories.map((mem) => (
              <tr key={mem.id} className="border-t border-slate-100">
                <td className="px-4 py-3 font-mono text-xs">{mem.id}</td>
                <td className="px-4 py-3">
                  <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs">{mem.type}</span>
                </td>
                <td className="px-4 py-3 font-mono text-xs text-slate-500 max-w-[200px] truncate">
                  {mem.memoryKey}
                </td>
                <td className="px-4 py-3">{mem.importance}</td>
                <td className="px-4 py-3">{mem.isPermanent ? "✅" : "—"}</td>
                <td className="px-4 py-3">{mem.isCompressed ? "✅" : "—"}</td>
                <td className="px-4 py-3 max-w-[300px] truncate text-slate-500">
                  {JSON.stringify(mem.content).slice(0, 80)}
                </td>
                <td className="px-4 py-3 text-xs text-slate-400">{formatDateTime(mem.updatedAt)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

// ── Tab 2: 向量搜索 ──

async function SearchTab({ projectId, query }: { projectId: number; query: string }) {
  if (!projectId) {
    return (
      <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
        请先选择一个项目
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <form className="flex gap-3" method="get" action="/admin/memories">
        <input type="hidden" name="tab" value="search" />
        <input type="hidden" name="projectId" value={projectId} />
        <input
          name="query"
          defaultValue={query}
          placeholder="输入搜索文本，如：角色遇到了什么危险？"
          className="flex-1 rounded-md border border-slate-200 px-4 py-3 text-sm"
        />
        <button
          type="submit"
          className="rounded-md bg-slate-900 px-6 py-3 text-sm font-medium text-white hover:bg-slate-800"
        >
          语义搜索
        </button>
      </form>

      {query ? <SearchResults projectId={projectId} query={query} /> : (
        <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
          输入搜索文本后点击"语义搜索"查看结果
        </div>
      )}
    </div>
  );
}

async function SearchResults({ projectId, query }: { projectId: number; query: string }) {
  const results = await searchSimilarMemories(projectId, query, { limit: 10 });

  if (results.length === 0) {
    return (
      <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
        未找到相关记忆（可能尚未配置 Embedding 模型或索引为空）
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium text-slate-700">
        搜索结果（{results.length} 条）
      </h3>
      {results.map((r, i) => (
        <div key={i} className="rounded-xl border border-slate-200 p-4">
          <div className="flex items-center justify-between">
            <span className="rounded-full bg-blue-100 px-2 py-0.5 text-xs text-blue-700">
              {r.type}
            </span>
            <span className="text-xs text-slate-400">
              相似度：{(1 - r.score).toFixed(4)} | ID: {r.memoryId}
            </span>
          </div>
          <p className="mt-2 text-sm text-slate-700">{r.text}</p>
        </div>
      ))}
    </div>
  );
}

// ── Tab 3: 世界知识 ──

async function KnowledgeTab({ projectId, query }: { projectId: number; query: string }) {
  if (!projectId) {
    return (
      <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
        请先选择一个项目
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <form className="flex gap-3" method="get" action="/admin/memories">
        <input type="hidden" name="tab" value="knowledge" />
        <input type="hidden" name="projectId" value={projectId} />
        <input
          name="query"
          defaultValue={query}
          placeholder="搜索世界知识，如：这个世界有哪些势力？"
          className="flex-1 rounded-md border border-slate-200 px-4 py-3 text-sm"
        />
        <button
          type="submit"
          className="rounded-md bg-slate-900 px-6 py-3 text-sm font-medium text-white hover:bg-slate-800"
        >
          搜索
        </button>
      </form>

      {query ? <KnowledgeResults projectId={projectId} query={query} /> : (
        <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
          输入搜索文本后点击"搜索"查看世界知识检索结果
        </div>
      )}
    </div>
  );
}

async function KnowledgeResults({ projectId, query }: { projectId: number; query: string }) {
  const results = await searchSimilarKnowledge(projectId, query, 10);

  if (results.length === 0) {
    return (
      <div className="rounded-xl border border-dashed border-slate-200 p-8 text-center text-sm text-slate-500">
        未找到相关世界知识（可能尚未配置 Embedding 模型或世界知识索引为空）
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium text-slate-700">
        搜索结果（{results.length} 条）
      </h3>
      {results.map((r, i) => (
        <div key={i} className="rounded-xl border border-slate-200 p-4">
          <div className="flex items-center justify-between">
            <span className="rounded-full bg-violet-100 px-2 py-0.5 text-xs text-violet-700">
              {r.category}
            </span>
            <span className="text-xs text-slate-400">
              相似度：{(1 - r.score).toFixed(4)}
            </span>
          </div>
          <p className="mt-2 text-sm text-slate-700">{r.text}</p>
        </div>
      ))}
    </div>
  );
}