import { useEffect, useMemo, useRef, useState } from "react";
import { typewriterVisibleCount } from "../../../core/state-machine/turn-phase";

function prefersReducedMotion() {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

/**
 * 已提交正文的逐字呈现。文本本身完整且已保存，只是展示节奏；
 * 点击即可显示全文，系统设置减少动态效果时直接显示全文。
 */
export function TypewriterProse({ text, className, onDone }: { text: string; className?: string; onDone?: () => void }) {
  const chars = useMemo(() => Array.from(text), [text]);
  const [visible, setVisible] = useState(() => prefersReducedMotion() ? chars.length : 0);
  const onDoneRef = useRef(onDone);
  onDoneRef.current = onDone;

  useEffect(() => {
    if (visible >= chars.length) { onDoneRef.current?.(); return; }
    const startedAt = performance.now();
    let frame = 0;
    const tick = () => {
      const next = typewriterVisibleCount(chars.length, performance.now() - startedAt);
      setVisible(next);
      if (next < chars.length) frame = window.requestAnimationFrame(tick);
    };
    frame = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frame);
    // 只在文本变化或被跳过时重启
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chars, visible >= chars.length]);

  const typing = visible < chars.length;
  return <div className={className} data-typing={typing || undefined} onClick={typing ? () => setVisible(chars.length) : undefined}
    title={typing ? "点击显示全文" : undefined}>
    <span className="sr-only">{text}</span>
    <span aria-hidden="true">{chars.slice(0, visible).join("")}</span>
    {typing ? <span aria-hidden="true" className="typewriter-caret" /> : null}
  </div>;
}
