/**
 * 世界风格：让每个世界的界面有自己的气质，而不是写死一套配色。
 *
 * 解析顺序（先到先得）：
 * 1. 玩家在“更多 → 世界风格”里为这个世界手动选择的风格（本机保存）；
 * 2. 世界数据里显式声明的风格：WORLD 实体 payload.presentation.theme（或 payload.theme），
 *    以后世界共创可以直接写入这个字段；payload.presentation.tokens 可再覆盖个别颜色；
 * 3. 根据世界名称、简介、题材与基调中的关键词推断；
 * 4. 都没有命中时，按世界 ID 稳定地分配一个风格，保证同一世界每次打开都一样。
 *
 * 风格只改变颜色、字体与装饰，不改变布局和交互。新增风格只需在 WORLD_THEMES 中加一项。
 */

export type ThemeMode = "light" | "dark";

type Palette = {
  bg: string; sidebar: string; card: string; control: string;
  text: string; text2: string; muted: string; faint: string;
  accent: string; accentSoft: string; accentInk: string;
  border: string; hairline: string; navActive: string;
  activeBg: string; activeText: string;
  warning: string; warningSoft: string;
  /** 阅读区背景纹理（CSS background-image），可为 none。 */
  texture?: string;
};

export type WorldTheme = {
  id: string;
  name: string;
  description: string;
  keywords: string[];
  /** 标题字体栈；正文仍使用 --font-reading，避免本机缺字体时影响阅读。 */
  display?: string;
  /** 两轮叙事之间的分隔装饰。 */
  divider: string;
  light: Palette;
  dark: Palette;
};

const KAI = `"LXGW WenKai", "霞鹜文楷", "STKaiti", "KaiTi", "楷体", var(--font-ui)`;
const SERIF = `"Noto Serif SC", "Noto Serif CJK SC", "Source Han Serif SC", "思源宋体", "Songti SC", "STSong", var(--font-ui)`;
const TECH = `"Bahnschrift", "Segoe UI Variable Display", "Segoe UI", "Microsoft YaHei UI", sans-serif`;

export const WORLD_THEMES: WorldTheme[] = [
  {
    id: "garden", name: "园", description: "纸与墨，苔绿点缀", divider: "·  ·  ·", display: SERIF,
    keywords: ["花园", "森林", "田园", "乡村", "自然", "伊甸", "山谷", "春"],
    light: { bg: "#f6f3ec", sidebar: "#efebe2", card: "#fffdf8", control: "#ebe6db", text: "#29251f", text2: "#4b453c", muted: "#776e62", faint: "#8f8679",
      accent: "#3d5a43", accentSoft: "#e3e9dc", accentInk: "#2f4934", border: "rgba(64,50,30,.12)", hairline: "rgba(64,50,30,.08)", navActive: "#e3ded2",
      activeBg: "#2d3a2f", activeText: "#fbf9f3", warning: "#8a5a1c", warningSoft: "#f5ead7" },
    dark: { bg: "#151816", sidebar: "#101311", card: "#1c211e", control: "#222824", text: "#e7e5dc", text2: "#c9c6bb", muted: "#9c998e", faint: "#868378",
      accent: "#a9c49f", accentSoft: "#232d25", accentInk: "#c4dbb9", border: "rgba(214,228,210,.1)", hairline: "rgba(214,228,210,.065)", navActive: "#222a24",
      activeBg: "#b5cdaa", activeText: "#141814", warning: "#ddb675", warningSoft: "#2a241a" },
  },
  {
    id: "fog", name: "雾", description: "冷灰海雾，悬疑与推理", divider: "—  ◦  —", display: SERIF,
    keywords: ["悬疑", "推理", "侦探", "雾", "港", "灯塔", "失踪", "谜", "案", "秘密", "旧事", "海", "码头", "小镇"],
    light: { bg: "#eef1f2", sidebar: "#e5e9eb", card: "#fafbfb", control: "#dfe4e7", text: "#1f2629", text2: "#3d484d", muted: "#66737a", faint: "#86929a",
      accent: "#2f5d6b", accentSoft: "#dbe7ea", accentInk: "#234753", border: "rgba(30,45,55,.13)", hairline: "rgba(30,45,55,.08)", navActive: "#dbe1e4",
      activeBg: "#22363d", activeText: "#f3f7f8", warning: "#8a5a1c", warningSoft: "#f2e8d7",
      texture: "linear-gradient(180deg, rgba(120,145,155,.10), transparent 280px)" },
    dark: { bg: "#121719", sidebar: "#0d1113", card: "#192023", control: "#1f272a", text: "#e1e6e8", text2: "#c0c8cc", muted: "#8f9a9f", faint: "#7a868b",
      accent: "#8fbccb", accentSoft: "#1b2a30", accentInk: "#b5d6e0", border: "rgba(200,220,230,.1)", hairline: "rgba(200,220,230,.06)", navActive: "#1d272b",
      activeBg: "#9cc6d4", activeText: "#0f1517", warning: "#d9b678", warningSoft: "#27231b",
      texture: "linear-gradient(180deg, rgba(143,188,203,.06), transparent 320px)" },
  },
  {
    id: "ink", name: "墨", description: "宣纸朱印，古风与江湖", divider: "◇", display: KAI,
    keywords: ["长安", "江湖", "武侠", "仙", "修真", "宫", "坊", "唐", "宋", "明", "清", "剑", "侠", "朝", "古风", "王朝", "书院", "府", "不夜"],
    light: { bg: "#f4efe4", sidebar: "#ece5d6", card: "#fbf8f1", control: "#e6dece", text: "#2a2420", text2: "#4a3f37", muted: "#7a6c5f", faint: "#958676",
      accent: "#a23b2c", accentSoft: "#f1dfd7", accentInk: "#862f22", border: "rgba(80,50,30,.14)", hairline: "rgba(80,50,30,.09)", navActive: "#e4dbc9",
      activeBg: "#3a2a24", activeText: "#fbf6ee", warning: "#8a5a1c", warningSoft: "#f2e5cf",
      texture: "linear-gradient(180deg, rgba(162,59,44,.05), transparent 240px)" },
    dark: { bg: "#17130f", sidebar: "#110e0b", card: "#201b16", control: "#28211b", text: "#ece3d6", text2: "#cfc3b3", muted: "#a09383", faint: "#8a7e70",
      accent: "#e0806c", accentSoft: "#33201b", accentInk: "#f0a594", border: "rgba(240,215,190,.1)", hairline: "rgba(240,215,190,.06)", navActive: "#2a221c",
      activeBg: "#e6927f", activeText: "#1a120e", warning: "#ddb675", warningSoft: "#2b2318" },
  },
  {
    id: "neon", name: "霓", description: "冷光与电路，赛博与科幻", divider: "▪ ▪ ▪", display: TECH,
    keywords: ["赛博", "未来", "星际", "太空", "机甲", "人工智能", "霓虹", "义体", "黑客", "科幻", "飞船", "殖民", "仿生", "数据"],
    light: { bg: "#eff1f6", sidebar: "#e6e9f1", card: "#fbfcfe", control: "#dfe3ed", text: "#1b1f2a", text2: "#3a4152", muted: "#636b7f", faint: "#868ea2",
      accent: "#3b4fd8", accentSoft: "#e0e4fb", accentInk: "#2c3cb0", border: "rgba(30,40,80,.12)", hairline: "rgba(30,40,80,.07)", navActive: "#dce1ee",
      activeBg: "#1d2440", activeText: "#f4f6ff", warning: "#9a5b12", warningSoft: "#f6ead6" },
    dark: { bg: "#0d1018", sidebar: "#090b11", card: "#141824", control: "#1a1f2e", text: "#e4e8f4", text2: "#c0c7da", muted: "#8a93ab", faint: "#727b93",
      accent: "#5ee0e6", accentSoft: "#112a33", accentInk: "#93eef2", border: "rgba(120,200,255,.12)", hairline: "rgba(120,200,255,.07)", navActive: "#171d2b",
      activeBg: "#5ee0e6", activeText: "#071114", warning: "#f0b45e", warningSoft: "#2a2214",
      texture: "linear-gradient(180deg, rgba(94,224,230,.05), transparent 260px), repeating-linear-gradient(0deg, rgba(255,255,255,.015) 0 1px, transparent 1px 4px)" },
  },
  {
    id: "dusk", name: "暮", description: "紫金暮色，奇幻与魔法", divider: "✦", display: SERIF,
    keywords: ["魔法", "巫师", "龙", "精灵", "王国", "奇幻", "骑士", "魔", "法师", "神殿", "圣", "城堡", "预言"],
    light: { bg: "#f4f1f5", sidebar: "#ebe6ee", card: "#fcfafd", control: "#e4dde8", text: "#251f2a", text2: "#463d4e", muted: "#726a7c", faint: "#8f8798",
      accent: "#6a3f8f", accentSoft: "#ebe1f2", accentInk: "#553174", border: "rgba(60,30,80,.12)", hairline: "rgba(60,30,80,.08)", navActive: "#e3dbe8",
      activeBg: "#33244a", activeText: "#fbf7ff", warning: "#8f6416", warningSoft: "#f4ead2" },
    dark: { bg: "#151219", sidebar: "#0f0d13", card: "#1d1923", control: "#251f2c", text: "#ebe5f0", text2: "#cbc2d4", muted: "#9a90a6", faint: "#857c91",
      accent: "#d6b36a", accentSoft: "#2c2618", accentInk: "#ecd096", border: "rgba(230,210,250,.1)", hairline: "rgba(230,210,250,.06)", navActive: "#221d29",
      activeBg: "#d6b36a", activeText: "#17120a", warning: "#e0b46a", warningSoft: "#2b2416",
      texture: "linear-gradient(180deg, rgba(214,179,106,.06), transparent 260px)" },
  },
  {
    id: "ember", name: "烬", description: "灰烬暗红，恐怖与末日", divider: "—  ✕  —", display: SERIF,
    keywords: ["恐怖", "末日", "丧尸", "鬼", "诡", "怪谈", "废土", "灾", "血", "噩梦", "诅咒", "惊悚"],
    light: { bg: "#f2efed", sidebar: "#e9e4e1", card: "#fbf9f8", control: "#e2dcd8", text: "#26201e", text2: "#463c39", muted: "#746864", faint: "#91857f",
      accent: "#8c2b23", accentSoft: "#f0dedb", accentInk: "#74231c", border: "rgba(70,30,25,.13)", hairline: "rgba(70,30,25,.08)", navActive: "#e2dad6",
      activeBg: "#2e1f1c", activeText: "#fbf6f5", warning: "#8a5a1c", warningSoft: "#f2e6d4" },
    dark: { bg: "#120f0f", sidebar: "#0c0a0a", card: "#1b1716", control: "#231d1c", text: "#e9e2df", text2: "#c9bfbb", muted: "#9a8f8a", faint: "#857a76",
      accent: "#e06a5c", accentSoft: "#311b19", accentInk: "#f29a8e", border: "rgba(240,200,190,.09)", hairline: "rgba(240,200,190,.055)", navActive: "#211b1a",
      activeBg: "#d9665a", activeText: "#140c0b", warning: "#dfae6c", warningSoft: "#2a2118",
      texture: "linear-gradient(0deg, rgba(224,106,92,.05), transparent 220px)" },
  },
  {
    id: "sepia", name: "旧", description: "泛黄车票，旅途与旧时光", divider: "~  ~  ~", display: SERIF,
    keywords: ["列车", "火车", "车站", "旅", "失物", "邮局", "信", "民国", "复古", "旧时", "怀旧", "照相", "上海"],
    light: { bg: "#f5efe3", sidebar: "#ede4d2", card: "#fcf8ef", control: "#e7dcc6", text: "#2b241b", text2: "#4d4233", muted: "#7c6e5a", faint: "#978870",
      accent: "#9a6324", accentSoft: "#f2e4cd", accentInk: "#7c4e1a", border: "rgba(90,60,20,.14)", hairline: "rgba(90,60,20,.09)", navActive: "#e5d9c2",
      activeBg: "#3b2d1c", activeText: "#fcf6ea", warning: "#8a4f1c", warningSoft: "#f3e1cf",
      texture: "linear-gradient(180deg, rgba(154,99,36,.06), transparent 240px)" },
    dark: { bg: "#17130e", sidebar: "#100d09", card: "#201a13", control: "#292117", text: "#ede4d4", text2: "#d0c4ae", muted: "#a2937a", faint: "#8b7e67",
      accent: "#e0aa63", accentSoft: "#2f2416", accentInk: "#f0c58d", border: "rgba(240,215,170,.1)", hairline: "rgba(240,215,170,.06)", navActive: "#2a2219",
      activeBg: "#e0aa63", activeText: "#1a120a", warning: "#e3a96a", warningSoft: "#2c2117" },
  },
  {
    id: "bloom", name: "樱", description: "柔粉奶白，日常与恋爱", divider: "❀", display: SERIF,
    keywords: ["校园", "恋爱", "日常", "咖啡", "青春", "学园", "社团", "夏日", "约会", "甜", "猫"],
    light: { bg: "#f8f2f1", sidebar: "#f1e8e7", card: "#fefafa", control: "#ede1e0", text: "#2c2224", text2: "#4e3f42", muted: "#7f6c70", faint: "#9a878b",
      accent: "#b0475e", accentSoft: "#f6e1e5", accentInk: "#93394d", border: "rgba(90,40,50,.12)", hairline: "rgba(90,40,50,.08)", navActive: "#ecdfdf",
      activeBg: "#3f2a30", activeText: "#fff8f9", warning: "#8f5a1c", warningSoft: "#f6e9d8" },
    dark: { bg: "#171214", sidebar: "#110d0f", card: "#211a1c", control: "#2a2124", text: "#efe5e7", text2: "#d2c3c6", muted: "#a5939a", faint: "#8f7e84",
      accent: "#ee9aac", accentSoft: "#35212a", accentInk: "#f6bccb", border: "rgba(250,210,220,.1)", hairline: "rgba(250,210,220,.06)", navActive: "#2a2024",
      activeBg: "#ee9aac", activeText: "#1c0f13", warning: "#e3b06e", warningSoft: "#2c2219" },
  },
];

export const DEFAULT_WORLD_THEME_ID = "garden";

export function worldThemeById(id: string | null | undefined): WorldTheme | null {
  return WORLD_THEMES.find((theme) => theme.id === id) ?? null;
}

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

export type WorldThemeSource = {
  worldbookId: number;
  name?: string | null;
  summary?: string | null;
  /** WORLD 实体的 payload（若已加载）。 */
  worldPayload?: unknown;
  worldSummary?: string | null;
  /** 玩家手动选择的风格 ID。 */
  override?: string | null;
};

export type ResolvedWorldTheme = {
  theme: WorldTheme;
  reason: "override" | "declared" | "keywords" | "stable";
  /** 世界数据中声明的颜色覆盖，已过滤为安全的颜色值。 */
  tokens: Partial<Record<ThemeMode, Partial<Palette>>>;
};

const SAFE_COLOR = /^(#[0-9a-f]{3,8}|rgba?\([\d\s.,%]+\)|hsla?\([\d\s.,%deg]+\))$/i;
const PALETTE_KEYS: (keyof Palette)[] = ["bg", "sidebar", "card", "control", "text", "text2", "muted", "faint", "accent", "accentSoft", "accentInk",
  "border", "hairline", "navActive", "activeBg", "activeText", "warning", "warningSoft"];

function declaredTokens(raw: unknown): ResolvedWorldTheme["tokens"] {
  const source = record(raw);
  const result: ResolvedWorldTheme["tokens"] = {};
  for (const mode of ["light", "dark"] as ThemeMode[]) {
    const values = record(source?.[mode]);
    if (!values) continue;
    const safe: Partial<Palette> = {};
    for (const key of PALETTE_KEYS) {
      const value = values[key];
      if (typeof value === "string" && SAFE_COLOR.test(value.trim())) safe[key] = value.trim();
    }
    if (Object.keys(safe).length) result[mode] = safe;
  }
  return result;
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** 关键词计分：名称命中权重更高，避免简介里偶然出现的词决定整体风格。 */
export function inferWorldThemeId(name: string, detail: string): string | null {
  let best: { id: string; score: number } | null = null;
  for (const theme of WORLD_THEMES) {
    let score = 0;
    for (const keyword of theme.keywords) {
      if (name.includes(keyword)) score += 3;
      if (detail.includes(keyword)) score += 1;
    }
    if (score > 0 && (!best || score > best.score)) best = { id: theme.id, score };
  }
  return best?.id ?? null;
}

export function resolveWorldTheme(source: WorldThemeSource): ResolvedWorldTheme {
  const payload = record(source.worldPayload);
  const presentation = record(payload?.presentation);
  const tokens = declaredTokens(presentation?.tokens);
  const overridden = worldThemeById(source.override);
  if (overridden) return { theme: overridden, reason: "override", tokens };
  const declared = worldThemeById(text(presentation?.theme) || text(payload?.theme));
  if (declared) return { theme: declared, reason: "declared", tokens };
  const detail = [source.summary, source.worldSummary, payload?.tone, payload?.genre, payload?.worldTone, payload?.background]
    .map(text).join(" ");
  const inferred = worldThemeById(inferWorldThemeId(text(source.name), detail));
  if (inferred) return { theme: inferred, reason: "keywords", tokens };
  const index = Math.abs(Math.trunc(source.worldbookId || 0)) % WORLD_THEMES.length;
  return { theme: WORLD_THEMES[index], reason: "stable", tokens };
}

/** 转为 CSS 自定义属性，变量名与 app/styles.css 中的主题变量一致。 */
export function worldThemeVariables(resolved: ResolvedWorldTheme, mode: ThemeMode): Record<string, string> {
  const p: Palette = { ...resolved.theme[mode], ...resolved.tokens[mode] };
  const vars: Record<string, string> = {
    "--app-bg": p.bg, "--topbar-bg": p.bg, "--reading-bg": p.bg, "--sidebar-bg": p.sidebar, "--card-bg": p.card,
    "--control-bg": p.control, "--play-soft": p.control,
    "--text-primary": p.text, "--text-secondary": p.text2, "--text-muted": p.muted, "--text-faint": p.faint,
    "--play-accent": p.accent, "--brand": p.accent, "--accent-soft": p.accentSoft, "--accent-ink": p.accentInk,
    "--chip-goal": p.accent, "--chip-goal-soft": p.accentSoft,
    "--glass-border": p.border, "--hairline": p.hairline, "--nav-active-bg": p.navActive,
    "--control-active-bg": p.activeBg, "--control-active-text": p.activeText,
    "--play-warning": p.warning, "--play-warning-soft": p.warningSoft,
    "--brand-soft": `color-mix(in srgb, ${p.accent} 18%, transparent)`,
    "--reading-texture": p.texture ?? "none",
    "--turn-divider": JSON.stringify(resolved.theme.divider),
  };
  if (resolved.theme.display) vars["--font-display"] = resolved.theme.display;
  return vars;
}

export const WORLD_THEME_VARIABLES = Object.keys(worldThemeVariables(
  { theme: WORLD_THEMES[0], reason: "stable", tokens: {} }, "light")).concat("--font-display");

/** 本机保存的手动选择。读写失败（隐私模式等）时视为未选择。 */
const OVERRIDE_KEY = (worldbookId: number) => `eden.world-theme.${worldbookId}`;
export const WORLD_THEME_EVENT = "eden-world-theme-change";

export function readWorldThemeOverride(worldbookId: number): string | null {
  try { return worldThemeById(localStorage.getItem(OVERRIDE_KEY(worldbookId)))?.id ?? null; } catch { return null; }
}

export function writeWorldThemeOverride(worldbookId: number, themeId: string | null) {
  try {
    if (themeId && worldThemeById(themeId)) localStorage.setItem(OVERRIDE_KEY(worldbookId), themeId);
    else localStorage.removeItem(OVERRIDE_KEY(worldbookId));
  } catch { /* 忽略：只影响本机偏好 */ }
  window.dispatchEvent(new CustomEvent(WORLD_THEME_EVENT, { detail: { worldbookId } }));
}
