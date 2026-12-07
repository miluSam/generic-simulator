/**
 * 知识可见性的类型
 *
 * 对应规格：spec/05-知识可见性与防全知.md
 *
 * 核心原则（抄自 Omni-plane 的 memoryVisibility）：
 *   「这是信息边界，与检索分数、置信度无关。」
 *   检索到了不等于可以看；置信度高不等于可以说。
 */

/** 事实种类 */
export type FactKind =
  | 'VISITED'      // 到过某地
  | 'SLOT'         // 知道某个状态槽的取值
  | 'ITEM_PLACE'   // 知道某物在哪
  | 'MATERIAL'     // 取得了某段材料
  | 'STATEMENT'    // 听到了某句话
  | 'PERSON_MET';  // 见过某个人

/** 知识获得的途径 */
export type LearnedVia =
  | 'ARRIVED'        // 到达
  | 'OBSERVED'       // 观察
  | 'CONTENTS_SEEN'  // 看过容器内容
  | 'ITEM_MOVED'     // 物品移动
  | 'REVEALED'       // 材料揭示
  | 'HEARD'          // 听到陈述
  | 'INITIAL'        // 初始已知
  | 'WITNESS';       // 目击

/** 授权途径 */
export type GrantVia =
  | 'ACTION'    // 动作效果（Reveal）
  | 'WITNESS'   // 在场看到
  | 'TELL'      // 别人告诉
  | 'PASSIVE'   // 到达即知
  | 'AUTHOR';   // 作者初始给

/** 视角 */
export type Audience =
  | { readonly kind: 'NARRATOR' }
  | { readonly kind: 'NPC'; readonly actorKey: string }
  | { readonly kind: 'PLAYER' }
  | { readonly kind: 'AUTHOR' };

/** 一条玩家已知的事实 */
export interface KnownFact {
  readonly factKind: FactKind;
  /** 复合键，见 spec/05 §3.1 */
  readonly factKey: string;
  readonly factValue: string | null;
  readonly learnedRevision: number;
  readonly learnedTurn: number;
  readonly learnedVia: LearnedVia;
  readonly learnedAtLocation: string | null;
}

/** 一条授权凭据 */
export interface KnowledgeGrant {
  /** 谁获得知识：'PLAYER' 或 actorKey */
  readonly subject: string;
  readonly targetKind: 'MATERIAL' | 'STATEMENT' | 'SLOT' | 'FACT';
  readonly targetKey: string;
  readonly grantVia: GrantVia;
  readonly sourceActorKey: string | null;
  readonly sourceActionId: string | null;
  /** ★ 转述时的原文片段，强制非空 */
  readonly evidenceText: string | null;
  readonly revision: number;
  readonly turnId: number | null;
}

/** 诉求：记录一次知识获得 */
export interface KnowledgeClaim {
  readonly subject: string;
  readonly factKind: FactKind;
  readonly factKey: string;
  readonly factValue: string | null;
  readonly via: LearnedVia;
  readonly revision: number;
  readonly turn: number;
  readonly atLocation: string | null;
  /** 对应的授权，可与事实一起提交 */
  readonly grant: KnowledgeGrantInput | null;
}

/** 授权的输入形式（不含 subject，由 claim 带入） */
export interface KnowledgeGrantInput {
  readonly targetKind: KnowledgeGrant['targetKind'];
  readonly targetKey: string;
  readonly grantVia: GrantVia;
  readonly sourceActorKey?: string;
  readonly sourceActionId?: string;
  readonly evidenceText?: string;
}

/** 投影结果：某视角能看到的知识 */
export interface KnowledgeProjection {
  readonly audience: Audience;
  readonly visited: readonly string[];
  readonly slots: ReadonlyMap<string, string>;
  readonly itemPlaces: ReadonlyMap<string, string>;
  readonly materials: ReadonlySet<string>;
  readonly statements: ReadonlySet<string>;
  readonly personsMet: ReadonlySet<string>;
}

/** 泄露检测结果 */
export interface LeakReport {
  readonly kind: 'NO_GRANT' | 'UNVISITED_STATE' | 'TELL_WITHOUT_EVIDENCE' | 'HIDDEN_SLOT_LEAK';
  readonly factKey: string;
  readonly detail: string;
}

/** 构造复合键 */
export function slotFactKey(entityKey: string, slotKey: string): string {
  return `${entityKey}|${slotKey}`;
}

/** 拆解复合键 */
export function parseSlotFactKey(factKey: string): { entityKey: string; slotKey: string } | null {
  const index = factKey.indexOf('|');
  if (index <= 0 || index >= factKey.length - 1) return null;
  return { entityKey: factKey.slice(0, index), slotKey: factKey.slice(index + 1) };
}
