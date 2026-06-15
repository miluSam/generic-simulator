import { notFound } from "next/navigation";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";
import { InGameChat } from "@/components/chat/InGameChat";
import type { ChatMessage, NarrativeState } from "@/hooks/useChatReducer";

export const dynamic = "force-dynamic";

export default async function ChatPage({ params }: { params: Promise<{ slug: string }> }) {
  const { slug: rawSlug } = await params;
  const slug = decodeURIComponent(rawSlug);

  if (!isDatabaseConfigured()) {
    return (
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col gap-6 px-6 py-10">
        <section className="rounded-2xl border border-amber-200 bg-amber-50 p-8 text-sm leading-7 text-amber-800">
          当前未配置数据库，聊天界面无法使用。请先配置 DATABASE_URL 并执行 prisma db push。
        </section>
      </main>
    );
  }

  const project = await prisma.simulationProject.findUnique({
    where: { slug },
    include: {
      worldbooks: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      actors: {
        where: { isPlayable: true },
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      states: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      narrativeNodes: {
        orderBy: { createdAt: "desc" },
        take: 20,
        include: {
          segment: true,
        },
      },
    },
  });

  if (!project) {
    notFound();
  }

  const worldbook = project.worldbooks[0];
  const actor = project.actors[0];
  const latestState = project.states[0];

  // 构建初始消息
  const initialMessages: ChatMessage[] = buildInitialMessages(project.narrativeNodes);

  // 构建初始叙事状态
  const initialNarrativeState: NarrativeState = {
    currentScene: latestState?.currentScene || "未知场景",
    currentTask: latestState?.currentTask || "等待开始",
    currentTime: latestState?.currentTime || "第一幕",
  };

  // 项目信息
  const projectInfo = {
    projectName: project.name,
    genre: project.genre,
    worldName: worldbook?.name || project.name,
    worldSummary: worldbook?.summary || "一个尚待展开的世界",
    worldTone: null as string | null,
    worldBackground: null as string | null,
    playableActorName: actor?.name || "主控角色",
    playableActorRole: actor?.role || null,
    playableActorBiography: actor?.biography || null,
  };

  const worldbookVersionId = worldbook?.publishedVersionId;
  const isNewGame = project.narrativeNodes.length === 0;
  const parentNodeId = project.narrativeNodes[0]?.id ?? null;

  // 如果没有世界观，显示引导页面
  if (!worldbook || !actor || !latestState) {
    return (
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col items-center justify-center gap-6 px-6 py-10">
        <div className="text-center">
          <div className="mb-4 text-5xl">🌍</div>
          <h1 className="text-2xl font-bold text-slate-900">{project.name}</h1>
          <p className="mt-2 text-sm leading-6 text-slate-500">
            还没有创建世界观。请先创建世界观，然后才能开始冒险。
          </p>
          <div className="mt-6 flex items-center justify-center gap-4">
            <a
              href={`/projects/${project.slug}/world-chat`}
              className="rounded-xl bg-blue-600 px-6 py-3 text-sm font-medium text-white hover:bg-blue-500 transition-colors"
            >
              对话创建世界观
            </a>
            <a
              href={`/projects/${project.slug}`}
              className="rounded-xl border border-slate-200 px-6 py-3 text-sm font-medium text-slate-700 hover:bg-slate-50 transition-colors"
            >
              传统方式创建
            </a>
          </div>
        </div>
      </main>
    );
  }

  // 如果没有世界版本 ID，提示先生成
  if (!worldbookVersionId) {
    return (
      <main className="mx-auto flex min-h-screen max-w-4xl flex-col items-center justify-center gap-6 px-6 py-10">
        <div className="text-center">
          <div className="mb-4 text-5xl">📦</div>
          <h1 className="text-2xl font-bold text-slate-900">{project.name}</h1>
          <p className="mt-2 text-sm leading-6 text-slate-500">
            世界观已创建，但还没有发布版本。请先发布世界观版本。
          </p>
          <div className="mt-6">
            <a
              href={`/projects/${project.slug}`}
              className="rounded-xl border border-slate-200 px-6 py-3 text-sm font-medium text-slate-700 hover:bg-slate-50 transition-colors"
            >
              前往项目页面
            </a>
          </div>
        </div>
      </main>
    );
  }

  return (
    <main className="flex h-screen flex-col bg-white">
      {/* 顶部导航 */}
      <header className="flex items-center justify-between border-b border-slate-200 px-6 py-3">
        <div className="flex items-center gap-4">
          <a href="/" className="text-sm font-medium text-slate-500 hover:text-slate-700 transition-colors">
            ← 返回
          </a>
          <h1 className="text-sm font-semibold text-slate-900">{project.name}</h1>
          <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs text-slate-500">
            {project.genre}
          </span>
        </div>
        <div className="flex items-center gap-3">
          <a
            href={`/projects/${project.slug}`}
            className="text-xs text-slate-400 hover:text-slate-600 transition-colors"
          >
            旧版页面
          </a>
        </div>
      </header>

      {/* 聊天界面 */}
      <div className="flex-1 overflow-hidden">
        <InGameChat
          projectId={project.id}
          worldbookVersionId={worldbookVersionId}
          actorId={actor.id}
          initialMessages={initialMessages}
          initialNarrativeState={initialNarrativeState}
          projectInfo={projectInfo}
          parentNodeId={parentNodeId}
          isNewGame={isNewGame}
        />
      </div>
    </main>
  );
}

/**
 * 从已有叙事节点构建初始消息列表
 * 将 NarrativeNode 的 prose 作为 AI 消息，inputText 作为用户消息
 */
function buildInitialMessages(nodes: Array<{
  id: number;
  nodeType: string;
  mode: string;
  inputText: string | null;
  selectedChoice: string | null;
  segment: { prose: string } | null;
  createdAt: Date;
}>): ChatMessage[] {
  const messages: ChatMessage[] = [];
  // 按时间正序排列
  const sorted = [...nodes].reverse();

  for (const node of sorted) {
    const userText = node.inputText || node.selectedChoice;
    if (userText && node.nodeType !== "START") {
      messages.push({
        id: `node-${node.id}-user`,
        role: "user",
        content: userText,
        timestamp: new Date(node.createdAt).getTime(),
      });
    }

    if (node.segment?.prose) {
      messages.push({
        id: `node-${node.id}-ai`,
        role: "assistant",
        content: node.segment.prose,
        timestamp: new Date(node.createdAt).getTime() + 1,
      });
    }
  }

  return messages;
}