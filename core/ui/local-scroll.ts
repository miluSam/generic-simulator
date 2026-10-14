/** Scroll only the intended reading surface, never its overflow-hidden ancestors. */
export function scrollReadingToEnd(container: Pick<HTMLElement, "scrollHeight" | "scrollTo"> | null): void {
  container?.scrollTo({ top: container.scrollHeight, behavior: "smooth" });
}

/** Reveal a confirmation within its own scrolling region, leaving the workspace fixed. */
export function revealInScrollRegion(container: HTMLElement | null, target: HTMLElement | null): void {
  if (!container || !target || !container.contains(target) || container.clientHeight <= 0) return;
  const viewportTop = container.getBoundingClientRect().top + container.clientTop;
  const viewportBottom = viewportTop + container.clientHeight;
  const bounds = target.getBoundingClientRect();
  let offset = 0;
  if (bounds.top < viewportTop || bounds.height > container.clientHeight) {
    offset = bounds.top - viewportTop;
  } else if (bounds.bottom > viewportBottom) {
    offset = bounds.bottom - viewportBottom;
  }
  if (!offset) return;
  const top = Math.max(0, Math.min(container.scrollTop + offset, container.scrollHeight - container.clientHeight));
  container.scrollTo({ top, behavior: "auto" });
}
