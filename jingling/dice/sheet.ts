/**
 * 角色卡
 *
 * 负责属性/技能的存取、校验与派生值计算。
 * 不直接掷骰——掷骰在 dnd.ts / coc.ts。
 */

import { abilityModifier, proficiencyBonus, computeModifier } from './dnd.ts';
import { cocThresholds } from './coc.ts';
import type { ActorSheet, AttributeSheet, SkillSheet } from './types.ts';

/** DND 属性键 */
export const DND_ATTRIBUTES = ['STR', 'DEX', 'CON', 'INT', 'WIS', 'CHA'] as const;

/** COC 属性键 */
export const COC_ATTRIBUTES = ['STR', 'CON', 'SIZ', 'DEX', 'APP', 'INT', 'POW', 'EDU', 'SAN', 'LUCK'] as const;

/** 属性取值范围 */
const RANGES = {
  DND: { min: 1, max: 30 },
  COC: { min: 1, max: 99 },
} as const;

/** 创建一张空白角色卡 */
export function createSheet(input: {
  readonly actorKey: string;
  readonly system: 'DND' | 'COC';
  readonly attributes: AttributeSheet;
  readonly skills?: SkillSheet;
  readonly level?: number;
  readonly proficientSkills?: readonly string[];
  readonly expertiseSkills?: readonly string[];
}): ActorSheet {
  return {
    actorKey: input.actorKey,
    system: input.system,
    attributes: { ...input.attributes },
    skills: { ...(input.skills ?? {}) },
    level: input.level ?? 1,
    proficientSkills: new Set(input.proficientSkills ?? []),
    expertiseSkills: new Set(input.expertiseSkills ?? []),
  };
}

/**
 * 校验角色卡，返回问题列表。无问题返回空数组。
 */
export function validateSheet(sheet: ActorSheet): string[] {
  const problems: string[] = [];
  const range = RANGES[sheet.system];

  const requiredKeys = sheet.system === 'DND' ? DND_ATTRIBUTES : COC_ATTRIBUTES;

  for (const key of requiredKeys) {
    const value = sheet.attributes[key];
    if (value === undefined) {
      problems.push(`缺少属性 ${key}`);
      continue;
    }
    if (!Number.isFinite(value)) {
      problems.push(`属性 ${key} 不是有效数字`);
      continue;
    }
    if (value < range.min || value > range.max) {
      problems.push(`属性 ${key} = ${value} 超出范围 ${range.min}..${range.max}`);
    }
  }

  for (const [key, value] of Object.entries(sheet.skills)) {
    if (!Number.isFinite(value) || value < 0) {
      problems.push(`技能 ${key} 的值无效：${value}`);
    }
    if (sheet.system === 'COC' && value > 99) {
      problems.push(`COC 技能 ${key} = ${value} 超过 99`);
    }
  }

  if (sheet.level < 1) {
    problems.push(`等级必须 ≥ 1，当前 ${sheet.level}`);
  }

  // 专精必须同时是熟练
  if (sheet.expertiseSkills) {
    for (const skill of sheet.expertiseSkills) {
      if (!sheet.proficientSkills?.has(skill)) {
        problems.push(`技能 ${skill} 标了专精但没有标熟练`);
      }
    }
  }

  return problems;
}

/**
 * 取某个属性的调整值（DND）。
 * COC 不返回调整值，直接抛错——两套规则不要混。
 */
export function modifierOf(sheet: ActorSheet, attributeKey: string): number {
  if (sheet.system !== 'DND') {
    throw new Error(`modifierOf 只适用于 DND，当前是 ${sheet.system}`);
  }
  const score = sheet.attributes[attributeKey];
  if (score === undefined) {
    throw new Error(`角色卡没有属性 ${attributeKey}`);
  }
  return abilityModifier(score);
}

/**
 * 计算某个技能的检定调整值（DND）。
 * 若该技能不在 skills 里，退回同名属性。
 */
export function skillModifier(sheet: ActorSheet, skillKey: string): number {
  if (sheet.system !== 'DND') {
    throw new Error(`skillModifier 只适用于 DND，当前是 ${sheet.system}`);
  }

  const governed = sheet.skills[skillKey] ?? sheet.attributes[skillKey];
  if (governed === undefined) {
    throw new Error(`角色卡既没有技能 ${skillKey} 也没有同名属性`);
  }

  return computeModifier({
    attributeScore: governed,
    level: sheet.level,
    proficient: sheet.proficientSkills?.has(skillKey) ?? false,
    expertise: sheet.expertiseSkills?.has(skillKey) ?? false,
  });
}

/**
 * 取某个技能的数值（COC）。
 */
export function cocSkillValue(sheet: ActorSheet, skillKey: string): number {
  if (sheet.system !== 'COC') {
    throw new Error(`cocSkillValue 只适用于 COC，当前是 ${sheet.system}`);
  }

  const value = sheet.skills[skillKey];
  if (value === undefined) {
    throw new Error(`角色卡没有技能 ${skillKey}`);
  }
  return value;
}

/**
 * COC 技能的三个门槛，给 UI 显示用。
 */
export function cocSkillThresholds(sheet: ActorSheet, skillKey: string): {
  readonly extreme: number;
  readonly hard: number;
  readonly regular: number;
} {
  return cocThresholds(cocSkillValue(sheet, skillKey));
}

/**
 * 熟练加值（DND），给 UI 显示用。
 */
export function sheetProficiencyBonus(sheet: ActorSheet): number {
  if (sheet.system !== 'DND') {
    throw new Error(`proficiencyBonus 只适用于 DND，当前是 ${sheet.system}`);
  }
  return proficiencyBonus(sheet.level);
}

/**
 * 更新属性，返回新角色卡（不改入参）。
 */
export function withAttribute(sheet: ActorSheet, attributeKey: string, value: number): ActorSheet {
  return {
    ...sheet,
    attributes: { ...sheet.attributes, [attributeKey]: value },
  };
}

/**
 * 更新技能，返回新角色卡。
 */
export function withSkill(sheet: ActorSheet, skillKey: string, value: number): ActorSheet {
  return {
    ...sheet,
    skills: { ...sheet.skills, [skillKey]: value },
  };
}

/**
 * 按职业模板快速生成一张 COC 角色卡。
 * 作者可以之后微调。
 */
export function cocTemplate(input: {
  readonly actorKey: string;
  readonly archetype: 'scholar' | 'detective' | 'laborer' | 'doctor';
}): ActorSheet {
  const templates: Record<string, { attributes: AttributeSheet; skills: SkillSheet }> = {
    scholar: {
      attributes: { STR: 45, CON: 50, SIZ: 55, DEX: 55, APP: 50, INT: 75, POW: 65, EDU: 80, SAN: 65, LUCK: 50 },
      skills: { 图书馆使用: 70, 侦查: 55, 聆听: 50, 神秘学: 40, 历史: 50, 母语: 80 },
    },
    detective: {
      attributes: { STR: 55, CON: 55, SIZ: 60, DEX: 65, APP: 50, INT: 70, POW: 60, EDU: 65, SAN: 60, LUCK: 55 },
      skills: { 侦查: 70, 聆听: 60, 心理分析: 55, 法律: 40, 开锁: 45, 射击: 50 },
    },
    laborer: {
      attributes: { STR: 75, CON: 70, SIZ: 70, DEX: 50, APP: 45, INT: 50, POW: 55, EDU: 40, SAN: 55, LUCK: 50 },
      skills: { 格斗: 65, 攀爬: 60, 投掷: 55, 机械维修: 50, 驾驶: 40 },
    },
    doctor: {
      attributes: { STR: 50, CON: 55, SIZ: 55, DEX: 60, APP: 55, INT: 75, POW: 60, EDU: 85, SAN: 60, LUCK: 50 },
      skills: { 医学: 75, 急救: 70, 心理分析: 60, 生物学: 55, 药学: 50, 拉丁语: 45 },
    },
  };

  const template = templates[input.archetype];
  if (!template) {
    throw new Error(`未知职业模板：${input.archetype}`);
  }

  return createSheet({
    actorKey: input.actorKey,
    system: 'COC',
    attributes: template.attributes,
    skills: template.skills,
    level: 1,
  });
}

/**
 * 按职业模板快速生成一张 DND 角色卡。
 */
export function dndTemplate(input: {
  readonly actorKey: string;
  readonly archetype: 'fighter' | 'rogue' | 'wizard' | 'cleric';
  readonly level?: number;
}): ActorSheet {
  const templates: Record<string, { attributes: AttributeSheet; skills: SkillSheet; proficient: string[] }> = {
    fighter: {
      attributes: { STR: 16, DEX: 13, CON: 15, INT: 10, WIS: 12, CHA: 8 },
      skills: { 运动: 16, 威吓: 8, 感知: 12 },
      proficient: ['运动', '威吓'],
    },
    rogue: {
      attributes: { STR: 10, DEX: 17, CON: 13, INT: 12, WIS: 11, CHA: 14 },
      skills: { 隐匿: 17, 巧手: 17, 盗窃工具: 17, 察觉: 11, 欺骗: 14 },
      proficient: ['隐匿', '巧手', '盗窃工具', '察觉'],
    },
    wizard: {
      attributes: { STR: 8, DEX: 13, CON: 12, INT: 17, WIS: 12, CHA: 10 },
      skills: { 奥秘: 17, 历史: 17, 调查: 17, 洞悉: 12 },
      proficient: ['奥秘', '历史', '调查'],
    },
    cleric: {
      attributes: { STR: 13, DEX: 10, CON: 14, INT: 11, WIS: 16, CHA: 12 },
      skills: { 宗教: 11, 医药: 16, 洞悉: 16, 说服: 12 },
      proficient: ['宗教', '医药', '洞悉'],
    },
  };

  const template = templates[input.archetype];
  if (!template) {
    throw new Error(`未知职业模板：${input.archetype}`);
  }

  return createSheet({
    actorKey: input.actorKey,
    system: 'DND',
    attributes: template.attributes,
    skills: template.skills,
    level: input.level ?? 1,
    proficientSkills: template.proficient,
  });
}
