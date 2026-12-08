import { useState } from "react";
import type { EnabledModulesMask } from "@app/tauri/types";

export const EMPTY_MODULES_MASK: EnabledModulesMask = {
  attributes: false,
  vitals: false,
  progression: false,
  abilities: false,
  economy: false,
  dice: false,
  sheets: false,
};

export type GenreModulePresetId = "DAILY_SLICE" | "XIANXIA_CULTIVATION" | "ELDRITCH_HORROR" | "MYSTERY_DETECTIVE";

export type GenreModulePreset = {
  id: GenreModulePresetId;
  label: string;
  summary: string;
  mask: EnabledModulesMask;
};

export const WORLD_MODULE_PRESETS: GenreModulePreset[] = [
  {
    id: "DAILY_SLICE",
    label: "日常 · 简洁",
    summary: "0 模块，保持纯净叙事与校园/生活互动",
    mask: { ...EMPTY_MODULES_MASK },
  },
  {
    id: "XIANXIA_CULTIVATION",
    label: "修仙 · 玄幻",
    summary: "属性 + 气血/法力 + 境界 + 功法 + 灵石 + D20 检定",
    mask: {
      attributes: true,
      vitals: true,
      progression: true,
      abilities: true,
      economy: true,
      dice: true,
      sheets: false,
    },
  },
  {
    id: "ELDRITCH_HORROR",
    label: "诡秘 · 调查",
    summary: "灵感/理智阈值 + 序列途径 + 非凡能力 + 货币 + D100 + 封印物表",
    mask: {
      attributes: true,
      vitals: true,
      progression: true,
      abilities: true,
      economy: true,
      dice: true,
      sheets: true,
    },
  },
  {
    id: "MYSTERY_DETECTIVE",
    label: "推理 · 检定",
    summary: "仅开启掷骰检定，不加入超自然数值",
    mask: { ...EMPTY_MODULES_MASK, dice: true },
  },
];

export const MODULE_ITEMS: { key: keyof EnabledModulesMask; label: string }[] = [
  { key: "attributes", label: "角色属性" },
  { key: "vitals", label: "生命/理智条" },
  { key: "progression", label: "境界/序列" },
  { key: "abilities", label: "功法/能力" },
  { key: "economy", label: "货币体系" },
  { key: "dice", label: "掷骰检定" },
  { key: "sheets", label: "自定义扩展表" },
];

export function hasAnyEnabledModule(mask: EnabledModulesMask): boolean {
  return Object.values(mask).some(Boolean);
}

export function enabledModuleCount(mask: EnabledModulesMask): number {
  return Object.values(mask).filter(Boolean).length;
}

export function matchesPreset(mask: EnabledModulesMask, preset: GenreModulePreset): boolean {
  return (Object.keys(EMPTY_MODULES_MASK) as (keyof EnabledModulesMask)[]).every(
    (key) => Boolean(mask[key]) === Boolean(preset.mask[key]),
  );
}

/** 根据当前启用的模块掩码识别对应的非空题材预设（用于向共创模型明确传达所选题材基调）。 */
export function detectGenrePresetId(mask: EnabledModulesMask): GenreModulePresetId | null {
  if (!hasAnyEnabledModule(mask)) return null;
  const matched = WORLD_MODULE_PRESETS.find((preset) => preset.id !== "DAILY_SLICE" && matchesPreset(mask, preset));
  return matched?.id ?? null;
}

/** 根据用户首句关键词推荐玩法模块预设（绝不强制覆盖用户手动选择）。 */
export function suggestGenrePreset(text: string): GenreModulePreset | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  if (/修仙|炼气|筑基|金丹|灵石|宗门|凡人|剑修|修真|武侠|江湖|内力/.test(trimmed)) {
    return WORLD_MODULE_PRESETS.find((p) => p.id === "XIANXIA_CULTIVATION") ?? null;
  }
  if (/诡秘|克苏鲁|序列|占卜家|理智|非凡|封印物|蒸汽朋克|旧日|怪谈|民俗诡/.test(trimmed)) {
    return WORLD_MODULE_PRESETS.find((p) => p.id === "ELDRITCH_HORROR") ?? null;
  }
  if (/推理|暴风雪山庄|侦探|凶案|密室|调查员/.test(trimmed)) {
    return WORLD_MODULE_PRESETS.find((p) => p.id === "MYSTERY_DETECTIVE") ?? null;
  }
  return null;
}

export function WorldModulePresetBar({
  mask,
  draftInput,
  disabled,
  onChange,
  onOpenImportPackage,
  onOpenNovelImport,
}: {
  mask: EnabledModulesMask;
  draftInput: string;
  disabled: boolean;
  onChange: (next: EnabledModulesMask) => void;
  onOpenImportPackage?: () => void;
  onOpenNovelImport?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const count = enabledModuleCount(mask);
  const suggested = !hasAnyEnabledModule(mask) ? suggestGenrePreset(draftInput) : null;

  return (
    <div className="world-module-preset-bar mb-2.5 rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-3 py-2" aria-label="玩法模块预设">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-[11px] font-medium text-[var(--text-faint)]">玩法模块</span>
          {WORLD_MODULE_PRESETS.map((preset) => {
            const active = matchesPreset(mask, preset);
            return (
              <button
                key={preset.id}
                type="button"
                disabled={disabled}
                aria-pressed={active}
                title={preset.summary}
                className="world-preset-chip"
                data-active={active ? "true" : undefined}
                onClick={() => onChange({ ...preset.mask })}
              >
                {preset.label}
              </button>
            );
          })}
          <button
            type="button"
            disabled={disabled}
            aria-expanded={expanded}
            className="world-preset-more"
            onClick={() => setExpanded((open) => !open)}
          >
            {expanded ? "收起细项" : count > 0 ? `自选 (${count}/7)` : "自选"}
          </button>
        </div>
        {onOpenNovelImport || onOpenImportPackage ? (
          <div className="flex flex-wrap items-center gap-1.5">
            {onOpenNovelImport ? (
              <button
                type="button"
                disabled={disabled}
                className="play-link rounded-lg px-2 py-1 text-xs font-medium"
                onClick={onOpenNovelImport}
              >
                从 TXT / EPUB 小说创建
              </button>
            ) : null}
            {onOpenImportPackage ? (
              <button
                type="button"
                disabled={disabled}
                className="play-link rounded-lg px-2 py-1 text-xs font-medium"
                onClick={onOpenImportPackage}
              >
                导入 .yidian 世界包
              </button>
            ) : null}
          </div>
        ) : null}
      </div>

      {suggested ? (
        <div className="mt-1.5 flex flex-wrap items-center gap-2 text-[11px] text-[var(--text-muted)]">
          <span>识别到题材关键词，推荐启用「{suggested.label}」模块：</span>
          <button
            type="button"
            disabled={disabled}
            className="world-preset-chip"
            onClick={() => onChange({ ...suggested.mask })}
          >
            一键装配 {suggested.label}
          </button>
        </div>
      ) : null}

      {expanded ? (
        <div className="mt-2 flex flex-wrap gap-1.5 border-t border-[var(--hairline)] pt-2" role="group" aria-label="独立玩法模块开关">
          {MODULE_ITEMS.map((item) => {
            const active = mask[item.key];
            return (
              <button
                key={item.key}
                type="button"
                disabled={disabled}
                aria-pressed={active}
                className="world-preset-chip"
                data-active={active ? "true" : undefined}
                onClick={() => onChange({ ...mask, [item.key]: !active })}
              >
                {active ? "✓ " : ""}{item.label}
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
