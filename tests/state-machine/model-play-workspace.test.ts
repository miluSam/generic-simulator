import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { BranchSummary, ModelPlayState, SnapshotSummary } from "@app/tauri/types";
import { ModelPlayPanel } from "@app/components/ModelPlayPanel";
import {
  ModelPrivateChatDrawer,
  modelNpcTone,
  resolveModelInventory,
  resolveModelNpcs,
} from "@app/components/model-play-drawers";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

function richModelPlayState(overrides: Partial<ModelPlayState> = {}): ModelPlayState {
  return {
    worldbookId: 36,
    branchId: 92,
    name: "临溪天文社",
    summary: "校园天文社的月食观测筹备",
    player: "林舟",
    location: { name: "高二（3）班教室", description: "傍晚的教室里课桌排得整齐。" },
    resources: { 精力: 10 },
    held: ["红光手电筒", "镜头布", "小螺丝刀"],
    time: "傍晚",
    people: [{ name: "王悦", mood: "平静" }],
    chapter: {
      number: 4,
      title: "多一把椅子",
      opening: "高二（3）班教室里，红光手电筒已经稳稳拿在林舟手里。",
      question: "周五看月食的座位怎么安排？",
      steps: [
        { description: "向王悦打听折叠椅", done: true },
        { description: "回观测室把红光手电筒放回器材柜", done: false },
        { description: "和苏晚确认周五安排", done: false },
      ],
      current: 1,
      finished: false,
      closing: null,
    },
    actions: [
      { id: "go:obs_room", label: "前往观测室", available: true, reason: null },
      { id: "talk:wangyue", label: "与王悦交谈", available: true, reason: null },
    ],
    turns: [],
    eventCount: 14,
    earlierChapters: [{ title: "擦亮主镜", resolution: "众人把观测室主镜擦净并备好了器材。" }],
    playerDetail: {
      key: "linzhou",
      name: "林舟",
      role: "天文社社长",
      description: "负责组织本周五的月食观测活动。",
      motivation: "让社员们顺利看到月食。",
      slots: [{ slot: "状态", value: "精神饱满" }],
    },
    inventory: [
      {
        key: "flashlight",
        name: "红光手电筒",
        description: "蒙着红色滤光纸的手电，夜间看星图不刺眼。",
        slots: [{ slot: "电量", value: "充足" }],
        actions: [{ id: "store-flashlight", label: "把红光手电筒放回器材柜", available: false, reason: "要先到观测室" }],
      },
      {
        key: "cloth",
        name: "镜头布",
        description: "",
        slots: [],
        actions: [],
      },
      {
        key: "screwdriver",
        name: "小螺丝刀",
        description: "校准寻星镜支架用的十字螺丝刀。",
        slots: [],
        actions: [],
      },
    ],
    npcs: [
      {
        key: "wangyue",
        name: "王悦",
        role: "高二新社员",
        description: "第一次参加月食观测的细心女生。",
        present: true,
        locationName: "高二（3）班教室",
        mood: "期待",
        trust: 56,
        affinity: 62,
        warmth: 64,
        anger: 0,
        fear: 0,
        talked: true,
        talkActionId: "talk:wangyue",
        canTalkNow: true,
        goActionId: null,
        goActionLabel: null,
        withheldHint: true,
        heardStatements: [{ id: "st-1", text: "周五晚上我一定准时来！" }],
        chatHistory: [
          {
            id: 101,
            chapterSeq: 3,
            inputText: "手电筒你带着吗？",
            actionLabel: "与王悦交谈",
            narration: "王悦点头从书包里掏出红光手电筒递给你。",
            statements: ["手电筒在我书包里。"],
            moodChanges: [],
          },
          {
            id: 102,
            chapterSeq: 4,
            inputText: "挤点一起看还能增进感情",
            actionLabel: "与王悦交谈",
            narration: "王悦眼睛一亮，笑着答应挤一挤看月食。",
            statements: ["周五晚上我一定准时来！"],
            moodChanges: ["王悦的好感上升了"],
          },
        ],
      },
      {
        key: "suwan",
        name: "苏晚",
        role: "副社长",
        description: "熟悉器材室与登记簿的副社长。",
        present: false,
        locationName: "观测室",
        mood: "平静",
        trust: 58,
        affinity: 55,
        warmth: 52,
        anger: 0,
        fear: 0,
        talked: true,
        talkActionId: null,
        canTalkNow: false,
        goActionId: "go:obs_room",
        goActionLabel: "前往观测室",
        withheldHint: false,
        heardStatements: [{ id: "st-2", text: "器材柜上层留着放手电筒的格子。" }],
        chatHistory: [],
      },
    ],
    sceneDetail: {
      key: "classroom_2_3",
      name: "高二（3）班教室",
      description: "傍晚的教室里课桌排得整齐，窗外暮色渐浓。",
      fixtures: [
        {
          key: "podium",
          name: "讲台抽屉",
          description: "放着粉笔盒和值日登记本。",
          slots: [{ slot: "开关", value: "虚掩着" }],
          containedItems: [{ key: "chalk", name: "红色粉笔", description: "半截红粉笔" }],
          actions: [{ id: "check-podium", label: "翻看讲台抽屉", available: true, reason: null }],
        },
      ],
      groundItems: [
        {
          key: "chair",
          name: "旧折叠椅",
          description: "靠墙折着的铝管椅子。",
          slots: [{ slot: "状态", value: "折叠" }],
          actions: [{ id: "take-chair", label: "拿起旧折叠椅", available: true, reason: null }],
        },
      ],
      exits: [
        {
          key: "obs_room",
          name: "观测室",
          description: "顶楼的天文社观测室。",
          visited: true,
          locked: false,
          actionId: "go:obs_room",
          actionLabel: "前往观测室",
          available: true,
          reason: null,
        },
        {
          key: "physics_office",
          name: "物理办公室",
          description: "楼下的老师办公室。",
          visited: false,
          locked: true,
          actionId: null,
          actionLabel: null,
          available: false,
          reason: "门已反锁",
        },
      ],
    },
    journal: {
      materials: [{ id: "mat-1", title: "社团器材登记簿", text: "折叠椅共 4 把，红光手电 1 支。" }],
      statements: [
        { id: "st-1", speakerKey: "wangyue", speakerName: "王悦", text: "周五晚上我一定准时来！" },
        { id: "st-2", speakerKey: "suwan", speakerName: "苏晚", text: "器材柜上层留着放手电筒的格子。" },
      ],
    },
    ...overrides,
  };
}

const sampleBranches: BranchSummary[] = [
  { id: 92, worldbookId: 36, key: "main", name: "主时间线", parentBranchId: null, sourceSnapshotId: null, headNodeId: 10, isActive: true, updatedAt: "2026-12-03 10:00:00" },
  { id: 95, worldbookId: 36, key: "save-1", name: "第4章前 的新时间线", parentBranchId: 92, sourceSnapshotId: 7, headNodeId: 10, isActive: false, updatedAt: "2026-12-03 10:15:00" },
];

const sampleSnapshots: SnapshotSummary[] = [
  { id: 7, worldbookId: 36, branchId: 92, sourceNodeId: 10, title: "第 4 章 · 多一把椅子", description: "准备和王悦商量", createdAt: "2026-12-03 10:10:00" },
];

describe("model play full workspace", () => {
  it("renders top workspace bar, live right status rail with clickable items and NPC meters, and talk target bar", () => {
    const view = richModelPlayState();
    const html = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      branches: sampleBranches,
      snapshots: sampleSnapshots,
      initialView: view,
    }));

    for (const expected of [
      "临溪天文社",
      "第 4 章 · 多一把椅子",
      "主时间线",
      "状态栏",
      "背包 (3)",
      "私聊 (2)",
      "场景与线索",
      "存档 / 读档",
      'aria-label="实时状态"',
      "你与随身物品",
      "天文社社长",
      "红光手电筒",
      "镜头布",
      "1/3",
      "在场人物",
      "王悦",
      "好像还有话没说",
      "其他已识人物（1）",
      'aria-label="输入对象切换"',
      "自由行动",
      "对 王悦 说话",
    ]) expect(html).toContain(expected);
    expect(html).toContain('aria-valuenow="56"');
    expect(html).toContain('aria-valuenow="62"');
  });

  it("renders inventory drawer with player details, highlighted item, fallback copy, slots, and item actions", () => {
    const html = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      initialView: richModelPlayState(),
      initialDrawer: "inventory",
      initialSelectedItemKey: "flashlight",
    }));

    for (const expected of [
      'aria-label="角色与背包"',
      "负责组织本周五的月食观测活动。",
      "让社员们顺利看到月食。",
      "状态：精神饱满",
      'data-highlighted="true"',
      "当前查看",
      "蒙着红色滤光纸的手电，夜间看星图不刺眼。",
      "电量：充足",
      "把红光手电筒放回器材柜（要先到观测室）",
      "随身携带的物品",
    ]) expect(html).toContain(expected);
  });

  it("renders private chat drawer for present NPC with cross-chapter bubbles, meters, direct send, and away NPC travel", () => {
    const view = richModelPlayState();

    // Present NPC: 王悦
    const presentHtml = renderToStaticMarkup(createElement(ModelPrivateChatDrawer, {
      view,
      selectedNpcKey: "wangyue",
      busy: false,
      rerouting: false,
      initialDraft: "我们一起看吧",
      onSelectNpc: () => {},
      onDirectTalk: async () => true,
      onRerouteFromChat: () => {},
      onExecuteAction: () => {},
      onClose: () => {},
    }));
    for (const expected of [
      'aria-label="人物私聊"',
      "与 王悦 私聊",
      "已获 王悦 的线索（1）",
      "第 3 章",
      "第 4 章",
      "手电筒你带着吗？",
      "王悦眼睛一亮，笑着答应挤一挤看月食。",
      "王悦的好感上升了",
      "直接对 王悦 说点什么…",
      "按这句提议改写本章走向",
    ]) expect(presentHtml).toContain(expected);

    // Away NPC: 苏晚
    const awayHtml = renderToStaticMarkup(createElement(ModelPrivateChatDrawer, {
      view,
      selectedNpcKey: "suwan",
      busy: false,
      rerouting: false,
      onSelectNpc: () => {},
      onDirectTalk: async () => true,
      onRerouteFromChat: () => {},
      onExecuteAction: () => {},
      onClose: () => {},
    }));
    for (const expected of [
      "与 苏晚 私聊",
      "位于观测室",
      "前往观测室",
    ]) expect(awayHtml).toContain(expected);
    expect(awayHtml).not.toContain("直接对 苏晚 说点什么");
  });

  it("renders scene & journal drawer tabs and archive drawer with save/load/theme controls", () => {
    const view = richModelPlayState();

    const sceneHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      initialView: view,
      initialDrawer: "scene",
      initialSceneSubTab: "scene",
    }));
    for (const expected of [
      'aria-label="场景与线索"',
      "讲台抽屉",
      "开关：虚掩着",
      "红色粉笔",
      "旧折叠椅",
      "前往观测室",
      "物理办公室",
      "已锁",
      "门已反锁",
    ]) expect(sceneHtml).toContain(expected);

    const journalHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      initialView: view,
      initialDrawer: "scene",
      initialSceneSubTab: "journal",
    }));
    for (const expected of [
      "社团器材登记簿",
      "折叠椅共 4 把，红光手电 1 支。",
      "周五晚上我一定准时来！",
      "擦亮主镜",
    ]) expect(journalHtml).toContain(expected);

    const archiveHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      branches: sampleBranches,
      snapshots: sampleSnapshots,
      initialView: view,
      initialDrawer: "archive",
    }));
    for (const expected of [
      'aria-label="存档与读档"',
      "保存存档",
      "读取存档",
      "准备和王悦商量",
      "第4章前 的新时间线",
      'aria-label="世界风格"',
    ]) expect(archiveHtml).toContain(expected);
  });

  it("switches main composer to direct NPC talk strip and maps helper fallbacks cleanly", () => {
    const view = richModelPlayState();
    const talkHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      initialView: view,
      initialTalkTargetKey: "wangyue",
      initialText: "晚风挺舒服的",
    }));
    for (const expected of [
      "正在对 王悦 说话",
      "直接发送即可对话并更新好感",
      "私聊窗口",
      "发送",
      "按这句话改写本章走向",
    ]) expect(talkHtml).toContain(expected);

    // Helper fallbacks when optional new DTO fields are omitted
    const minimal = richModelPlayState({ inventory: undefined, npcs: undefined });
    expect(resolveModelInventory(minimal).map((item) => item.name)).toEqual(["红光手电筒", "镜头布", "小螺丝刀"]);
    expect(resolveModelNpcs(minimal)[0]).toMatchObject({ name: "王悦", present: true, mood: "平静", trust: 50, affinity: 50 });
    expect(modelNpcTone("期待", 0, 0)).toBe("warm");
    expect(modelNpcTone("平静", 50, 0)).toBe("angry");
    expect(modelNpcTone("紧张", 0, 50)).toBe("afraid");
    expect(modelNpcTone("冷淡", 0, 0)).toBe("cold");
  });

  it("enforces three-zero compatibility when modules is absent and renders genre modules on demand", () => {
    // 1. 校园日常（modules 未启用）：状态栏与角色背包抽屉 0 新增模块 DOM 节点
    const dailyView = richModelPlayState({ modules: null });
    const dailyHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 36,
      initialView: dailyView,
      initialDrawer: "inventory",
      initialRailOpen: true,
    }));
    for (const forbidden of [
      "rail-progression-badge",
      "rail-vitals",
      "rail-currencies",
      "rail-status-tags",
      "model-module-attr-grid",
      "model-ability-card",
      "model-sheet-table",
    ]) {
      expect(dailyHtml).not.toContain(forbidden);
    }

    // 2. 诡秘悬疑（启用全部模块 + 扩展台账）：按需渲染序列、理智警告区间、英制货币折算、属性加值与锁、功法与扩展表
    const eldritchView = richModelPlayState({
      name: "廷根夜巡",
      player: "克莱恩",
      resources: {},
      modules: {
        progression: {
          label: "非凡途径·占卜家",
          currentKey: "seq9_seer",
          currentName: "序列9·占卜家",
          currentRank: 1,
          nextTier: { key: "seq8_clown", name: "序列8·小丑", rank: 2 },
        },
        vitals: {
          items: [
            {
              key: "sanity",
              label: "理智",
              style: "SANITY",
              value: 48,
              min: 0,
              max: 100,
              baseMax: 100,
              band: { id: "murmur", label: "耳畔低语", checkModifier: -10, isDefault: false },
            },
            {
              key: "spirituality",
              label: "灵性",
              style: "MANA",
              value: 26,
              min: 0,
              max: 30,
              baseMax: 30,
              band: null,
            },
          ],
        },
        statusTags: [
          { key: "vision_on", label: "灵视开启", checkModifier: 10, remainingTurns: 2, source: "灵视" },
        ],
        economy: {
          currencies: [
            { key: "pence", name: "鲁恩货币", amount: 546, formatted: "2 金镑 5 苏勒 6 便士" },
          ],
        },
        attributes: {
          items: [
            { key: "inspiration", name: "灵感", description: "灵性直觉", base: 65, bonus: 0, effective: 65, min: 1, max: 99, locked: true },
            { key: "agility", name: "敏捷", description: "身手反应", base: 50, bonus: 15, effective: 65, min: 1, max: 99, locked: false },
          ],
        },
        abilities: {
          label: "非凡能力与仪式",
          items: [
            {
              key: "spirit_vision",
              name: "灵视",
              category: "非凡能力",
              description: "观察以太体与情绪气场颜色。",
              level: 1,
              maxLevel: 1,
              cost: [{ key: "spirituality", label: "灵性", amount: 2 }],
              scalingAttribute: "inspiration",
              scalingAttributeName: "灵感",
              checkBonus: 15,
            },
          ],
        },
        sheets: {
          items: [
            {
              key: "sealed_artifacts",
              title: "封印物记录",
              columns: [
                { key: "code", label: "编号", kind: "TEXT", options: [] },
                { key: "risk", label: "危险度", kind: "TEXT", options: [] },
              ],
              rows: [
                { id: "art_2_049", locked: false, cells: { code: "2-049", risk: "极高" }, lockedColumns: ["code"] },
              ],
            },
          ],
        },
      },
    });

    const eldritchHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 99,
      initialView: eldritchView,
      initialDrawer: "inventory",
      initialRailOpen: true,
    }));
    for (const expected of [
      "序列9·占卜家",
      "下一阶：序列8·小丑",
      "理智",
      "耳畔低语",
      "48",
      "/100",
      "灵视开启",
      "2回合",
      "2 金镑 5 苏勒 6 便士",
      "灵感",
      "已锁",
      "50+15",
      "消耗 灵性 2",
      "施展 灵视",
      "封印物记录",
      "2-049",
      "格锁",
    ]) {
      expect(eldritchHtml).toContain(expected);
    }
  });

  it("renders three-tier free-action confirmation bar and embedded DiceCheckCard in turn results", () => {
    const diceTurnView = richModelPlayState({
      name: "太南谷散修",
      modules: {
        dice: { system: "D20_MODIFIER", modifierFormula: "DIRECT", allowAdvantage: true },
      },
      turns: [
        {
          id: 501,
          seq: 1,
          inputText: "运转天眼术隔门探查石匣禁制",
          narration: "你双目微亮，隐约看见石匣锁孔处流转着一丝微弱灵纹。",
          result: [
            {
              kind: "DICE_CHECK",
              text: "检定「运转天眼术探查石匣」（2d20kh1 · 困难）：总计 20 vs DC 16 → 成功",
              dice: {
                actionSummary: "运转天眼术探查石匣",
                system: "D20_MODIFIER",
                diceExpr: "2d20kh1",
                rngNonce: "a1b2c3d4",
                rawRolls: [7, 14],
                keptRoll: 14,
                modifiers: [
                  { label: "神识", value: 4 },
                  { label: "天眼术", value: 2 },
                ],
                total: 20,
                target: 16,
                difficulty: "HARD",
                difficultyLabel: "困难",
                outcome: "SUCCESS",
                outcomeLabel: "成功",
              },
            },
          ],
        },
      ],
    });

    const freeHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 88,
      initialView: diceTurnView,
      initialText: "运转天眼术探查石匣",
      initialChoices: {
        text: "运转天眼术探查石匣",
        reading: { kind: "FREE_ACTION", ability: "tianyan_shu", abilityName: "天眼术", usesDice: true },
      },
    }));
    for (const expected of [
      "🎲 自由行动检定（~4s）",
      "运转天眼术探查石匣",
      "2d20kh1",
      "model-dice-dropped",
      "+4[神识]",
      "+2[天眼术]",
      "总计 20 vs DC 16",
      "困难",
      "成功",
    ]) {
      expect(freeHtml).toContain(expected);
    }

    const rerouteSuggestedHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 88,
      initialView: diceTurnView,
      initialText: "放弃原计划，改去后山",
      initialChoices: {
        text: "放弃原计划，改去后山",
        reading: { kind: "REROUTE_SUGGESTED" },
      },
    }));
    expect(rerouteSuggestedHtml).toContain("🔀 按此提议重排本章走向（~40s）");
    expect(rerouteSuggestedHtml).toContain("仅在当前场景尝试自由行动");
  });

  it("renders director clocks, rumors, location traces, and missing-actor fog strictly on demand (three-zero guarantee)", () => {
    const plainHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 101,
      initialView: richModelPlayState({ modules: null }),
      initialRailOpen: true,
      initialDrawer: "scene",
    }));
    expect(plainHtml).not.toContain("rail-director-clocks");
    expect(plainHtml).not.toContain("model-trace-box");
    expect(plainHtml).not.toContain("风声与传闻");

    const directorView = richModelPlayState({
      directorClocks: [
        { id: "tide", title: "涨潮倒计时", current: 2, max: 4, public: true, halted: false },
        { id: "conspiracy", title: "已阻止的仪式", current: 1, max: 3, public: true, halted: true },
      ],
      rumors: [
        { arc: "secret", atSegment: 1, text: "酒馆后巷昨晚搬进了一口铁箱。", source: "酒馆" },
      ],
      sceneDetail: {
        ...richModelPlayState().sceneDetail!,
        locationTraces: ["长凳上留着一杯还温热的浓茶和一顶湿草帽。"],
      },
      npcs: [
        {
          ...richModelPlayState().npcs![1],
          present: false,
          locationName: "观测室",
          goActionId: null,
          goActionLabel: null,
          intelCertainty: "MISSING",
          missingTrace: "桌上留着一张字迹潦草的便签。",
        },
      ],
    });

    const railAndSceneHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 102,
      initialView: directorView,
      initialRailOpen: true,
      initialDrawer: "scene",
    }));
    expect(railAndSceneHtml).toContain("rail-director-clocks");
    expect(railAndSceneHtml).toContain("涨潮倒计时");
    expect(railAndSceneHtml).toContain("2/4");
    expect(railAndSceneHtml).toContain("已阻止");
    expect(railAndSceneHtml).toContain("现场留痕");
    expect(railAndSceneHtml).toContain("温热的浓茶");

    const journalHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 102,
      initialView: directorView,
      initialDrawer: "scene",
      initialSceneSubTab: "journal",
    }));
    expect(journalHtml).toContain("风声与传闻（1）");
    expect(journalHtml).toContain("酒馆后巷昨晚搬进了一口铁箱。");

    const missingChatHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 102,
      initialView: directorView,
      initialDrawer: "chat",
    }));
    expect(missingChatHtml).toContain("已离开观测室（去向待查）");
    expect(missingChatHtml).toContain("桌上留着一张字迹潦草的便签。");
    const composerSlice = missingChatHtml.slice(missingChatHtml.indexOf("model-chat-composer"));
    expect(composerSlice).not.toContain("前往");
  });
});
