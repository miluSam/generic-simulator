import { describe, expect, it, vi } from "vitest";
import { revealInScrollRegion, scrollReadingToEnd } from "@core/ui/local-scroll";

function region(targetTop: number, targetHeight: number) {
  const ancestor = { scrollTop: 0, scrollTo: vi.fn() };
  const target = {
    getBoundingClientRect: () => ({ top: targetTop, bottom: targetTop + targetHeight, height: targetHeight }),
    scrollIntoView: vi.fn(),
  };
  const container = {
    parentElement: ancestor, scrollTop: 100, scrollHeight: 900, clientHeight: 200, clientTop: 2,
    getBoundingClientRect: () => ({ top: 400 }),
    contains: (node: unknown) => node === target,
    scrollTo: vi.fn(),
  };
  return { ancestor, target, container, reveal: () => revealInScrollRegion(container as unknown as HTMLElement, target as unknown as HTMLElement) };
}

describe("workspace-local scrolling", () => {
  it("scrolls new reading content only inside its reading viewport", () => {
    const { container, ancestor, target } = region(1000, 80);
    scrollReadingToEnd(container);
    expect(container.scrollTo).toHaveBeenCalledExactlyOnceWith({ top: 900, behavior: "smooth" });
    expect(ancestor.scrollTo).not.toHaveBeenCalled();
    expect(ancestor.scrollTop).toBe(0);
    expect(target.scrollIntoView).not.toHaveBeenCalled();
    expect(() => scrollReadingToEnd(null)).not.toThrow();
  });

  it("reveals a clipped confirmation locally without scrolling the hidden workspace shell", () => {
    const below = region(570, 100);
    below.reveal();
    expect(below.container.scrollTo).toHaveBeenCalledExactlyOnceWith({ top: 168, behavior: "auto" });
    expect(below.ancestor.scrollTop).toBe(0);
    expect(below.ancestor.scrollTo).not.toHaveBeenCalled();
    expect(below.target.scrollIntoView).not.toHaveBeenCalled();
    const above = region(350, 40);
    above.reveal();
    expect(above.container.scrollTo).toHaveBeenCalledExactlyOnceWith({ top: 48, behavior: "auto" });
  });

  it("leaves a visible confirmation stationary and starts an oversized one at its beginning", () => {
    const visible = region(410, 100);
    visible.reveal();
    expect(visible.container.scrollTo).not.toHaveBeenCalled();
    const oversized = region(450, 300);
    oversized.reveal();
    expect(oversized.container.scrollTo).toHaveBeenCalledExactlyOnceWith({ top: 148, behavior: "auto" });
  });

  it("ignores stale targets and hidden regions, and clamps to the region's valid range", () => {
    const stale = region(800, 100);
    revealInScrollRegion(stale.container as unknown as HTMLElement, {} as HTMLElement);
    expect(stale.container.scrollTo).not.toHaveBeenCalled();
    stale.container.clientHeight = 0;
    stale.reveal();
    expect(stale.container.scrollTo).not.toHaveBeenCalled();
    const end = region(1800, 100);
    end.reveal();
    expect(end.container.scrollTo).toHaveBeenCalledExactlyOnceWith({ top: 700, behavior: "auto" });
  });
});
