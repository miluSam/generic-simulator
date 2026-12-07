/**
 * 确定性随机数发生器
 *
 * 算法：xorshift64*（Marsaglia）
 *   不引入任何依赖，给定种子完全可复现。
 *
 * 禁止使用 Math.random()：重放时会得到不同结果，玩家会当成 bug。
 */

const MASK_64 = 0xffffffffffffffffn;

export class DeterministicRng {
  private state: bigint;

  constructor(seed: bigint) {
    // 种子不能为 0，否则 xorshift 会永远输出 0
    this.state = seed === 0n ? 0x9e3779b97f4a7c15n : seed & MASK_64;
  }

  /** 下一个 64 位无符号整数 */
  nextU64(): bigint {
    let value = this.state;
    value ^= (value >> 12n) & MASK_64;
    value ^= (value << 25n) & MASK_64;
    value ^= (value >> 27n) & MASK_64;
    this.state = value & MASK_64;

    // xorshift64* 的输出混合
    const mixed = (this.state * 0x2545f4914f6cdd1dn) & MASK_64;
    return mixed;
  }

  /**
   * [0, maxExclusive) 的整数
   * 使用高位而不是低位：低位在 xorshift 里质量较差
   */
  nextInt(maxExclusive: number): number {
    if (maxExclusive <= 0) {
      throw new Error(`nextInt 的上界必须为正数，收到 ${maxExclusive}`);
    }
    const bound = BigInt(maxExclusive);
    const value = this.nextU64() >> 33n; // 取高 31 位，足够覆盖常见范围
    return Number(value % bound);
  }

  /** [min, max] 的整数（闭区间，符合"掷骰"直觉） */
  between(min: number, max: number): number {
    if (min > max) {
      throw new Error(`between 的下界 ${min} 大于上界 ${max}`);
    }
    return min + this.nextInt(max - min + 1);
  }

  /** 掷一颗骰子：1..sides */
  roll(sides: number): number {
    return this.between(1, sides);
  }

  /** 掷多颗骰子 */
  rollMany(count: number, sides: number): number[] {
    if (count < 0) {
      throw new Error(`骰子数量不能为负，收到 ${count}`);
    }
    const results: number[] = [];
    for (let index = 0; index < count; index += 1) {
      results.push(this.roll(sides));
    }
    return results;
  }

  /** 概率判定：返回 true 的概率为 chance（0..1） */
  chance(probability: number): boolean {
    if (probability <= 0) return false;
    if (probability >= 1) return true;
    return this.nextInt(10_000) < Math.round(probability * 10_000);
  }

  /** 百分位判定：0..100，返回 true 表示命中 */
  rollPercent(): number {
    return this.nextInt(100) + 1;
  }
}

/**
 * 按权重抽一个元素。
 * 权重必须为正整数；总数用累加方式判定，不需要预先求和。
 */
export function pickWeighted<T>(
  rng: DeterministicRng,
  items: readonly T[],
  weightOf: (item: T) => number,
): T | null {
  if (items.length === 0) return null;

  let total = 0;
  for (const item of items) {
    const weight = weightOf(item);
    if (weight > 0) total += weight;
  }
  if (total <= 0) return null;

  let target = rng.nextInt(total);
  for (const item of items) {
    const weight = weightOf(item);
    if (weight <= 0) continue;
    if (target < weight) return item;
    target -= weight;
  }

  // 理论上不会到这里；兜底返回最后一个正权重项
  return items[items.length - 1] ?? null;
}

/**
 * 从数组中按均匀分布取一项
 */
export function pickUniform<T>(rng: DeterministicRng, items: readonly T[]): T | null {
  if (items.length === 0) return null;
  return items[rng.nextInt(items.length)] ?? null;
}

/**
 * 原地洗牌（Fisher-Yates）。
 * 返回新数组，不修改入参。
 */
export function shuffled<T>(rng: DeterministicRng, items: readonly T[]): T[] {
  const result = [...items];
  for (let index = result.length - 1; index > 0; index -= 1) {
    const swap = rng.nextInt(index + 1);
    const temp = result[index];
    const other = result[swap];
    // 两者都在 [0, result.length) 内，非空断言只为满足 noUncheckedIndexedAccess
    if (temp === undefined || other === undefined) continue;
    result[index] = other;
    result[swap] = temp;
  }
  return result;
}
