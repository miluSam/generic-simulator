import { describe, expect, it } from "vitest";
import { resolveActions, resolveAvailableActions } from "@core/state-machine/action-resolver";
import { validatePatch } from "@core/state-machine/patch-validator";
import type { StateMachineEntity, StateMachineRelation } from "@core/state-machine/types";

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
  };
}

describe("resolveActions", () => {
  it("根据当前位置、连接、锁定状态和可见角色生成动作", () => {
    const { entities, relations } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
    });

    expect(actions.some((action) => action.id === "observe")).toBe(true);
    expect(actions.some((action) => action.id === "dialogue.free-input")).toBe(true);
    expect(actions.some((action) => action.id === "engage:actor-guard")).toBe(true);
    expect(actions.some((action) => action.id === "travel:location-lounge")).toBe(true);
    expect(actions.some((action) => action.id === "risk:location-vault")).toBe(true);
    expect(actions.some((action) => action.id === "travel:location-vault")).toBe(false);
  });

  it("事件锁可以禁用指定行动", () => {
    const { entities, relations } = buildFixture();
    entities[5] = {
      ...entities[5],
      payload: {
        eventLifecycle: {
          status: "ACTIVE",
          lockedActionIds: ["observe", "dialogue.free-input"],
        },
      },
    };

    const actions = resolveActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
    });

    expect(actions.find((action) => action.id === "observe")?.availability.available).toBe(false);
    expect(actions.find((action) => action.id === "dialogue.free-input")?.availability.available).toBe(false);
  });
});

describe("validatePatch", () => {
  it("拒绝用普通行动把玩家移动到锁定地点", () => {
    const { entities, relations } = buildFixture();
    const actions = resolveAvailableActions({
      entities,
      relations,
      playerEntityKey: "actor-1",
      currentScene: "大厅",
      currentTask: "确认失窃线索",
    });
    const selectedAction = actions.find((action) => action.id === "travel:location-lounge") ?? null;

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
    expect(result.errors.some((error) => error.includes("未授权地点") || error.includes("锁定地点"))).toBe(true);
  });
});
