import Link from "next/link";
import prisma from "@/lib/prisma";
import { isDatabaseConfigured } from "@/lib/database";
import { archiveProjectAction, createProjectAction } from "@/app/actions/project/action";
import { formatDateTime } from "@/lib/utils";

export const dynamic = "force-dynamic";

const capabilityList = [
  "多模型接入与后台模型选择",
  "模板导入 / 对话生成两种世界观创建方式",
  "选项模式 / 对话模式双推进链路",
  "结构化记忆、长期记忆与永久记忆",
  "Prompt、日志、Eval、成本控制后台",
];

const milestoneList = [
  "第一阶段：完成去修仙化与领域重命名",
  "第二阶段：落地世界观模板导入与对话生成",
  "第三阶段：落地通用剧情推进与 prose 生成",
  "第四阶段：完成记忆压缩、永久记忆、防循环",
  "第五阶段：补齐后台、测试、可观测性与展示文档",
];

export default async function HomePage() {
  const projects = isDatabaseConfigured()
    ? await prisma.simulationProject.findMany({
        orderBy: [{ updatedAt: "desc" }],
        include: {
          _count: {
            select: {
              worldbooks: true,
              actors: true,
              narrativeNodes: true,
            },
          },
        },
      })
    : [];

  return (
    <main className="mx-auto flex min-h-screen max-w-7xl flex-col gap-8 px-6 py-10">
      <section className="rounded-2xl border border-slate-200 bg-white p-8 shadow-sm">
        <div className="flex flex-col gap-4 lg:flex-row lg:items-end lg:justify-between">
          <div className="max-w-3xl">
            <p className="text-sm font-medium text-blue-600">Web 主链路启动阶段</p>
            <h1 className="mt-2 text-4xl font-bold tracking-tight text-slate-900">
              通用模拟器
            </h1>
            <p className="mt-4 text-base leading-7 text-slate-600">
              这是基于 MOB.AI 工程基础重构出的新项目，目标是把“修仙题材专用叙事引擎”
              抽象成一个可承载多题材、多模型、多玩法模式的通用文本模拟平台。
            </p>
          </div>
          <div className="rounded-xl bg-slate-50 px-5 py-4 text-sm text-slate-600">
            <div>默认前台：`/`</div>
            <div>后台入口：`/admin`</div>
            <div>默认开发端口：`3017`</div>
          </div>
        </div>
      </section>

      <section className="grid gap-6 xl:grid-cols-[380px_minmax(0,1fr)]">
        <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
          <div className="flex items-center justify-between">
            <h2 className="text-xl font-semibold text-slate-900">创建模拟器项目</h2>
            <Link href="/admin" className="text-sm text-blue-600 hover:underline">
              进入后台
            </Link>
          </div>
          <form action={createProjectAction} className="mt-6 space-y-4">
            <label className="block space-y-2 text-sm">
              <span className="font-medium text-slate-700">项目名称</span>
              <input
                name="name"
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="例如：现代职场模拟器"
              />
            </label>
            <label className="block space-y-2 text-sm">
              <span className="font-medium text-slate-700">题材类型</span>
              <input
                name="genre"
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="例如：现代都市 / 悬疑 / 宫廷 / 末日"
              />
            </label>
            <label className="block space-y-2 text-sm">
              <span className="font-medium text-slate-700">默认推进模式</span>
              <select name="defaultMode" className="w-full rounded-md border border-slate-200 px-3 py-2">
                <option value="MIXED">MIXED</option>
                <option value="CHOICE">CHOICE</option>
                <option value="DIALOGUE">DIALOGUE</option>
              </select>
            </label>
            <label className="block space-y-2 text-sm">
              <span className="font-medium text-slate-700">项目描述</span>
              <textarea
                name="description"
                rows={5}
                className="w-full rounded-md border border-slate-200 px-3 py-2"
                placeholder="描述这个模拟器项目想表达的题材、体验和玩法重点"
              />
            </label>
            <button
              type="submit"
              className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-800"
            >
              创建项目
            </button>
          </form>
        </div>

        <div className="grid gap-6">
          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
            <h2 className="text-xl font-semibold text-slate-900">核心能力</h2>
            <ul className="mt-4 space-y-3 text-sm leading-6 text-slate-600">
              {capabilityList.map((item) => (
                <li key={item}>- {item}</li>
              ))}
            </ul>
          </div>

          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
            <h2 className="text-xl font-semibold text-slate-900">当前里程碑</h2>
            <ul className="mt-4 grid gap-3 text-sm leading-6 text-slate-600 md:grid-cols-2">
              {milestoneList.map((item) => (
                <li key={item}>- {item}</li>
              ))}
            </ul>
          </div>
        </div>
      </section>

      <section className="rounded-2xl border border-slate-200 bg-white p-6 shadow-sm">
        <div className="flex items-center justify-between">
          <h2 className="text-xl font-semibold text-slate-900">项目列表</h2>
          <span className="text-sm text-slate-500">{projects.length} 个项目</span>
        </div>
        {!isDatabaseConfigured() ? (
          <div className="mt-4 rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm leading-6 text-amber-800">
            当前未配置 `DATABASE_URL`，所以项目列表以空状态显示。配置数据库后，这里会展示真实项目数据。
          </div>
        ) : null}
        <div className="mt-6 grid gap-4 lg:grid-cols-2">
          {projects.map((project) => (
            <div key={project.id} className="rounded-2xl border border-slate-200 p-5">
              <div className="flex flex-col gap-3 md:flex-row md:items-start md:justify-between">
                <div>
                  <div className="text-lg font-semibold text-slate-900">{project.name}</div>
                  <div className="mt-1 text-sm text-slate-500">
                    题材：{project.genre} / 状态：{project.status} / 模式：{project.defaultMode}
                  </div>
                </div>
                <div className="text-xs text-slate-500">更新时间：{formatDateTime(project.updatedAt)}</div>
              </div>
              <p className="mt-4 text-sm leading-6 text-slate-600">
                {project.description || "这个项目还没有填写描述。"}
              </p>
              <div className="mt-4 flex flex-wrap gap-4 text-xs text-slate-500">
                <span>世界观：{project._count.worldbooks}</span>
                <span>角色：{project._count.actors}</span>
                <span>叙事节点：{project._count.narrativeNodes}</span>
              </div>
              <div className="mt-5 flex flex-wrap gap-3">
                <Link
                  href={`/projects/${project.slug}/chat`}
                  className="rounded-md bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-500"
                >
                  进入聊天
                </Link>
                <Link
                  href={`/projects/${project.slug}`}
                  className="rounded-md border border-slate-200 px-4 py-2 text-sm text-slate-700 hover:bg-slate-50"
                >
                  项目详情
                </Link>
                {project.status !== "ARCHIVED" ? (
                  <form action={archiveProjectAction}>
                    <input type="hidden" name="id" value={project.id} />
                    <button
                      type="submit"
                      className="rounded-md border border-slate-200 px-4 py-2 text-sm text-slate-700 hover:bg-slate-50"
                    >
                      归档
                    </button>
                  </form>
                ) : null}
              </div>
            </div>
          ))}
          {projects.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-slate-200 p-8 text-sm leading-6 text-slate-500 lg:col-span-2">
              还没有任何模拟器项目。先创建一个项目，下一步就可以给它接入世界观、Prompt 和叙事节点。
            </div>
          ) : null}
        </div>
      </section>
    </main>
  );
}
