import { useRef, useState, type ReactNode } from "react";
import { desktopApi } from "../tauri/api";
import type { ModelSummary, SaveModelInput } from "../tauri/types";
import { createModelDraft, defaultChatModel, isAvailableChatModel, modelInputFromSummary, modelPresets, modelProtocolOptions, validateModelDraft, type ModelPresetId } from "@core/skill/model-setup";

const inputClass = "w-full rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] px-3 py-2.5 text-sm text-[var(--text-primary)] outline-none focus:border-[var(--brand-soft)] focus:ring-1 focus:ring-[var(--brand-soft)]";
const panelClass = "rounded-2xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-5";

function Field({ label, value, onChange, helper, placeholder }: {
  label: string; value: string; onChange: (value: string) => void; helper?: string; placeholder?: string;
}) {
  return <label className="block space-y-1.5">
    <span className="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
    <input className={inputClass} value={value} onChange={(event) => onChange(event.target.value)} placeholder={placeholder} spellCheck={false} />
    {helper ? <span className="block text-[11px] leading-5 text-[var(--text-faint)]">{helper}</span> : null}
  </label>;
}

export function SecretInput({ label, value, onChange, helper }: {
  label: string; value: string; onChange: (value: string) => void; helper?: string;
}) {
  const [visible, setVisible] = useState(false);
  return <div className="space-y-1.5">
    <div className="flex items-center justify-between gap-3">
      <span className="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
      <button type="button" aria-label={`${visible ? "隐藏" : "显示"}${label}`} aria-pressed={visible}
        className="text-xs text-[var(--text-muted)] underline-offset-4 hover:underline"
        onClick={() => setVisible((current) => !current)}>{visible ? "隐藏" : "显示"}</button>
    </div>
    <input aria-label={label} className={inputClass} type={visible ? "text" : "password"} autoComplete="off" spellCheck={false}
      value={value} onChange={(event) => onChange(event.target.value)} placeholder="输入密钥" />
    {helper ? <p className="text-[11px] leading-5 text-[var(--text-faint)]">{helper}</p> : null}
  </div>;
}

function Action({ children, onClick, disabled, primary = false, danger = false }: {
  children: ReactNode; onClick: () => void; disabled?: boolean; primary?: boolean; danger?: boolean;
}) {
  return <button type="button" onClick={onClick} disabled={disabled}
    className={`rounded-xl border px-3.5 py-2 text-xs font-medium transition disabled:cursor-not-allowed disabled:opacity-45 ${primary
      ? "border-transparent bg-[var(--control-active-bg)] text-[var(--control-active-text)]"
      : danger ? "border-rose-300/40 text-rose-500 hover:bg-rose-500/10" : "border-[var(--glass-border)] text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)]"}`}>
    {children}
  </button>;
}

export function ModelSetupPanel({ models, isLoading, reloadDashboard, startupNotice }: {
  models: ModelSummary[]; isLoading: boolean; reloadDashboard: () => Promise<void>; startupNotice: string | null;
}) {
  const [draft, setDraft] = useState<SaveModelInput>(() => createModelDraft());
  const [preset, setPreset] = useState<ModelPresetId>("custom");
  const [notice, setNotice] = useState<{ text: string; error?: boolean } | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<Record<number, string>>({});
  const actionRef = useRef(false);
  const editorRef = useRef<HTMLDivElement>(null);
  const inherited = defaultChatModel(models);
  const currentDecision = models.find((model) => model.modelType === "DECISION" && model.isActive);
  const editing = models.find((model) => model.id === draft.id);
  const busy = pending !== null;
  const setText = (key: keyof SaveModelInput, value: string) => setDraft((current) => ({ ...current, [key]: value || null }));

  async function runAction(key: string, operation: () => Promise<void>) {
    if (actionRef.current) return;
    actionRef.current = true;
    setPending(key);
    setNotice(null);
    try { await operation(); }
    catch (error) { setNotice({ text: error instanceof Error ? error.message : String(error), error: true }); }
    finally { actionRef.current = false; setPending(null); }
  }

  function newDraft(preset: ModelPresetId = "custom") {
    setPreset(preset);
    setDraft(createModelDraft(preset));
    setNotice(null);
    editorRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
  }

  async function save() {
    const error = validateModelDraft(draft);
    if (error) { setNotice({ text: error, error: true }); return; }
    await runAction("save", async () => {
      const saved = await desktopApi.saveModel({ ...draft, name: draft.name.trim(), apiUrl: draft.apiUrl?.trim() || null });
      setDraft(modelInputFromSummary(saved));
      setTestResults((current) => { const next = { ...current }; delete next[saved.id]; return next; });
      setNotice({ text: `已保存 ${saved.name}${saved.isDefaultChat ? "，当前默认文本模型。" : saved.modelType === "DECISION" ? saved.isActive ? "，当前剧情判定接入。" : "，判定接入尚未启用。" : "。可在已接入模型中测试连接或设为默认。"}` });
      await reloadDashboard();
    });
  }

  return <div className="min-w-0 space-y-5">
    <div className="flex flex-wrap items-end justify-between gap-3">
      <div><h1 className="text-2xl font-semibold text-[var(--text-primary)]">模型接入</h1>
        <p className="mt-2 text-sm text-[var(--text-muted)]">接入一个文本模型，设为默认，就能开始创建世界。</p></div>
      <Action onClick={() => newDraft()} disabled={busy}>＋ 新增接入</Action>
    </div>
    {startupNotice ? <p className="text-sm text-[var(--text-muted)]">{startupNotice}</p> : null}

    <section className={`${panelClass} flex flex-wrap items-center justify-between gap-4`} aria-label="默认模型">
      <div className="min-w-0">
        <p className="text-xs text-[var(--text-muted)]">默认文本模型</p>
        <p className="mt-1 break-all text-lg font-semibold text-[var(--text-primary)]">{inherited?.name ?? "尚未接入"}</p>
        <p className="mt-2 text-xs leading-5 text-[var(--text-muted)]">未单独指定模型的文字调用使用此模型。技能中的独立绑定会保留。</p>
      </div>
      <details className="max-w-md text-xs text-[var(--text-muted)]">
        <summary className="cursor-pointer py-2 font-medium">模型是怎样继承的？</summary>
        <p className="mt-2 leading-6">默认模型用于通用文字调用。需要让某个技能用其他模型时，再到技能页单独选择。已发布世界技能保存的指定模型优先生效；切换默认不会改写这些版本。</p>
      </details>
    </section>

    <details className={`${panelClass} text-xs text-[var(--text-muted)]`}>
      <summary className="cursor-pointer font-medium">可选 NPC 判定 · {currentDecision?.name ?? "未启用"}</summary>
      <p className="my-3 leading-6">Jev 用于 NPC 言语刺激分类、核对是否说出了任务指定线索。人物状态和任务推进由本地规则决定，正文的生成与来源核验使用文本模型。线索判定不通过时会保留对白，并提示目标尚未推进。</p>
      <p className="mb-3 leading-6">启用新的 Jev 接入会替换当前判定接入；文本技能的模型绑定保持原样。</p>
      <Action disabled={busy} onClick={() => newDraft("jev")}>配置 NPC 判定</Action>
    </details>

    {notice ? <div role={notice.error ? "alert" : "status"} aria-live="polite"
      className={`rounded-xl border px-4 py-3 text-sm ${notice.error ? "border-rose-300/40 bg-rose-500/10 text-rose-600" : "border-emerald-300/40 bg-emerald-500/10 text-emerald-600"}`}>{notice.text}</div> : null}

    <div className="grid items-start gap-5 lg:grid-cols-[minmax(280px,390px)_minmax(0,1fr)]">
      <section ref={editorRef} className={`${panelClass} scroll-mt-5`} aria-label="模型接入表单">
        <div className="mb-4 flex items-center justify-between gap-3">
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">{draft.id ? `编辑 ${editing?.name ?? draft.name}` : "添加模型"}</h2>
          {draft.id ? <Action disabled={busy} onClick={() => newDraft()}>完成编辑</Action> : null}
        </div>
        {!draft.id ? <label className="mb-5 block space-y-1.5">
          <span className="text-xs font-medium text-[var(--text-secondary)]">选择服务商</span>
          <select className={inputClass} value={preset} disabled={busy} onChange={(event) => newDraft(event.target.value as ModelPresetId)}>
            {modelPresets.map((option) => <option key={option.id} value={option.id}>{option.label}</option>)}
          </select>
          <span className="block text-[11px] leading-5 text-[var(--text-faint)]">自动填写地址与协议；模型 ID 请使用该账户或本机实际可用的模型。</span>
        </label> : null}
        <fieldset disabled={busy} className="min-w-0 space-y-4 disabled:opacity-65">
          {draft.modelType === "DECISION" ? <p className="rounded-xl bg-[var(--control-bg)] px-3 py-2 text-xs leading-5 text-[var(--text-muted)]">可选 NPC 话语与意图判定，不生成台词；启用后替换当前判定接入。</p> : null}
          <Field label="API 地址" value={draft.apiUrl ?? ""} onChange={(value) => setText("apiUrl", value)}
            placeholder="https://api.deepseek.com" helper="填写服务商的 API 地址，也支持本地兼容接口。" />
          <Field label="模型 ID" value={draft.name} onChange={(name) => setDraft((current) => ({ ...current, name }))}
            placeholder={draft.callMethod === "ollama-native" ? "填写本机已安装的模型名称" : "填写服务商提供的模型 ID"}
            helper={draft.callMethod === "ollama-native" ? "与 Ollama 中已安装模型的完整名称一致，包含名称中的标签。" : "使用服务商给出的模型 ID，会原样发送给 API；不是自定义昵称。"} />
          <SecretInput key={`api-${draft.id ?? "new"}`} label="API 密钥" value={draft.apiKey ?? ""} onChange={(value) => setText("apiKey", value)}
            helper={editing?.hasApiKey ? "已保存密钥。留空保留原值；填写新值后保存可替换。"
              : draft.callMethod === "ollama-native" ? "本地 Ollama 通常不需要密钥，可留空；如经认证网关访问，按网关要求填写。"
              : "填写服务商提供的密钥。无认证的本地接口可以留空。"} />
          <details className="rounded-xl border border-[var(--glass-border)] px-3 py-1">
            <summary className="cursor-pointer py-2 text-xs font-medium text-[var(--text-muted)]">高级设置 · 协议、用途与认证</summary>
            <div className="space-y-4 pb-3 pt-2">
              <label className="block space-y-1.5"><span className="text-xs text-[var(--text-secondary)]">调用协议</span>
                <select className={inputClass} value={draft.callMethod ?? "auto"} onChange={(event) => {
                  const callMethod = event.target.value;
                  setDraft((current) => ({ ...current, callMethod, modelType: callMethod === "jev-systemone" ? "DECISION" : current.modelType === "DECISION" ? "CHAT" : current.modelType }));
                }}>
                  {modelProtocolOptions(draft.callMethod).map((protocol) => <option key={protocol.value} value={protocol.value} disabled={editing?.isDefaultChat && protocol.value === "jev-systemone"}>{protocol.label}</option>)}
                </select>
                <span className="block text-[11px] leading-5 text-[var(--text-faint)]">预设已选择对应协议。兼容网关可指定 OpenAI 协议；自动模式按接口识别。</span>
              </label>
              <label className="block space-y-1.5"><span className="text-xs text-[var(--text-secondary)]">接入用途</span>
                <select className={inputClass} value={draft.modelType} onChange={(event) => {
                  const modelType = event.target.value;
                  setDraft((current) => ({ ...current, modelType, callMethod: modelType === "DECISION" ? "jev-systemone" : current.callMethod === "jev-systemone" ? "auto" : current.callMethod }));
                }} disabled={editing?.isDefaultChat}>
                  <option value="CHAT">文本生成 / 剧情对话</option><option value="DECISION">NPC 判定 / Jev</option><option value="EMBEDDING">远程嵌入 / 高级替代</option>
                </select></label>
              <Field label="提供商标识（Provider）" value={draft.provider ?? ""} onChange={(value) => setText("provider", value)} />
              <SecretInput key={`ak-${draft.id ?? "new"}`} label="Access Key ID" value={draft.accessKeyId ?? ""} onChange={(value) => setText("accessKeyId", value)} helper={editing?.hasAccessKeyId ? "已保存；留空保留。" : "仅服务商要求时填写。"} />
              <SecretInput key={`sk-${draft.id ?? "new"}`} label="Secret Key" value={draft.secretAccessKey ?? ""} onChange={(value) => setText("secretAccessKey", value)} helper={editing?.hasSecretAccessKey ? "已保存；留空保留。" : "仅服务商要求时填写。"} />
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="认证方式" value={draft.authType ?? ""} onChange={(value) => setText("authType", value)} />
                <Field label="模型版本" value={draft.modelVersion ?? ""} onChange={(value) => setText("modelVersion", value)} />
                <Field label="区域" value={draft.region ?? ""} onChange={(value) => setText("region", value)} />
              </div>
              <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]"><input type="checkbox" checked={draft.isActive} disabled={editing?.isDefaultChat}
                onChange={(event) => setDraft((current) => ({ ...current, isActive: event.target.checked }))} />启用模型</label>
              {editing?.isDefaultChat ? <p className="text-[11px] text-[var(--text-faint)]">如需停用或更改用途，请先选择另一个默认文本模型。</p> : null}
            </div>
          </details>
          <div className="flex items-center gap-3 pt-1">
            <Action primary disabled={busy} onClick={() => void save()}>{pending === "save" ? "正在保存…" : draft.id ? "保存修改" : "保存接入"}</Action>
            <span className="text-[11px] text-[var(--text-faint)]">保存后可测试连接</span>
          </div>
        </fieldset>
      </section>

      <section className={`${panelClass} min-w-0`} aria-label="已接入模型">
        <h2 className="text-sm font-semibold text-[var(--text-primary)]">已接入模型 <span className="ml-1 text-[var(--text-faint)]">{models.length}</span></h2>
        {isLoading && models.length === 0 ? <p className="py-10 text-center text-sm text-[var(--text-muted)]">正在加载…</p>
          : models.length === 0 ? <p className="py-10 text-center text-sm leading-6 text-[var(--text-muted)]">先填写并保存一个模型。<br />首个可用文本模型会自动成为默认。</p>
          : <div className="mt-4 space-y-3">{models.map((model) => (
            <article key={model.id} className="rounded-xl border border-[var(--glass-border)] bg-[var(--control-bg)] p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="min-w-0 break-all text-sm font-semibold text-[var(--text-primary)]">{model.name}</h3>
                <span className={`rounded-full px-2 py-1 text-[10px] ${model.isDefaultChat ? "bg-emerald-500/10 text-emerald-600" : "text-[var(--text-muted)]"}`}>
                  {model.isDefaultChat ? "默认文本模型" : !model.isActive ? "已停用" : model.modelType === "DECISION" ? "当前判定模型" : model.modelType === "CHAT" ? "文本模型" : "嵌入模型"}
                </span>
              </div>
              <p className="mt-2 break-all text-xs text-[var(--text-muted)]">{model.apiUrl || "尚未填写 API 地址"}</p>
              <p className="mt-1 text-[11px] text-[var(--text-faint)]">{model.hasApiKey ? "已保存密钥" : "未设置 API 密钥"} · 独立绑定 {model.skillRefCount} 个平台技能 / {model.worldSkillRefCount} 个世界技能版本</p>
              <div className="mt-4 flex flex-wrap gap-2">
                {!model.isDefaultChat && isAvailableChatModel(model) ? <Action primary disabled={busy} onClick={() => void runAction(`default-${model.id}`, async () => {
                  await desktopApi.setDefaultChatModel(model.id);
                  setNotice({ text: `已将 ${model.name} 设为默认。未单独绑定的文字调用会使用它。` });
                  await reloadDashboard();
                })}>{pending === `default-${model.id}` ? "正在设置…" : "设为默认"}</Action> : null}
                <Action disabled={busy || !["CHAT", "DECISION"].includes(model.modelType) || !model.apiUrl?.trim()} onClick={() => void runAction(`test-${model.id}`, async () => {
                  setTestResults((current) => { const next = { ...current }; delete next[model.id]; return next; });
                  const result = await desktopApi.testModelConnection(model.id);
                  setTestResults((current) => ({ ...current, [model.id]: `连接成功 · ${result.latencyMs} ms` }));
                })}>{pending === `test-${model.id}` ? "正在测试…" : "测试连接"}</Action>
                <Action disabled={busy} onClick={() => { setDraft(modelInputFromSummary(model)); setNotice(null); editorRef.current?.scrollIntoView({ behavior: "smooth", block: "start" }); }}>编辑</Action>
              </div>
              <p className="mt-2 text-[10px] text-[var(--text-faint)]">{model.modelType === "DECISION" ? "测试连接会调用 Jev 的判定接口。" : "测试连接会向此模型发送一条短测试消息。"}</p>
              {testResults[model.id] ? <p role="status" className="mt-2 text-xs text-emerald-600">{testResults[model.id]}</p> : null}
              <details className="mt-3 text-xs text-[var(--text-muted)]">
                <summary className="cursor-pointer py-1">管理此接入</summary>
                <div className="mt-2 flex flex-wrap gap-2">
                  <Action disabled={busy || model.isDefaultChat} onClick={() => void runAction(`toggle-${model.id}`, async () => {
                    await desktopApi.toggleModel(model.id); setNotice({ text: model.isActive ? "模型已停用。" : model.modelType === "DECISION" ? "判定接入已启用，并替换原判定接入。" : "模型已启用。" }); await reloadDashboard();
                  })}>{model.isActive ? "停用" : "启用"}</Action>
                  <Action danger disabled={busy || model.isDefaultChat || model.skillRefCount + model.worldSkillRefCount > 0} onClick={() => void runAction(`delete-${model.id}`, async () => {
                    await desktopApi.deleteModel(model.id); if (draft.id === model.id) setDraft(createModelDraft()); setNotice({ text: "模型接入已删除。" }); await reloadDashboard();
                  })}>删除接入</Action>
                </div>
                <p className="mt-2 text-[11px] leading-5 text-[var(--text-faint)]">{model.isDefaultChat ? "先将其他文本模型设为默认，才能停用或删除此接入。" : model.skillRefCount + model.worldSkillRefCount > 0 ? "仍有技能版本绑定此模型，解除绑定后才能删除。" : "删除会移除此接入及其保存的认证信息。"}</p>
              </details>
            </article>
          ))}</div>}
      </section>
    </div>
  </div>;
}
