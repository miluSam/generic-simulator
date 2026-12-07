/**
 * 生图模块自测
 */

import {
  ANATOMY_NEGATIVE, buildNegative, buildPositivePrompt, buildRequest, CAMERA_FIRST_RULES,
  currentAsset, MAX_ATTEMPTS, MAX_NEGATIVE_TERMS, onSubmitTimeout, passesMaterialFilter,
  resolvePoll, seedForVariant, SERVICE_CAPABILITIES, shouldRetry, supersedeOld,
  supportsNegative, TECHNICAL_NEGATIVE, validateServiceConfig, validateVisualPrompt,
  deriveShotKind, expressionFromMood, EXPRESSION_PHRASES, filterMaterials,
  isVisuallyRelevant, poseFromMood, projectActor, projectLocation, validateProjection,
  visualOfSlot,
} from './index.ts';
import type { AssetVersion, ImageJob, ServiceConfig, VisualPrompt } from './index.ts';

let failures = 0;
function check(name: string, passed: boolean, detail = ''): void {
  if (passed) console.log(`  [OK]   ${name}`);
  else { failures += 1; console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`); }
}
function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

// ── 一、素材筛选 ────────────────────────────────────────────
section('一、素材筛选');

check('四问全过才进',
  passesMaterialFilter({ visibleToPlayer: true, inCurrentScene: true, revealed: true, meaningful: true }));
check('不可见 → 排除',
  !passesMaterialFilter({ visibleToPlayer: false, inCurrentScene: true, revealed: true, meaningful: true }));
check('不在场景 → 排除',
  !passesMaterialFilter({ visibleToPlayer: true, inCurrentScene: false, revealed: true, meaningful: true }));
check('未揭示 → 排除',
  !passesMaterialFilter({ visibleToPlayer: true, inCurrentScene: true, revealed: false, meaningful: true }));
check('无意义 → 排除',
  !passesMaterialFilter({ visibleToPlayer: true, inCurrentScene: true, revealed: true, meaningful: false }));

// ── 二、正面提示词 ──────────────────────────────────────────
section('二、正面提示词');

const prompt: VisualPrompt = {
  subject: 'elderly Chinese miller',
  appearance: 'white hair, weathered face',
  clothing: 'faded blue linen shirt',
  expression: 'calm, slightly worried',
  pose: 'standing by the millstone',
  setting: 'stone mill interior, flour dust in air',
  lighting: 'warm afternoon light from window',
  style: 'realistic, muted colors',
  composition: 'rule of thirds',
  seed: 847291,
};

const positive = buildPositivePrompt(prompt, 'PORTRAIT');
check('含主体', positive.includes('elderly Chinese miller'));
check('含镜头规则', positive.includes(CAMERA_FIRST_RULES.PORTRAIT));
check('镜头规则在细节之后', positive.indexOf('weathered face') < positive.indexOf('medium close-up'),
  `${positive.indexOf('weathered face')} vs ${positive.indexOf('medium close-up')}`);
check('空字段被跳过', (() => {
  const sparse = buildPositivePrompt({ ...prompt, clothing: '', pose: '' }, 'SCENE');
  return !sparse.includes(',,');
})());
check('提示词非空', positive.length > 50);

check('四种镜头各有规则',
  Object.keys(CAMERA_FIRST_RULES).length === 4);

// ── 三、负面词四层 ──────────────────────────────────────────
section('三、负面词四层');

const negative = buildNegative({ presets: [], hasFigure: true });
check('含技术层', negative.text.includes('lowres'));
check('含人体层（有人物）', negative.text.includes('extra fingers'));
check('层级可叠加', negative.termCount > 20, `${negative.termCount}`);

const noFigure = buildNegative({ presets: [], hasFigure: false });
check('无人不启人体层', !noFigure.text.includes('extra fingers'));
check('无人时词更少', noFigure.termCount < negative.termCount,
  `${noFigure.termCount} vs ${negative.termCount}`);

const withStyle = buildNegative({ presets: [], hasFigure: true, styleKey: 'realistic' });
check('风格层生效', withStyle.text.includes('3d render'));

const withContent = buildNegative({
  presets: [{ presetKey: 'c', layer: 'CONTENT', text: 'modern clothing, zipper', enabled: true }],
  hasFigure: true,
});
check('内容层生效', withContent.text.includes('modern clothing'));

const disabledContent = buildNegative({
  presets: [{ presetKey: 'c', layer: 'CONTENT', text: 'modern clothing', enabled: false }],
  hasFigure: true,
});
check('禁用的内容层不生效', !disabledContent.text.includes('modern clothing'));

const duplicated = buildNegative({
  presets: [{ presetKey: 'd', layer: 'CONTENT', text: 'lowres, blurry', enabled: true }],
  hasFigure: false,
});
const lowresCount = (duplicated.text.match(/lowres/g) ?? []).length;
check('去重生效', lowresCount === 1, `${lowresCount}`);

// 关键：长度控制
const hugePresets = Array.from({ length: 40 }, (_, index) => ({
  presetKey: `p${index}`, layer: 'CONTENT' as const,
  text: `term${index}a, term${index}b, term${index}c, term${index}d`,
  enabled: true,
}));
const huge = buildNegative({ presets: hugePresets, hasFigure: true });
check('超长被截断', huge.termCount <= MAX_NEGATIVE_TERMS, `${huge.termCount}`);
check('报告截断', huge.truncated === true);
check('上限 150', MAX_NEGATIVE_TERMS === 150);

// ── 四、服务适配 ────────────────────────────────────────────
section('四、服务适配');

check('OpenAI 不支持负面词', !supportsNegative('OPENAI'));
check('NovelAI 支持', supportsNegative('NOVELAI'));
check('ComfyUI 支持', supportsNegative('COMFYUI'));

const openaiConfig: ServiceConfig = {
  service: 'OPENAI', endpoint: 'https://api.openai.com/v1', apiKey: 'sk-x',
  model: 'gpt-image-1', width: 1024, height: 1536, steps: null, cfg: null, sampler: null,
};
const openaiRequest = buildRequest({
  config: openaiConfig, positive: 'a mill', negative: 'lowres', seed: 123,
});
check('OpenAI 请求含 prompt', openaiRequest.prompt === 'a mill');
check('OpenAI 请求不含 negative_prompt',
  JSON.stringify(openaiRequest).includes('lowres') === false);

const novelaiConfig: ServiceConfig = {
  ...openaiConfig, service: 'NOVELAI', model: 'nai-4-5', steps: 28, cfg: 5,
};
const novelaiRequest = buildRequest({
  config: novelaiConfig, positive: 'a mill', negative: 'lowres', seed: 123,
});
check('NovelAI 请求含负面词',
  JSON.stringify(novelaiRequest).includes('lowres'));
check('NovelAI 请求含种子',
  JSON.stringify(novelaiRequest).includes('123'));

const comfyConfig: ServiceConfig = { ...openaiConfig, service: 'COMFYUI', apiKey: null, steps: 20, cfg: 7 };
const comfyRequest = buildRequest({
  config: comfyConfig, positive: 'a mill', negative: 'lowres', seed: 123,
});
check('ComfyUI 请求含正负提示', JSON.stringify(comfyRequest).includes('a mill'));

// ── 五、种子策略 ────────────────────────────────────────────
section('五、种子策略');

check('同变体同种子', seedForVariant(1000, 1) === seedForVariant(1000, 1));
check('不同变体不同种子', seedForVariant(1000, 1) !== seedForVariant(1000, 2));
check('种子在有效范围', (() => {
  for (let index = 0; index < 100; index += 1) {
    const seed = seedForVariant(847291, index);
    if (seed < 0 || seed > 2147483647) return false;
  }
  return true;
})());

// 关键：同角色不同"回合"应该同种子（脸稳定）
check('不按回合算种子（同变体恒定）', (() => {
  // 变体 0 = 基础形象，无论第几回合都同种子
  const a = seedForVariant(847291, 0);
  const b = seedForVariant(847291, 0);
  return a === b;
})());

// ── 六、队列与重试 ──────────────────────────────────────────
section('六、队列与重试');

const job: ImageJob = {
  jobId: 'j1', worldbookId: 1, purpose: 'PORTRAIT', subjectKey: 'zhoubo',
  prompt: 'elderly miller', negativePrompt: 'lowres', seed: 847291,
  status: 'RUNNING', attempt: 0, externalId: null, errorKind: null,
};

const timeout = onSubmitTimeout(job);
check('提交超时标 UNKNOWN', timeout.job.status === 'UNKNOWN');
check('给出不重发建议', timeout.action.includes('不要立即重发'));
check('UNKNOWN 不等于失败', timeout.job.status !== 'FAILED');

check('第 1 次可重试', shouldRetry({ ...job, attempt: 1 }, 'TIMEOUT'));
check('第 3 次不再重试', !shouldRetry({ ...job, attempt: MAX_ATTEMPTS }, 'TIMEOUT'));
check('鉴权错误不重试', !shouldRetry({ ...job, attempt: 1 }, 'AUTH'));
check('额度错误不重试', !shouldRetry({ ...job, attempt: 1 }, 'QUOTA'));
check('解析错误不重试', !shouldRetry({ ...job, attempt: 1 }, 'PARSE_ERROR'));
check('超时可重试', shouldRetry({ ...job, attempt: 1 }, 'TIMEOUT'));

check('无记录 → 继续等',
  resolvePoll({ historyFound: false, status: null }).status === 'RUNNING');
check('成功 → DONE',
  resolvePoll({ historyFound: true, status: 'success' }).status === 'DONE');
check('报错 → FAILED',
  resolvePoll({ historyFound: true, status: 'error' }).status === 'FAILED');
check('还在跑 → RUNNING',
  resolvePoll({ historyFound: true, status: 'running' }).status === 'RUNNING');

// ── 七、产物版本 ────────────────────────────────────────────
section('七、产物版本');

const assets: AssetVersion[] = [
  { assetId: 1, subjectKey: 'zhoubo', kind: 'PORTRAIT', supersededBy: null, createdAt: '2026-01-01' },
  { assetId: 2, subjectKey: 'agui', kind: 'PORTRAIT', supersededBy: null, createdAt: '2026-01-01' },
];

const updated = supersedeOld({ assets, subjectKey: 'zhoubo', kind: 'PORTRAIT', newAssetId: 3 });
check('旧版被标 superseded', updated.find((a) => a.assetId === 1)?.supersededBy === 3);
check('其他角色不受影响', updated.find((a) => a.assetId === 2)?.supersededBy === null);
check('不删除旧版', updated.length === assets.length);

const withNew: AssetVersion[] = [...updated, {
  assetId: 3, subjectKey: 'zhoubo', kind: 'PORTRAIT', supersededBy: null, createdAt: '2026-01-02',
}];
check('当前版是新的', currentAsset(withNew, 'zhoubo', 'PORTRAIT')?.assetId === 3);
check('可回看旧版', withNew.some((a) => a.assetId === 1));

// ── 八、配置校验 ────────────────────────────────────────────
section('八、配置校验');

check('正常提示词无问题', validateVisualPrompt(prompt).length === 0,
  validateVisualPrompt(prompt).join('; '));
check('空主体被发现',
  validateVisualPrompt({ ...prompt, subject: '' }).length > 0);
check('外观场景都空被发现',
  validateVisualPrompt({ ...prompt, appearance: '', setting: '' }).length > 0);
check('种子越界被发现',
  validateVisualPrompt({ ...prompt, seed: -1 }).length > 0);

check('正常服务配置无问题', validateServiceConfig(openaiConfig).length === 0,
  validateServiceConfig(openaiConfig).join('; '));
check('尺寸非 8 倍数被发现',
  validateServiceConfig({ ...openaiConfig, width: 1001 }).length > 0,
  `1001 % 8 = ${1001 % 8}`);
check('常见的 8 倍数不误报',
  validateServiceConfig({ ...openaiConfig, width: 832, height: 1216 }).length === 0);
check('OpenAI 缺 key 被发现',
  validateServiceConfig({ ...openaiConfig, apiKey: null }).length > 0);
check('ComfyUI 不需要 key',
  validateServiceConfig({ ...comfyConfig, apiKey: null }).length === 0);

// ── 九、视觉投影（spec/10） ────────────────────────────────
section('九、视觉投影');

const neutralMood = { anger: 0, fear: 0, warmth: 50, trust: 50, affinity: 50 };

check('平静 → neutral', expressionFromMood(neutralMood) === EXPRESSION_PHRASES.neutral);
check('怒 20 → 微恼',
  expressionFromMood({ ...neutralMood, anger: 20 }) === EXPRESSION_PHRASES.irritated,
  expressionFromMood({ ...neutralMood, anger: 20 }));
check('怒 60 → 生气',
  expressionFromMood({ ...neutralMood, anger: 60 }) === EXPRESSION_PHRASES.angry);
check('怕 60 → 恐惧',
  expressionFromMood({ ...neutralMood, fear: 60 }) === EXPRESSION_PHRASES.afraid);
check('暖 80 → 温和',
  expressionFromMood({ ...neutralMood, warmth: 80 }) === EXPRESSION_PHRASES.warm);
check('只取主导情绪（怒与怕并存时取更强）', (() => {
  const both = { anger: 50, fear: 80, warmth: 50, trust: 50, affinity: 50 };
  return expressionFromMood(both) === EXPRESSION_PHRASES.afraid;
})());

check('愤怒 → 身体绷紧',
  poseFromMood({ ...neutralMood, anger: 60 }).includes('rigid'));
check('恐惧 → 缩肩',
  poseFromMood({ ...neutralMood, fear: 60 }).includes('shoulders'));
check('平静 → 自然站立',
  poseFromMood(neutralMood).includes('naturally'));

check('内置槽位映射：昏暗', visualOfSlot('昏暗') === 'dim, low light');
check('内置槽位映射：凌乱', visualOfSlot('凌乱').includes('messy'));
check('作者映射优先', visualOfSlot('凌乱', { 凌乱: 'author-custom' }) === 'author-custom');
check('无映射时回退原值', visualOfSlot('未知值') === '未知值');

check('光照槽位相关', isVisuallyRelevant('light'));
check('整洁槽位相关', isVisuallyRelevant('tidiness'));
check('无关槽位被过滤', !isVisuallyRelevant('secretNote'));

// 场景投影
const locationSnapshot = {
  name: '磨房',
  description: '石磨占了大半间屋子。',
  indoor: true,
  size: '宽敞' as const,
  ambientAudio: '水轮吱呀',
  ambientSmell: '面粉、陈木',
  ambientTemp: '凉',
  timeOfDay: '黄昏',
  activeSlots: [
    { slotKey: 'tidiness', value: '凌乱' },
    { slotKey: 'light', value: '昏暗' },
    { slotKey: 'secretNote', value: '有暗道' },
  ],
};

const projected = projectLocation(locationSnapshot);
check('场景含地点名', projected.setting.includes('磨房'));
check('场景含尺寸', projected.setting.includes('spacious'));
check('场景含室内', projected.setting.includes('interior'));
check('场景含整洁度', projected.setting.includes('messy'));
check('无关槽位不进提示词', !projected.setting.includes('暗道'),
  projected.setting);
check('黄昏光照', projected.lighting.includes('golden hour'));

// 关键：声音气味转可见痕迹
check('面粉味 → 可见粉尘', projected.setting.includes('flour dust'));
check('水声 → 水轮可见', projected.setting.includes('water wheel'));

const bloodLocation = projectLocation({
  ...locationSnapshot, ambientSmell: '血腥', ambientAudio: null,
  activeSlots: [],
});
check('血腥味 → 地面痕迹', bloodLocation.setting.includes('dark stains'));

const noSensory = projectLocation({
  ...locationSnapshot, ambientSmell: null, ambientAudio: null, activeSlots: [],
});
check('无感官素材时不编造', !noSensory.setting.includes('stains'));

// 镜头推导
check('SCENE 用途 → SCENE 镜头',
  deriveShotKind({ purpose: 'SCENE', otherActorCount: 0 }) === 'SCENE');
check('EMOTION 用途 → EMOTION 镜头',
  deriveShotKind({ purpose: 'EMOTION', otherActorCount: 3 }) === 'EMOTION');
check('单人 → PORTRAIT',
  deriveShotKind({ purpose: 'PORTRAIT', otherActorCount: 0 }) === 'PORTRAIT');
check('有他人在场 → DIALOGUE',
  deriveShotKind({ purpose: 'PORTRAIT', otherActorCount: 1 }) === 'DIALOGUE');

// 角色投影
const actorSnapshot = {
  actorKey: 'zhoubo',
  name: '周伯',
  appearancePrompt: 'elderly Chinese miller, white hair, weathered face',
  clothingPrompt: 'faded blue linen shirt',
  style: 'realistic, muted colors',
  seedBase: 847291,
  mood: { anger: 0, fear: 0, warmth: 70, trust: 70, affinity: 70 },
  locationName: '磨房',
};

const portrait = projectActor({ actor: actorSnapshot, shot: 'PORTRAIT', variant: 0 });
check('肖像含主体', portrait.subject.includes('周伯'));
check('肖像含外观', portrait.appearance.includes('white hair'));
check('肖像含服装', portrait.clothing.includes('faded blue'));
check('肖像含表情', portrait.expression.length > 0);
check('肖像含构图', portrait.composition.includes('medium close-up'));
check('肖像种子非空', portrait.seed !== null);

// 关键：同角色同变体种子恒定（脸稳定）
const portraitAgain = projectActor({ actor: actorSnapshot, shot: 'PORTRAIT', variant: 0 });
check('同变体同种子', portrait.seed === portraitAgain.seed);

const portraitVariant = projectActor({ actor: actorSnapshot, shot: 'PORTRAIT', variant: 1 });
check('不同变体不同种子', portrait.seed !== portraitVariant.seed);

const emotionShot = projectActor({ actor: actorSnapshot, shot: 'EMOTION', variant: 0 });
check('特写构图不同于肖像', emotionShot.composition !== portrait.composition);
check('特写用柔光', emotionShot.lighting.includes('soft'));

check('投影校验通过', validateProjection(portrait).length === 0,
  validateProjection(portrait).join('; '));

check('空主体被发现',
  validateProjection({ ...portrait, subject: '' }).length > 0);
check('缺构图被发现',
  validateProjection({ ...portrait, composition: '' }).length > 0);
check('缺表情被发现',
  validateProjection({ ...portrait, expression: '' }).length > 0);

const leakyPrompt = { ...portrait, clothing: 'shirt with agenda label' };
check('私有关键词泄漏被发现',
  validateProjection(leakyPrompt).some((p) => p.includes('私有')),
  validateProjection(leakyPrompt).join('; '));

// 素材批量筛选
const materials = [
  { id: 'a', visibleToPlayer: true, inCurrentScene: true, revealed: true, meaningful: true },
  { id: 'b', visibleToPlayer: false, inCurrentScene: true, revealed: true, meaningful: true },
  { id: 'c', visibleToPlayer: true, inCurrentScene: false, revealed: true, meaningful: true },
  { id: 'd', visibleToPlayer: true, inCurrentScene: true, revealed: false, meaningful: true },
  { id: 'e', visibleToPlayer: true, inCurrentScene: true, revealed: true, meaningful: false },
];
const passed = filterMaterials(materials);
check('四问筛出 1 个', passed.length === 1, `${passed.length}`);
check('筛出的正是全部通过的', passed[0]?.id === 'a');

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) console.log('结论：全部通过 ✓');
else { console.log(`结论：${failures} 项失败 ✗`); process.exitCode = 1; }
