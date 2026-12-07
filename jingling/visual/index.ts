/**
 * 生图
 *
 * 合并 spec/10（视觉投影设计）与 spec/19（服务接入）：
 *   10 讲"状态怎么变成提示词"，19 讲"怎么真正画出来"。
 *
 * 三条硬约束：
 *   1. 生图不改任何世界状态
 *   2. 媒体失败不影响文字回合
 *   3. 负面词 ≤ 150 项（堆太多会稀释权重）
 */

// ── 一、视觉投影 ────────────────────────────────────────────

/** 视觉提示词 */
export interface VisualPrompt {
  readonly subject: string;
  readonly appearance: string;
  readonly clothing: string;
  readonly expression: string;
  readonly pose: string;
  readonly setting: string;
  readonly lighting: string;
  readonly style: string;
  readonly composition: string;
  /** 固定种子，按变体算，不按回合算 */
  readonly seed: number | null;
}

/** 素材筛选的四个问题 */
export interface MaterialQuestions {
  /** 玩家能看到它吗？ */
  readonly visibleToPlayer: boolean;
  /** 它在当前场景里吗？ */
  readonly inCurrentScene: boolean;
  /** 状态是已揭示的吗？ */
  readonly revealed: boolean;
  /** 它对这个镜头有意义吗？ */
  readonly meaningful: boolean;
}

/**
 * 素材筛选：四问全过才进提示词。
 *
 * 少任何一问都会导致图里出现"玩家不该知道的东西"。
 */
export function passesMaterialFilter(questions: MaterialQuestions): boolean {
  return questions.visibleToPlayer
    && questions.inCurrentScene
    && questions.revealed
    && questions.meaningful;
}

/**
 * 镜头优先规则。
 *
 * 先定"谁在画面里、多大、什么角度"，再填细节。
 * 反过来会让模型自由发挥构图，人物常常不对。
 */
export const CAMERA_FIRST_RULES = {
  /** 单人肖像 */
  PORTRAIT: 'medium close-up, eye level, subject centered, shallow depth of field',
  /** 双人对话 */
  DIALOGUE: 'two-shot, slightly wider than portrait, subject facing each other',
  /** 场景全景 */
  SCENE: 'wide shot, establishing, no dominant figure',
  /** 情绪特写 */
  EMOTION: 'close-up on face, soft light, subject fills frame',
} as const;

export type ShotKind = keyof typeof CAMERA_FIRST_RULES;

/**
 * 拼装正面提示词。
 *
 * 顺序很重要：多数模型对前置 token 权重更高。
 */
export function buildPositivePrompt(prompt: VisualPrompt, shot: ShotKind): string {
  const blocks = [
    prompt.subject,
    prompt.appearance,
    prompt.clothing,
    prompt.expression,
    prompt.pose,
    prompt.setting,
    prompt.lighting,
    prompt.style,
    CAMERA_FIRST_RULES[shot],
    prompt.composition,
  ];

  return blocks
    .map((block) => block.trim())
    .filter((block) => block.length > 0)
    .join(', ');
}

// ── 二、负面提示词四层 ──────────────────────────────────────

export type NegativeLayer = 'TECHNICAL' | 'ANATOMY' | 'STYLE' | 'CONTENT';

export interface NegativePreset {
  readonly presetKey: string;
  readonly layer: NegativeLayer;
  readonly text: string;
  readonly enabled: boolean;
}

/** 内置的技术层：永远启用 */
export const TECHNICAL_NEGATIVE =
  'lowres, bad quality, worst quality, jpeg artifacts, blurry, out of focus, '
  + 'text, watermark, signature, username, logo, cropped, framed, border';

/** 内置的人体层：有人物时启用 */
export const ANATOMY_NEGATIVE =
  'bad anatomy, bad hands, extra fingers, fewer fingers, mutated hands, '
  + 'malformed limbs, extra limbs, missing limbs, disconnected limbs, floating limbs, '
  + 'long neck, bad proportions, deformed face, asymmetrical eyes, cross-eyed, '
  + 'extra ears, blurry face, cloned face, duplicate';

/** 风格层预设 */
export const STYLE_NEGATIVES: Readonly<Record<string, string>> = {
  realistic: '3d render, cartoon, anime, illustration, painting, sketch',
  anime: 'realistic, photo, photorealistic, 3d render',
  ink: 'photo, photorealistic, 3d render, saturated, vivid',
};

/** 负面词上限。超过就稀释权重，实际质量反而下降。 */
export const MAX_NEGATIVE_TERMS = 150;

/**
 * 组合负面提示词。
 *
 * 四层按需启用，去重后截断到上限。
 */
export function buildNegative(input: {
  readonly presets: readonly NegativePreset[];
  readonly hasFigure: boolean;
  readonly styleKey?: string;
}): { readonly text: string; readonly termCount: number; readonly truncated: boolean } {
  const parts: string[] = [];

  // ① 技术层：永远
  parts.push(TECHNICAL_NEGATIVE);

  // ② 人体层：有人物时
  if (input.hasFigure) {
    parts.push(ANATOMY_NEGATIVE);
  }

  // ③ 风格层
  const styleNegative = input.styleKey ? STYLE_NEGATIVES[input.styleKey] : undefined;
  if (styleNegative) {
    parts.push(styleNegative);
  }

  // ④ 内容层：作者配置
  for (const preset of input.presets) {
    if (!preset.enabled) continue;
    if (preset.layer !== 'CONTENT') continue;
    parts.push(preset.text);
  }

  // 去重（不区分大小写）
  const seen = new Set<string>();
  const terms: string[] = [];

  for (const part of parts) {
    for (const raw of part.split(',')) {
      const term = raw.trim();
      if (term.length === 0) continue;
      const key = term.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      terms.push(term);
    }
  }

  const truncated = terms.length > MAX_NEGATIVE_TERMS;
  const kept = truncated ? terms.slice(0, MAX_NEGATIVE_TERMS) : terms;

  return {
    text: kept.join(', '),
    termCount: kept.length,
    truncated,
  };
}

// ── 三、服务适配 ────────────────────────────────────────────

export type ServiceKind = 'OPENAI' | 'NOVELAI' | 'COMFYUI';

export interface ServiceConfig {
  readonly service: ServiceKind;
  readonly endpoint: string;
  readonly apiKey: string | null;
  readonly model: string | null;
  readonly width: number;
  readonly height: number;
  readonly steps: number | null;
  readonly cfg: number | null;
  readonly sampler: string | null;
}

/** 各服务的能力 */
export const SERVICE_CAPABILITIES = {
  OPENAI: { supportsNegative: false, supportsSeed: false, supportsSteps: false, supportsCfg: false },
  NOVELAI: { supportsNegative: true, supportsSeed: true, supportsSteps: true, supportsCfg: true },
  COMFYUI: { supportsNegative: true, supportsSeed: true, supportsSteps: true, supportsCfg: true },
} as const;

/**
 * 判断某个服务是否支持负面提示词。
 *
 * 知道这点很重要：OpenAI 不支持，硬塞进去会被忽略，别以为生效了。
 */
export function supportsNegative(service: ServiceKind): boolean {
  return SERVICE_CAPABILITIES[service].supportsNegative;
}

/**
 * 生成请求体。
 */
export function buildRequest(input: {
  readonly config: ServiceConfig;
  readonly positive: string;
  readonly negative: string;
  readonly seed: number | null;
}): Record<string, unknown> {
  const { config } = input;

  switch (config.service) {
    case 'OPENAI':
      return {
        model: config.model ?? 'gpt-image-1',
        prompt: input.positive,
        size: `${config.width}x${config.height}`,
        n: 1,
      };

    case 'NOVELAI':
      return {
        input: input.positive,
        model: config.model ?? 'nai-diffusion-4-5-full',
        action: 'generate',
        parameters: {
          width: config.width,
          height: config.height,
          steps: config.steps ?? 28,
          scale: config.cfg ?? 5,
          sampler: config.sampler ?? 'k_euler_ancestral',
          seed: input.seed ?? 0,
          negative_prompt: input.negative,
        },
      };

    case 'COMFYUI':
      return {
        prompt: {
          positive: input.positive,
          negative: input.negative,
          seed: input.seed ?? 0,
          width: config.width,
          height: config.height,
          steps: config.steps ?? 20,
          cfg: config.cfg ?? 7,
        },
      };

    default: {
      const exhaustive: never = config.service;
      throw new Error(`未知服务：${String(exhaustive)}`);
    }
  }
}

// ── 四、种子策略 ────────────────────────────────────────────

/**
 * 按变体算种子。
 *
 * 关键：**不按回合算**。否则同一角色每张图长得都不一样。
 * 变了的是表情和姿态，脸应该稳定。
 */
export function seedForVariant(seedBase: number, variant: number): number {
  return (seedBase * 31 + variant) % 2147483647;
}

// ── 五、队列与重试 ──────────────────────────────────────────

export type JobStatus = 'QUEUED' | 'RUNNING' | 'UNKNOWN' | 'DONE' | 'FAILED' | 'CANCELLED';

export interface ImageJob {
  readonly jobId: string;
  readonly worldbookId: number;
  readonly purpose: 'PORTRAIT' | 'SCENE' | 'EMOTION';
  readonly subjectKey: string | null;
  readonly prompt: string;
  readonly negativePrompt: string | null;
  readonly seed: number | null;
  readonly status: JobStatus;
  readonly attempt: number;
  readonly externalId: string | null;
  readonly errorKind: string | null;
}

/** 最大重试次数 */
export const MAX_ATTEMPTS = 3;

/**
 * 提交超时的处理。
 *
 * 关键：**不盲目重发**。ComfyUI 的任务可能已经在跑，重发会占两份显存。
 */
export function onSubmitTimeout(job: ImageJob): { readonly job: ImageJob; readonly action: string } {
  return {
    job: { ...job, status: 'UNKNOWN' },
    action: '标记为 UNKNOWN，下次轮询时查 /history 确认，不要立即重发',
  };
}

/**
 * 决定失败后是否重试。
 */
export function shouldRetry(job: ImageJob, errorKind: string): boolean {
  if (job.attempt >= MAX_ATTEMPTS) return false;

  // 这些错误重试没意义
  const fatal = ['AUTH', 'QUOTA', 'PARSE_ERROR'];
  if (fatal.includes(errorKind)) return false;

  return true;
}

/**
 * 轮询结果的处理。
 */
export function resolvePoll(input: {
  readonly historyFound: boolean;
  readonly status: string | null;
}): { readonly status: JobStatus; readonly note: string } {
  if (!input.historyFound) {
    return { status: 'RUNNING', note: '队列里还没开始，继续等' };
  }

  if (input.status === 'success') {
    return { status: 'DONE', note: '可以取图' };
  }
  if (input.status === 'error') {
    return { status: 'FAILED', note: '服务端报错' };
  }

  return { status: 'RUNNING', note: '还在跑' };
}

// ── 六、产物版本 ────────────────────────────────────────────

export interface AssetVersion {
  readonly assetId: number;
  readonly subjectKey: string | null;
  readonly kind: 'PORTRAIT' | 'SCENE' | 'EMOTION';
  readonly supersededBy: number | null;
  readonly createdAt: string;
}

/**
 * 标出新版：旧版被 supersede，不是被删除。
 */
export function supersedeOld(input: {
  readonly assets: readonly AssetVersion[];
  readonly subjectKey: string;
  readonly kind: AssetVersion['kind'];
  readonly newAssetId: number;
}): AssetVersion[] {
  return input.assets.map((asset) => {
    if (asset.subjectKey !== input.subjectKey) return asset;
    if (asset.kind !== input.kind) return asset;
    if (asset.supersededBy !== null) return asset;
    return { ...asset, supersededBy: input.newAssetId };
  });
}

/** 取出某对象某类的当前版 */
export function currentAsset(
  assets: readonly AssetVersion[],
  subjectKey: string,
  kind: AssetVersion['kind'],
): AssetVersion | null {
  return assets.find((asset) =>
    asset.subjectKey === subjectKey && asset.kind === kind && asset.supersededBy === null,
  ) ?? null;
}

/**
 * 校验视觉提示词是否可用。
 */
export function validateVisualPrompt(prompt: VisualPrompt): string[] {
  const problems: string[] = [];

  if (prompt.subject.trim().length === 0) {
    problems.push('画面主体不能为空');
  }
  if (prompt.appearance.trim().length === 0 && prompt.setting.trim().length === 0) {
    problems.push('外观与场景至少填一个，否则模型不知道画什么');
  }
  if (prompt.seed !== null && (prompt.seed < 0 || prompt.seed > 2147483647)) {
    problems.push(`种子 ${prompt.seed} 超出范围`);
  }

  const positive = buildPositivePrompt(prompt, 'PORTRAIT');
  if (positive.length > 2000) {
    problems.push(`正面提示词 ${positive.length} 字，过长会稀释权重`);
  }

  return problems;
}

/** 校验服务配置 */
export function validateServiceConfig(config: ServiceConfig): string[] {
  const problems: string[] = [];

  if (config.endpoint.trim().length === 0) {
    problems.push('endpoint 不能为空');
  }
  if (config.width <= 0 || config.height <= 0) {
    problems.push('尺寸必须为正');
  }
  if (config.width % 8 !== 0 || config.height % 8 !== 0) {
    problems.push('尺寸必须是 8 的倍数');
  }
  if (config.service !== 'COMFYUI' && config.apiKey === null) {
    problems.push(`${config.service} 需要 API key`);
  }

  return problems;
}

// spec/10 视觉投影（状态 → 提示词），与 spec/19 的服务接入分开
export * from './projection.ts';
