import { describe, expect, it } from "vitest";
import { extractWorldFactsFromSeed } from "@/shared/world-modeling/knowledge/facts";
import type { WorldbookCreationSeed } from "@/shared/world-modeling/seed";

function makeSeed(overrides: Partial<WorldbookCreationSeed> = {}): WorldbookCreationSeed {
  return {
    worldbook: {
      name: "测试世界",
      sourceType: "TEMPLATE_JSON",
      summary: "一个测试用的奇幻世界",
      rules: [
        { key: "魔法规则", description: "魔法需要消耗魔力值" },
        { key: "战斗规则", description: "回合制战斗" },
      ],
      regions: ["王都", "边境森林", "龙之谷"],
      factions: ["王国军", "反抗军", "商会联盟"],
      economy: {},
      rawDefinition: {
        worldTone: "史诗奇幻",
        worldBackground: "中古魔法时代",
      },
    },
    playableActor: {
      name: "艾伦",
      role: "流浪剑士",
      biography: "曾是王国骑士，因故离开军队，四处流浪",
      profile: { tags: ["剑术", "正义感"] },
      resources: [],
    },
    supportingActors: [
      {
        name: "莉娜",
        role: "女巫",
        biography: "隐居在边境森林的神秘女巫",
        profile: {},
        resources: [],
      },
      {
        name: "商人罗德",
        role: "情报贩子",
        biography: "商会联盟的线人",
        profile: {},
        resources: [],
      },
    ],
    initialState: {
      currentScene: "王都城门",
      currentTask: "寻找关于父亲失踪的线索",
      currentTime: "第一幕",
      globalState: {},
      resourceState: [],
    },
    ...overrides,
  };
}

describe("extractWorldFactsFromSeed", () => {
  it("提取世界基本信息", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const worldName = facts.find((f) => f.id === "world-name");
    const worldSummary = facts.find((f) => f.id === "world-summary");

    expect(worldName).toBeDefined();
    expect(worldName!.text).toBe("世界名称：测试世界");
    expect(worldName!.category).toBe("world");
    expect(worldSummary!.text).toBe("世界简介：一个测试用的奇幻世界");
  });

  it("从 rawDefinition 提取风格和背景", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const tone = facts.find((f) => f.id === "world-tone");
    const background = facts.find((f) => f.id === "world-background");

    expect(tone).toBeDefined();
    expect(tone!.text).toBe("叙事基调：史诗奇幻");
    expect(background!.text).toBe("时代背景：中古魔法时代");
  });

  it("提取地区信息", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const geos = facts.filter((f) => f.category === "geography");
    expect(geos).toHaveLength(3);
    expect(geos[0].text).toBe("地区：王都");
    expect(geos[1].text).toBe("地区：边境森林");
    expect(geos[2].text).toBe("地区：龙之谷");
  });

  it("提取势力信息", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const factions = facts.filter((f) => f.category === "faction");
    expect(factions).toHaveLength(3);
    expect(factions[0].text).toBe("势力：王国军");
  });

  it("提取规则信息", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const rules = facts.filter((f) => f.category === "rule");
    expect(rules).toHaveLength(2);
    expect(rules[0].text).toContain("魔法规则");
    expect(rules[0].text).toContain("魔法需要消耗魔力值");
  });

  it("提取角色信息", () => {
    const facts = extractWorldFactsFromSeed(makeSeed());
    const characters = facts.filter((f) => f.category === "character");
    expect(characters).toHaveLength(3); // 1 playable + 2 supporting

    const playable = facts.find((f) => f.id === "playable-actor");
    expect(playable).toBeDefined();
    expect(playable!.text).toContain("艾伦");
    expect(playable!.text).toContain("流浪剑士");

    const supporting1 = facts.find((f) => f.id === "supporting-0");
    expect(supporting1!.text).toContain("莉娜");
    expect(supporting1!.text).toContain("女巫");
  });

  it("空数据时正常处理", () => {
    const emptySeed = makeSeed({
      worldbook: {
        name: "",
        sourceType: "TEMPLATE_JSON",
        summary: "",
        rules: [],
        regions: [],
        factions: [],
        economy: {},
        rawDefinition: {},
      },
      supportingActors: [],
    });

    const facts = extractWorldFactsFromSeed(emptySeed);
    expect(facts.length).toBeGreaterThan(0); // 至少包含 world-name, world-summary, playable-actor
  });

  it("rawDefinition 不是对象时正常处理", () => {
    const seed = makeSeed({
      worldbook: {
        name: "测试",
        sourceType: "TEMPLATE_JSON",
        summary: "测试",
        rules: [],
        regions: [],
        factions: [],
        economy: {},
        rawDefinition: "not-an-object",
      },
    });

    const facts = extractWorldFactsFromSeed(seed);
    // 不应该抛出错误，tone/background 应该被跳过
    expect(facts.find((f) => f.id === "world-tone")).toBeUndefined();
  });
});
