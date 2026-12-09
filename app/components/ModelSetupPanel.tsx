import { useEffect, useReducer, useRef, useState, type ReactNode } from "react";
import { desktopApi } from "../tauri/api";
import type { ModelNetworkMode, ModelSummary, ModelThinkingMode, SaveModelInput } from "../tauri/types";
import { defaultChatModel, geminiSuggestedModels, hasApiKeyInUrl, isAvailableChatModel, isGeminiModelDraft, isGoogleAiStudioUrl, isOpenAiCompatibleUrl, modelConnectionTestBlockReason, modelDraftHasUnsavedChanges, modelDraftWithApiUrl, modelDraftWithProtocol, modelDraftWithType, modelMaxTokenPresets, modelPresets, modelProtocolOptions, modelProtocolUrlMismatch, modelThinkingModeBadge, modelThinkingModes, testSavedModelConnection, validateModelDraft, type ModelConnectionFeedback, type ModelPresetId } from "@core/skill/model-setup";
import { createModelEditorState, modelEditorDirty, modelEditorReducer, type ModelEditorAction, type ModelEditorState } from "./model-setup-editor";
import "./model-setup.css";

const inputClass = "min-h-10 w-full min-w-0 rounded-lg border border-[var(--glass-border)] bg-[var(--card-bg)] px-3 py-2.5 text-sm text-[var(--text-primary)] outline-none transition-colors focus:border-[var(--play-accent)] focus:ring-1 focus:ring-[var(--play-accent)]";
const panelClass = "min-w-0 rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] p-4 sm:p-5";
const summaryClass = "cursor-pointer rounded py-2 text-xs font-medium text-[var(--text-secondary)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--play-accent)] focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--card-bg)]";

function Field({ label, value, onChange, helper, placeholder }: {
  label: string; value: string; onChange: (value: string) => void; helper?: string; placeholder?: string;
}) {
  return <label className="model-field block space-y-1.5">
    <span className="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
    <input className={inputClass} value={value} onChange={(event) => onChange(event.target.value)} placeholder={placeholder} spellCheck={false} />
    {helper ? <span className="block text-[11px] leading-5 text-[var(--text-faint)]">{helper}</span> : null}
  </label>;
}

export function SecretInput({ label, value, onChange, helper }: {
  label: string; value: string; onChange: (value: string) => void; helper?: string;
}) {
  const [visible, setVisible] = useState(false);
  return <div className="model-secret-field space-y-1.5">
    <div className="flex items-center justify-between gap-3">
      <span className="text-xs font-medium text-[var(--text-secondary)]">{label}</span>
      <button type="button" aria-label={`${visible ? "隐藏" : "显示"}${label}`} aria-pressed={visible}
        className="min-h-8 rounded px-2 text-xs text-[var(--play-accent)] underline-offset-4 hover:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)]"
        onClick={() => setVisible((current) => !current)}>{visible ? "隐藏" : "显示"}</button>
    </div>
    <input aria-label={label} className={inputClass} type={visible ? "text" : "password"} autoComplete="off" spellCheck={false}
      value={value} onChange={(event) => onChange(event.target.value)} placeholder="输入密钥" />
    {helper ? <p className="text-[11px] leading-5 text-[var(--text-faint)]">{helper}</p> : null}
  </div>;
}

function Action({ children, onClick, disabled, primary = false, danger = false, quiet = false }: {
  children: ReactNode; onClick: () => void; disabled?: boolean; primary?: boolean; danger?: boolean; quiet?: boolean;
}) {
  return <button type="button" onClick={onClick} disabled={disabled}
    className={`min-h-9 rounded-lg border px-3.5 py-2 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--play-accent)] disabled:cursor-not-allowed disabled:opacity-45 ${primary
      ? "border-transparent bg-[var(--play-accent)] text-[var(--app-bg)] hover:brightness-110"
      : danger ? "border-rose-300/40 text-rose-500 hover:bg-rose-500/10" : quiet ? "border-transparent text-[var(--play-accent)] hover:bg-[var(--nav-hover-bg)]" : "border-[var(--glass-border)] bg-[var(--card-bg)] text-[var(--text-secondary)] hover:bg-[var(--nav-hover-bg)]"}`}>
    {children}
  </button>;
}

export function ModelSetupPanel({ models, isLoading, reloadDashboard, startupNotice, initialEditor }: {
  models: ModelSummary[]; isLoading: boolean; reloadDashboard: () => Promise<void>; startupNotice: string | null;
  initialEditor?: ModelEditorState;
}) {
  const [editor, dispatchEditor] = useReducer(
    modelEditorReducer,
    initialEditor,
    (provided) => provided ?? createModelEditorState(),
  );
  const { draft, preset } = editor;
  const [notice, setNotice] = useState<{ text: string; error?: boolean } | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<Record<number, ModelConnectionFeedback>>({});
  const actionRef = useRef(false);
  const editorRef = useRef<HTMLDivElement>(null);
  const editorHeadingRef = useRef<HTMLHeadingElement>(null);
  const addButtonRef = useRef<HTMLDivElement>(null);
  const editorFocusRequested = useRef(false);
  const inherited = defaultChatModel(models);
  const currentDecision = models.find((model) => model.modelType === "DECISION" && model.isActive);
  const editing = models.find((model) => model.id === draft.id);
  const busy = pending !== null;
  const editorOpen = editor.open ?? (!isLoading && models.length === 0);
  const dirty = modelEditorDirty(editor);
  const geminiDraft = isGeminiModelDraft(draft);
  const apiKeyInUrl = hasApiKeyInUrl(draft.apiUrl);
  const protocolMismatch = modelProtocolUrlMismatch(draft);
  const aiStudioOpenAiUrl = isGoogleAiStudioUrl(draft.apiUrl) && isOpenAiCompatibleUrl(draft.apiUrl);
  const orderedModels = [...models].sort((a, b) => Number(b.isDefaultChat) - Number(a.isDefaultChat));
  useEffect(() => {
    if (!editorOpen || !editorFocusRequested.current) return;
    editorFocusRequested.current = false;
    editorRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    editorHeadingRef.current?.focus({ preventScroll: true });
  }, [editorOpen, editor]);
  function openEditor(action: ModelEditorAction) {
    if (actionRef.current) return;
    editorFocusRequested.current = true;
    dispatchEditor(action);
    setNotice(null);
  }
  function hideEditor() {
    dispatchEditor({ type: "hide" });
    addButtonRef.current?.querySelector("button")?.focus();
  }
  function clearTestResult(modelId: number | null) {
    if (modelId === null) return;
    setTestResults((current) => { const next = { ...current }; delete next[modelId]; return next; });
  }
  function updateDraft(update: (current: SaveModelInput) => SaveModelInput) {
    clearTestResult(draft.id);
    dispatchEditor({ type: "update", update });
  }
  const setText = (key: keyof SaveModelInput, value: string) => updateDraft((current) => ({ ...current, [key]: value || null }));

  async function runAction(key: string, operation: () => Promise<void>) {
    if (actionRef.current) return;
    actionRef.current = true;
    setPending(key);
    setNotice(null);
    try { await operation(); }
    catch (error) { setNotice({ text: error instanceof Error ? error.message : String(error), error: true }); }
    finally { actionRef.current = false; setPending(null); }
  }

  async function save() {
    if (editor.pendingTarget) return;
    const error = validateModelDraft(draft);
    if (error) { setNotice({ text: error, error: true }); return; }
    await runAction("save", async () => {
      clearTestResult(draft.id);
      const saved = await desktopApi.saveModel({ ...draft, name: draft.name.trim(), apiUrl: draft.apiUrl?.trim() || null });
      dispatchEditor({ type: "saved", model: saved });
      addButtonRef.current?.querySelector("button")?.focus();
      clearTestResult(saved.id);
      setNotice({ text: `已保存 ${saved.name}${saved.isDefaultChat ? "，当前默认文本模型。" : saved.modelType === "DECISION" ? saved.isActive ? "，当前剧情判定接入。" : "，判定接入尚未启用。" : "。可在已接入模型中测试连接或设为默认。"}` });
      await reloadDashboard();
    });
  }

  return <div className="model-setup-page mx-auto w-full min-w-0 space-y-5">
    <div className="model-setup-heading flex flex-wrap items-center justify-between gap-3">
      <div><h1 className="text-2xl font-semibold text-[var(--text-primary)]">模型接入</h1>
        <p className="mt-1.5 text-sm text-[var(--text-muted)]">管理默认模型与服务连接。</p></div>
      <div ref={addButtonRef}><Action primary={!inherited} onClick={() => openEditor(!editorOpen && dirty ? { type: "show" } : { type: "new" })} disabled={busy}>
        {!editorOpen && dirty ? "继续未保存的编辑" : "新增接入"}
      </Action></div>
    </div>
    {startupNotice ? <p className="text-sm text-[var(--text-muted)]">{startupNotice}</p> : null}

    <section className="model-default-summary flex flex-wrap items-center justify-between gap-x-6 gap-y-3 rounded-xl bg-[var(--play-soft)] px-4 py-4 sm:px-5" aria-label="默认模型">
      <div className="min-w-0 flex-1">
        <p className="text-[11px] font-medium text-[var(--play-accent)]">默认文本模型</p>
        <p className="model-default-name mt-1 break-all font-semibold text-[var(--text-primary)]">{inherited?.name ?? "还没有默认模型"}</p>
        <p className="mt-1 text-xs leading-5 text-[var(--text-secondary)]">{inherited ? "创建世界、故事与人物对话默认使用此接入。" : "保存首个可用文本模型后，就能开始创建世界。"}</p>
      </div>
      <details className="max-w-md text-xs text-[var(--text-secondary)]">
        <summary className={summaryClass}>它会用在哪里？</summary>
        <p className="mt-1 max-w-sm leading-6">未单独指定模型的文字调用使用此模型。需要让某个技能用其他模型时，再到技能页选择；切换默认不会改写已有的独立绑定。</p>
      </details>
    </section>

    {notice ? <div role={notice.error ? "alert" : "status"} aria-live="polite"
      className={`rounded-lg border-l-2 px-4 py-3 text-sm leading-6 ${notice.error ? "border-[var(--play-warning)] bg-[var(--play-warning-soft)] text-[var(--play-warning)]" : "border-[var(--play-success)] bg-[var(--play-soft)] text-[var(--play-success)]"}`}>{notice.text}</div> : null}

    {!editorOpen && dirty ? <p role="status" className="model-draft-note">未保存的输入已保留在本页，展开后可继续编辑。</p> : null}

    <div className="space-y-6">
      {editorOpen ? <section ref={editorRef} className={`${panelClass} model-editor scroll-mt-5`} aria-label="模型接入表单">
        <div className="model-editor-heading mb-4 flex items-start justify-between gap-3">
          <div className="min-w-0"><h2 ref={editorHeadingRef} tabIndex={-1} className="break-all text-base font-semibold text-[var(--text-primary)]">{draft.id ? "编辑接入" : "添加模型"}</h2>
            <p className="mt-1 break-all text-xs leading-5 text-[var(--text-muted)]">{draft.id ? editing?.name ?? draft.name : "填写地址、模型 ID 和密钥即可。"}</p></div>
          <Action quiet disabled={busy} onClick={hideEditor}>收起{dirty ? " · 保留草稿" : ""}</Action>
        </div>
        {editor.pendingTarget ? <div role="alert" className="model-editor-switch mb-5">
          <p className="text-sm font-medium">当前输入尚未保存</p>
          <p className="mt-1 text-xs leading-6">切换会放弃当前修改，包括尚未保存的密钥。</p>
          <div className="mt-3 flex flex-wrap gap-2">
            <Action primary onClick={() => openEditor({ type: "keep" })}>继续当前编辑</Action>
            <Action danger onClick={() => openEditor({ type: "discard" })}>放弃修改并切换</Action>
          </div>
        </div> : null}
        {!draft.id ? <label className="model-preset mb-4 block space-y-1.5">
          <span className="text-xs font-medium text-[var(--text-secondary)]">选择服务商</span>
          <select className={inputClass} value={preset} disabled={busy || Boolean(editor.pendingTarget)} onChange={(event) => openEditor({ type: "new", preset: event.target.value as ModelPresetId })}>
            {modelPresets.map((option) => <option key={option.id} value={option.id}>{option.label}</option>)}
          </select>
          <span className="block text-[11px] leading-5 text-[var(--text-faint)]">预设填写地址与协议；密钥由你提供。</span>
        </label> : null}
        <fieldset disabled={busy || Boolean(editor.pendingTarget)} className="min-w-0 space-y-4 disabled:opacity-65">
          {draft.modelType === "DECISION" ? <p className="rounded-lg bg-[var(--play-soft)] px-3 py-2 text-xs leading-5 text-[var(--text-secondary)]">可选 NPC 话语与意图判定，不生成台词；启用后替换当前判定接入。</p> : null}
          {geminiDraft && draft.modelType !== "DECISION" ? <div className="model-provider-guide">
            <p className="font-medium text-[var(--text-primary)]">Google AI Studio 接入</p>
            <p className="mt-1">支持 aistudio.google.com 的 API Key（密钥仅保存在本地加密存储，先保存再点「测试连接」）。原生地址与 /v1beta/openai 兼容地址均可用；国内环境保持默认「跟随环境（默认）」即可，通常无需切直连。</p>
          </div> : null}
          <div className="model-basics"><Field label="API 地址" value={draft.apiUrl ?? ""} onChange={(value) => updateDraft((current) => modelDraftWithApiUrl(current, value))}
            placeholder={geminiDraft ? "https://generativelanguage.googleapis.com" : "https://api.deepseek.com"}
            helper={aiStudioOpenAiUrl ? "已识别 Google AI Studio OpenAI 兼容地址；也可使用原生地址 https://generativelanguage.googleapis.com。"
              : geminiDraft ? "原生地址默认即可；也支持 /v1beta/openai 兼容地址，密钥请填在下方密钥栏。"
              : undefined} />
          <Field label="模型 ID" value={draft.name} onChange={(name) => updateDraft((current) => ({ ...current, name }))}
            placeholder={draft.callMethod === "ollama-native" ? "填写本机已安装的模型名称" : geminiDraft ? "例如 gemini-3.8-flash" : "填写服务商提供的模型 ID"}
            helper={draft.callMethod === "ollama-native" ? "与本机已安装模型的完整名称一致，包含标签。" : geminiDraft ? "可点选下方常用模型，也可手动输入任意新模型 ID。" : "使用模型 ID，不是昵称。"} />
          {geminiDraft && draft.modelType !== "DECISION" ? <div className="model-suggestions" role="group" aria-label="常用 Gemini 模型">
            <span className="model-suggestions-label">常用 Google AI Studio 模型</span>
            <div className="model-suggestion-list">
              {geminiSuggestedModels.map((item) => {
                const selected = draft.name.trim() === item.id;
                return <button key={item.id} type="button" aria-pressed={selected}
                  className="model-suggestion-chip"
                  onClick={() => updateDraft((current) => ({ ...current, name: item.id }))}>
                  <span className="font-mono text-[11px]">{item.id}</span>
                  <span className="model-suggestion-hint">{item.hint}</span>
                </button>;
              })}
            </div>
          </div> : null}
          {apiKeyInUrl ? <p role="alert" className="model-inline-warning">请将 API Key 填入密钥栏，不要放在 API 地址参数中。</p> : null}
          {!apiKeyInUrl && protocolMismatch ? <div role="alert" className="model-inline-warning">
            <p>{protocolMismatch.message}</p>
            <div className="mt-2">
              <Action onClick={() => updateDraft((current) => modelDraftWithProtocol(current, protocolMismatch.suggestedProtocol))}>
                切换为「{protocolMismatch.suggestedLabel}」
              </Action>
            </div>
          </div> : null}
          <SecretInput key={`api-${draft.id ?? "new"}`} label="API 密钥" value={draft.apiKey ?? ""} onChange={(value) => setText("apiKey", value)}
            helper={editing?.hasApiKey ? "已保存密钥。留空保留原值；填写新值后保存可替换。"
              : draft.callMethod === "ollama-native" ? "本地 Ollama 通常不需要密钥，可留空；如经认证网关访问，按网关要求填写。"
              : geminiDraft ? "填写 Google AI Studio（aistudio.google.com）的 API Key（AIza...），仅加密保存在本地。"
              : "填写服务商提供的密钥。无认证的本地接口可以留空。"} /></div>
          {draft.modelType === "CHAT" ? <div className="space-y-3 rounded-xl border border-[var(--glass-border)] bg-[var(--play-soft)]/50 p-3.5" aria-label="生成与思考参数">
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="block space-y-1.5">
                <span className="text-xs font-medium text-[var(--text-secondary)]">思考程度（Thinking）</span>
                <select
                  aria-label="思考程度"
                  className={inputClass}
                  value={draft.thinkingMode ?? "DEFAULT"}
                  onChange={(event) => {
                    const thinkingMode = event.target.value as ModelThinkingMode;
                    updateDraft((current) => ({ ...current, thinkingMode }));
                  }}
                >
                  {modelThinkingModes.map((item) => (
                    <option key={item.value} value={item.value}>{item.label}</option>
                  ))}
                </select>
                <span className="block text-[11px] leading-5 text-[var(--text-faint)]">
                  自动适配自部署 OpenAI 兼容端点（Qwen3/4、llama-server）、DeepSeek、Gemini、Claude 与 Ollama。
                </span>
              </label>
              <label className="block space-y-1.5">
                <span className="text-xs font-medium text-[var(--text-secondary)]">最大回复长度（Max Tokens）</span>
                <input
                  aria-label="最大回复长度"
                  type="number"
                  min={256}
                  max={131072}
                  step={256}
                  className={inputClass}
                  value={draft.maxTokens ?? ""}
                  placeholder="自动（按场景默认）"
                  onChange={(event) => {
                    const raw = event.target.value.trim();
                    if (!raw) {
                      updateDraft((current) => ({ ...current, maxTokens: null }));
                      return;
                    }
                    const parsed = Number.parseInt(raw, 10);
                    updateDraft((current) => ({ ...current, maxTokens: Number.isFinite(parsed) ? parsed : null }));
                  }}
                />
                <div className="flex flex-wrap gap-1.5 pt-0.5" role="group" aria-label="常用 Max Tokens 快捷档位">
                  {modelMaxTokenPresets.map((presetOpt) => {
                    const active = (draft.maxTokens ?? null) === presetOpt.value;
                    return (
                      <button
                        key={presetOpt.label}
                        type="button"
                        aria-pressed={active}
                        className="world-preset-chip"
                        data-active={active ? "true" : undefined}
                        onClick={() => updateDraft((current) => ({ ...current, maxTokens: presetOpt.value }))}
                      >
                        {presetOpt.label}
                      </button>
                    );
                  })}
                </div>
              </label>
            </div>
            <p className="text-[11px] leading-5 text-[var(--text-faint)]">
              不开思考（纯剧情直出）：2048–4096 足够；开启思考：建议设到 8192–16384 以上，防止思考链把剧情正文额度吃光。留空表示按各环节自动决定。
            </p>
            {(draft.thinkingMode === "LOW" || draft.thinkingMode === "MEDIUM" || draft.thinkingMode === "HIGH")
              && draft.maxTokens !== null
              && draft.maxTokens !== undefined
              && draft.maxTokens < 8192 ? (
              <p role="status" className="rounded-md bg-[var(--play-warning-soft)] px-3 py-1.5 text-[11px] leading-5 text-[var(--play-warning)]">
                当前开启了思考模式且 Max Tokens 低于 8192，思考过程可能吃光输出额度导致正文截断；建议点上方「8192」或「16384」。
              </p>
            ) : null}
          </div> : null}
          <details className="border-y border-[var(--glass-border)] py-1">
            <summary className={summaryClass}>高级设置 <span className="ml-1 font-normal text-[var(--text-muted)]">协议、网络与认证</span></summary>
            <div className="space-y-4 pb-3 pt-3">
              <label className="block space-y-1.5"><span className="text-xs text-[var(--text-secondary)]">调用协议</span>
                <select className={inputClass} value={draft.callMethod ?? "auto"} onChange={(event) => {
                  const callMethod = event.target.value;
                  updateDraft((current) => modelDraftWithProtocol(current, callMethod));
                }}>
                  {modelProtocolOptions(draft.callMethod).map((protocol) => <option key={protocol.value} value={protocol.value} disabled={editing?.isDefaultChat && protocol.value === "jev-systemone"}>{protocol.label}</option>)}
                </select>
                <span className="block text-[11px] leading-5 text-[var(--text-faint)]">预设已选择对应协议。兼容网关可指定 OpenAI 协议；自动模式按接口识别。</span>
              </label>
              <label className="block space-y-1.5"><span className="text-xs text-[var(--text-secondary)]">接入用途</span>
                <select className={inputClass} value={draft.modelType} onChange={(event) => {
                  const modelType = event.target.value;
                  updateDraft((current) => modelDraftWithType(current, modelType));
                }} disabled={editing?.isDefaultChat}>
                  <option value="CHAT">文本生成 / 剧情对话</option><option value="DECISION">NPC 判定 / Jev</option><option value="EMBEDDING">远程嵌入 / 高级替代</option>
                </select></label>
              <label className="block space-y-1.5"><span className="text-xs text-[var(--text-secondary)]">网络连接</span>
                <select className={inputClass} value={draft.networkMode ?? "DEFAULT"} onChange={(event) => {
                  const networkMode = event.target.value as ModelNetworkMode;
                  updateDraft((current) => ({ ...current, networkMode }));
                }}>
                  <option value="DEFAULT">跟随环境（默认）</option><option value="DIRECT">直连</option>
                </select>
                <span className="block text-[11px] leading-5 text-[var(--text-faint)]">仅影响此模型。默认使用应用进程的代理环境（访问 Google AI Studio 等海外服务建议保持默认）；直连不使用代理。保存后再测试连接，不会自动切换。</span>
              </label>
              <Field label="提供商标识（Provider）" value={draft.provider ?? ""} onChange={(value) => setText("provider", value)} />
              <SecretInput key={`ak-${draft.id ?? "new"}`} label="Access Key ID" value={draft.accessKeyId ?? ""} onChange={(value) => setText("accessKeyId", value)} helper={editing?.hasAccessKeyId ? "已保存；留空保留。" : "仅服务商要求时填写。"} />
              <SecretInput key={`sk-${draft.id ?? "new"}`} label="Secret Key" value={draft.secretAccessKey ?? ""} onChange={(value) => setText("secretAccessKey", value)} helper={editing?.hasSecretAccessKey ? "已保存；留空保留。" : "仅服务商要求时填写。"} />
              <div className="grid gap-3 sm:grid-cols-2">
                <Field label="认证方式" value={draft.authType ?? ""} onChange={(value) => setText("authType", value)} />
                <Field label="模型版本" value={draft.modelVersion ?? ""} onChange={(value) => setText("modelVersion", value)} />
                <Field label="区域" value={draft.region ?? ""} onChange={(value) => setText("region", value)} />
              </div>
              <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]"><input type="checkbox" checked={draft.isActive} disabled={editing?.isDefaultChat}
                onChange={(event) => { const isActive = event.target.checked; updateDraft((current) => ({ ...current, isActive })); }} />启用模型</label>
              {editing?.isDefaultChat ? <p className="text-[11px] text-[var(--text-faint)]">如需停用或更改用途，请先选择另一个默认文本模型。</p> : null}
            </div>
          </details>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2 pt-1">
            <Action primary disabled={busy} onClick={() => void save()}>{pending === "save" ? "正在保存…" : draft.id ? "保存修改" : "保存接入"}</Action>
            <span className="text-[11px] text-[var(--text-faint)]">保存后可测试连接</span>
          </div>
        </fieldset>
      </section> : null}

      <section className="min-w-0" aria-label="已接入模型">
        <div className="flex items-baseline justify-between gap-3 px-1 py-1">
          <h2 className="text-base font-semibold text-[var(--text-primary)]">已接入模型</h2>
          <span className="text-xs tabular-nums text-[var(--text-muted)]">{models.length} 个接入</span>
        </div>
        {isLoading && models.length === 0 ? <p className="py-10 text-center text-sm text-[var(--text-muted)]">正在加载…</p>
          : models.length === 0 ? <div className="mt-3 rounded-xl border border-dashed border-[var(--glass-border)] px-5 py-10 text-center">
            <p className="text-sm font-medium text-[var(--text-secondary)]">还没有保存的接入</p>
            <p className="mt-2 text-xs leading-6 text-[var(--text-muted)]">先在表单填写并保存一个模型。<br />首个可用文本模型会自动成为默认。</p>
          </div>
          : <div className="model-connection-list mt-4">{orderedModels.map((model) => (
            <article key={model.id} aria-label={`${model.name} 接入`} className={`model-connection min-w-0 border ${editorOpen && draft.id === model.id ? "border-[var(--play-accent)]" : "border-[var(--glass-border)]"}`}>
              <div className="model-connection-info">
              <div className="flex flex-wrap items-start justify-between gap-2">
                <h3 className="min-w-0 flex-1 break-all text-base font-semibold text-[var(--text-primary)]">{model.name}</h3>
                <div className="flex flex-wrap items-center gap-1.5">
                  {modelThinkingModeBadge(model.thinkingMode) ? <span className="rounded-md border border-[var(--glass-border)] px-2 py-1 text-[10px] text-[var(--text-muted)]">{modelThinkingModeBadge(model.thinkingMode)}</span> : null}
                  {model.maxTokens ? <span className="rounded-md border border-[var(--glass-border)] px-2 py-1 text-[10px] tabular-nums text-[var(--text-muted)]">Max {model.maxTokens}</span> : null}
                  {model.networkMode === "DIRECT" ? <span className="rounded-md border border-[var(--glass-border)] px-2 py-1 text-[10px] text-[var(--text-muted)]">直连</span> : null}
                  <span className={`rounded-md px-2 py-1 text-[10px] font-medium ${model.isDefaultChat ? "bg-[var(--play-soft)] text-[var(--play-accent)]" : "bg-[var(--control-bg)] text-[var(--text-muted)]"}`}>
                    {model.isDefaultChat ? "默认文本模型" : !model.isActive ? "已停用" : model.modelType === "DECISION" ? "当前判定模型" : model.modelType === "CHAT" ? "文本模型" : "嵌入模型"}
                  </span>
                </div>
              </div>
              <p className="mt-2 break-all text-xs leading-5 text-[var(--text-muted)]">{model.apiUrl || "尚未填写 API 地址"}</p>
              <p className="mt-1 text-[11px] text-[var(--text-faint)]">{model.hasApiKey ? "已保存密钥" : "未设置 API 密钥"}{editorOpen && draft.id === model.id ? " · 正在编辑" : ""}</p>
              {model.modelType === "DECISION" ? <p className="mt-2 text-xs leading-5 text-[var(--text-muted)]">仅用于 NPC 言语刺激与指定对话线索核验。</p> : null}
              </div>
              <div className="model-connection-controls">
              <div className="flex flex-wrap gap-2">
                {!model.isDefaultChat && isAvailableChatModel(model) ? <Action quiet disabled={busy} onClick={() => void runAction(`default-${model.id}`, async () => {
                  await desktopApi.setDefaultChatModel(model.id);
                  setNotice({ text: `已将 ${model.name} 设为默认。未单独绑定的文字调用会使用它。` });
                  await reloadDashboard();
                })}>{pending === `default-${model.id}` ? "正在设置…" : "设为默认"}</Action> : null}
                <Action disabled={busy || Boolean(modelConnectionTestBlockReason(model, draft))} onClick={() => void runAction(`test-${model.id}`, async () => {
                  clearTestResult(model.id);
                  const result = await testSavedModelConnection(model, draft, desktopApi.testModelConnection);
                  setTestResults((current) => ({ ...current, [model.id]: result }));
                })}>{pending === `test-${model.id}` ? "正在测试…" : "测试连接"}</Action>
                <Action quiet disabled={busy} onClick={() => openEditor({ type: "edit", model })}>编辑</Action>
              </div>
              <p className="mt-2 text-[11px] leading-5 text-[var(--text-faint)]">{model.modelType === "DECISION" ? "测试连接会调用 Jev 的判定接口。" : "测试连接会向此模型发送一条短测试消息。"}</p>
              </div>
              {modelDraftHasUnsavedChanges(draft, model) ? <p className="model-connection-feedback rounded-md bg-[var(--play-warning-soft)] px-3 py-2 text-xs leading-5 text-[var(--play-warning)]">此接入有未保存的修改，请先保存再测试连接。</p> : null}
              {testResults[model.id] ? <p role={testResults[model.id].error ? "alert" : "status"} className={`model-connection-feedback rounded-md border-l-2 px-3 py-2 text-xs leading-5 ${testResults[model.id].error ? "border-[var(--play-warning)] bg-[var(--play-warning-soft)] text-[var(--play-warning)]" : "border-[var(--play-success)] bg-[var(--play-soft)] text-[var(--play-success)]"}`}>{testResults[model.id].text}</p> : null}
              <details className="model-connection-management border-t border-[var(--glass-border)] pt-1 text-xs text-[var(--text-muted)]">
                <summary className={summaryClass}>管理此接入</summary>
                <p className="mt-1 leading-5">独立绑定 {model.skillRefCount} 个平台技能 / {model.worldSkillRefCount} 个世界技能版本</p>
                <div className="mt-2 flex flex-wrap gap-2">
                  <Action disabled={busy || model.isDefaultChat} onClick={() => void runAction(`toggle-${model.id}`, async () => {
                    clearTestResult(model.id);
                    await desktopApi.toggleModel(model.id); setNotice({ text: model.isActive ? "模型已停用。" : model.modelType === "DECISION" ? "判定接入已启用，并替换原判定接入。" : "模型已启用。" }); await reloadDashboard();
                  })}>{model.isActive ? "停用" : "启用"}</Action>
                  <Action danger disabled={busy || model.isDefaultChat || model.skillRefCount + model.worldSkillRefCount > 0 || (draft.id === model.id && dirty)} onClick={() => void runAction(`delete-${model.id}`, async () => {
                    await desktopApi.deleteModel(model.id); if (draft.id === model.id) dispatchEditor({ type: "new", preset: "custom" }); setNotice({ text: "模型接入已删除。" }); await reloadDashboard();
                  })}>删除接入</Action>
                </div>
                {draft.id === model.id && dirty ? <p className="mt-2 text-[11px] leading-5">请先保存当前修改，再删除此接入。</p> : null}
                <p className="mt-2 text-[11px] leading-5 text-[var(--text-faint)]">{model.isDefaultChat ? "先将其他文本模型设为默认，才能停用或删除此接入。" : model.skillRefCount + model.worldSkillRefCount > 0 ? "仍有技能版本绑定此模型，解除绑定后才能删除。" : "删除会移除此接入及其保存的认证信息。"}</p>
              </details>
            </article>
          ))}</div>}
        <details className="mt-5 border-t border-[var(--glass-border)] px-1 pt-2 text-xs text-[var(--text-muted)]">
          <summary className={summaryClass}>可选 NPC 判定 <span className="ml-1 font-normal text-[var(--text-muted)]">· {currentDecision?.name ?? "未启用"}</span></summary>
          <p className="my-3 leading-6">Jev 用于 NPC 言语刺激分类、核对是否说出了任务指定线索。人物状态和任务推进由本地规则决定；Jev 不生成台词、不结算数值，也不授予普通行动权限。正文的生成与来源核验使用文本模型。线索判定不通过时会保留对白，并提示目标尚未推进。</p>
          <p className="mb-3 leading-6">启用新的 Jev 接入会替换当前判定接入；文本技能的模型绑定保持原样。</p>
          <Action disabled={busy} onClick={() => openEditor({ type: "new", preset: "jev" })}>配置 NPC 判定</Action>
        </details>
      </section>
    </div>
  </div>;
}
