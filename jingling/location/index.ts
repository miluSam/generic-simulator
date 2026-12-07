/**
 * 地点系统
 *
 * 对应规格：spec/16-地点系统.md
 *
 * 核心：地点不只是"名字 + 描述"，它有区域归属、危险度、容量、感官素材。
 * 感官素材（声音/气味/温度）是解决"文字干"最便宜的办法——
 * 给旁白可写的素材，它就不用编。
 */

import type { Condition } from '../worlddef/types.ts';

/** 区域 */
export interface Region {
  readonly regionKey: string;
  readonly name: string;
  readonly description: string;
  /** 危险度 0-100 */
  readonly danger: number;
  /** 富裕度 0-100 */
  readonly wealth: number;
  readonly population: '无人' | '稀疏' | '寻常' | '稠密';
  readonly controllingFaction: string | null;
  readonly climate: string | null;
  /** 给旁白的感官素材 */
  readonly ambientAudio: string | null;
  readonly ambientSmell: string | null;
}

/** 地点扩展 */
export interface LocationDetail {
  readonly locationKey: string;
  readonly regionKey: string | null;
  readonly indoor: boolean;
  readonly lit: '自然光' | '昏暗' | '漆黑' | '常明';
  readonly size: '狭小' | '中等' | '宽敞' | '开阔';
  readonly ambientAudio: string | null;
  readonly ambientSmell: string | null;
  readonly ambientTemp: string | null;
  /** 最多容纳几人 */
  readonly capacity: number;
  /** 最多容纳几件物品 */
  readonly itemCapacity: number;
  /** 地点级额外危险，叠加区域 */
  readonly danger: number;
  /** 安全区不触发危险事件 */
  readonly safeZone: boolean;
}

/** 进入条件 */
export interface LocationAccess {
  readonly locationKey: string;
  readonly condition: Condition;
  /** 不满足时给玩家看的话，必须是具体的 */
  readonly denyMessage: string;
  readonly ordinal: number;
}

/** 容量状态 */
export interface CapacityStatus {
  readonly actorsFull: boolean;
  readonly itemsFull: boolean;
  readonly actorCount: number;
  readonly itemCount: number;
  readonly actorCapacity: number;
  readonly itemCapacity: number;
}

/** 感官素材，喂给旁白 */
export interface Ambient {
  readonly audio: string | null;
  readonly smell: string | null;
  readonly temperature: string | null;
  readonly light: string;
  readonly size: string;
  readonly indoor: boolean;
}

/** 危险度分级 */
export function dangerLevel(danger: number): 'SAFE' | 'LOW' | 'MODERATE' | 'HIGH' | 'DEADLY' {
  if (danger <= 0) return 'SAFE';
  if (danger <= 20) return 'LOW';
  if (danger <= 40) return 'MODERATE';
  if (danger <= 60) return 'HIGH';
  return 'DEADLY';
}

/** 危险度的可读名 */
export function describeDanger(danger: number): string {
  const labels: Record<ReturnType<typeof dangerLevel>, string> = {
    SAFE: '绝对安全',
    LOW: '基本安全',
    MODERATE: '需留意',
    HIGH: '危险',
    DEADLY: '致命',
  };
  return labels[dangerLevel(danger)];
}

/**
 * 计算地点的有效危险度：区域危险 + 地点危险，安全区归零。
 */
export function effectiveDanger(region: Region | null, detail: LocationDetail): number {
  if (detail.safeZone) return 0;
  const base = region?.danger ?? 0;
  return Math.min(100, Math.max(0, base + detail.danger));
}

/**
 * 危险度对事件权重的调整系数。
 * 高山（60）比村子（10）危险约 1.8 倍。
 */
export function dangerWeightFactor(danger: number): number {
  return (50 + danger) / 100;
}

/**
 * 检查能否进入某地点。
 * 返回 null 表示可以；否则返回给玩家看的原因。
 */
export function canEnter(
  accessList: readonly LocationAccess[],
  holds: (condition: Condition) => boolean,
): { readonly allowed: true } | { readonly allowed: false; readonly reason: string } {
  const sorted = [...accessList].sort((left, right) => left.ordinal - right.ordinal);

  for (const access of sorted) {
    if (!holds(access.condition)) {
      return { allowed: false, reason: access.denyMessage };
    }
  }

  return { allowed: true };
}

/**
 * 容量检查。
 */
export function checkCapacity(
  detail: LocationDetail,
  actorCount: number,
  itemCount: number,
): CapacityStatus {
  return {
    actorsFull: actorCount >= detail.capacity,
    itemsFull: itemCount >= detail.itemCapacity,
    actorCount,
    itemCount,
    actorCapacity: detail.capacity,
    itemCapacity: detail.itemCapacity,
  };
}

/**
 * 拼装感官素材。
 * 地点优先，回退到区域，再回退到 null。
 */
export function buildAmbient(
  region: Region | null,
  detail: LocationDetail,
  currentLight?: string,
): Ambient {
  return {
    audio: detail.ambientAudio ?? region?.ambientAudio ?? null,
    smell: detail.ambientSmell ?? region?.ambientSmell ?? null,
    temperature: detail.ambientTemp,
    light: currentLight ?? detail.lit,
    size: detail.size,
    indoor: detail.indoor,
  };
}

/**
 * 组装给旁白的完整地点上下文。
 */
export function buildLocationContext(input: {
  readonly locationKey: string;
  readonly name: string;
  readonly description: string;
  readonly region: Region | null;
  readonly detail: LocationDetail;
  readonly access: readonly LocationAccess[];
  readonly actorCount: number;
  readonly itemCount: number;
  readonly currentLight?: string;
}): {
  readonly key: string;
  readonly name: string;
  readonly description: string;
  readonly region: string | null;
  readonly ambient: Ambient;
  readonly danger: number;
  readonly dangerLevel: string;
  readonly capacity: CapacityStatus;
  readonly hasAccessRestriction: boolean;
} {
  return {
    key: input.locationKey,
    name: input.name,
    description: input.description,
    region: input.region?.name ?? null,
    ambient: buildAmbient(input.region, input.detail, input.currentLight),
    danger: effectiveDanger(input.region, input.detail),
    dangerLevel: dangerLevel(effectiveDanger(input.region, input.detail)),
    capacity: checkCapacity(input.detail, input.actorCount, input.itemCount),
    hasAccessRestriction: input.access.length > 0,
  };
}

/**
 * 校验地点配置是否有问题。
 */
export function validateLocation(
  detail: LocationDetail,
  region: Region | null,
): string[] {
  const problems: string[] = [];

  if (detail.capacity <= 0) {
    problems.push('地点容量必须为正数');
  }
  if (detail.itemCapacity <= 0) {
    problems.push('物品容量必须为正数');
  }
  if (detail.danger < 0 || detail.danger > 100) {
    problems.push(`地点危险度 ${detail.danger} 超出 0..100`);
  }
  if (region) {
    if (region.danger < 0 || region.danger > 100) {
      problems.push(`区域危险度 ${region.danger} 超出 0..100`);
    }
    if (region.wealth < 0 || region.wealth > 100) {
      problems.push(`区域富裕度 ${region.wealth} 超出 0..100`);
    }
  }

  // 感官素材应该写具体名词，不写抽象形容词
  const abstractWords = ['安静', '自然', '舒适', '普通', '正常'];
  for (const field of ['ambientAudio', 'ambientSmell'] as const) {
    const value = detail[field];
    if (value && abstractWords.some((word) => value.includes(word))) {
      problems.push(`${field}「${value}」偏抽象，建议写具体的名词`);
    }
  }

  return problems;
}

/** 创建默认地点详情 */
export function defaultDetail(locationKey: string, regionKey: string | null = null): LocationDetail {
  return {
    locationKey,
    regionKey,
    indoor: false,
    lit: '自然光',
    size: '中等',
    ambientAudio: null,
    ambientSmell: null,
    ambientTemp: null,
    capacity: 10,
    itemCapacity: 20,
    danger: 0,
    safeZone: false,
  };
}

/** 创建默认区域 */
export function defaultRegion(regionKey: string, name: string): Region {
  return {
    regionKey,
    name,
    description: '',
    danger: 30,
    wealth: 50,
    population: '稀疏',
    controllingFaction: null,
    climate: null,
    ambientAudio: null,
    ambientSmell: null,
  };
}
