import { useEffect, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import { fillMissingWorldRuntime, inspectWorldRuntime, type RuntimeBusyChange, type WorldRuntimeReadiness } from "@core/skill/world-runtime-bootstrap";

export function WorldRuntimeSetup({ worldbookVersionId, scopeKey, worldName, disabled = false, readOnly = false, hideWhenReady = false, isScopeCurrent, onCompleted, onOpenSettings, onBusyChange }: {
  worldbookVersionId: number;
  scopeKey: string;
  worldName: string;
  disabled?: boolean;
  readOnly?: boolean;
  hideWhenReady?: boolean;
  isScopeCurrent?: () => boolean;
  onCompleted?: () => void | Promise<void>;
  onOpenSettings?: () => void;
  onBusyChange?: (change: RuntimeBusyChange) => boolean | void;
}) {
  const [report, setReport] = useState<WorldRuntimeReadiness | null>(null);
  const [busy, setBusy] = useState(false);
  const [checking, setChecking] = useState(true);
  const [message, setMessage] = useState<string | null>(null);
  const epoch = useRef(0);
  const busyRef = useRef(false);
  const releaseBusyRef = useRef<(() => void) | null>(null);
  const scope = `${scopeKey}:${worldbookVersionId}`;
  const scopeRef = useRef(scope);
  scopeRef.current = scope;
  const scopeCurrentRef = useRef(isScopeCurrent);
  scopeCurrentRef.current = isScopeCurrent;
  useEffect(() => {
    const token = ++epoch.current;
    busyRef.current = false;
    setBusy(false); setChecking(true); setReport(null); setMessage(null);
    const current = () => epoch.current === token && scopeRef.current === scope && scopeCurrentRef.current?.() !== false;
    void inspectWorldRuntime(desktopApi, worldbookVersionId, current).then((result) => {
      if (current()) { setReport(result); setChecking(false); }
    });
    return () => {
      epoch.current += 1;
      releaseBusyRef.current?.();
      releaseBusyRef.current = null;
    };
  }, [worldbookVersionId, scope]);

  async function run(generate: boolean) {
    if (busyRef.current || disabled || generate && readOnly || scopeCurrentRef.current?.() === false) return;
    const lease = { scopeKey, worldbookVersionId, owner: Symbol("runtime-preparation") };
    if (onBusyChange?.({ ...lease, busy: true }) === false) return;
    busyRef.current = true; setBusy(true); setChecking(!generate); setMessage(null);
    const token = ++epoch.current;
    const current = () => epoch.current === token && scopeRef.current === scope && scopeCurrentRef.current?.() !== false;
    const release = () => onBusyChange?.({ ...lease, busy: false });
    releaseBusyRef.current = release;
    try {
      const result = generate
        ? await fillMissingWorldRuntime(desktopApi, worldbookVersionId, { isCurrent: current, onProgress: setReport })
        : await inspectWorldRuntime(desktopApi, worldbookVersionId, current);
      if (!current()) return;
      setReport(result);
      if (generate) await onCompleted?.();
    } catch (error) {
      if (current()) setMessage(`刷新准备状态失败：${error instanceof Error ? error.message : String(error)}。请重新检查，不会自动重试。`);
    } finally {
      if (releaseBusyRef.current === release) {
        releaseBusyRef.current = null;
        release();
      }
      if (current()) { busyRef.current = false; setBusy(false); setChecking(false); }
    }
  }

  const ready = report?.modules.filter((module) => module.state === "READY").length ?? 0;
  const missing = report?.modules.filter((module) => module.state === "MISSING" || module.state === "FAILED").length ?? 0;
  if (hideWhenReady && report && ready === report.modules.length && !busy && !message) return null;
  return <section aria-label="自定义世界技能" className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-4 py-3 text-xs">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div role="status" aria-live="polite" aria-atomic="true" className="min-w-0">
        <p className="font-medium text-[var(--text-secondary)]">{busy && !checking ? "正在生成自定义模块" : "自定义世界技能（高级，可选）"}{report ? ` · ${ready}/${report.modules.length} 项已发布` : ""}</p>
        <p className="mt-1 leading-5 text-[var(--text-muted)]">{readOnly ? "此版本仅供查看。需要调整时，请先复制为阶段草稿。" : "默认文字运行已提供内置流程，无需生成这些模块。需要调整本世界的写作或生成规则时再配置。"}</p>
        <p className="mt-1 break-words text-[var(--text-muted)]">{checking ? "正在检查已有记录…" : busy ? `正在为「${worldName}」准备，每项只请求一次。` : missing > 0 ? "只补齐尚未发布的准备项；已有版本会保留。" : ready === report?.modules.length ? "已准备就绪。" : "部分准备项尚未确认，可重新检查。"}</p>
      </div>
      <div className="flex flex-wrap gap-2">
        {missing > 0 && !readOnly ? <button type="button" disabled={busy || checking || disabled} onClick={() => void run(true)}
          className="rounded-lg bg-[var(--control-active-bg)] px-3 py-2 font-medium text-[var(--control-active-text)] disabled:opacity-50">{busy && !checking ? "生成中…" : `生成 ${missing} 项（调用模型）`}</button> : null}
        <button type="button" disabled={busy || checking || disabled} onClick={() => void run(false)}
          className="rounded-lg border border-[var(--glass-border)] px-3 py-2 text-[var(--text-secondary)] disabled:opacity-50">重新检查</button>
        {onOpenSettings && report?.modules.some((module) => module.state === "UNAVAILABLE") ? <button type="button" onClick={onOpenSettings}
          className="rounded-lg px-3 py-2 text-[var(--text-secondary)] underline underline-offset-4">打开世界技能</button> : null}
      </div>
    </div>
    {message ? <p role="alert" className="mt-2 break-words text-[var(--text-muted)]">{message}</p> : null}
    {report ? <details className="mt-2 text-[var(--text-muted)]">
      <summary className="cursor-pointer py-1">查看准备详情</summary>
      <p className="mt-1 leading-5">补齐会调用当前配置的模型。切换世界或离开页面会停止尚未发出的请求；已发出的请求仍可能完成。</p>
      <ul className="mt-2 space-y-2">
        {report.modules.map((module) => <li key={module.key} className="break-words leading-5">
          <span>{module.name} · {({ READY: "已就绪", MISSING: "尚未准备", UNAVAILABLE: "需检查", GENERATING: "准备中", FAILED: "未完成" })[module.state]}</span>
          {module.error ? <p className="text-[var(--text-faint)]">{module.error}</p> : null}
        </li>)}
      </ul>
    </details> : null}
  </section>;
}
