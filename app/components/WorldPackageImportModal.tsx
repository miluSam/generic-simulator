import { useState, type ChangeEvent } from "react";
import { desktopApi } from "@app/tauri/api";
import type { ImportWorldPackageResult, WorldPackagePreview } from "@app/tauri/types";

export function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}

export function base64ToBlob(base64: string, mimeType: string): Blob {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: mimeType });
}

export function WorldPackageImportModal({
  onClose,
  onImported,
  initialPreview = null,
}: {
  onClose: () => void;
  onImported: (result: ImportWorldPackageResult) => Promise<void>;
  initialPreview?: WorldPackagePreview | null;
}) {
  const [fileName, setFileName] = useState<string>("");
  const [contentBase64, setContentBase64] = useState<string>("");
  const [preview, setPreview] = useState<WorldPackagePreview | null>(initialPreview);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleFileChange(event: ChangeEvent<HTMLInputElement>) {
    const input = event.currentTarget;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    setBusy(true);
    setError(null);
    setPreview(null);
    try {
      const buffer = await file.arrayBuffer();
      const encoded = arrayBufferToBase64(buffer);
      setFileName(file.name);
      setContentBase64(encoded);
      const checked = await desktopApi.previewWorldPackage({ fileName: file.name, contentBase64: encoded });
      setPreview(checked);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function handleConfirmImport() {
    if (!preview?.valid || !contentBase64 || busy) return;
    setBusy(true);
    setError(null);
    try {
      const imported = await desktopApi.importWorldPackage({ fileName, contentBase64 });
      await onImported(imported);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="model-drawer-backdrop" onClick={onClose}>
      <aside
        role="dialog"
        aria-modal="true"
        aria-label="导入世界包"
        className="model-play-drawer"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="model-drawer-header">
          <div className="min-w-0 flex-1">
            <h3 className="text-base font-semibold text-[var(--text-primary)]">导入 .yidian 世界包</h3>
            <p className="mt-0.5 text-xs text-[var(--text-muted)]">支持纯净世界种子包（.yidian.json / .yidian.zip）与单分支时间线存档包</p>
          </div>
          <button type="button" className="play-link rounded-lg px-2.5 py-1 text-xs" onClick={onClose}>关闭</button>
        </div>

        <div className="model-drawer-body space-y-4">
          <section className="model-drawer-card space-y-2.5">
            <label className="block text-xs font-medium text-[var(--text-secondary)]">
              选择本地世界包文件
              <input
                type="file"
                accept=".json,.zip,.yidian"
                disabled={busy}
                className="mt-2 block w-full text-xs text-[var(--text-muted)]"
                onChange={(event) => void handleFileChange(event)}
              />
            </label>
            <p className="text-[11px] leading-5 text-[var(--text-faint)]">
              导入前将自动执行五步沙箱预检：体积与路径安全检查、SHA256 完整性校验、零密钥扫描、首章可达性预演及同名自动编号。
            </p>
          </section>

          {busy ? <p role="status" className="text-xs text-[var(--text-muted)]">正在校验并处理世界包…</p> : null}
          {error ? <div role="alert" className="play-notice">{error}</div> : null}

          {preview ? (
            <section className="model-drawer-card space-y-2.5" aria-label="世界包预检结果">
              <div className="flex items-center justify-between gap-2">
                <h4 className="text-sm font-semibold text-[var(--text-primary)]">
                  {preview.manifest?.title ?? fileName ?? "世界包"}
                </h4>
                <span className="model-slot-badge">
                  {preview.valid ? "预检通过" : "预检拦截"}
                </span>
              </div>
              {preview.manifest?.summary ? (
                <p className="text-xs leading-5 text-[var(--text-secondary)]">{preview.manifest.summary}</p>
              ) : null}
              <div className="flex flex-wrap gap-1.5 text-[11px]">
                {preview.packageKind ? (
                  <span className="model-slot-badge">
                    {preview.packageKind === "SAVE_ARCHIVE" ? "时间线存档包" : "纯净世界种子包"}
                  </span>
                ) : null}
                {preview.manifest?.genre ? <span className="model-slot-badge">{preview.manifest.genre}</span> : null}
                {preview.valid ? (
                  <span className="model-slot-badge">
                    {preview.chapterCount} 章 · {preview.turnCount} 回合 · {preview.eventCount} 事件
                  </span>
                ) : null}
              </div>
              {preview.manifest?.requiredModules?.length ? (
                <p className="text-xs text-[var(--text-muted)]">
                  启用模块：{preview.manifest.requiredModules.join("、")}
                </p>
              ) : null}
              {preview.resolvedTitle && preview.manifest && preview.resolvedTitle !== preview.manifest.title ? (
                <p className="text-xs text-[var(--play-accent)]">
                  检测到同名世界，导入后将自动命名为「{preview.resolvedTitle}」（不覆盖现有世界）。
                </p>
              ) : null}
              {preview.errors.length ? (
                <ul className="space-y-1 text-xs text-[var(--play-danger)]" aria-label="预检错误">
                  {preview.errors.map((msg, idx) => <li key={idx}>• {msg}</li>)}
                </ul>
              ) : null}
              {preview.valid ? (
                <button
                  type="button"
                  disabled={busy || !contentBase64}
                  className="play-action play-primary rounded-lg px-4 py-2 text-xs font-medium disabled:opacity-50"
                  onClick={() => void handleConfirmImport()}
                >
                  {busy ? "正在导入…" : "确认导入并进入世界"}
                </button>
              ) : null}
            </section>
          ) : null}
        </div>
      </aside>
    </div>
  );
}
