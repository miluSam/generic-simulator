import Link from "next/link";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";

const adminCards = [
  {
    title: "模型中心",
    description: "管理 LLM、密钥、API 地址、启停状态与默认策略。",
    href: "/admin/models",
  },
  {
    title: "平台元技能中心",
    description: "管理平台自身的元技能，它们负责生成世界版本专属的运行模块。",
    href: "/admin/skills",
  },
  {
    title: "世界技能包中心",
    description: "查看每个世界发布版本绑定的运行时技能模块、生成来源与发布状态。",
    href: "/admin/world-skills",
  },
  {
    title: "世界观中心",
    description: "导入模板、对话生成世界观，并在开始游戏前进行校对与编辑。",
    href: "#",
  },
  {
    title: "记忆中心",
    description: "查看结构化记忆、向量检索、语义搜索与索引管理。",
    href: "/admin/memories",
  },
  {
    title: "运行观测",
    description: "查看 LLM 日志、成本、错误分类、技能命中版本与耗时。",
    href: "#",
  },
  {
    title: "质量中心",
    description: "管理 Eval、回归结果、发布门禁与关键链路验收指标。",
    href: "#",
  },
];

export default async function AdminPage() {
  const [projectCount, modelCount, skillCount, publishedVersionCount] = isDatabaseConfigured()
    ? await Promise.all([
        prisma.simulationProject.count(),
        prisma.modelConfig.count(),
        prisma.skillTemplate.count(),
        prisma.skillVersion.count({ where: { isPublished: true } }),
      ])
    : [0, 0, 0, 0];

  return (
    <main className="space-y-8">
      <div className="mb-8">
        <p className="text-sm font-medium text-violet-600">后台首页</p>
        <h1 className="mt-2 text-3xl font-bold text-slate-900">通用模拟器后台</h1>
        <p className="mt-3 max-w-3xl text-sm leading-6 text-slate-600">
          当前后台先打通模型中心与技能中心，把 AI 能力从“硬编码提示词”抽象成“可配置技能”。
          后续的世界观中心、记忆中心、日志中心和质量中心都会围绕这条主线继续扩展。
        </p>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，后台统计面板会显示占位值。配置数据库后即可进入真实运行状态。
          </div>
        ) : null}
      </div>

      <div className="grid gap-4 md:grid-cols-4">
        <MetricCard label="模拟器项目" value={projectCount} />
        <MetricCard label="模型配置" value={modelCount} />
        <MetricCard label="平台元技能" value={skillCount} />
        <MetricCard label="已发布版本" value={publishedVersionCount} />
      </div>

      <div className="grid gap-6 md:grid-cols-2 xl:grid-cols-3">
        {adminCards.map((card) => (
          <Link
            key={card.title}
            href={card.href}
            className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm"
          >
            <h2 className="text-lg font-semibold text-slate-900">{card.title}</h2>
            <p className="mt-3 text-sm leading-6 text-slate-600">{card.description}</p>
          </Link>
        ))}
      </div>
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
