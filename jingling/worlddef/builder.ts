/**
 * 世界定义构造器
 *
 * 手写完整的 WorldDef 对象很啰嗦，且容易漏字段。
 * 这个构造器让测试和示例更容易写，同时保证默认值合理。
 */

import type {
  ActionDef,
  ActionEffectDef,
  ActorProfile,
  Condition,
  Effect,
  EntityDef,
  EntityKind,
  MaterialDef,
  Place,
  RouteDef,
  SecretDef,
  SlotDef,
  StatementDef,
  Verb,
  Visibility,
  WorldDef,
} from './types.ts';

/** 当前 schema 版本 */
export const CURRENT_SCHEMA_VERSION = 2;

/** 链式构造器 */
export class WorldBuilder {
  /**
   * 注意：不能用参数属性语法 `constructor(private readonly x)`，
   * Node 的 type-stripping 模式不支持。必须显式声明字段。
   */
  private readonly worldbookId: number;
  private readonly entities: EntityDef[] = [];
  private readonly routes: RouteDef[] = [];
  private readonly actions: ActionDef[] = [];
  private readonly materials: MaterialDef[] = [];
  private readonly statements: StatementDef[] = [];
  private readonly secrets: SecretDef[] = [];
  private readonly initialItems = new Map<string, Place>();

  private nameValue = '未命名世界';
  private summaryValue = '';
  private toneValue = '';
  private backgroundValue = '';
  private playerKeyValue = '';
  private initialLocationValue = '';
  private timeValue: WorldDef['time'] = null;

  constructor(worldbookId: number = 1) {
    this.worldbookId = worldbookId;
  }

  name(value: string): this {
    this.nameValue = value;
    return this;
  }

  summary(value: string): this {
    this.summaryValue = value;
    return this;
  }

  tone(value: string): this {
    this.toneValue = value;
    return this;
  }

  background(value: string): this {
    this.backgroundValue = value;
    return this;
  }

  player(entityKey: string): this {
    this.playerKeyValue = entityKey;
    return this;
  }

  initialLocation(locationKey: string): this {
    this.initialLocationValue = locationKey;
    return this;
  }

  time(phases: readonly string[], initial?: string): this {
    this.timeValue = { phases, initial };
    return this;
  }

  /** 添加地点 */
  location(input: {
    key: string;
    name: string;
    description?: string;
    aliases?: readonly string[];
    slots?: readonly SlotDef[];
  }): this {
    this.entities.push(makeEntity({
      kind: 'LOCATION',
      key: input.key,
      name: input.name,
      description: input.description ?? '',
      aliases: input.aliases ?? [],
      locationKey: null,
      slots: input.slots ?? [],
    }));
    return this;
  }

  /** 添加人物 */
  actor(input: {
    key: string;
    name: string;
    locationKey: string;
    description?: string;
    aliases?: readonly string[];
    slots?: readonly SlotDef[];
    profile?: ActorProfile;
  }): this {
    this.entities.push(makeEntity({
      kind: 'ACTOR',
      key: input.key,
      name: input.name,
      description: input.description ?? '',
      aliases: input.aliases ?? [],
      locationKey: input.locationKey,
      slots: input.slots ?? [],
      profile: input.profile,
    }));
    return this;
  }

  /** 添加场景物件 */
  fixture(input: {
    key: string;
    name: string;
    locationKey: string;
    description?: string;
    aliases?: readonly string[];
    slots?: readonly SlotDef[];
  }): this {
    this.entities.push(makeEntity({
      kind: 'FIXTURE',
      key: input.key,
      name: input.name,
      description: input.description ?? '',
      aliases: input.aliases ?? [],
      locationKey: input.locationKey,
      slots: input.slots ?? [],
    }));
    return this;
  }

  /** 添加物品，必须立刻给位置 */
  item(input: {
    key: string;
    name: string;
    description?: string;
    aliases?: readonly string[];
    place: Place;
  }): this {
    this.entities.push(makeEntity({
      kind: 'ITEM',
      key: input.key,
      name: input.name,
      description: input.description ?? '',
      aliases: input.aliases ?? [],
      locationKey: null,
      slots: [],
    }));
    this.initialItems.set(input.key, input.place);
    return this;
  }

  /** 添加路线 */
  route(input: { from: string; to: string; locked?: boolean; timeSegments?: number }): this {
    this.routes.push({
      fromKey: input.from,
      toKey: input.to,
      locked: input.locked ?? false,
      timeSegments: input.timeSegments ?? 0,
    });
    return this;
  }

  /** 添加动作 */
  action(input: {
    id: string;
    verb: Verb;
    target?: string | null;
    object?: string | null;
    label: string;
    preconditions?: readonly Condition[];
    effects?: readonly (Effect | ActionEffectDef)[];
  }): this {
    this.actions.push({
      actionId: input.id,
      verb: input.verb,
      targetKey: input.target ?? null,
      objectKey: input.object ?? null,
      label: input.label,
      preconditions: input.preconditions ?? [],
      effects: (input.effects ?? []).map((entry) =>
        'effect' in entry ? entry : { effect: entry, when: [] },
      ),
    });
    return this;
  }

  /** 添加材料 */
  material(input: {
    id: string;
    title: string;
    content: string;
    holderKey: string;
    teaserText?: string;
  }): this {
    this.materials.push({
      materialId: input.id,
      title: input.title,
      content: input.content,
      holderKey: input.holderKey,
      teaserText: input.teaserText,
    });
    return this;
  }

  /** 添加陈述 */
  statement(input: {
    id: string;
    actorKey: string;
    text: string;
    when?: readonly Condition[];
  }): this {
    this.statements.push({
      statementId: input.id,
      actorKey: input.actorKey,
      text: input.text,
      when: input.when ?? [],
    });
    return this;
  }

  /** 添加秘密 */
  secret(input: {
    id: string;
    content: string;
    audience?: SecretDef['audience'];
    npcKey?: string;
  }): this {
    this.secrets.push({
      secretId: input.id,
      content: input.content,
      audience: input.audience ?? 'AUTHOR',
      npcKey: input.npcKey,
    });
    return this;
  }

  /** 产出定义对象 */
  build(): WorldDef {
    return {
      worldbookId: this.worldbookId,
      schemaVersion: CURRENT_SCHEMA_VERSION,
      name: this.nameValue,
      summary: this.summaryValue,
      tone: this.toneValue,
      background: this.backgroundValue,
      playerKey: this.playerKeyValue,
      initialLocation: this.initialLocationValue,
      time: this.timeValue,
      entities: [...this.entities],
      routes: [...this.routes],
      actions: [...this.actions],
      materials: [...this.materials],
      statements: [...this.statements],
      secrets: [...this.secrets],
      initialItems: new Map(this.initialItems),
    };
  }
}

function makeEntity(input: {
  kind: EntityKind;
  key: string;
  name: string;
  description: string;
  aliases: readonly string[];
  locationKey: string | null;
  slots: readonly SlotDef[];
  profile?: ActorProfile;
}): EntityDef {
  return {
    entityKey: input.key,
    kind: input.kind,
    name: input.name,
    aliases: [...input.aliases],
    locationKey: input.locationKey,
    description: input.description,
    slots: [...input.slots],
    profile: input.profile,
  };
}

/** 快捷构造一个状态槽 */
export function slot(input: {
  key: string;
  values: readonly string[];
  initial: string;
  visibility?: Visibility;
  visual?: Readonly<Record<string, string>>;
}): SlotDef {
  return {
    slotKey: input.key,
    values: [...input.values],
    initialValue: input.initial,
    visibility: input.visibility ?? 'VISIBLE',
    visual: input.visual,
  };
}

/** 快速造一个"河湾磨坊"式的示例世界（供测试与演示） */
export function buildMillWorld(): WorldDef {
  return new WorldBuilder(1)
    .name('河湾磨坊')
    .summary('雨后磨坊的水轮停了，学徒要让它重新转起来。')
    .tone('朴实、忙碌')
    .background('河湾边一座老水磨坊。')
    .player('xiaoman')
    .initialLocation('yard')
    .time(['黎明', '白天', '黄昏', '夜晚'])

    .location({ key: 'yard', name: '磨坊院子', description: '院子里堆着几袋待磨的麦子。', aliases: ['院子'] })
    .location({ key: 'millroom', name: '磨房', description: '石磨占了大半间屋子。' })
    .location({ key: 'sluice', name: '上游闸口', description: '水渠在这里接上河水。', aliases: ['闸口'] })

    .actor({
      key: 'xiaoman', name: '小满', locationKey: 'yard',
      description: '十五岁的磨坊学徒，袖口沾着面粉。',
      profile: { role: '磨坊学徒', biography: '跟着周伯学了一年磨面。', motivation: '赶在晌午前把麦子磨完。' },
    })
    .actor({
      key: 'zhoubo', name: '周伯', locationKey: 'millroom',
      description: '头发花白的磨坊主。',
      profile: { role: '磨坊主', biography: '守着这座磨坊三十年。', agenda: '让学徒自己学会照看水渠。' },
    })

    .fixture({ key: 'toolrack', name: '工具架', locationKey: 'yard', description: '靠墙的木架子。' })
    .fixture({
      key: 'gate', name: '闸门', locationKey: 'sluice', description: '木闸门，旁边有个绞盘。',
      slots: [
        slot({ key: 'channel', values: ['堵着', '通了'], initial: '堵着' }),
        slot({ key: 'position', values: ['放下', '拉起'], initial: '放下' }),
      ],
    })
    .fixture({
      key: 'wheel', name: '水轮', locationKey: 'millroom', description: '磨房外墙上的大木轮。',
      slots: [slot({ key: 'status', values: ['停着', '转着'], initial: '停着' })],
    })

    .item({ key: 'sickle', name: '柴刀', description: '刀口有些钝的旧柴刀。', place: { type: 'IN', key: 'toolrack' } })

    .route({ from: 'yard', to: 'millroom' })
    .route({ from: 'yard', to: 'sluice' })

    .action({
      id: 'take-sickle', verb: 'TAKE', target: 'sickle', label: '从工具架上取下柴刀',
      effects: [{ type: 'MOVE_ITEM', item: 'sickle', to: { type: 'HELD_BY', key: 'xiaoman' } }],
    })
    .action({
      id: 'clear-branches', verb: 'USE', target: 'sickle', object: 'gate', label: '用柴刀砍开堵住闸口的树枝',
      preconditions: [{ type: 'AT', location: 'sluice' }],
      effects: [{ type: 'SET_SLOT', entity: 'gate', slot: 'channel', value: '通了' }],
    })
    .action({
      id: 'raise-gate', verb: 'OPERATE', target: 'gate', label: '转动绞盘拉起闸门',
      effects: [
        { type: 'SET_SLOT', entity: 'gate', slot: 'position', value: '拉起' },
        {
          effect: { type: 'SET_SLOT', entity: 'wheel', slot: 'status', value: '转着' },
          when: [{ type: 'SLOT', entity: 'gate', slot: 'channel', value: '通了' }],
        },
      ],
    })

    .statement({
      id: 'zhoubo-sluice', actorKey: 'zhoubo',
      text: '雨后上游闸口常被树枝堵住，水下不来，水轮就不转。工具架上有柴刀。',
    })
    .material({
      id: 'mill-ledger', title: '磨坊账本', holderKey: 'toolrack',
      content: '账本上记着近十年的收成，最后一页写着「今年的雨，比往年多」。',
      teaserText: '架子底下压着个本子。',
    })

    .build();
}
