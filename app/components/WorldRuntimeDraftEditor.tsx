import { useEffect, useRef, useState } from "react";
import type { WorldRuntimeDraftDetail, WorldSkillBlueprint } from "@app/tauri/types";
import { blueprintFields, parseBlueprintFields, prepareStageDesignInput, type BlueprintFields } from "@core/skill/world-runtime-draft";

export function WorldRuntimeDraftEditor({ draft, disabled, onSave, onGenerate }: {
  draft: WorldRuntimeDraftDetail;
  disabled: boolean;
  onSave: (blueprint: WorldSkillBlueprint) => Promise<void>;
  onGenerate?: (blueprint: WorldSkillBlueprint, direction: string) => Promise<WorldSkillBlueprint>;
}) {
  const [fields, setFields] = useState(() => blueprintFields(draft.blueprint));
  const [direction, setDirection] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [working, setWorking] = useState<"saving" | "generating" | null>(null);
  const requestRef = useRef(false);
  const editRevisionRef = useRef(0);
  const mountedRef = useRef(true);
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; }; }, []);
  const editable = draft.isMutable && draft.isRuntimeDraft;
  const controlsDisabled = disabled || working !== null;
  const change = (key: keyof BlueprintFields, value: string) => {
    editRevisionRef.current += 1;
    setFields(current => ({ ...current, [key]: value }));
    setMessage("有未保存的修改。");
  };
  async function save() {
    if (controlsDisabled || !editable || requestRef.current) return;
    requestRef.current = true; setWorking("saving");
    try {
      const blueprint = parseBlueprintFields(fields);
      await onSave(blueprint);
      if (mountedRef.current) setMessage("阶段玩法已保存，尚未应用到当前进度。请在续章时明确选择。");
    } catch (error) {
      if (mountedRef.current) setMessage(`保存失败：${error instanceof Error ? error.message : String(error)}。输入已保留，不会自动重试。`);
    } finally { requestRef.current = false; if (mountedRef.current) setWorking(null); }
  }
  async function generate() {
    if (controlsDisabled || !editable || !onGenerate || requestRef.current) return;
    requestRef.current = true; setWorking("generating"); setMessage(null);
    const revision = editRevisionRef.current;
    try {
      const input = prepareStageDesignInput(fields, direction);
      const result = await onGenerate(input.currentBlueprint, input.direction);
      if (!mountedRef.current) return;
      if (editRevisionRef.current !== revision) { setMessage("输入已变化，当前修改已保留；未替换为迟到的设计结果。"); return; }
      setFields(blueprintFields(result));
      setMessage("AI 设计已填入下方，尚未保存，也未应用。请检查后明确保存阶段玩法。");
    } catch (error) {
      if (mountedRef.current) setMessage(`AI 设计失败：${error instanceof Error ? error.message : String(error)}。原输入已保留，不会自动重试。`);
    } finally { requestRef.current = false; if (mountedRef.current) setWorking(null); }
  }
  const inputClass = "mt-1 w-full rounded-lg border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2 text-sm text-[var(--text-primary)]";
  const field = (key: keyof BlueprintFields, label: string, rows = 3) => <label className="block text-xs text-[var(--text-secondary)]">
    {label}<textarea aria-label={label} value={fields[key]} rows={rows} readOnly={!editable} disabled={controlsDisabled}
      onChange={event => change(key, event.target.value)} className={inputClass} />
  </label>;
  return <section aria-label="阶段玩法蓝图" className="space-y-3">
    <p className="text-xs leading-5 text-[var(--text-muted)]">{editable
      ? "在这里调整下一阶段的玩法与写作指导。保存不调用模型，也不会切换当前分支；只有续章成功后才会采用所选阶段。"
      : "玩法蓝图只读。复制为阶段草稿后，可为新地区或下一段剧情调整玩法。"}</p>
    {editable && onGenerate ? <details>
      <summary className="cursor-pointer py-2 text-sm text-[var(--text-secondary)]">让 AI 设计阶段玩法（可选）</summary>
      <div className="mt-2 space-y-2">
        <label className="block text-xs text-[var(--text-secondary)]">下一阶段的想法（可选）<textarea aria-label="下一阶段的想法（可选）" rows={2}
          value={direction} disabled={controlsDisabled} onChange={event => { editRevisionRef.current += 1; setDirection(event.target.value); setMessage(null); }}
          placeholder="留空按当前剧情与阶段方向设计，也可以写下想探索的地区或玩法。" className={inputClass} /></label>
        <p className="text-xs leading-5 text-[var(--text-muted)]">会调用模型，可能产生费用。以当前剧情和编辑内容为基础生成一份未保存预案；生成后仍需检查并明确保存。</p>
        <button type="button" disabled={controlsDisabled} onClick={() => void generate()}
          className="rounded-lg border border-[var(--glass-border)] px-4 py-2 text-sm text-[var(--text-secondary)] disabled:opacity-50">
          {working === "generating" ? "AI 设计中…" : "AI 设计阶段玩法"}
        </button>
      </div>
    </details> : null}
    <label className="block text-xs text-[var(--text-secondary)]">玩法名称<input aria-label="玩法名称" value={fields.name} readOnly={!editable} disabled={controlsDisabled}
      onChange={event => change("name", event.target.value)} className={inputClass} /></label>
    {field("experience", "体验目标")}
    <details>
      <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">写作与阶段指导</summary>
      <div className="mt-2 space-y-3">
        <p className="text-xs text-[var(--text-muted)]">每行一条。指导用于创作，不会把尚未发生的事件变成事实。</p>
        {field("narrativeGuidance", "叙事风格与边界")}
        {field("npcGuidance", "人物交互指导")}
        {field("progressionGuidance", "剧情推进指导")}
        {field("stageDirections", "新地区与阶段方向")}
      </div>
    </details>
    <details>
      <summary className="cursor-pointer py-2 text-xs text-[var(--text-muted)]">高级 · 行动与状态规则</summary>
      <div className="mt-2 space-y-3">
        <p className="text-xs leading-5 text-[var(--text-muted)]">可保留原有规则，只修改上方指导。规则以 JSON 保存，由宿主校验后同步至此阶段的运行配置。</p>
        <p className="text-xs leading-5 text-[var(--text-muted)]">现有人物与物品数值保留；新增属性的默认值不会补发给现有人物或物品。</p>
        {field("actionTemplates", "行动规则（JSON 数组）", 8)}
        {field("payloadSchema", "状态规则（JSON 对象）", 8)}
      </div>
    </details>
    {editable ? <button type="button" disabled={controlsDisabled} onClick={() => void save()}
      className="rounded-lg bg-[var(--control-active-bg)] px-4 py-2 text-sm text-[var(--control-active-text)] disabled:opacity-50">{working === "saving" ? "保存中…" : "保存阶段玩法（不调用模型）"}</button> : null}
    {message ? <p role="status" className="text-xs leading-5 text-[var(--text-muted)]" style={{ overflowWrap: "anywhere" }}>{message}</p> : null}
  </section>;
}
