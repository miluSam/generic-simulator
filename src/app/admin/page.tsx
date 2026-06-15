import Link from "next/link";
import { isDatabaseConfigured } from "@/lib/database";
import prisma from "@/lib/prisma";

const adminCards = [
  {
    title: "模型中心",
    description: "管理主流 LLM、密钥、API 地址、启停状态与默认策略。",
    href: "/admin/models",
  },
  {
    title: "平台元 Prompt 中心",
    description: "管理平台自身的元 Prompt，它们负责生成世界版本专属的运行模块。",
    href: "/admin/prompts",
  },
  {
    title: "世界 Prompt 包中心",
    description: "查看每个世界发布版本绑定的运行时 Prompt 模块、生成来源与发布状态。",
    href: "/admin/world-prompts",
  },
  {
    title: "世界观中心",
    description: "导入模板、对话生成世界观，并在开始游戏前进行校对与编辑。",
    href: "#",
  },
  {
    title: "记忆中心",
    description: "查看结构化记忆、压缩摘要、永久记忆与循环检测信号。",
    href: "#",
  },
  {
    title: "运行观测",
    description: "查看 LLM 日志、成本、错误分类、提示词命中版本与耗时。",
    href: "#",
  },
  {
    title: "质量中心",
    description: "管理 Eval、回归结果、发布门禁与关键链路验收指标。",
    href: "#",
  },
];

export default async function AdminPage() {
  const [projectCount, modelCount, promptCount, publishedVersionCount] = isDatabaseConfigured()
    ? await Promise.all([
        prisma.simulationProject.count(),
        prisma.modelConfig.count(),
        prisma.promptTemplate.count(),
        prisma.promptVersion.count({ where: { isPublished: true } }),
      ])
    : [0, 0, 0, 0];

  return (
    <main className="space-y-8">
      <div className="mb-8">
        <p className="text-sm font-medium text-violet-600">后台首页</p>
        <h1 className="mt-2 text-3xl font-bold text-slate-900">通用模拟器后台</h1>
        <p className="mt-3 max-w-3xl text-sm leading-6 text-slate-600">
          后台第一轮先打通模型中心和 Prompt 中心，把 AI 配置能力从代码中抽出来。世界观中心、
          记忆中心、日志中心和质量中心会沿着这个壳继续长。
        </p>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，后台统计面板显示为占位值。配置数据库后即可进入真实运营模式。
          </div>
        ) : null}
      </div>

      <div className="grid gap-4 md:grid-cols-4">
        <MetricCard label="模拟器项目" value={projectCount} />
        <MetricCard label="模型配置" value={modelCount} />
        <MetricCard label="平台元 Prompt" value={promptCount} />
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
