import Link from "next/link";

export const dynamic = "force-dynamic";

const navItems = [
  { href: "/admin", label: "后台首页" },
  { href: "/admin/models", label: "模型中心" },
  { href: "/admin/skills", label: "平台元技能" },
  { href: "/admin/world-skills", label: "世界技能包" },
  { href: "/admin/memories", label: "记忆中心" },
];

export default function AdminLayout({ children }: { children: React.ReactNode }) {
  return (
    <div className="min-h-screen bg-slate-50">
      <header className="border-b border-slate-200 bg-white">
        <div className="mx-auto flex max-w-7xl items-center justify-between px-6 py-4">
          <div>
            <div className="text-lg font-semibold text-slate-900">通用模拟器后台</div>
            <div className="text-sm text-slate-500">
              当前仍处于开发阶段，世界观中心、认证与运营能力会继续补齐
            </div>
          </div>
          <nav className="flex flex-wrap gap-3 text-sm text-slate-600">
            {navItems.map((item) => (
              <Link
                key={item.href}
                href={item.href}
                className="rounded-md px-3 py-2 transition hover:bg-slate-100 hover:text-slate-900"
              >
                {item.label}
              </Link>
            ))}
          </nav>
        </div>
      </header>
      <div className="mx-auto max-w-7xl px-6 py-8">{children}</div>
    </div>
  );
}
