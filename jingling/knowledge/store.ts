/**
 * 知识库
 *
 * 负责：记录已知事实、校验授权凭据、四视角投影、泄露检测。
 *
 * 三条硬约束（见 spec/05）：
 *   1. 无 Grant 的 KnownFact 不允许存在
 *   2. TELL 必须有 evidenceText
 *   3. 投影必须按视角过滤，不能"取到了就给"
 */

import type {
  Audience,
  GrantVia,
  KnowledgeClaim,
  KnowledgeGrant,
  KnowledgeGrantInput,
  KnowledgeProjection,
  KnownFact,
  LeakReport,
} from './types.ts';
import { parseSlotFactKey } from './types.ts';

/**
 * 知识库。
 *
 * 内部用 Map 索引，方便按 kind 查询。
 * 所有写入都经过校验；读操作返回副本，不暴露内部结构。
 */
export class KnowledgeStore {
  private readonly facts = new Map<string, KnownFact>();
  private readonly grants: KnowledgeGrant[] = [];

  /** 复合索引键：kind + ':' + factKey */
  private static indexKey(kind: string, factKey: string): string {
    return `${kind}:${factKey}`;
  }

  /** 记录一条知识。授权不合法时抛错，不写入。 */
  record(claim: KnowledgeClaim): void {
    // ① 先校验授权
    if (claim.grant) {
      requireGrantValid(claim.grant);
    }

    // ② 写事实（同 kind + key 只保留第一条）
    const indexKey = KnowledgeStore.indexKey(claim.factKind, claim.factKey);
    if (!this.facts.has(indexKey)) {
      this.facts.set(indexKey, {
        factKind: claim.factKind,
        factKey: claim.factKey,
        factValue: claim.factValue,
        learnedRevision: claim.revision,
        learnedTurn: claim.turn,
        learnedVia: claim.via,
        learnedAtLocation: claim.atLocation,
      });
    }

    // ③ 写授权
    if (claim.grant) {
      this.grants.push({
        subject: claim.subject,
        targetKind: claim.grant.targetKind,
        targetKey: claim.grant.targetKey,
        grantVia: claim.grant.grantVia,
        sourceActorKey: claim.grant.sourceActorKey ?? null,
        sourceActionId: claim.grant.sourceActionId ?? null,
        evidenceText: claim.grant.evidenceText ?? null,
        revision: claim.revision,
        turnId: claim.turn,
      });
    }
  }

  /** 查询是否存在某条已知 */
  has(factKind: KnownFact['factKind'], factKey: string): boolean {
    return this.facts.has(KnowledgeStore.indexKey(factKind, factKey));
  }

  /** 取一条已知 */
  get(factKind: KnownFact['factKind'], factKey: string): KnownFact | null {
    return this.facts.get(KnowledgeStore.indexKey(factKind, factKey)) ?? null;
  }

  /** 按种类列出全部已知 */
  listByKind(factKind: KnownFact['factKind']): KnownFact[] {
    const result: KnownFact[] = [];
    for (const fact of this.facts.values()) {
      if (fact.factKind === factKind) result.push(fact);
    }
    return result.sort((left, right) => left.learnedRevision - right.learnedRevision);
  }

  /** 全部授权（只读副本） */
  allGrants(): readonly KnowledgeGrant[] {
    return [...this.grants];
  }

  /** 某主体在某 revision 之前学过的东西（用于"本轮之前"判断） */
  learnedBefore(revision: number): KnownFact[] {
    return [...this.facts.values()].filter((fact) => fact.learnedRevision < revision);
  }

  /** 总数，给统计用 */
  size(): number {
    return this.facts.size;
  }

  /**
   * 按视角投影。
   *
   * AUTHOR 看到全部；其它视角按已知过滤。
   */
  project(audience: Audience): KnowledgeProjection {
    if (audience.kind === 'AUTHOR') {
      return this.buildProjection(audience, [...this.facts.values()]);
    }

    // 非作者视角：只能看自己"知道"的事实
    // 本实现里 KnowledgeStore 只存玩家已知；NPC 视角需要单独的 store
    if (audience.kind === 'NPC') {
      return emptyProjection(audience);
    }

    return this.buildProjection(audience, [...this.facts.values()]);
  }

  private buildProjection(audience: Audience, facts: readonly KnownFact[]): KnowledgeProjection {
    const visited: string[] = [];
    const slots = new Map<string, string>();
    const itemPlaces = new Map<string, string>();
    const materials = new Set<string>();
    const statements = new Set<string>();
    const personsMet = new Set<string>();

    for (const fact of facts) {
      switch (fact.factKind) {
        case 'VISITED':
          visited.push(fact.factKey);
          break;
        case 'SLOT':
          if (fact.factValue !== null) slots.set(fact.factKey, fact.factValue);
          break;
        case 'ITEM_PLACE':
          if (fact.factValue !== null) itemPlaces.set(fact.factKey, fact.factValue);
          break;
        case 'MATERIAL':
          materials.add(fact.factKey);
          break;
        case 'STATEMENT':
          statements.add(fact.factKey);
          break;
        case 'PERSON_MET':
          personsMet.add(fact.factKey);
          break;
        default:
          break;
      }
    }

    return { audience, visited, slots, itemPlaces, materials, statements, personsMet };
  }

  /**
   * 泄露检测。
   *
   * 三类问题：
   *   ① 有已知但无授权
   *   ② 未到过某地却知道那里的状态
   *   ③ 转述缺少原文凭据
   */
  audit(options?: { readonly hiddenSlots?: ReadonlySet<string> }): LeakReport[] {
    const reports: LeakReport[] = [];
    const grantedKeys = new Set(
      this.grants.map((grant) => `${grant.targetKind}:${grant.targetKey}`),
    );

    // ① 无授权
    for (const fact of this.facts.values()) {
      const kindMap: Record<string, string> = {
        MATERIAL: 'MATERIAL',
        STATEMENT: 'STATEMENT',
        SLOT: 'SLOT',
      };
      const mapped = kindMap[fact.factKind];
      if (!mapped) continue;

      if (!grantedKeys.has(`${mapped}:${fact.factKey}`)) {
        reports.push({
          kind: 'NO_GRANT',
          factKey: fact.factKey,
          detail: `${fact.factKind} 没有对应的授权记录`,
        });
      }
    }

    // ② 未到过某地却知状态
    const visitedSet = new Set(
      this.listByKind('VISITED').map((fact) => fact.factKey),
    );
    for (const fact of this.listByKind('SLOT')) {
      const parsed = parseSlotFactKey(fact.factKey);
      if (!parsed) continue;
      if (!visitedSet.has(parsed.entityKey)) {
        // 只有到过该实体所在地才算"看过"
        reports.push({
          kind: 'UNVISITED_STATE',
          factKey: fact.factKey,
          detail: `知道 ${parsed.entityKey} 的 ${parsed.slotKey}，但从没到过那里`,
        });
      }
    }

    // ③ TELL 缺凭据
    for (const grant of this.grants) {
      if (grant.grantVia === 'TELL') {
        if (!grant.evidenceText || grant.evidenceText.trim().length === 0) {
          reports.push({
            kind: 'TELL_WITHOUT_EVIDENCE',
            factKey: grant.targetKey,
            detail: '转述缺少原文片段',
          });
        }
        if (!grant.sourceActorKey) {
          reports.push({
            kind: 'TELL_WITHOUT_EVIDENCE',
            factKey: grant.targetKey,
            detail: '转述缺少说话人',
          });
        }
      }
    }

    // ④ HIDDEN 槽泄露
    if (options?.hiddenSlots) {
      for (const fact of this.listByKind('SLOT')) {
        if (options.hiddenSlots.has(fact.factKey)) {
          reports.push({
            kind: 'HIDDEN_SLOT_LEAK',
            factKey: fact.factKey,
            detail: 'HIDDEN 槽出现在可见知识里',
          });
        }
      }
    }

    return reports;
  }
}

/**
 * 校验授权是否合法。
 * 不合法的授权直接抛错 —— 宁可让写入失败，也不静默放过。
 */
export function requireGrantValid(grant: KnowledgeGrantInput): void {
  if (grant.grantVia === 'TELL') {
    if (!grant.evidenceText || grant.evidenceText.trim().length === 0) {
      throw new Error(
        `转述「${grant.targetKey}」缺少原文凭据：必须记录说话人原话的片段`,
      );
    }
    if (!grant.sourceActorKey) {
      throw new Error(`转述「${grant.targetKey}」必须记录说话人`);
    }
  }

  if (grant.grantVia === 'ACTION' && !grant.sourceActionId) {
    throw new Error(`动作取得的「${grant.targetKey}」必须记录动作 id`);
  }

  if (grant.targetKey.trim().length === 0) {
    throw new Error('授权目标不能为空');
  }
}

/** 空投影，给没有知识的视角用 */
function emptyProjection(audience: Audience): KnowledgeProjection {
  return {
    audience,
    visited: [],
    slots: new Map<string, string>(),
    itemPlaces: new Map<string, string>(),
    materials: new Set<string>(),
    statements: new Set<string>(),
    personsMet: new Set<string>(),
  };
}

/**
 * 判断某个字段在某视角下是否可见。
 *
 * 对应 spec/05 §3.3 的视角矩阵。
 * 默认拒绝：没登记的字段一律不可见，避免"忘了配就泄露"。
 */
export function isFieldVisible(
  table: string,
  column: string,
  audience: Audience,
): boolean {
  const policy: Record<string, readonly string[]> = {
    'WorldEntityDef.name': ['NARRATOR', 'NPC', 'PLAYER', 'AUTHOR'],
    'WorldEntityDef.description': ['NARRATOR', 'NPC', 'PLAYER', 'AUTHOR'],
    'WorldEntityDef.privateNote': ['AUTHOR'],
    'ActorProfile.role': ['NARRATOR', 'NPC', 'PLAYER', 'AUTHOR'],
    'ActorProfile.biography': ['NARRATOR', 'NPC', 'PLAYER', 'AUTHOR'],
    'ActorProfile.agenda': ['AUTHOR'],
    'ActorProfile.motivation': ['PLAYER', 'AUTHOR'],
    'NpcKnownFact.text': ['AUTHOR'],
    'WorldSecret.content': ['AUTHOR'],
    'NpcMoodCurrent.trust': ['AUTHOR'],
    'NpcMoodCurrent.moodWord': ['NARRATOR', 'NPC', 'PLAYER', 'AUTHOR'],
    'WorldMaterialDef.content': ['NARRATOR', 'PLAYER', 'AUTHOR'],
    'WorldStatementDef.text': ['NARRATOR', 'PLAYER', 'AUTHOR'],
  };

  const allowed = policy[`${table}.${column}`];
  if (!allowed) return false;

  return allowed.includes(audience.kind);
}

/** 授权途径的可读名 */
export function describeGrantVia(via: GrantVia): string {
  const labels: Record<GrantVia, string> = {
    ACTION: '通过动作取得',
    WITNESS: '在场看到',
    TELL: '别人告诉',
    PASSIVE: '到达即知',
    AUTHOR: '作者设定',
  };
  return labels[via];
}
