import { useEffect, useRef } from "react";

/** 应用内确认框，替代浏览器原生 confirm/alert。默认焦点在「取消」，Esc 取消，危险操作需明确点击。 */
export function ConfirmDialog({ title, message, confirmLabel, danger = false, busy = false, error, onConfirm, onCancel }: {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
  busy?: boolean;
  error?: string | null;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { cancelRef.current?.focus(); }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape" && !busy) onCancel(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onCancel]);
  return <div className="eden-dialog-scrim eden-scrim-fill" onMouseDown={(event) => { if (event.target === event.currentTarget && !busy) onCancel(); }}>
    <div role="alertdialog" aria-modal="true" aria-labelledby="eden-confirm-title" aria-describedby="eden-confirm-message" className="eden-dialog">
      <h2 id="eden-confirm-title">{title}</h2>
      <p id="eden-confirm-message">{message}</p>
      {error ? <p role="alert" className="!text-[var(--play-warning)]">{error}</p> : null}
      <div className="eden-dialog-actions">
        <button ref={cancelRef} type="button" disabled={busy} onClick={onCancel}>取消</button>
        <button type="button" disabled={busy} onClick={onConfirm} className={danger ? "eden-danger" : undefined}>{busy ? "处理中…" : confirmLabel}</button>
      </div>
    </div>
  </div>;
}
