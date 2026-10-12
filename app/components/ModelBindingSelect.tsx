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
  return (
    <label className="block space-y-1.5">
      <span className="text-xs font-medium text-[var(--text-secondary)]">使用模型</span>
      <select className="w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)]"
        value={value ?? ""} onChange={(event) => onChange(event.target.value ? Number(event.target.value) : null)}>
        <option value="">{inheritedModel ? "继承世界构建模型" : "跟随默认"}{inherited ? ` · ${inherited.name}` : " · 尚未设置"}</option>
        {value !== null && !current ? <option value={value}>原指定模型 #{value}（不可用）</option> : null}
        {models.filter((model) => isAvailableChatModel(model) || model.id === value).map((model) => (
          <option key={model.id} value={model.id}>{model.name}{isAvailableChatModel(model) ? "" : "（不可用）"}</option>
        ))}
      </select>
      <span className={`block text-[11px] leading-5 ${unavailable ? "text-amber-600" : "text-[var(--text-faint)]"}`}>
        {unavailable ? "当前指定模型不可用，可改为跟随默认或选择其他文本模型。"
          : value === null ? inheritedModel
            ? "此模块生成器优先继承世界构建技能指定的模型；该绑定取消后使用默认文本模型。"
            : "使用模型页的默认文本模型；以后切换默认，此技能一起跟随。"
          : "此技能单独使用所选模型，不随默认模型切换。"}
      </span>
    </label>
  );
}
