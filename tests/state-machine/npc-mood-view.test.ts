import { describe, expect, it } from "vitest";
import { npcMood, npcMoodView, npcTrustLabel } from "@core/state-machine/npc-mood-view";

const graph = {
  entities: [
    { id: 1, entityType: "ACTOR", entityKey: "player", name: "林夏", payload: { isPlayable: true } },
    { id: 2, entityType: "ACTOR", entityKey: "chen", name: "老陈", summary: "掌柜", payload: { npcState: { anger: 12, fear: 0, warmth: 70, lastStimulus: "PRAISE", successfulInteractions: 3 } } },
    { id: 3, entityType: "ACTOR", entityKey: "yu", name: "阿瑜", payload: { emotion: { anger: 75 } } },
    { id: 4, entityType: "ACTOR", entityKey: "new", name: "路人", payload: {} },
  ],
  relations: [
    { fromEntityId: 2, toEntityId: 1, relationType: "ACTOR_RELATION", payload: { npcRelationship: { trust: 66, affinity: 58 } } },
    { fromEntityId: 1, toEntityId: 2, relationType: "ACTOR_RELATION", payload: { npcRelationship: { trust: 5 } } },
    { fromEntityId: 3, toEntityId: 1, relationType: "ACTOR_RELATION", payload: { trust: 150, affinity: -3 } },
  ],
};

describe("NPC 实时状态展示", () => {
  it("读取 NPC 对玩家的定向关系，而不是玩家对 NPC 的关系", () => {
    const view = npcMoodView(graph, "chen")!;
    expect(view.trust).toBe(66);
    expect(view.affinity).toBe(58);
    expect(view.mood).toBe("友善");
    expect(view.lastStimulus).toBe("称赞");
    expect(view.interactions).toBe(3);
    expect(view.recorded).toBe(true);
  });

  it("兼容旧的 emotion 字段和关系根部数值，并限制在 0–100", () => {
    const view = npcMoodView(graph, "yu")!;
    expect(view.mood).toBe("愤怒");
    expect(view.tone).toBe("angry");
    expect(view.trust).toBe(100);
    expect(view.affinity).toBe(0);
    expect(view.lastStimulus).toBeNull();
  });

  it("没有记录时使用与后端一致的缺省值并标记未记录", () => {
    const view = npcMoodView(graph, "new")!;
    expect([view.anger, view.fear, view.warmth, view.trust, view.affinity]).toEqual([0, 0, 50, 50, 50]);
    expect(view.recorded).toBe(false);
    expect(view.relationRecorded).toBe(false);
  });

  it("玩家本人或不存在的角色不显示 NPC 状态", () => {
    expect(npcMoodView(graph, "player")).toBeNull();
    expect(npcMoodView(graph, "missing")).toBeNull();
    expect(npcMoodView(null, "chen")).toBeNull();
  });

  it("强烈负面情绪优先于温和程度", () => {
    expect(npcMood(65, 0, 90).mood).toBe("愤怒");
    expect(npcMood(0, 70, 90).mood).toBe("惊惧");
    expect(npcMood(0, 0, 20).mood).toBe("冷淡");
    expect(npcMood(0, 0, 50).mood).toBe("平静");
    expect(npcTrustLabel(10)).toBe("对你戒备");
  });
});
