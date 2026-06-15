import { notFound } from "next/navigation";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { WorldChatProvider } from "@/components/world-chat/WorldChatProvider";
import { WorldChatArea } from "@/components/world-chat/WorldChatArea";

export const dynamic = "force-dynamic";

export default async function WorldChatPage({
  params,
}: {
  params: Promise<{ slug: string }>;
}) {
  const { slug: rawSlug } = await params;
  const slug = decodeURIComponent(rawSlug);

  if (!isDatabaseConfigured()) {
    return (
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col gap-6 px-6 py-10">
        <section className="rounded-2xl border border-amber-200 bg-amber-50 p-8 text-sm leading-7 text-amber-800">
          当前未配置数据库，无法创建世界观。请先配置 DATABASE_URL。
        </section>
      </main>
    );
  }

  const project = await prisma.simulationProject.findUnique({
    where: { slug },
    select: {
      id: true,
      name: true,
      genre: true,
      slug: true,
      worldbooks: {
        orderBy: { updatedAt: "desc" },
        take: 1,
        select: { id: true, name: true },
      },
    },
  });

  if (!project) {
    notFound();
  }

  const hasWorldbook = project.worldbooks.length > 0;

  return (
    <main className="flex h-screen flex-col bg-white">
      {/* 顶部导航 */}
      <header className="flex items-center justify-between border-b border-slate-200 px-6 py-3">
        <div className="flex items-center gap-4">
          <a
            href={`/projects/${project.slug}/chat`}
            className="text-sm font-medium text-slate-500 hover:text-slate-700 transition-colors"
          >
            ← 返回
          </a>
          <h1 className="text-sm font-semibold text-slate-900">
            {project.name} · 世界观创建
          </h1>
          <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs text-slate-500">
            {project.genre}
          </span>
        </div>
        <div className="flex items-center gap-3">
          {hasWorldbook && (
            <span className="text-xs text-slate-400">
              已有世界观：{project.worldbooks[0].name}
            </span>
          )}
        </div>
      </header>

      {/* 聊天界面 */}
      <div className="flex-1 overflow-hidden">
        <WorldChatProvider
          projectId={project.id}
          projectName={project.name}
          genre={project.genre}
        >
          <WorldChatArea />
        </WorldChatProvider>
      </div>
    </main>
  );
}