/**
 * 确定性种子
 *
 * 设计约束（见 spec/12、spec/20）：
 *   同一世界 + 同一分支 + 同一 revision + 同一 key → 永远得到同一个种子
 *   这是"随机可复现"的基础：随机只发生一次，之后全是重放。
 *
 * 禁止使用 Math.random() 或任何系统随机源。
 */

/** 64 位掩码。JavaScript 的位运算是 32 位的，所以全程用 BigInt 并手动截断。 */
const MASK_64 = 0xffffffffffffffffn;

/** FNV-1a 64 位常量 */
const FNV_OFFSET_BASIS = 0xcbf29ce484222325n;
const FNV_PRIME = 0x100000001b3n;

/** 参与种子计算的要素。缺一不可，否则不同上下文会撞种子。 */
export interface SeedParts {
  /** 世界 ID */
  worldbookId: number;
  /** 分支 ID */
  branchId: number;
  /** 世界版本号（单调递增） */
  revision: number;
  /** 本次随机的用途标识，例如 "region:millroom" 或 "fire:lamp-oil-runs-out" */
  key: string;
  /** 世界级盐值，可留空 */
  salt?: string;
}

/**
 * FNV-1a 64 位哈希。
 * 对同一字符串永远返回同一值；不依赖任何外部状态。
 */
export function fnv1a64(input: string): bigint {
  let hash = FNV_OFFSET_BASIS;
  for (let index = 0; index < input.length; index += 1) {
    hash ^= BigInt(input.charCodeAt(index));
    hash = (hash * FNV_PRIME) & MASK_64;
  }
  return hash;
}

/**
 * 由上下文推导种子。
 *
 * 拼接顺序固定，字段之间用不可见分隔符隔开，避免 ("a","bc") 与 ("ab","c") 撞车。
 */
export function deriveSeed(parts: SeedParts): bigint {
  const payload = [
    String(parts.worldbookId),
    String(parts.branchId),
    String(parts.revision),
    parts.key,
    parts.salt ?? '',
  ].join('\u0001');

  return fnv1a64(payload);
}

/**
 * 由种子派生一个子种子。
 * 用途：同一次推演内需要多个独立随机序列时（比如先抽事件、再抽奖励）。
 */
export function deriveChildSeed(parent: bigint, label: string): bigint {
  return fnv1a64(`${parent.toString(16)}\u0001${label}`);
}

/** 把 BigInt 种子转成可写入数据库的字符串（SQLite INTEGER 装不下 u64） */
export function seedToStorageString(seed: bigint): string {
  return seed.toString(16).padStart(16, '0');
}

/** 从存储字符串还原种子 */
export function seedFromStorageString(text: string): bigint {
  return BigInt(`0x${text}`);
}

/** 调试用：把种子转成短指纹，日志里显示不会太长 */
export function seedFingerprint(seed: bigint): string {
  return seedToStorageString(seed).slice(0, 8);
}
