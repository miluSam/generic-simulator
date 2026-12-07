/**
 * 世界定义的结构校验
 *
 * 对应规格：spec/01 §3 的 13 条不变量。
 *
 * 设计原则：错误信息必须"可操作"——写明哪里错、怎么改。
 * 这条来自项目自己的经验（chapter.rs 的错误信息写得很好）。
 */

import type { ActionDef, Condition, Effect, EntityDef, Issue, Place, WorldDef } from './types.ts';

/** 动作的动词与目标类型必须匹配 */
const VERB_TARGETS: Readonly<Record<string, readonly string[]>> = {
  GO: ['LOCATION'],
  TALK: ['ACTOR'],
  LOOK: ['LOCATION', 'FIXTURE', 'ITEM', 'ACTOR'],
  SEARCH: ['LOCATION', 'FIXTURE', 'ITEM', 'ACTOR'],
  READ: ['ITEM', 'FIXTURE'],
  USE: ['ITEM'],
  TAKE: ['ITEM'],
  PUT: ['ITEM'],
  GIVE: ['ITEM'],
  OPERATE: ['FIXTURE'],
  REST: [],
  WAIT: [],
};

/** 关系调整的单次上限 */
export const MAX_RELATION_ADJUST = 20;

/**
 * 校验世界定义，返回全部问题。
 * 空数组表示通过。
 */
export function validateWorld(world: WorldDef): Issue[] {
  const issues: Issue[] = [];

  // ── 0. 基础字段 ──────────────────────────────────────────
  if (world.name.trim().length === 0) {
    issues.push(error('name', '世界名不能为空'));
  }
  if (world.playerKey.trim().length === 0) {
    issues.push(error('playerKey', '必须指定玩家扮演的实体'));
  }

  // ── 1. 实体唯一性与结构 ──────────────────────────────────
  const entityOf = new Map<string, EntityDef>();
  for (const [index, entity] of world.entities.entries()) {
    const field = `entities[${index}]`;

    if (entity.entityKey.trim().length === 0) {
      issues.push(error(`${field}.entityKey`, '实体标识不能为空'));
      continue;
    }
    if (entityOf.has(entity.entityKey)) {
      issues.push(error(`${field}.entityKey`, `实体标识「${entity.entityKey}」重复`));
      continue;
    }
    entityOf.set(entity.entityKey, entity);

    if (entity.name.trim().length === 0) {
      issues.push(error(`${field}.name`, `实体「${entity.entityKey}」缺少名称`));
    }

    // 地点不能有 locationKey；人物/物件必须有；物品的位置只写在 initialItems
    if (entity.kind === 'LOCATION' && entity.locationKey !== null) {
      issues.push(error(`${field}.locationKey`,
        `地点「${entity.name}」不能再写所在地点`));
    }
    if ((entity.kind === 'ACTOR' || entity.kind === 'FIXTURE') && entity.locationKey === null) {
      issues.push(error(`${field}.locationKey`,
        `「${entity.name}」缺少所在地点`));
    }
    if (entity.kind === 'ITEM' && entity.locationKey !== null) {
      issues.push(error(`${field}.locationKey`,
        `物品「${entity.name}」的位置只写在 initialItems 里`));
    }

    // 状态槽
    const slotKeys = new Set<string>();
    for (const [slotIndex, slot] of entity.slots.entries()) {
      const slotField = `${field}.slots[${slotIndex}]`;

      if (slotKeys.has(slot.slotKey)) {
        issues.push(error(`${slotField}.slotKey`,
          `「${entity.name}」的状态「${slot.slotKey}」重复`));
      }
      slotKeys.add(slot.slotKey);

      if (slot.values.length < 2) {
        issues.push(error(`${slotField}.values`,
          `「${entity.name}」的状态「${slot.slotKey}」至少要有两个取值`));
      }
      if (new Set(slot.values).size !== slot.values.length) {
        issues.push(error(`${slotField}.values`,
          `「${entity.name}」的状态「${slot.slotKey}」有重复取值`));
      }
      if (!slot.values.includes(slot.initialValue)) {
        issues.push(error(`${slotField}.initialValue`,
          `「${entity.name}」的状态「${slot.slotKey}」初始值「${slot.initialValue}」不在取值里`));
      }
    }
  }

  // ── 2. 玩家与初始地点 ────────────────────────────────────
  const player = entityOf.get(world.playerKey);
  if (!player) {
    issues.push(error('playerKey', `玩家「${world.playerKey}」不存在`));
  } else if (player.kind !== 'ACTOR') {
    issues.push(error('playerKey', `玩家「${player.name}」必须是人物，当前是${player.kind}`));
  }

  const initialLocation = entityOf.get(world.initialLocation);
  if (!initialLocation) {
    issues.push(error('initialLocation', `初始地点「${world.initialLocation}」不存在`));
  } else if (initialLocation.kind !== 'LOCATION') {
    issues.push(error('initialLocation', `初始地点「${initialLocation.name}」不是地点`));
  }

  // 所有 ACTOR / FIXTURE 的 locationKey 必须指向地点
  for (const entity of world.entities) {
    if (entity.locationKey === null) continue;
    const location = entityOf.get(entity.locationKey);
    if (!location) {
      issues.push(error(`entities.${entity.entityKey}.locationKey`,
        `「${entity.name}」所在的「${entity.locationKey}」不存在`));
    } else if (location.kind !== 'LOCATION') {
      issues.push(error(`entities.${entity.entityKey}.locationKey`,
        `「${entity.name}」所在的「${location.name}」不是地点`));
    }
  }

  // ── 3. 路线 ──────────────────────────────────────────────
  for (const [index, route] of world.routes.entries()) {
    const field = `routes[${index}]`;
    for (const end of [route.fromKey, route.toKey]) {
      const entity = entityOf.get(end);
      if (!entity) {
        issues.push(error(`${field}`, `路线指向的「${end}」不存在`));
      } else if (entity.kind !== 'LOCATION') {
        issues.push(error(`${field}`, `路线指向的「${entity.name}」不是地点`));
      }
    }
    if (route.timeSegments < 0) {
      issues.push(error(`${field}.timeSegments`, '路线的时段数不能为负'));
    }
    if (route.timeSegments > 0 && world.time === null) {
      issues.push(error(`${field}.timeSegments`,
        '路线声明了时段数，但世界没有启用时间（time 为 null）'));
    }
  }

  // ── 4. 物品位置 ──────────────────────────────────────────
  const items = world.entities.filter((entity) => entity.kind === 'ITEM');
  for (const item of items) {
    const place = world.initialItems.get(item.entityKey);
    if (!place) {
      issues.push(error(`initialItems.${item.entityKey}`,
        `物品「${item.name}」缺少初始位置`));
      continue;
    }
    const placeIssue = checkPlace(place, item.name, entityOf);
    if (placeIssue) issues.push(placeIssue);
  }

  // initialItems 里不能有非物品
  for (const key of world.initialItems.keys()) {
    const entity = entityOf.get(key);
    if (!entity) {
      issues.push(error(`initialItems.${key}`, `「${key}」不是存在的实体`));
    } else if (entity.kind !== 'ITEM') {
      issues.push(error(`initialItems.${key}`, `「${entity.name}」不是物品`));
    }
  }

  // ── 5. 动作 ──────────────────────────────────────────────
  const actionIds = new Set<string>();
  for (const [index, action] of world.actions.entries()) {
    const field = `actions[${index}]`;
    if (actionIds.has(action.actionId)) {
      issues.push(error(`${field}.actionId`, `动作标识「${action.actionId}」重复`));
    }
    actionIds.add(action.actionId);

    issues.push(...validateAction(action, field, entityOf, world.playerKey));
  }

  // ── 6. 材料与陈述 ────────────────────────────────────────
  const materialIds = new Set<string>();
  for (const [index, material] of world.materials.entries()) {
    const field = `materials[${index}]`;
    if (materialIds.has(material.materialId)) {
      issues.push(error(`${field}.materialId`, `材料标识「${material.materialId}」重复`));
    }
    materialIds.add(material.materialId);

    if (material.content.trim().length === 0) {
      issues.push(error(`${field}.content`, `材料「${material.title}」内容为空`));
    }
    if (!entityOf.has(material.holderKey)) {
      issues.push(error(`${field}.holderKey`,
        `材料「${material.title}」挂在不存在的「${material.holderKey}」上`));
    }
  }

  const statementIds = new Set<string>();
  for (const [index, statement] of world.statements.entries()) {
    const field = `statements[${index}]`;
    if (statementIds.has(statement.statementId)) {
      issues.push(error(`${field}.statementId`, `陈述标识「${statement.statementId}」重复`));
    }
    statementIds.add(statement.statementId);

    const actor = entityOf.get(statement.actorKey);
    if (!actor) {
      issues.push(error(`${field}.actorKey`, `陈述的人物「${statement.actorKey}」不存在`));
    } else if (actor.kind !== 'ACTOR') {
      issues.push(error(`${field}.actorKey`, `陈述的人物「${actor.name}」不是人物`));
    }
    if (statement.text.trim().length === 0) {
      issues.push(error(`${field}.text`, '陈述内容不能为空'));
    }
  }

  // ── 7. 秘密 ──────────────────────────────────────────────
  if (world.secrets.some((secret) => secret.audience === 'NPC_SPECIFIC' && !secret.npcKey)) {
    issues.push(error('secrets', 'audience 为 NPC_SPECIFIC 时必须指定 npcKey'));
  }

  // ── 8. 时间 ──────────────────────────────────────────────
  if (world.time) {
    if (world.time.phases.length < 2) {
      issues.push(error('time.phases', '时间至少要有两个时段'));
    }
    if (new Set(world.time.phases).size !== world.time.phases.length) {
      issues.push(error('time.phases', '时间段的名称重复'));
    }
  }

  return issues;
}

/** 校验单个动作 */
function validateAction(
  action: ActionDef,
  field: string,
  entityOf: ReadonlyMap<string, EntityDef>,
  playerKey: string,
): Issue[] {
  const issues: Issue[] = [];

  if (action.label.trim().length === 0) {
    issues.push(error(`${field}.label`, '按钮文字不能为空'));
    return issues;
  }

  const allowed = VERB_TARGETS[action.verb];
  if (!allowed) {
    issues.push(error(`${field}.verb`, `未知动词「${action.verb}」`));
    return issues;
  }

  // 目标
  if (action.targetKey === null) {
    if (allowed.length > 0) {
      issues.push(error(`${field}.targetKey`, `动作「${action.label}」缺少目标`));
    }
  } else {
    const target = entityOf.get(action.targetKey);
    if (!target) {
      issues.push(error(`${field}.targetKey`,
        `动作「${action.label}」的目标「${action.targetKey}」不存在`));
    } else if (allowed.length > 0 && !allowed.includes(target.kind)) {
      issues.push(error(`${field}.targetKey`,
        `动作「${action.label}」是${action.verb}，目标「${target.name}」是${target.kind}，类型不符`));
    }
  }

  // 作用对象
  if (action.objectKey !== null && !entityOf.has(action.objectKey)) {
    issues.push(error(`${field}.objectKey`,
      `动作「${action.label}」的作用对象「${action.objectKey}」不存在`));
  }

  // 前置条件
  for (const [index, condition] of action.preconditions.entries()) {
    const issue = checkCondition(condition, entityOf, playerKey);
    if (issue) issues.push({ ...issue, field: `${field}.preconditions[${index}]` });
  }

  // 效果
  for (const [index, actionEffect] of action.effects.entries()) {
    const effectField = `${field}.effects[${index}]`;

    for (const [whenIndex, condition] of actionEffect.when.entries()) {
      const issue = checkCondition(condition, entityOf, playerKey);
      if (issue) issues.push({ ...issue, field: `${effectField}.when[${whenIndex}]` });
    }

    const issue = checkEffect(actionEffect.effect, entityOf, playerKey);
    if (issue) issues.push({ ...issue, field: effectField });
  }

  return issues;
}

/** 校验一个位置 */
function checkPlace(
  place: Place,
  what: string,
  entityOf: ReadonlyMap<string, EntityDef>,
): Issue | null {
  if (place.type === 'GONE') return null;

  const target = entityOf.get(place.key);
  if (!target) {
    return error('', `「${what}」的位置指向不存在的「${place.key}」`);
  }

  const expected: Record<string, string> = {
    HELD_BY: 'ACTOR',
    AT: 'LOCATION',
    IN: 'FIXTURE',
  };

  const want = expected[place.type];
  if (want && target.kind !== want) {
    return error('', `「${what}」的${place.type}位置指向「${target.name}」，应该是${want}`);
  }

  return null;
}

/** 校验一个条件 */
export function checkCondition(
  condition: Condition,
  entityOf: ReadonlyMap<string, EntityDef>,
  playerKey: string,
): Issue | null {
  switch (condition.type) {
    case 'AT': {
      const entity = entityOf.get(condition.location);
      if (!entity) return error('', `地点「${condition.location}」不存在`);
      if (entity.kind !== 'LOCATION') return error('', `「${entity.name}」不是地点`);
      return null;
    }

    case 'SLOT': {
      const entity = entityOf.get(condition.entity);
      if (!entity) return error('', `实体「${condition.entity}」不存在`);
      const slot = entity.slots.find((candidate) => candidate.slotKey === condition.slot);
      if (!slot) return error('', `「${entity.name}」没有状态「${condition.slot}」`);
      if (!slot.values.includes(condition.value)) {
        return error('', `「${entity.name}」的状态「${condition.slot}」没有取值「${condition.value}」`);
      }
      return null;
    }

    case 'HOLDS': {
      const entity = entityOf.get(condition.item);
      if (!entity) return error('', `物品「${condition.item}」不存在`);
      if (entity.kind !== 'ITEM') return error('', `「${entity.name}」不是物品`);
      return null;
    }

    case 'ITEM_AT': {
      const entity = entityOf.get(condition.item);
      if (!entity || entity.kind !== 'ITEM') {
        return error('', `「${condition.item}」不是物品`);
      }
      return checkPlace(condition.place, condition.item, entityOf);
    }

    case 'REVEALED':
      return null;   // 材料存在性在建表时校验

    case 'HEARD':
      return null;   // 陈述存在性在建表时校验

    case 'RESOURCE':
      return condition.atLeast < 0 ? error('', '资源条件不能要求负数') : null;

    case 'RELATION': {
      const entity = entityOf.get(condition.actor);
      if (!entity) return error('', `人物「${condition.actor}」不存在`);
      if (entity.kind !== 'ACTOR') return error('', `「${entity.name}」不是人物`);
      if (condition.actor === playerKey) {
        return error('', '关系条件的对象不能是玩家自己');
      }
      const hasBound = condition.atLeast !== undefined || condition.atMost !== undefined;
      if (!hasBound) return error('', '关系条件要写 atLeast 或 atMost');
      for (const bound of [condition.atLeast, condition.atMost]) {
        if (bound !== undefined && (bound < 0 || bound > 100)) {
          return error('', '关系条件的取值要在 0 到 100 之间');
        }
      }
      return null;
    }

    default: {
      const exhaustive: never = condition;
      return error('', `未知条件类型：${JSON.stringify(exhaustive)}`);
    }
  }
}

/** 校验一个效果 */
export function checkEffect(
  effect: Effect,
  entityOf: ReadonlyMap<string, EntityDef>,
  playerKey: string,
): Issue | null {
  switch (effect.type) {
    case 'SET_SLOT': {
      const entity = entityOf.get(effect.entity);
      if (!entity) return error('', `实体「${effect.entity}」不存在`);
      const slot = entity.slots.find((candidate) => candidate.slotKey === effect.slot);
      if (!slot) return error('', `「${entity.name}」没有状态「${effect.slot}」`);
      if (!slot.values.includes(effect.value)) {
        return error('', `「${entity.name}」的状态「${effect.slot}」没有取值「${effect.value}」`);
      }
      return null;
    }

    case 'MOVE_ITEM': {
      const entity = entityOf.get(effect.item);
      if (!entity || entity.kind !== 'ITEM') return error('', `「${effect.item}」不是物品`);
      return checkPlace(effect.to, effect.item, entityOf);
    }

    case 'MOVE_ACTOR': {
      const entity = entityOf.get(effect.actor);
      if (!entity || entity.kind !== 'ACTOR') return error('', `「${effect.actor}」不是人物`);
      if (effect.actor === playerKey) return error('', 'MOVE_ACTOR 不能移动玩家');
      const destination = entityOf.get(effect.to);
      if (!destination || destination.kind !== 'LOCATION') {
        return error('', `「${effect.to}」不是地点`);
      }
      return null;
    }

    case 'REVEAL':
      return null;

    case 'UNLOCK': {
      const destination = entityOf.get(effect.location);
      if (!destination || destination.kind !== 'LOCATION') {
        return error('', `「${effect.location}」不是地点`);
      }
      return null;
    }

    case 'CONSUME_RESOURCE':
    case 'RESTORE_RESOURCE':
      return effect.amount <= 0 ? error('', '资源变化量必须为正数') : null;

    case 'CONSUME_ITEM': {
      const entity = entityOf.get(effect.item);
      if (!entity || entity.kind !== 'ITEM') return error('', `「${effect.item}」不是物品`);
      return null;
    }

    case 'ADVANCE_TIME':
      return effect.segments <= 0 ? error('', '推进时间必须为正数') : null;

    case 'ADJUST_RELATION': {
      const entity = entityOf.get(effect.actor);
      if (!entity || entity.kind !== 'ACTOR') return error('', `「${effect.actor}」不是人物`);
      if (effect.actor === playerKey) return error('', '不能调整玩家自己的关系');
      if (effect.amount === 0) return error('', '关系调整量不能为 0');
      if (Math.abs(effect.amount) > MAX_RELATION_ADJUST) {
        return error('', `一次关系调整不超过 ${MAX_RELATION_ADJUST}`);
      }
      return null;
    }

    default: {
      const exhaustive: never = effect;
      return error('', `未知效果类型：${JSON.stringify(exhaustive)}`);
    }
  }
}

function error(field: string, message: string): Issue {
  return { severity: 'ERROR', field, message };
}

/** 只返回 ERROR 级别的问题 */
export function errorsOnly(issues: readonly Issue[]): Issue[] {
  return issues.filter((issue) => issue.severity === 'ERROR');
}

/** 是否有阻断性问题 */
export function hasBlockingIssue(issues: readonly Issue[]): boolean {
  return issues.some((issue) => issue.severity === 'ERROR');
}

/** 把问题列表格式化成可读文本 */
export function formatIssues(issues: readonly Issue[]): string {
  if (issues.length === 0) return '没有发现问题。';
  return issues
    .map((issue) => `[${issue.severity}] ${issue.field}：${issue.message}`)
    .join('\n');
}
