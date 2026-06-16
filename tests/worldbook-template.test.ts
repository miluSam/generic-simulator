import { describe, expect, it } from "vitest";
import { buildCompressedMemoryFallback } from "@/shared/state-machine/memory/fallback";
import { resolveMemoryCompressionPolicy } from "@/shared/state-machine/memory/policy";
import { buildAdvancedNarrative, buildOpeningNarrative } from "@/shared/narrative/fallback/engine";
import { renderSkillTemplate } from "@/shared/skill/foundation/template";
import { buildWorldbookDialogueFallback } from "@/shared/world-modeling/dialogue/fallback";
import { buildWorldbookSeedFromBrief, buildWorldbookSeedFromTemplate } from "@/shared/world-modeling/seed";
import { parseWorldbookTemplate } from "@/shared/world-modeling/template/schema";

describe("worldbook template", () => {
  it("能够解析有效的世界观模板", () => {
    const parsed = parseWorldbookTemplate({
      meta: {
        templateVersion: "1.0.0",
        genre: "现代职场",
      },
      world: {
        name: "远川集团",
        summary: "一家高速扩张中的科技公司，内部权力和利益重新洗牌。",
        tone: "现实、紧张、带一点黑色幽默",
        background: "近未来一线城市",
        timeScale: "按天推进",
        geography: ["总部大楼", "创业园", "投资酒会"],
        factions: ["董事会", "产品中心", "资本方"],
        rules: [
          {
            key: "组织等级",
            description: "角色的权限与话语权会影响其可执行动作与信息获取范围。",
          },
        ],
      },
      playableActor: {
        name: "林澈",
        role: "产品负责人",
        biography: "从创业团队一路打拼上来，正夹在老板、资本与团队之间。",
      },
      initialState: {
        location: "总部大楼",
        task: "稳住项目发布会并查清异常数据来源",
      },
    });

    expect(parsed.world.name).toBe("远川集团");
    expect(parsed.playableActor.role).toBe("产品负责人");
  });

  it("永久记忆不应进入压缩队列", () => {
    const policy = resolveMemoryCompressionPolicy("PERMANENT_MEMORY", 10);
    expect(policy.isPermanent).toBe(true);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBeGreaterThanOrEqual(100);
  });

  it("模板导入会生成主控角色与初始状态种子", () => {
    const template = parseWorldbookTemplate({
      meta: {
        templateVersion: "1.0.0",
        genre: "现代职场",
      },
      world: {
        name: "远川集团",
        summary: "一家高速扩张中的科技公司，内部权力和利益重新洗牌。",
        tone: "现实、紧张、带一点黑色幽默",
        background: "近未来一线城市",
        timeScale: "按天推进",
        geography: ["总部大楼", "创业园", "投资酒会"],
        factions: ["董事会", "产品中心", "资本方"],
        rules: [
          {
            key: "组织等级",
            description: "角色的权限与话语权会影响其可执行动作与信息获取范围。",
          },
        ],
      },
      playableActor: {
        name: "林澈",
        role: "产品负责人",
        biography: "从创业团队一路打拼上来，正夹在老板、资本与团队之间。",
      },
      supportingActors: [
        {
          name: "许临",
          role: "董事会秘书",
          biography: "总能比别人更早知道风向。",
        },
      ],
      initialState: {
        location: "总部大楼",
        task: "稳住项目发布会并查清异常数据来源",
      },
    });

    const seed = buildWorldbookSeedFromTemplate(template);

    expect(seed.worldbook.sourceType).toBe("TEMPLATE_JSON");
    expect(seed.playableActor.name).toBe("林澈");
    expect(seed.supportingActors).toHaveLength(1);
    expect(seed.initialState.currentTask).toContain("异常数据");
  });

  it("文本快速建世界会把逗号和换行转成结构化数组", () => {
    const seed = buildWorldbookSeedFromBrief({
      worldName: "雾港财团城",
      worldSummary: "一座由资本与官僚共同治理的海港都市。",
      worldTone: "冷峻、现实、悬疑",
      worldBackground: "近未来巨型都市",
      currentLocation: "审计署档案室",
      currentTask: "追查失踪账本",
      playableActorName: "沈砚",
      playableActorRole: "监察官",
      playableActorBiography: "出身普通，却被卷入高层财务黑洞。",
      sourceBrief: "财团与审计署互相牵制，黑市情报贩子掌握关键碎片。",
      geographyText: "上城区, 旧码头\n地下黑市",
      factionsText: "审计署, 财团董事会",
      rulesText: "任何官方行动都需要授权链\n现金流决定角色行动上限",
      actorTagsText: "理性, 克制",
    });

    expect(seed.worldbook.sourceType).toBe("TEXT_BRIEF");
    expect(seed.worldbook.regions).toEqual(["上城区", "旧码头", "地下黑市"]);
    expect(seed.worldbook.factions).toEqual(["审计署", "财团董事会"]);
    expect(seed.playableActor.profile).toMatchObject({
      tags: ["理性", "克制"],
    });
  });

  it("可以生成开场正文和首组选项", () => {
    const draft = buildOpeningNarrative({
      projectName: "雾港调查局",
      genre: "现代悬疑",
      worldName: "雾港财团城",
      worldSummary: "一座由资本与官僚共同治理的海港都市。",
      worldTone: "冷峻、现实、悬疑",
      worldBackground: "近未来巨型都市",
      currentScene: "审计署档案室",
      currentTask: "追查失踪账本",
      currentTime: "第一幕",
      playableActorName: "沈砚",
      playableActorRole: "监察官",
      playableActorBiography: "出身普通，却被卷入高层财务黑洞。",
      actorTags: ["理性", "克制"],
      regions: ["审计署档案室", "旧码头", "地下黑市"],
      factions: ["审计署", "财团董事会"],
    });

    expect(draft.prose).toContain("沈砚");
    expect(draft.choiceSet).toHaveLength(3);
    expect(draft.memory.latestChoice).toBeNull();
  });

  it("推进剧情后会更新场景和任务摘要", () => {
    const draft = buildAdvancedNarrative(
      {
        projectName: "雾港调查局",
        genre: "现代悬疑",
        worldName: "雾港财团城",
        worldSummary: "一座由资本与官僚共同治理的海港都市。",
        worldTone: "冷峻、现实、悬疑",
        worldBackground: "近未来巨型都市",
        currentScene: "审计署档案室",
        currentTask: "追查失踪账本",
        currentTime: "第一幕",
        playableActorName: "沈砚",
        playableActorRole: "监察官",
        playableActorBiography: "出身普通，却被卷入高层财务黑洞。",
        actorTags: ["理性", "克制"],
        regions: ["审计署档案室", "旧码头", "地下黑市"],
        factions: ["审计署", "财团董事会"],
      },
      {
        mode: "CHOICE",
        selectedChoice: "前往旧码头冒险推进，以更激烈的方式逼近“追查失踪账本”",
      },
    );

    expect(draft.currentScene).toBe("旧码头");
    expect(draft.currentTask).toContain("追查");
    expect(draft.memory.latestChoice).toContain("旧码头");
  });

  it("提示词模板会正确插值", () => {
    const rendered = renderSkillTemplate("你好，{{ name }}，当前任务是 {{ task }}。", {
      name: "沈砚",
      task: "追查失踪账本",
    });

    expect(rendered).toContain("沈砚");
    expect(rendered).toContain("追查失踪账本");
  });

  it("世界观对话 fallback 可以生成合法模板", () => {
    const template = buildWorldbookDialogueFallback({
      projectName: "雾港调查局",
      genre: "现代悬疑",
      brief: "主角是一名监察官，被迫调查港口黑市与财团账本往来。",
    });

    expect(template.world.name).toContain("雾港调查局");
    expect(template.initialState.task.length).toBeGreaterThan(0);
    expect(template.playableActor.biography).toContain("监察官");
  });

  it("记忆压缩 fallback 会把多条上下文汇总成摘要", () => {
    const compressed = buildCompressedMemoryFallback([
      { summary: "第一轮到达审计署档案室" },
      { summary: "第二轮前往旧码头找线人" },
      { summary: "第三轮发现账本可能被黑市中介转手" },
    ]);

    expect(compressed.summary.length).toBeGreaterThan(0);
    expect(compressed.keyFacts.length).toBeGreaterThan(0);
  });
});
