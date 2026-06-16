import type { WorldbookTemplate } from "@/shared/world-modeling/template/schema";

export function buildWorldbookDialogueFallback(input: {
  projectName: string;
  genre: string;
  brief: string;
}): WorldbookTemplate {
  const headline =
    input.brief
      .split(/[\n。！？]/)
      .map((item) => item.trim())
      .find(Boolean) || `${input.genre}世界的开场冲突`;

  const genreConflictMap: Record<string, { description: string; history: string }> = {
    修仙: {
      description: "正邪门派的千年恩怨，主角身负不可告人的秘密",
      history: "三千年前，正道联盟与邪道血河宗在昆仑山顶决战，血河宗惨败后隐入暗处，伺机复仇。",
    },
    悬疑: {
      description: "一个看似普通的案件背后隐藏着庞大的权力网络",
      history: "数月前，多起看似无关的失踪案件接连发生，受害者都曾接触过同一份文件。",
    },
    宫廷: {
      description: "皇权与世家之间的权力博弈，新皇登基引发朝局动荡",
      history: "老皇帝驾崩后，各方势力暗中角力，太子继位之路充满变数。",
    },
    赛博: {
      description: "巨型财团与地下反抗组织之间的信息战争",
      history: "二十年前，财团垄断了城市的数据网络，反抗者在暗网中寻找突破口。",
    },
    末日: {
      description: "幸存者之间的资源争夺与人性的极限考验",
      history: "病毒爆发后，文明崩塌，幸存者分成多个聚落，资源日益枯竭。",
    },
  };

  const genreConflict = genreConflictMap[input.genre] || {
    description: headline,
    history: `在${input.genre}世界中，一场关键冲突正在酝酿。`,
  };

  return {
    meta: {
      templateVersion: "2.0.0",
      genre: input.genre || "通用题材",
      language: "zh-CN",
    },
    world: {
      name: `${input.projectName}世界`,
      summary: headline,
      tone: "紧张、悬念、充满张力",
      background: `${input.genre}题材下的叙事世界。${input.brief.slice(0, 200)}。这是一个充满未知与挑战的世界，每一个选择都可能改变命运的走向。`,
      timeScale: "按场景推进",
      coreConflict: {
        description: genreConflict.description,
        history: genreConflict.history,
        stakes: "失败意味着失去最重要的东西——也许是生命，也许是真相，也许是所爱之人。",
        keyFactions: ["主角阵营", "对立势力", "中立观察者"],
      },
      atmosphereDetails: `整个世界弥漫着${input.genre === "悬疑" ? "隐秘与不安的气息" : input.genre === "修仙" ? "玄妙与危险的氛围" : "紧张与不确定的感觉"}。空气中仿佛有某种力量在酝酿，每一步都可能触发命运的连锁反应。`,
      geography: [
        {
          name: "主场景",
          type: "neutral",
          description: "故事的起点，看似平静实则暗流涌动",
          atmosphere: "表面平静，暗藏危机",
          notableFeatures: ["核心地标", "关键建筑", "隐藏角落"],
        },
        {
          name: "风险地带",
          type: "dangerous",
          description: "充满未知危险，但也许藏有关键线索",
          atmosphere: "压抑、危险",
          notableFeatures: ["危险标记", "可能的线索"],
        },
        {
          name: "安全角落",
          type: "safe",
          description: "暂时的庇护所，可以在这里休整与思考",
          atmosphere: "相对安宁",
          notableFeatures: ["休憩点", "信息交换场所"],
        },
      ],
      factions: [
        {
          name: "主角阵营",
          type: "ally",
          description: "与主控角色立场相近的力量",
          agenda: "追求真相、维护正义、达成目标",
          keyMembers: ["主控角色", "关键盟友"],
          relationToPlayable: "直接关联",
        },
        {
          name: "对立势力",
          type: "enemy",
          description: "阻挠主角达成目标的力量",
          agenda: "阻止主角、隐藏真相、维护自身利益",
          keyMembers: ["核心对手"],
          relationToPlayable: "敌对",
        },
        {
          name: "中立势力",
          type: "neutral",
          description: "立场未明，可能成为助力或阻力",
          agenda: "观望局势、权衡利弊",
          keyMembers: [],
          relationToPlayable: "待定",
        },
      ],
      rules: [
        {
          key: "推进约束",
          description: "每一轮行动都必须推动信息、关系或任务状态发生变化。停滞意味着失败。",
          priority: "high",
        },
        {
          key: "信息代价",
          description: "获取关键信息需要付出代价——时间、资源、或暴露自己。",
          priority: "medium",
        },
        {
          key: "关系影响",
          description: "与角色的互动会改变关系走向，影响后续剧情发展。",
          priority: "medium",
        },
      ],
      keyEvents: [`故事开始前，${headline}已经发生，现在到了关键转折点。`],
      worldSecrets: ["这个世界隐藏着一个不为人知的真相，等待被发现。"],
    },
    playableActor: {
      name: "主控角色",
      role: "局中人",
      biography: `${input.brief.slice(0, 300)}。角色身处这个世界的核心漩涡，背负着不可回避的使命。过往的经历塑造了现在的选择，每一个决定都将影响未来的走向。`,
      motivation: {
        primaryGoal: "揭开真相/达成使命/保护所爱",
        hiddenGoals: ["寻找属于自己的答案", "在不失去自我的前提下前行"],
        fears: ["失去最在乎的人", "发现真相后无法承受", "在关键时刻做出错误选择"],
        values: ["坚持", "真相", "责任"],
      },
      relationshipHints: ["与关键角色存在未解纠葛", "某个人知道主角不知道的事"],
      initialResources: [],
      tags: ["可塑", "有目标", "背负秘密"],
      initialStatus: {
        health: "正常",
        mood: "紧张",
        condition: [],
      },
      secrets: ["主角知道某个不该知道的事"],
    },
    supportingActors: [
      {
        name: "关键对手",
        role: "阻力来源",
        biography: "掌握主线冲突另一端的重要线索，立场与主角相左，但并非纯粹的恶人。有自己的理由和坚持。",
        relationshipWithPlayable: "立场对立，但存在某种未明的关系",
        agenda: "阻止主角达成目标，维护自身利益",
        secrets: ["对手知道一个关键秘密"],
        relationshipHints: ["与主控角色存在明确的利益冲突"],
        initialResources: [],
        tags: ["强势", "有隐藏动机"],
      },
      {
        name: "神秘盟友",
        role: "潜在助力",
        biography: "立场模糊，可能在关键时刻提供帮助，但也可能有自己的打算。掌握某些主角不知道的信息。",
        relationshipWithPlayable: "若即若离，态度不明",
        agenda: "观望局势，伺机而动",
        secrets: ["盟友的真实立场尚未暴露"],
        relationshipHints: ["可能成为助力，也可能成为变数"],
        initialResources: [],
        tags: ["神秘", "不可预测"],
      },
    ],
    initialState: {
      location: "主场景",
      task: "先确认第一轮最值得推进的冲突",
      taskContext: "这是故事的开端，需要明确当前最紧迫的目标是什么。",
      initialItems: [
        { name: "基础装备", quantity: 1, description: "角色的随身物品", category: "道具" },
      ],
      resources: [],
      flags: {
        source: "fallback",
      },
    },
  };
}
