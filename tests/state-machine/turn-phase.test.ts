import { describe, expect, it } from "vitest";
import { advanceTurnPhase, parseTurnPhase, turnPhaseSteps, turnPhaseStatusText, turnWaitHint, typewriterVisibleCount } from "../../core/state-machine/turn-phase";

describe("turn wait hint", () => {
  it("sets a one-minute expectation for chapters and reassures when it runs long", () => {
    expect(turnWaitHint("writing", true, 5)).toContain("约一分钟");
    expect(turnWaitHint("reviewing", true, 75)).toContain("两分钟");
    expect(turnWaitHint("writing", true, 75)).toContain("约一分钟");
    expect(turnWaitHint("reviewing", true, 160)).toContain("不会重复发送");
  });

  it("stays quiet on ordinary turns until they are unusually slow", () => {
    expect(turnWaitHint("writing", false, 12)).toBeNull();
    expect(turnWaitHint("reviewing", false, 31)).toContain("不会重复发送");
  });
});

describe("turn phase", () => {
  it("accepts only known backend phases", () => {
    expect(parseTurnPhase("writing")).toBe("writing");
    expect(parseTurnPhase("saving")).toBe("saving");
    expect(parseTurnPhase("preparing")).toBeNull();
    expect(parseTurnPhase("thinking")).toBeNull();
    expect(parseTurnPhase(null)).toBeNull();
  });

  it("never moves backwards on late or repeated events", () => {
    expect(advanceTurnPhase(null, "writing")).toBe("writing");
    expect(advanceTurnPhase("reviewing", "writing")).toBe("reviewing");
    expect(advanceTurnPhase("writing", "reviewing")).toBe("reviewing");
    expect(advanceTurnPhase("reviewing", "reviewing")).toBe("reviewing");
  });

  it("shows the NPC step only when the turn involves one", () => {
    const plain = turnPhaseSteps("writing", { npcInvolved: false, continuingStory: false });
    expect(plain.map((step) => step.key)).toEqual(["preparing", "writing", "reviewing", "saving"]);
    expect(plain.map((step) => step.state)).toEqual(["done", "active", "pending", "pending"]);
    const npc = turnPhaseSteps("npc", { npcInvolved: false, continuingStory: false });
    expect(npc.map((step) => step.key)).toContain("npc");
  });

  it("marks skipped review as done once saving starts", () => {
    const steps = turnPhaseSteps("saving", { npcInvolved: true, continuingStory: false });
    expect(steps.filter((step) => step.state === "done").map((step) => step.key)).toEqual(["preparing", "npc", "writing", "reviewing"]);
  });

  it("uses chapter wording when continuing the story", () => {
    const steps = turnPhaseSteps("writing", { npcInvolved: false, continuingStory: true });
    expect(steps.find((step) => step.key === "writing")?.label).toBe("构思新章");
    expect(turnPhaseStatusText("writing", true)).toContain("下一段剧情");
  });

  it("types at least 40 chars per second and finishes long prose in about six seconds", () => {
    expect(typewriterVisibleCount(100, 0)).toBe(0);
    expect(typewriterVisibleCount(100, 1000)).toBe(40);
    expect(typewriterVisibleCount(100, 10_000)).toBe(100);
    expect(typewriterVisibleCount(1200, 6000)).toBe(1200);
    expect(typewriterVisibleCount(1200, 3000)).toBe(600);
    expect(typewriterVisibleCount(0, 5000)).toBe(0);
  });
});
