import { describe, expect, it } from "vitest";
import { clearsDraftOnNewChapter } from "@core/state-machine/play-feedback";

describe("draft left over from the previous chapter", () => {
  it("clears only a draft that already matched nothing, and only when a new chapter starts", () => {
    // 真实白鸥角灯塔：第二章开头还显示第一章的「当前没有与“灯塔日志”……匹配的行动」
    const blocked = { status: "blocked" as const, message: "当前没有与“灯塔日志”及这次意图匹配的行动，请选择该目标的可用行动。" };
    expect(clearsDraftOnNewChapter("chapter-1", "chapter-2", blocked)).toBe(true);
    expect(clearsDraftOnNewChapter("chapter-1", "chapter-2", { status: "ambiguous", message: "多个目标" })).toBe(true);
    expect(clearsDraftOnNewChapter("chapter-2", "chapter-2", blocked)).toBe(false);
    expect(clearsDraftOnNewChapter(null, "chapter-2", blocked)).toBe(false);
    expect(clearsDraftOnNewChapter("chapter-1", "chapter-2", { status: "no-match" })).toBe(false);
    expect(clearsDraftOnNewChapter("chapter-1", "chapter-2", null)).toBe(false);
  });
});
