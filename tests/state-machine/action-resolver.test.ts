import { describe, expect, it } from "vitest";
import { resolveActions, resolveAvailableActions } from "@core/state-machine/action-resolver";
import { validatePatch } from "@core/state-machine/patch-validator";
import type { StateMachineEntity, StateMachineRelation } from "@core/state-machine/types";
import type { Precondition, TransitionRules } from "../../app/tauri/types";

function buildTransitionRules(): TransitionRules {
  return {
    actionTemplates: [
      {
        id: "observe",
        name: "观察",
        intent: "observe",
        kind: "SELF",
        preconditions: [{ type: "PLAYER_FREE" }],
        labelTemplate: "留在当前位置继续观察",
        difficulty: "低",
        effects: [],
        isDialogueAction: false,
      },
      {
        id: "dialogue",
        name: "自由对话",
        intent: "dialogue",
        kind: "SELF",
        preconditions: [{ type: "PLAYER_FREE" }],
        labelTemplate: "围绕当前情境自由输入",
        difficulty: "中",
        effects: [],
        isDialogueAction: true,
      },
      {
        id: "engage:{targetKey}",
        name: "接触",
        intent: "engage",
        kind: "INTERACT",
        preconditions: [{ type: "SAME_LOCATION" }, { type: "TARGET_VISIBLE" }],
        labelTemplate: "主动接触{targetName}",
        difficulty: "中",
        effects: [],
        isDialogueAction: false,
        targetEntityType: "ACTOR",
      },
      {
        id: "travel:{targetKey}",
        name: "前往",
        intent: "travel",
        kind: "LOCATION",
        preconditions: [{ type: "PLAYER_FREE" }, { type: "LOCATION_REACHABLE" }],
        labelTemplate: "前往{targetName}",
        difficulty: "中",
        effects: [],
        isDialogueAction: false,
      },
    ],
  };
}

function buildFixture() {
  const entities: StateMachineEntity[] = [
    {
      id: 1,
      entityType: "ACTOR",
      entityKey: "actor-1",
      name: "主角",
      status: "ACTIVE",
      payload: { isPlayable: true },
    },
    {
      id: 2,
      entityType: "ACTOR",
      entityKey: "actor-guard",
      name: "守卫",
      status: "ACTIVE",
      payload: { visibility: "VISIBLE" },
    },
    {
      id: 3,
      entityType: "LOCATION",
      entityKey: "location-hall",
      name: "大厅",
      status: "ACTIVE",
      payload: {
        connectedLocationKeys: ["location-lounge", "location-vault"],
      },
    },
    {
      id: 4,
      entityType: "LOCATION",
      entityKey: "location-lounge",
      name: "休息室",
      status: "ACTIVE",
      payload: {
        isUnlocked: true,
      },
    },
    {
      id: 5,
      entityType: "LOCATION",
      entityKey: "location-vault",
      name: "金库",
      status: "LOCKED",
      payload: {
        isUnlocked: false,
      },
    },
    {
      id: 6,
      entityType: "TASK",
      entityKey: "task-1",
      name: "确认失窃线索",
      status: "ACTIVE",
      payload: {
        eventLifecycle: {
          status: "ACTIVE",
          lockedActionIds: [],
        },
      },
    },
  ];

  const relations: StateMachineRelation[] = [
    {
      id: 11,
      relationType: "ACTOR_AT",
      fromEntityId: 1,
      toEntityId: 3,
      status: "ACTIVE",
      payload: {},
    },
    {
      id: 12,
      relationType: "ACTOR_AT",
      fromEntityId: 2,
      toEntityId: 3,
      status: "ACTIVE",
      payload: {},
    },
    {
      id: 13,
      relationType: "ACTOR_FOCUS_ON",
      fromEntityId: 1,
      toEntityId: 6,
      status: "ACTIVE",
      payload: {},
    },
    {
      id: 14,
      relationType: "LOCATION_CONNECTS",
      fromEntityId: 3,
      toEntityId: 4,
      status: "ACTIVE",
      payload: {},
    },
    {
      id: 15,
      relationType: "LOCATION_CONNECTS",
      fromEntityId: 3,
      toEntityId: 5,
      status: "ACTIVE",
      payload: {},
    },
  ];

  return {
    entities,
    relations,
    transitionRules: buildTransitionRules(),
  };
}

describe("resolveActions (动态模板)", () => {
  it("TARGET_ITEM_IS binds an action to exactly one item while PLAYER_HAS_ITEM keeps its tool meaning", () => {
    const { entities, relations, transitionRules } = buildFixture();
    for (const [id, key, name] of [[7, "tea", "温茶"], [8, "rope", "绳索"]] as const) {
      entities.push({ id, entityType: "ITEM", entityKey: key, name, status: "AVAILABLE", payload: { quantity: 1 } });
      relations.push({ id: 20 + id, fromEntityId: 1, toEntityId: id, relationType: "ACTOR_OWNS_ITEM", status: "ACTIVE", payload: {} });
    }
    transitionRules.actionTemplates = [{ id: "drink:{itemKey}", name: "喝茶", intent: "use", kind: "ITEM",
      preconditions: [{ type: "PLAYER_HAS_ITEM", itemKey: "tea" }, { type: "TARGET_ITEM_IS", itemKey: "tea" }],
      labelTemplate: "饮用{itemName}", difficulty: "低", effects: [], isDialogueAction: false }];
    const context = { entities, relations, transitionRules, playerEntityKey: "actor-1", currentScene: "大厅", currentTask: "确认失窃线索" };
    const actions = resolveActions(context);
    expect(actions).toHaveLength(2);
    expect(actions.find((action) => action.targetItemKey === "tea")?.availability.available).toBe(true);
    expect(actions.find((action) => action.targetItemKey === "rope")?.availability).toMatchObject({ available: false, reasons: ["此行动只适用于指定物品"] });
    transitionRules.actionTemplates[0].preconditions.pop();
    expect(resolveActions(context).every((action) => action.availability.available)).toBe(true);

    for (const itemKey of [undefined, "", " ", " tea ", "TEA"]) {
      transitionRules.actionTemplates[0].preconditions = [{ type: "TARGET_ITEM_IS", itemKey }];
      expect(resolveActions(context).every((action) => !action.availability.available)).toBe(true);
    }
    transitionRules.actionTemplates[0].preconditions = [{ type: "UNSUPPORTED_CONDITION" } as unknown as Precondition];
    expect(resolveActions(context).every((action) => !action.availability.available)).toBe(true);
  });

  it("TARGET_ITEM_IS rejects matching keys on non-items and actions without a target", () => {
    const fixture = buildFixture();
    fixture.transitionRules.actionTemplates = [{ id: "use:{targetKey}", name: "使用", intent: "use", kind: "INTERACT",
      targetEntityType: "ACTOR", preconditions: [{ type: "TARGET_ITEM_IS", itemKey: "actor-guard" }],
      labelTemplate: "使用{targetName}", difficulty: "低", effects: [], isDialogueAction: false }];
    const context = { ...fixture, playerEntityKey: "actor-1", currentScene: "大厅", currentTask: "确认失窃线索" };
    const actor = resolveActions(context);
    expect(actor).toHaveLength(1);
    expect(actor[0].availability.available).toBe(false);
    fixture.transitionRules.actionTemplates[0].kind = "SELF";
    const self = resolveActions(context);
    expect(self).toHaveLength(1);
    expect(self[0].availability.available).toBe(false);
  });

  it("根据 actionTemplates 动态生成动作", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    expect(actions.some((a) => a.id === "observe")).toBe(true);
    expect(actions.some((a) => a.isDialogueAction)).toBe(true);
    expect(actions.some((a) => a.id === "engage:actor-guard")).toBe(true);
    expect(actions.some((a) => a.id === "travel:location-lounge")).toBe(true);
    // location-vault 应该也被展开（模板无 LocationStatusNot 条件）
    expect(actions.some((a) => a.id === "travel:location-vault")).toBe(true);
  });

  it("无 actionTemplates 时返回空动作列表", () => {
    const { entities, relations } = buildFixture();
    const actions = resolveActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules: { actionTemplates: [] },
    });
    expect(actions).toHaveLength(0);
  });

  it("事件锁可以禁用指定行动", () => {
    const { entities, relations, transitionRules } = buildFixture();
    entities[5] = {
      ...entities[5],
      payload: {
        eventLifecycle: {
          status: "ACTIVE",
          lockedActionIds: ["observe", "dialogue"],
        },
      },
    };

    const actions = resolveActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    expect(actions.find((a) => a.id === "observe")?.availability.available).toBe(false);
    expect(actions.find((a) => a.intent === "dialogue")?.availability.available).toBe(false);
  });

  it("PLAYER_FREE 条件在玩家 CAPTURED 时失败", () => {
    const { entities, relations, transitionRules } = buildFixture();
    entities[0] = { ...entities[0], status: "CAPTURED" };

    const actions = resolveActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    expect(actions.find((a) => a.id === "observe")?.availability.available).toBe(false);
  });

  it("TARGET_VISIBLE 条件在目标不可见时失败", () => {
    const { entities, relations, transitionRules } = buildFixture();
    // 将守卫设置为隐藏
    entities[1] = { ...entities[1], status: "HIDDEN" };

    const actions = resolveActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    // engage:actor-guard 应该不可用
    const engageGuard = actions.find((a) => a.id === "engage:actor-guard");
    expect(engageGuard?.availability.available).toBe(false);
  });

  it("ITEM kind 按玩家持有物品展开", () => {
    const { entities, relations, transitionRules } = buildFixture();
    // 添加物品
    entities.push({
      id: 10,
      entityType: "ITEM",
      entityKey: "item-potion",
      name: "治疗药水",
      status: "AVAILABLE",
      payload: {},
    });
    relations.push({
      id: 20,
      relationType: "ACTOR_OWNS_ITEM",
      fromEntityId: 1,
      toEntityId: 10,
      status: "ACTIVE",
      payload: {},
    });
    // 添加物品使用模板
    transitionRules.actionTemplates.push({
      id: "use:{itemKey}",
      name: "使用物品",
      intent: "use_item",
      kind: "ITEM",
      preconditions: [{ type: "PLAYER_FREE" }],
      labelTemplate: "使用{itemName}",
      difficulty: "低",
      effects: [],
      isDialogueAction: false,
    });

    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    expect(actions.some((a) => a.id === "use:item-potion")).toBe(true);
    expect(actions.find((a) => a.id === "use:item-potion")?.label).toBe("使用治疗药水");
  });
});

describe("validatePatch", () => {
  it("拒绝用非移动行动把玩家移动到未授权地点", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });
    const selectedAction = actions.find((a) => a.id === "observe") ?? null;

    const result = validatePatch(
      {
        entities,
        relations,
        playerEntityKey: "actor-1",
        currentScene: "大厅",
        selectedAction,
        allowedActions: actions,
      },
      {
        entities: [],
        relations: [
          {
            relationType: "ACTOR_AT",
            fromEntityType: "ACTOR",
            fromEntityKey: "actor-1",
            toEntityType: "LOCATION",
            toEntityKey: "location-vault",
          },
        ],
      },
    );

    expect(result.accepted).toBe(false);
    expect(result.errors.some((e) => e.includes("不允许") || e.includes("未授权"))).toBe(true);
  });

  it("允许非移动行动重复声明玩家仍在当前地点", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });
    const selectedAction = actions.find((a) => a.id === "observe") ?? null;

    const result = validatePatch(
      {
        entities,
        relations,
        playerEntityKey: "actor-1",
        currentScene: "大厅",
        selectedAction,
        allowedActions: actions,
      },
      {
        entities: [],
        relations: [
          {
            relationType: "ACTOR_AT",
            fromEntityType: "ACTOR",
            fromEntityKey: "actor-1",
            toEntityType: "LOCATION",
            toEntityKey: "location-hall",
          },
        ],
      },
    );

    expect(result.accepted).toBe(true);
  });

  it("拒绝非法任务状态", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    const result = validatePatch(
      {
        entities,
        relations,
        playerEntityKey: "actor-1",
        currentScene: "大厅",
        selectedAction: actions.find((a) => a.id === "observe") ?? null,
        allowedActions: actions,
      },
      {
        entities: [
          {
            entityType: "TASK",
            entityKey: "task-1",
            name: "确认失窃线索",
            status: "DONE_SO_HARD",
            payload: {},
          },
        ],
      },
    );

    expect(result.accepted).toBe(false);
    expect(result.errors.some((error) => error.includes("任务状态不合法"))).toBe(true);
  });

  it("拒绝引用不存在关系端点", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    const result = validatePatch(
      {
        entities,
        relations,
        playerEntityKey: "actor-1",
        currentScene: "大厅",
        selectedAction: actions.find((a) => a.id === "observe") ?? null,
        allowedActions: actions,
      },
      {
        entities: [],
        relations: [
          {
            relationType: "ACTOR_RELATION",
            fromEntityType: "ACTOR",
            fromEntityKey: "actor-ghost",
            toEntityType: "ACTOR",
            toEntityKey: "actor-guard",
          },
        ],
      },
    );

    expect(result.accepted).toBe(false);
    expect(result.errors.some((error) => error.includes("关系起点"))).toBe(true);
  });

  it("拒绝把非人主控角色重置为普通人类", () => {
    const { entities, relations, transitionRules } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
      transitionRules,
    });

    const result = validatePatch(
      {
        entities,
        relations,
        playerEntityKey: "actor-1",
        currentScene: "大厅",
        playableActorIdentity: {
          species: "犬",
          desiredForm: "狗",
          tags: ["非人", "动物"],
        },
        selectedAction: actions.find((a) => a.id === "observe") ?? null,
        allowedActions: actions,
      },
      {
        entities: [
          {
            entityType: "ACTOR",
            entityKey: "actor-1",
            name: "主角",
            status: "ACTIVE",
            payload: { species: "人类" },
          },
        ],
      },
    );

    expect(result.accepted).toBe(false);
    expect(result.errors.some((error) => error.includes("主控角色身份字段") || error.includes("普通人类"))).toBe(true);
  });
});
