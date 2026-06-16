import { describe, expect, it } from "vitest";
import {
  extractMemoryText,
  type SharedMemoryEntry,
  type SharedMemoryType,
} from "@/shared/state-machine/memory/vector";

function makeMemory(
  overrides: Partial<SharedMemoryEntry> & { id: number; projectId: number; type: SharedMemoryType },
): SharedMemoryEntry {
  return {
    nodeId: null,
    actorId: null,
    importance: 50,
    isCompressed: false,
    isPermanent: false,
    memoryKey: "test-key",
    createdAt: new Date(),
    updatedAt: new Date(),
    content: {},
    ...overrides,
  };
}

describe("extractMemoryText", () => {
  it("从 PERMANENT_MEMORY 提取文本", () => {
    const entry = makeMemory({
      id: 1,
      projectId: 1,
      type: "PERMANENT_MEMORY",
      content: { title: "世界核心设定", content: "这是一个魔法世界" },
    });
    expect(extractMemoryText(entry)).toBe("世界核心设定：这是一个魔法世界");
  });

  it("从 SUMMARY_MEMORY 提取文本", () => {
    const entry = makeMemory({
      id: 2,
      projectId: 1,
      type: "SUMMARY_MEMORY",
      content: { summary: "主角进入了城堡", keyFacts: ["城堡", "守卫"] },
    });
    expect(extractMemoryText(entry)).toBe("主角进入了城堡");
  });

  it("SUMMARY_MEMORY 无 summary 字段时 fallback", () => {
    const entry = makeMemory({
      id: 2,
      projectId: 1,
      type: "SUMMARY_MEMORY",
      content: { keyFacts: ["城堡"] },
    });
    expect(extractMemoryText(entry)).toContain("keyFacts");
  });

  it("从 RECENT_CONTEXT 提取文本", () => {
    const entry = makeMemory({
      id: 3,
      projectId: 1,
      type: "RECENT_CONTEXT",
      content: { summary: "主角在酒馆遇到了神秘人", currentScene: "酒馆" },
    });
    expect(extractMemoryText(entry)).toBe("主角在酒馆遇到了神秘人");
  });

  it("从 STORY_STATE 提取文本", () => {
    const entry = makeMemory({
      id: 4,
      projectId: 1,
      type: "STORY_STATE",
      content: { currentScene: "皇宫", currentTask: "觐见国王" },
    });
    expect(extractMemoryText(entry)).toBe("皇宫 觐见国王");
  });

  it("从 TASK 提取文本", () => {
    const entry = makeMemory({
      id: 5,
      projectId: 1,
      type: "TASK",
      content: { currentTask: "寻找失落的圣剑" },
    });
    expect(extractMemoryText(entry)).toBe("寻找失落的圣剑");
  });

  it("从 LOCATION 提取文本", () => {
    const entry = makeMemory({
      id: 6,
      projectId: 1,
      type: "LOCATION",
      content: { currentScene: "迷雾森林" },
    });
    expect(extractMemoryText(entry)).toBe("迷雾森林");
  });

  it("空 content 返回空字符串", () => {
    const entry = makeMemory({
      id: 7,
      projectId: 1,
      type: "RECENT_CONTEXT",
      content: null,
    });
    expect(extractMemoryText(entry)).toBe("");
  });

  it("PERMANENT_MEMORY 仅有 title 时正确处理", () => {
    const entry = makeMemory({
      id: 8,
      projectId: 1,
      type: "PERMANENT_MEMORY",
      content: { title: "仅标题" },
    });
    expect(extractMemoryText(entry)).toBe("仅标题");
  });
});
