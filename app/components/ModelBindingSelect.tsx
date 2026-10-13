import { useId } from "react";
import type { ModelSummary } from "../tauri/types";
import { defaultChatModel, isAvailableChatModel } from "@core/skill/model-setup";

export function ModelBindingSelect({ models, value, onChange, inheritedModel }: {
  models: ModelSummary[];
  value: number | null;
  onChange: (value: number | null) => void;
  inheritedModel?: ModelSummary | null;
}) {
  const inherited = inheritedModel ?? defaultChatModel(models);
  const current = models.find((model) => model.id === value);
  const unavailable = value !== null && (!current || !isAvailableChatModel(current));
  const descriptionId = useId();
  return (
    <label className="block min-w-0 space-y-2">
      <span className="flex flex-wrap items-center justify-between gap-2 text-xs font-medium text-[var(--text-secondary)]">
        <span>使用模型</span>
        <span className={`rounded-md px-2 py-0.5 text-[10px] font-normal ${unavailable ? "bg-[var(--play-warning-soft)] text-[var(--play-warning)]" : "bg-[var(--play-soft)] text-[var(--play-accent)]"}`}>
          {unavailable ? "需要重新选择" : value === null ? "自动跟随" : "单独指定"}
        </span>
      </span>
      <select className="min-h-10 w-full min-w-0 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-3 py-2.5 text-sm text-[var(--text-primary)] outline-none focus:border-[var(--play-accent)] focus:ring-1 focus:ring-[var(--play-accent)]"
        aria-describedby={descriptionId} aria-invalid={unavailable || undefined}
        value={value ?? ""} onChange={(event) => onChange(event.target.value ? Number(event.target.value) : null)}>
        <option value="">{inheritedModel ? "继承世界构建模型" : "跟随默认"}{inherited ? ` · ${inherited.name}` : " · 尚未设置"}</option>
        {value !== null && !current ? <option value={value}>原指定模型 #{value}（不可用）</option> : null}
        {models.filter((model) => isAvailableChatModel(model) || model.id === value).map((model) => (
          <option key={model.id} value={model.id}>{model.name}{isAvailableChatModel(model) ? "" : "（不可用）"}</option>
        ))}
      </select>
      <span id={descriptionId} className={`block text-[11px] leading-5 ${unavailable ? "border-l-2 border-[var(--play-warning)] pl-2 text-[var(--play-warning)]" : "text-[var(--text-muted)]"}`}>
        {unavailable ? "当前指定模型不可用，可改为跟随默认或选择其他文本模型。"
          : value === null ? inheritedModel
            ? "此模块生成器优先继承世界构建技能指定的模型；该绑定取消后使用默认文本模型。"
            : "使用模型页的默认文本模型；以后切换默认，此技能一起跟随。"
          : "此技能单独使用所选模型，不随默认模型切换。"}
      </span>
    </label>
  );
}
