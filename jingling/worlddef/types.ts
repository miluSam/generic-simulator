/**
 * 世界定义的类型
 *
 * 对应规格：spec/01-世界定义与共创.md
 *
 * 注意：`world/types.ts` 里的 Condition 只有 6 种（推演够用）。
 *       这里是**完整版 8 种**，合并时应统一到这一份。
 */

/** 实体种类 */
export type EntityKind = 'LOCATION' | 'ACTOR' | 'ITEM' | 'FIXTURE';

/** 状态槽可见性 */
export type Visibility = 'VISIBLE' | 'ON_LOOK' | 'HIDDEN';

/** 基本动词，封闭集合 */
export type Verb =
  | 'GO' | 'LOOK' | 'SEARCH' | 'READ' | 'TALK'
  | 'USE' | 'OPERATE' | 'TAKE' | 'PUT' | 'GIVE'
  | 'REST' | 'WAIT';

/** 物品位置，唯一 */
export type Place =
  | { readonly type: 'HELD_BY'; readonly key: string }
  | { readonly type: 'AT'; readonly key: string }
  | { readonly type: 'IN'; readonly key: string }
  | { readonly type: 'GONE' };

/** 条件，完整 8 种 */
export type Condition =
  | { readonly type: 'AT'; readonly location: string }
  | { readonly type: 'SLOT'; readonly entity: string; readonly slot: string; readonly value: string }
  | { readonly type: 'HOLDS'; readonly item: string }
  | { readonly type: 'ITEM_AT'; readonly item: string; readonly place: Place }
  | { readonly type: 'REVEALED'; readonly material: string }
  | { readonly type: 'HEARD'; readonly statement: string }
  | { readonly type: 'RESOURCE'; readonly resource: string; readonly atLeast: number }
  | {
      readonly type: 'RELATION';
      readonly actor: string;
      readonly measure: 'trust' | 'affinity' | 'warmth' | 'anger' | 'fear';
      readonly atLeast?: number;
      readonly atMost?: number;
    };

/** 效果，声明式 */
export type Effect =
  | { readonly type: 'SET_SLOT'; readonly entity: string; readonly slot: string; readonly value: string }
  | { readonly type: 'MOVE_ITEM'; readonly item: string; readonly to: Place }
  | { readonly type: 'MOVE_ACTOR'; readonly actor: string; readonly to: string }
  | { readonly type: 'REVEAL'; readonly material: string }
  | { readonly type: 'UNLOCK'; readonly location: string }
  | { readonly type: 'CONSUME_RESOURCE'; readonly resource: string; readonly amount: number }
  | { readonly type: 'RESTORE_RESOURCE'; readonly resource: string; readonly amount: number }
  | { readonly type: 'CONSUME_ITEM'; readonly item: string }
  | { readonly type: 'ADVANCE_TIME'; readonly segments: number }
  | {
      readonly type: 'ADJUST_RELATION';
      readonly actor: string;
      readonly measure: 'trust' | 'affinity' | 'warmth' | 'anger' | 'fear';
      readonly amount: number;
    };

/** 状态槽定义 */
export interface SlotDef {
  readonly slotKey: string;
  /** 至少两个取值 */
  readonly values: readonly string[];
  readonly initialValue: string;
  readonly visibility: Visibility;
  /** 可选：视觉化短语，给生图用 */
  readonly visual?: Readonly<Record<string, string>>;
}

/** 角色资料 */
export interface ActorProfile {
  readonly role: string;
  readonly biography: string;
  /** 私下的打算，只在本人视角出现 */
  readonly agenda?: string;
  /** 玩家的动机 */
  readonly motivation?: string;
  readonly traits?: { readonly reactivity: number; readonly forgiveness: number };
}

/** 实体定义 */
export interface EntityDef {
  readonly entityKey: string;
  readonly kind: EntityKind;
  readonly name: string;
  readonly aliases: readonly string[];
  /** 地点填 null；人物/物件填所在地点 */
  readonly locationKey: string | null;
  readonly description: string;
  /** 私有描述，只给作者与核验 */
  readonly privateNote?: string;
  readonly slots: readonly SlotDef[];
  readonly profile?: ActorProfile;
}

/** 路线 */
export interface RouteDef {
  readonly fromKey: string;
  readonly toKey: string;
  readonly locked: boolean;
  /** 走这段要推进几个时段 */
  readonly timeSegments: number;
}

/** 动作定义 */
export interface ActionDef {
  readonly actionId: string;
  readonly verb: Verb;
  readonly targetKey: string | null;
  readonly objectKey: string | null;
  readonly label: string;
  readonly preconditions: readonly Condition[];
  readonly effects: readonly ActionEffectDef[];
}

/** 带条件的效果 */
export interface ActionEffectDef {
  readonly effect: Effect;
  /** 执行到这一步时的条件 */
  readonly when: readonly Condition[];
}

/** 材料：只写一次，按 id 引用 */
export interface MaterialDef {
  readonly materialId: string;
  readonly title: string;
  readonly content: string;
  /** 未揭示时的模糊提示 */
  readonly teaserText?: string;
  readonly holderKey: string;
}

/** 陈述：NPC 说过的话 */
export interface StatementDef {
  readonly statementId: string;
  readonly actorKey: string;
  readonly text: string;
  readonly when: readonly Condition[];
}

/** 作者秘密 */
export interface SecretDef {
  readonly secretId: string;
  readonly content: string;
  readonly audience: 'AUTHOR' | 'NARRATOR_ONLY' | 'NPC_SPECIFIC';
  readonly npcKey?: string;
}

/** 时间段定义 */
export interface TimeDef {
  readonly phases: readonly string[];
  readonly initial?: string;
}

/** 完整的 世界定义 */
export interface WorldDef {
  readonly worldbookId: number;
  readonly schemaVersion: number;
  readonly name: string;
  readonly summary: string;
  readonly tone: string;
  readonly background: string;
  readonly playerKey: string;
  readonly initialLocation: string;
  readonly time: TimeDef | null;
  readonly entities: readonly EntityDef[];
  readonly routes: readonly RouteDef[];
  readonly actions: readonly ActionDef[];
  readonly materials: readonly MaterialDef[];
  readonly statements: readonly StatementDef[];
  readonly secrets: readonly SecretDef[];
  /** 物品初始位置 */
  readonly initialItems: ReadonlyMap<string, Place>;
}

/** 校验问题 */
export interface Issue {
  readonly severity: 'ERROR' | 'WARNING';
  readonly field: string;
  readonly message: string;
  readonly hint?: string;
}

/** 实体种类的可读名 */
export function describeKind(kind: EntityKind): string {
  const labels: Record<EntityKind, string> = {
    LOCATION: '地点',
    ACTOR: '人物',
    ITEM: '物品',
    FIXTURE: '场景物件',
  };
  return labels[kind];
}

/** 动词的可读名 */
export function describeVerb(verb: Verb): string {
  const labels: Record<Verb, string> = {
    GO: '前往', LOOK: '查看', SEARCH: '翻找', READ: '阅读', TALK: '交谈',
    USE: '使用', OPERATE: '操作', TAKE: '拿取', PUT: '放下', GIVE: '交给',
    REST: '休息', WAIT: '等待',
  };
  return labels[verb];
}

/** 位置的可读描述 */
export function describePlace(place: Place, nameOf: (key: string) => string): string {
  switch (place.type) {
    case 'HELD_BY':
      return `${nameOf(place.key)}身上`;
    case 'AT':
      return nameOf(place.key);
    case 'IN':
      return `${nameOf(place.key)}里`;
    case 'GONE':
      return '已用掉';
    default: {
      const exhaustive: never = place;
      throw new Error(`未知位置类型：${JSON.stringify(exhaustive)}`);
    }
  }
}
