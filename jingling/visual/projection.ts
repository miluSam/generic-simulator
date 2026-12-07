/**
 * 视觉投影
 *
 * 对应规格：spec/10-生图与多模态接口.md
 *
 * 职责：把世界状态投影成生图提示词。
 *   与 visual/index.ts 的分工：
 *     index.ts       → 服务接入、负面词、队列（spec/19）
 *     projection.ts  → 状态 → VisualPrompt 的映射（spec/10）
 *
 * 三条硬约束：
 *   1. 只读投影：不改任何世界状态
 *   2. 素材四问：不可见 / 不在场 / 未揭示 / 无意义的东西不进提示词
 *   3. 描述必须来自数据，不靠模型自由发挥
 */

import {
  CAMERA_FIRST_RULES,
  passesMaterialFilter,
  type MaterialQuestions,
  type ShotKind,
  type VisualPrompt,
} from './index.ts';

// 从主模块复用，不在这里重复定义：
//   ShotKind / MaterialQuestions / passesMaterialFilter / CAMERA_FIRST_RULES
export { passesMaterialFilter, type MaterialQuestions, type ShotKind };

// ── 一、情绪 → 表情 ────────────────────────────────────────

/** NPC 的五维情绪（与 npc 模块的 Mood 结构对齐，但只取需要的部分） */
export interface MoodSnapshot {
  readonly anger: number;
  readonly fear: number;
  readonly warmth: number;
  readonly trust: number;
  readonly affinity: number;
}

/**
 * 情绪 → 表情短语。
 *
 * 按主导情绪判定，而不是把五维都塞进提示词——
 * 模型会因此画出"又生气又高兴"的怪脸。
 */
export function expressionFromMood(mood: MoodSnapshot): string {
  // 找出最强的一维
  const scores: { dimension: string; value: number }[] = [
    { dimension: 'anger', value: mood.anger },
    { dimension: 'fear', value: mood.fear },
    { dimension: 'warmth', value: mood.warmth >= 65 ? mood.warmth - 50 : 0 },
    { dimension: 'trust', value: mood.trust >= 65 ? mood.trust - 50 : 0 },
    { dimension: 'affinity', value: mood.affinity >= 65 ? mood.affinity - 50 : 0 },
  ];

  const dominant = scores.reduce((left, right) => (right.value > left.value ? right : left));

  // 阈值：低于 15 视为无显著情绪
  if (dominant.value < 15) {
    return EXPRESSION_PHRASES.neutral;
  }

  switch (dominant.dimension) {
    case 'anger':
      return mood.anger >= 40 ? EXPRESSION_PHRASES.angry : EXPRESSION_PHRASES.irritated;
    case 'fear':
      return mood.fear >= 40 ? EXPRESSION_PHRASES.afraid : EXPRESSION_PHRASES.uneasy;
    case 'warmth':
      return EXPRESSION_PHRASES.warm;
    case 'trust':
      return EXPRESSION_PHRASES.trusting;
    case 'affinity':
      return EXPRESSION_PHRASES.fond;
    default:
      return EXPRESSION_PHRASES.neutral;
  }
}

/** 表情短语表 */
export const EXPRESSION_PHRASES = {
  neutral: 'calm neutral expression',
  irritated: 'slightly irritated, tight mouth',
  angry: 'angry, furrowed brow, glaring',
  uneasy: 'uneasy, guarded look',
  afraid: 'fearful, wide eyes, tense',
  warm: 'warm gentle smile',
  trusting: 'relaxed trusting expression',
  fond: 'fond look, soft eyes',
} as const;

/**
 * 情绪 → 姿态微调。
 * 只给极少的身体语言，避免模型编造动作。
 */
export function poseFromMood(mood: MoodSnapshot): string {
  if (mood.anger >= 50) return 'standing rigid, fists slightly clenched';
  if (mood.fear >= 50) return 'shoulders raised, leaning away';
  if (mood.warmth >= 65) return 'relaxed posture, open to the viewer';
  return 'standing naturally';
}

// ── 二、槽位值 → 视觉短语 ──────────────────────────────────

/** 槽位视觉映射：作者在 WorldSlotDef.visual 里配的部分 + 内置公用词 */
const BUILTIN_SLOT_VISUALS: Readonly<Record<string, string>> = {
  // 光照
  '自然光': 'natural daylight',
  '昏暗': 'dim, low light',
  '漆黑': 'pitch dark, barely visible',
  '常明': 'steady lamp light',
  // 整洁度
  '整洁': 'tidy, everything in place',
  '寻常': 'lived-in, ordinary',
  '凌乱': 'messy, scattered objects',
  '一片狼藉': 'trashed, debris scattered',
  // 损坏
  '完好': 'intact, well-kept',
  '有损': 'slightly worn, minor damage',
  '损毁': 'badly broken, ruinous',
  // 气味
  '正常': 'neutral smell',
  '血腥': 'visible stains, metallic smell implied',
  '霉味': 'damp, mildewed surfaces',
  '焦糊': 'scorched, soot marks',
  // 门/闸
  '堵着': 'blocked, obstructed',
  '通了': 'clear, unobstructed',
  '放下': 'lowered',
  '拉起': 'raised',
  // 运转
  '停着': 'motionless',
  '转着': 'in motion, spinning',
};

/**
 * 把槽位值翻译成视觉短语。
 *
 * 优先用作者配置的 visual，回退到内置表，再回退到原值。
 */
export function visualOfSlot(
  slotValue: string,
  authorVisual?: Readonly<Record<string, string>>,
): string {
  const fromAuthor = authorVisual?.[slotValue];
  if (fromAuthor) return fromAuthor;

  const builtin = BUILTIN_SLOT_VISUALS[slotValue];
  if (builtin) return builtin;

  // 没配映射就用原值——总比丢掉好
  return slotValue;
}

/** 某个槽位是否值得画进提示词 */
export function isVisuallyRelevant(slotKey: string): boolean {
  const RELEVANT = new Set([
    'light', 'tidiness', 'damage', 'smell', 'status', 'position',
    'channel', 'lit', 'weather', 'season',
  ]);
  return RELEVANT.has(slotKey);
}

// ── 三、地点 → 场景提示词 ──────────────────────────────────

/** 地点状态输入 */
export interface LocationSnapshot {
  readonly name: string;
  readonly description: string;
  readonly indoor: boolean;
  readonly size: '狭小' | '中等' | '宽敞' | '开阔';
  readonly ambientAudio: string | null;
  readonly ambientSmell: string | null;
  readonly ambientTemp: string | null;
  /** 当前时段 */
  readonly timeOfDay: string | null;
  /** 当前生效的槽位值 */
  readonly activeSlots: readonly { readonly slotKey: string; readonly value: string }[];
}

/** 地点尺寸 → 视觉短语 */
const SIZE_VISUALS: Readonly<Record<LocationSnapshot['size'], string>> = {
  '狭小': 'cramped interior, tight space',
  '中等': 'medium room',
  '宽敞': 'spacious interior',
  '开阔': 'open outdoor space, wide vista',
};

/** 时段 → 光照 */
const TIMEOFDAY_LIGHTING: Readonly<Record<string, string>> = {
  '黎明': 'soft dawn light, long shadows',
  '白天': 'bright daylight',
  '黄昏': 'golden hour, warm low sun',
  '夜晚': 'night, dim moonlight',
};

/**
 * 把地点状态投影成场景描述。
 *
 * 关键：声音和气味不直接进图像提示词（模型画不出声音），
 *      但会转成"可见的痕迹"——这是从感官素材到视觉的桥。
 */
export function projectLocation(location: LocationSnapshot): {
  readonly setting: string;
  readonly lighting: string;
  readonly atmosphere: string;
} {
  const blocks: string[] = [location.name, location.description];

  blocks.push(SIZE_VISUALS[location.size]);
  if (location.indoor) blocks.push('interior');

  // 槽位 → 视觉
  for (const slot of location.activeSlots) {
    if (!isVisuallyRelevant(slot.slotKey)) continue;
    blocks.push(visualOfSlot(slot.value));
  }

  // 声音/气味 → 可见痕迹
  const traces = sensoryToVisibleTraces(location);
  if (traces.length > 0) blocks.push(...traces);

  const lighting = location.timeOfDay
    ? (TIMEOFDAY_LIGHTING[location.timeOfDay] ?? 'natural light')
    : 'natural light';

  return {
    setting: blocks.filter((block) => block.trim().length > 0).join(', '),
    lighting,
    atmosphere: atmosphereOf(location),
  };
}

/**
 * 声音与气味转成"看得见的痕迹"。
 *
 * 这是本模块最有价值的一步：
 *   "水轮吱呀" → 画不出来，但"水轮在转"可以
 *   "血腥味"   → 画不出气味，但"地上有深色痕迹"可以
 */
export function sensoryToVisibleTraces(location: LocationSnapshot): string[] {
  const traces: string[] = [];

  const smell = location.ambientSmell ?? '';
  if (smell.includes('血腥')) traces.push('dark stains on the floor');
  if (smell.includes('霉')) traces.push('mildew on the walls');
  if (smell.includes('焦')) traces.push('soot and scorch marks');
  if (smell.includes('面粉') || smell.includes('粉')) traces.push('flour dust in the air');

  const audio = location.ambientAudio ?? '';
  if (audio.includes('水轮') || audio.includes('水声')) traces.push('water wheel visible outside');
  if (audio.includes('犬吠') || audio.includes('鸟')) traces.push('open to the outside');

  return traces;
}

/** 氛围词组 */
function atmosphereOf(location: LocationSnapshot): string {
  const temp = location.ambientTemp ?? '';
  if (temp.includes('冷') || temp.includes('凉')) return 'cold, quiet atmosphere';
  if (temp.includes('热') || temp.includes('暖')) return 'warm, enclosed atmosphere';
  return 'quiet, still atmosphere';
}

// ── 四、角色 → 肖像提示词 ──────────────────────────────────

/** 角色快照 */
export interface ActorSnapshot {
  readonly actorKey: string;
  readonly name: string;
  /** 外观描述（来自 ActorVisualCard.appearancePrompt） */
  readonly appearancePrompt: string;
  readonly clothingPrompt: string | null;
  /** 视觉风格 */
  readonly style: string;
  /** 固定种子基址 */
  readonly seedBase: number | null;
  readonly mood: MoodSnapshot;
  /** 当前所在地点名 */
  readonly locationName: string;
}

/** 镜头类型 */

/**
 * 推导镜头类型。
 *
 * 规则：用途决定构图，不是让模型自由选。
 */
export function deriveShotKind(input: {
  readonly purpose: 'PORTRAIT' | 'SCENE' | 'EMOTION';
  readonly otherActorCount: number;
}): ShotKind {
  if (input.purpose === 'SCENE') return 'SCENE';
  if (input.purpose === 'EMOTION') return 'EMOTION';
  // 有别人在场 → 双人镜头
  return input.otherActorCount > 0 ? 'DIALOGUE' : 'PORTRAIT';
}

/**
 * 把角色状态投影成完整提示词。
 *
 * 注意 seed：按 `seedBase × 31 + variant`，variant 由用途决定。
 * 同一角色同一用途，种子恒定 —— 脸稳定，变的只是表情。
 */
export function projectActor(input: {
  readonly actor: ActorSnapshot;
  readonly shot: ShotKind;
  readonly variant: number;
}): VisualPrompt {
  const { actor, shot } = input;

  return {
    subject: `${actor.name}, ${actor.appearancePrompt}`,
    appearance: actor.appearancePrompt,
    clothing: actor.clothingPrompt ?? '',
    expression: expressionFromMood(actor.mood),
    pose: poseFromMood(actor.mood),
    setting: actor.locationName,
    lighting: shot === 'EMOTION' ? 'soft diffused light on face' : 'natural light',
    style: actor.style,
    composition: CAMERA_FIRST_RULES[shot],
    seed: actor.seedBase === null
      ? null
      : (actor.seedBase * 31 + input.variant) % 2147483647,
  };
}

// ── 五、素材筛选 ────────────────────────────────────────────
// passesMaterialFilter / MaterialQuestions 从主模块复用，见文件头。

/**
 * 批量筛选素材，返回通过的那些。
 */
export function filterMaterials<T extends MaterialQuestions>(materials: readonly T[]): T[] {
  return materials.filter((material) => passesMaterialFilter(material));
}

// ── 六、校验 ────────────────────────────────────────────────

/** 校验投影结果 */
export function validateProjection(prompt: VisualPrompt): string[] {
  const problems: string[] = [];

  if (prompt.subject.trim().length === 0) {
    problems.push('主体为空，模型不知道画谁');
  }
  if (prompt.appearance.trim().length === 0 && prompt.setting.trim().length === 0) {
    problems.push('外观与场景都为空');
  }
  if (prompt.composition.trim().length === 0) {
    problems.push('缺少构图，模型会自由发挥');
  }
  if (prompt.expression.trim().length === 0) {
    problems.push('缺少表情，会画成面瘫');
  }

  // 私有内容不能进提示词
  const privateMarkers = ['agenda', 'secret', 'privateNote'];
  const joined = Object.values(prompt).join(' ').toLowerCase();
  for (const marker of privateMarkers) {
    if (joined.includes(marker.toLowerCase())) {
      problems.push(`提示词含私有字段名「${marker}」，可能泄漏`);
    }
  }

  return problems;
}
