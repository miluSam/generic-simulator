import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { createModelDraft, defaultChatModel, geminiSuggestedModels, hasApiKeyInUrl, isAvailableChatModel, isGeminiModelDraft, modelConnectionFailureMessage, modelConnectionTestBlockReason, modelDraftHasUnsavedChanges, modelDraftWithApiUrl, modelDraftWithProtocol, modelDraftWithType, modelInputFromSummary, modelProtocolOptions, modelProtocolUrlMismatch, testSavedModelConnection, validateModelDraft, worldSkillDraftFromPublished, type ModelPresetId } from "@core/skill/model-setup";
import { ModelSetupPanel, SecretInput } from "@app/components/ModelSetupPanel";
import { createModelEditorState, modelEditorDirty, modelEditorReducer } from "@app/components/model-setup-editor";
import { ModelBindingSelect } from "@app/components/ModelBindingSelect";
import type { ModelSummary, SaveModelInput, WorldSkillModuleDetail } from "../../app/tauri/types";

const calls = vi.hoisted(() => ({ saveModel: vi.fn(), testModelConnection: vi.fn(), setDefaultChatModel: vi.fn() }));
vi.mock("../../app/tauri/api", () => ({ desktopApi: calls }));

function model(overrides: Partial<ModelSummary> = {}): ModelSummary {
  return {
    id: 1, name: "deepseek-flash", provider: "deepseek", apiUrl: "https://api.deepseek.com",
    authType: null, callMethod: null, modelVersion: null, region: null, modelType: "CHAT", networkMode: "DEFAULT",
    isActive: true, isDefaultChat: true, hasApiKey: true, hasAccessKeyId: false, hasSecretAccessKey: false,
    updatedAt: "2026-10-11 01:00:00", skillRefCount: 0, worldSkillRefCount: 0, ...overrides,
  };
}

describe("model setup", () => {
  it("creates a usable DeepSeek preset without inventing credentials", () => {
    const draft = createModelDraft("deepseek");
    expect(draft.name).toBe("deepseek-flash");
    expect(draft.apiUrl).toBe("https://api.deepseek.com");
    expect(draft.callMethod).toBe("openai-chat");
    expect(draft.networkMode).toBe("DEFAULT");
    expect(draft.apiKey).toBeNull();
    expect(draft.accessKeyId).toBeNull();
    expect(draft.secretAccessKey).toBeNull();
    expect(createModelDraft().apiUrl).toBeNull();
  });

  it("preserves advanced configuration while leaving saved secrets unchanged on edit", () => {
    const source = model({ authType: "custom", callMethod: "chat", modelVersion: "v2", region: "region-a", provider: "private", networkMode: "DIRECT" });
    const draft = modelInputFromSummary(source);
    expect(draft).toMatchObject({ id: 1, authType: "custom", callMethod: "chat", modelVersion: "v2", region: "region-a", provider: "private", networkMode: "DIRECT" });
    expect(draft.apiKey).toBeNull();
    expect(draft.accessKeyId).toBeNull();
    expect(draft.secretAccessKey).toBeNull();
  });

  it("uses the backend default flag rather than the most recently edited model", () => {
    const chosen = model();
    const newest = model({ id: 2, name: "newer", isDefaultChat: false, updatedAt: "2026-10-11 02:00:00" });
    expect(defaultChatModel([newest, chosen])).toBe(chosen);
    expect(defaultChatModel([newest])).toBeNull();
    expect(defaultChatModel([model({ isActive: false })])).toBeNull();
    expect(defaultChatModel([model({ modelType: "EMBEDDING" })])).toBeNull();
  });

  it("validates the minimal fields and supports unauthenticated local endpoints", () => {
    expect(validateModelDraft(createModelDraft())).toContain("模型 ID");
    expect(validateModelDraft({ ...createModelDraft(), name: "local-model" })).toContain("API 地址");
    expect(validateModelDraft({ ...createModelDraft(), name: "local-model", apiUrl: "http://localhost:11434/v1" })).toBeNull();
    expect(validateModelDraft({ ...createModelDraft("deepseek"), apiUrl: "file:///private" })).toContain("http");
    expect(validateModelDraft({ ...createModelDraft("deepseek"), apiUrl: "https://user:secret@example.com" })).toContain("密钥栏");
    expect(validateModelDraft({ ...createModelDraft("deepseek"), maxTokens: 128 })).toContain("256");
    expect(validateModelDraft({ ...createModelDraft("deepseek"), maxTokens: 8192, thinkingMode: "LOW" })).toBeNull();
    expect(validateModelDraft({ ...createModelDraft("deepseek"), thinkingMode: "EXTREME" as unknown as SaveModelInput["thinkingMode"] })).toContain("思考程度");
    const withGen = model({ maxTokens: 16384, thinkingMode: "OFF" });
    expect(modelInputFromSummary(withGen)).toMatchObject({ maxTokens: 16384, thinkingMode: "OFF" });
    expect(modelDraftHasUnsavedChanges({ ...modelInputFromSummary(withGen), maxTokens: 8192 }, withGen)).toBe(true);
    expect(modelDraftHasUnsavedChanges({ ...modelInputFromSummary(withGen), thinkingMode: "HIGH" }, withGen)).toBe(true);
  });

  it("masks secret input by default and exposes an explicit reveal control", () => {
    const html = renderToStaticMarkup(createElement(SecretInput, { label: "API 密钥", value: "synthetic-key", onChange: () => {} }));
    expect(html).toContain('type="password"');
    expect(html).toContain('aria-label="显示API 密钥"');
    expect(html).toContain('autoComplete="off"');
    expect(html).not.toContain("textarea");
  });

  it("keeps advanced fields available but collapsed, without making API calls on render", () => {
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [], isLoading: false, startupNotice: null, reloadDashboard: async () => {},
    }));
    for (const text of ["选择服务商", "模型 ID", "高级设置", "Access Key ID", "Secret Key", "认证方式", "调用协议", "区域", "保存后可测试连接", "网络连接", "跟随环境（默认）", "仅影响此模型", "保存后再测试连接，不会自动切换"]) expect(html).toContain(text);
    expect(html).not.toContain("跟随系统");
    expect(html).not.toMatch(/<details[^>]*\bopen(?:=|[ >])/);
    expect(html).not.toContain("textarea");
    expect(calls.saveModel).not.toHaveBeenCalled();
    expect(calls.testModelConnection).not.toHaveBeenCalled();
    expect(calls.setDefaultChatModel).not.toHaveBeenCalled();
  });

  it("keeps explicit network choice across protocol and purpose changes, defaulting only old missing fields", () => {
    const direct = modelInputFromSummary(model({ networkMode: "DIRECT" }));
    const decision = modelDraftWithProtocol(direct, "jev-systemone");
    expect(decision).toMatchObject({ networkMode: "DIRECT", callMethod: "jev-systemone", modelType: "DECISION" });
    expect(modelDraftWithType(decision, "CHAT")).toMatchObject({ networkMode: "DIRECT", callMethod: "auto", modelType: "CHAT" });
    expect(modelDraftWithType(direct, "DECISION")).toMatchObject({ networkMode: "DIRECT", callMethod: "jev-systemone" });
    const oldModel = model();
    delete (oldModel as Partial<ModelSummary>).networkMode;
    expect(modelInputFromSummary(oldModel).networkMode).toBe("DEFAULT");
    expect(validateModelDraft({ ...direct, networkMode: undefined })).toBeNull();
    expect(validateModelDraft({ ...direct, networkMode: "direct" } as unknown as SaveModelInput)).toContain("网络连接");
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [model({ networkMode: "DIRECT" })], isLoading: false, startupNotice: null, reloadDashboard: async () => {},
    }));
    expect(html).toMatch(/<span[^>]*>直连<\/span>/);
  });

  it("blocks testing the saved configuration behind dirty edits but leaves other cards testable", async () => {
    const saved = model();
    const clean = modelInputFromSummary(saved);
    const probe = vi.fn();
    expect(modelConnectionTestBlockReason(saved, clean)).toBeNull();
    for (const patch of [
      { networkMode: "DIRECT" }, { apiUrl: "http://localhost:11434" }, { name: "new-model" },
      { callMethod: "anthropic-messages" }, { modelType: "EMBEDDING" }, { provider: "custom" },
      { authType: "custom" }, { region: "local" }, { modelVersion: "new" }, { isActive: false },
      { apiKey: "new-synthetic-key" }, { accessKeyId: "new-synthetic-id" }, { secretAccessKey: "new-synthetic-secret" },
    ] satisfies Partial<SaveModelInput>[]) {
      const draft = { ...clean, ...patch };
      expect(modelDraftHasUnsavedChanges(draft, saved)).toBe(true);
      expect(await testSavedModelConnection(saved, draft, probe)).toEqual({ text: "此接入有未保存的修改，请先保存再测试连接。", error: true });
      expect(modelConnectionTestBlockReason(model({ id: 2 }), draft)).toBeNull();
    }
    expect(probe).not.toHaveBeenCalled();
    expect(modelDraftHasUnsavedChanges({ ...clean, apiKey: "  ", region: "" }, saved)).toBe(false);
    expect(modelDraftHasUnsavedChanges(modelInputFromSummary(saved), saved)).toBe(false);
    const direct = model({ networkMode: "DIRECT" });
    expect(modelDraftHasUnsavedChanges({ ...modelInputFromSummary(direct), networkMode: undefined }, direct)).toBe(false);
  });

  it("probes once by saved ID, supports inactive models, and ignores arbitrary provider success text", async () => {
    const saved = model({ isActive: false, networkMode: "DIRECT" });
    const probe = vi.fn().mockResolvedValue({ modelId: saved.id, modelName: saved.name, latencyMs: 25, message: "raw synthetic provider content" });
    expect(await testSavedModelConnection(saved, modelInputFromSummary(saved), probe)).toEqual({ text: "连接成功 · 25 ms" });
    expect(probe).toHaveBeenCalledExactlyOnceWith(saved.id);
    expect(saved.networkMode).toBe("DIRECT");
    const wrongScope = vi.fn().mockResolvedValue({ modelId: 99, latencyMs: 25 });
    expect(await testSavedModelConnection(saved, modelInputFromSummary(saved), wrongScope)).toEqual({ text: "连接测试结果无法对应当前接入，请稍后重新测试。", error: true });
  });

  it("returns safe per-card failures with no retry or automatic network fallback", async () => {
    const saved = model({ networkMode: "DIRECT" });
    const safe = "连接失败，请检查 API 地址、代理服务或高级设置中的网络连接方式。";
    expect(modelConnectionFailureMessage(new Error(safe))).toBe(safe);
    expect(modelConnectionFailureMessage("模型服务返回 HTTP 503，请检查服务状态和接入配置。")).toContain("HTTP 503");
    const raw = "https://private.invalid?key=synthetic-secret: raw body";
    for (const error of [new Error(raw), raw, { message: raw }, `${safe} ${raw}`]) {
      const probe = vi.fn().mockRejectedValue(error);
      const result = await testSavedModelConnection(saved, modelInputFromSummary(saved), probe);
      expect(result).toEqual({ text: "无法完成模型连接测试，请检查 API 地址、模型名称、API Key 和网络。", error: true });
      expect(probe).toHaveBeenCalledExactlyOnceWith(saved.id);
      expect(saved.networkMode).toBe("DIRECT");
    }
  });

  it("shows inheritance and preserves an existing independent binding", () => {
    const models = [model(), model({ id: 2, name: "custom-writer", isDefaultChat: false })];
    const independent = renderToStaticMarkup(createElement(ModelBindingSelect, { models, value: 2, onChange: () => {} }));
    expect(independent).toContain('value="2" selected=""');
    expect(independent).toContain("不随默认模型切换");
    expect(independent).toContain("单独指定");
    const inherited = renderToStaticMarkup(createElement(ModelBindingSelect, { models, value: null, onChange: () => {} }));
    expect(inherited).toContain("跟随默认 · deepseek-flash");
    expect(inherited).toContain('value="" selected=""');
    expect(inherited).toContain("自动跟随");
  });

  it("keeps unavailable bindings selected and explains them through the accessible control", () => {
    const html = renderToStaticMarkup(createElement(ModelBindingSelect, {
      models: [model(), model({ id: 2, name: "unavailable-writer", isActive: false, isDefaultChat: false })], value: 2, onChange: vi.fn(),
    }));
    expect(html).toContain('value="2" selected=""');
    expect(html).toContain('aria-invalid="true"');
    const helpId = html.match(/aria-describedby="([^"]+)"/)?.[1];
    expect(helpId).toBeTruthy();
    expect(html).toContain(`id="${helpId}"`);
    expect(html).toContain("当前指定模型不可用");
    expect(html).toContain("需要重新选择");
  });

  it("prioritizes saved connections without mounting the add form or probing on arrival", () => {
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [model({ id: 2, name: "secondary", isDefaultChat: false }), model({ networkMode: "DIRECT" })], isLoading: false, startupNotice: null, reloadDashboard: async () => {},
    }));
    expect(html).not.toContain('aria-label="模型接入表单"');
    expect(html.indexOf('aria-label="已接入模型"')).toBeLessThan(html.indexOf("可选 NPC 判定"));
    expect(html.indexOf('aria-label="deepseek-flash 接入"')).toBeLessThan(html.indexOf('aria-label="secondary 接入"'));
    expect(html.indexOf("独立绑定 0 个平台技能")).toBeGreaterThan(html.indexOf("管理此接入"));
    for (const label of ["新增接入", "测试连接", "编辑", "管理此接入", "配置 NPC 判定", "测试连接会向此模型发送一条短测试消息"]) {
      expect(html).toContain(label);
    }
    expect(html).not.toMatch(/<details[^>]*\bopen(?:=|[ >])/);
    expect(html).not.toContain('type="password"');
    expect(calls.saveModel).not.toHaveBeenCalled();
    expect(calls.testModelConnection).not.toHaveBeenCalled();
  });

  it("does not briefly open an empty form while saved connections are still loading", () => {
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [], isLoading: true, startupNotice: null, reloadDashboard: async () => {},
    }));
    expect(html).not.toContain('aria-label="模型接入表单"');
    expect(html).toContain("正在加载");
  });

  it("retains a new credential draft across collapse and Add without changing its preset", () => {
    let state = modelEditorReducer(createModelEditorState(), { type: "new", preset: "deepseek" });
    state = modelEditorReducer(state, { type: "update", update: (draft) => ({ ...draft, apiKey: "unsaved-synthetic-key", networkMode: "DIRECT" }) });
    expect(modelEditorDirty(state)).toBe(true);
    state = modelEditorReducer(state, { type: "hide" });
    expect(state.open).toBe(false);
    state = modelEditorReducer(state, { type: "new" });
    expect(state).toMatchObject({ open: true, preset: "deepseek", draft: { apiKey: "unsaved-synthetic-key", networkMode: "DIRECT" } });
    expect(state.pendingTarget).toBeNull();
  });

  it("requires an explicit discard before changing models or providers behind unsaved secrets", () => {
    let state = modelEditorReducer(createModelEditorState(), { type: "edit", model: model() });
    state = modelEditorReducer(state, { type: "update", update: (draft) => ({ ...draft, secretAccessKey: "unsaved-synthetic-secret" }) });
    state = modelEditorReducer(state, { type: "edit", model: model({ id: 2, name: "other" }) });
    expect(state.draft).toMatchObject({ id: 1, secretAccessKey: "unsaved-synthetic-secret" });
    expect(state.pendingTarget?.draft.id).toBe(2);
    state = modelEditorReducer(state, { type: "keep" });
    expect(state.pendingTarget).toBeNull();
    state = modelEditorReducer(state, { type: "new", preset: "ollama" });
    expect(state.draft.id).toBe(1);
    state = modelEditorReducer(state, { type: "discard" });
    expect(state.draft).toMatchObject({ id: null, callMethod: "ollama-native", apiKey: null, secretAccessKey: null });
    expect(modelEditorDirty(state)).toBe(false);
  });

  it("reopening the same saved model retains edits, while saving clears draft credentials and closes the form", () => {
    let state = modelEditorReducer(createModelEditorState(), { type: "edit", model: model() });
    state = modelEditorReducer(state, { type: "update", update: (draft) => ({ ...draft, apiKey: "synthetic-replacement", networkMode: "DIRECT" }) });
    state = modelEditorReducer(state, { type: "hide" });
    state = modelEditorReducer(state, { type: "edit", model: model() });
    expect(state.draft.apiKey).toBe("synthetic-replacement");
    expect(state.pendingTarget).toBeNull();
    state = modelEditorReducer(state, { type: "saved", model: model({ networkMode: "DIRECT" }) });
    expect(state).toMatchObject({ open: false, pendingTarget: null, draft: { networkMode: "DIRECT", apiKey: null } });
    expect(modelEditorDirty(state)).toBe(false);
  });

  it("explains the world-builder override inherited by unbound meta modules", () => {
    const configured = model({ id: 2, name: "world-builder", isDefaultChat: false });
    const html = renderToStaticMarkup(createElement(ModelBindingSelect, {
      models: [model(), configured], value: null, inheritedModel: configured, onChange: () => {},
    }));
    expect(html).toContain("继承世界构建模型 · world-builder");
    expect(html).toContain("该绑定取消后使用默认文本模型");
  });

  it("copies the published world skill without changing its prompts, parameters or explicit binding", () => {
    const published = {
      id: 21, version: 2, selectedModelId: 2, selectedModelName: "custom-writer", systemPrompt: "Private custom system",
      userPrompt: "Custom {{actionText}}", inputParams: '{"input":"custom"}', params: '{"temperature":0.3}',
      outputSchema: '{"type":"object"}', generatedFromMetaSkillKey: null, generatedFromMetaSkillVersion: null,
      generationError: null, isPublished: true, updatedAt: null,
    };
    const detail: WorldSkillModuleDetail = {
      id: 7, packId: 3, worldbookVersionId: 8, moduleKey: "NARRATIVE_WRITER", moduleStatus: "PUBLISHED", packStatus: "PUBLISHED",
      activeVersion: 2, worldbookName: "world", worldbookVersionName: "v1", worldbookVersionNumber: 1,
      versions: [{ ...published, id: 22, version: 3, isPublished: false, userPrompt: "Unpublished draft" }, published],
    };
    const draft = worldSkillDraftFromPublished(detail);
    expect(draft).toEqual({ moduleId: 7, selectedModelId: 2, systemPrompt: published.systemPrompt,
      userPrompt: published.userPrompt, inputParams: published.inputParams, params: published.params, outputSchema: published.outputSchema });
    const rebind = { ...draft, selectedModelId: null };
    expect(rebind.userPrompt).toBe(published.userPrompt);
    expect(detail.versions[1].selectedModelId).toBe(2);
  });

  it.each([
    ["openai", "https://api.openai.com/v1", "openai-chat"],
    ["anthropic", "https://api.anthropic.com", "anthropic-messages"],
    ["ollama", "http://localhost:11434", "ollama-native"],
    ["custom", null, "auto"],
  ] as [ModelPresetId, string | null, string][])("maps the %s preset to its native or compatible protocol", (preset, apiUrl, callMethod) => {
    const draft = createModelDraft(preset);
    expect(draft).toMatchObject({ apiUrl, callMethod, name: "", apiKey: null, accessKeyId: null, secretAccessKey: null });
    expect(modelProtocolOptions(draft.callMethod).some((option) => option.value === callMethod)).toBe(true);
  });

  it("creates an out-of-the-box Google AI Studio Gemini preset without inventing credentials", () => {
    const draft = createModelDraft("gemini");
    expect(draft).toMatchObject({
      name: "gemini-3.8-flash",
      provider: "gemini",
      apiUrl: "https://generativelanguage.googleapis.com",
      callMethod: "gemini-native",
      modelType: "CHAT",
      networkMode: "DEFAULT",
      apiKey: null,
      accessKeyId: null,
      secretAccessKey: null,
    });
    expect(validateModelDraft(draft)).toBeNull();
    expect(modelProtocolOptions(draft.callMethod).some((option) => option.value === "gemini-native")).toBe(true);
    expect(geminiSuggestedModels.map((item) => item.id)).toEqual([
      "gemini-3.8-flash",
      "gemini-3.1-pro-preview",
      "gemini-2.5-pro",
      "gemini-2.5-flash",
    ]);
  });

  it("rejects API keys placed in URL query parameters and guards Gemini protocol/URL mismatches", () => {
    const gemini = createModelDraft("gemini");
    for (const leakyUrl of [
      "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent?key=AIzaSySyntheticTestKey",
      "https://generativelanguage.googleapis.com/v1beta/openai?api_key=synthetic",
      "https://generativelanguage.googleapis.com/v1beta?apikey=synthetic",
      "https://generativelanguage.googleapis.com/v1beta?token=AIzaSySyntheticTestKey",
    ]) {
      expect(hasApiKeyInUrl(leakyUrl)).toBe(true);
      expect(validateModelDraft({ ...gemini, apiUrl: leakyUrl })).toBe("请将 API Key 填入密钥栏，不要放在 API 地址参数中。");
    }

    // Mismatched protocol vs URL
    const nativeWithOpenAiUrl = { ...gemini, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai", callMethod: "gemini-native" };
    expect(modelProtocolUrlMismatch(nativeWithOpenAiUrl)).toMatchObject({ suggestedProtocol: "openai-chat" });
    expect(validateModelDraft(nativeWithOpenAiUrl)).toContain("OpenAI 兼容端点");
    expect(validateModelDraft({ ...nativeWithOpenAiUrl, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai/" })).toContain("OpenAI 兼容端点");
    expect(validateModelDraft({ ...nativeWithOpenAiUrl, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions" })).toContain("OpenAI 兼容端点");

    const openAiWithNativeUrl = { ...gemini, apiUrl: "https://generativelanguage.googleapis.com", callMethod: "openai-chat" };
    expect(modelProtocolUrlMismatch(openAiWithNativeUrl)).toMatchObject({ suggestedProtocol: "gemini-native" });
    expect(validateModelDraft(openAiWithNativeUrl)).toContain("Google AI Studio 原生端点");
    expect(validateModelDraft({ ...openAiWithNativeUrl, apiUrl: "https://generativelanguage.googleapis.com/v1beta" })).toContain("Google AI Studio 原生端点");

    // Valid native, OpenAI-compatible, auto, and third-party proxy combinations
    expect(validateModelDraft({ ...gemini, apiUrl: "https://generativelanguage.googleapis.com/v1beta", callMethod: "gemini-native" })).toBeNull();
    expect(validateModelDraft({ ...gemini, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai", callMethod: "openai-chat" })).toBeNull();
    expect(validateModelDraft({ ...gemini, apiUrl: "https://generativelanguage.googleapis.com", callMethod: "auto" })).toBeNull();
    expect(validateModelDraft({ ...gemini, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai", callMethod: "auto" })).toBeNull();
    expect(validateModelDraft({ ...gemini, apiUrl: "https://proxy.example.com/v1", callMethod: "openai-chat" })).toBeNull();
  });

  it("auto-aligns Gemini native and OpenAI-compatible protocol when pasting Google AI Studio URLs", () => {
    const gemini = createModelDraft("gemini");
    const switchedToOpenAi = modelDraftWithApiUrl(gemini, "https://generativelanguage.googleapis.com/v1beta/openai");
    expect(switchedToOpenAi).toMatchObject({
      apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
      callMethod: "openai-chat",
      name: "gemini-3.8-flash",
      networkMode: "DEFAULT",
    });
    expect(validateModelDraft(switchedToOpenAi)).toBeNull();

    const switchedBackToNative = modelDraftWithApiUrl(switchedToOpenAi, "https://generativelanguage.googleapis.com");
    expect(switchedBackToNative).toMatchObject({
      apiUrl: "https://generativelanguage.googleapis.com",
      callMethod: "gemini-native",
    });
    expect(validateModelDraft(switchedBackToNative)).toBeNull();

    // Auto protocol stays auto for both Google AI Studio endpoints
    const customAuto = { ...createModelDraft("custom"), name: "gemini-2.5-flash" };
    expect(modelDraftWithApiUrl(customAuto, "https://generativelanguage.googleapis.com").callMethod).toBe("auto");
    expect(modelDraftWithApiUrl(customAuto, "https://generativelanguage.googleapis.com/v1beta/openai").callMethod).toBe("auto");
    expect(isGeminiModelDraft(modelDraftWithApiUrl(customAuto, "https://generativelanguage.googleapis.com"))).toBe(true);
    expect(isGeminiModelDraft(createModelDraft("deepseek"))).toBe(false);

    // Decision drafts stay Jev
    const jev = createModelDraft("jev");
    expect(modelDraftWithApiUrl(jev, "https://generativelanguage.googleapis.com/v1beta/openai").callMethod).toBe("jev-systemone");
  });

  it("renders Google AI Studio guidance, model quick-picks, and inline anti-footgun warnings", () => {
    const geminiState = modelEditorReducer(createModelEditorState(), { type: "new", preset: "gemini" });
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [], isLoading: false, startupNotice: null, reloadDashboard: async () => {}, initialEditor: geminiState,
    }));
    for (const text of [
      "Google AI Studio 接入",
      "aistudio.google.com",
      "常用 Google AI Studio 模型",
      "例如 gemini-3.8-flash",
      "gemini-3.8-flash",
      "gemini-3.1-pro-preview",
      "gemini-2.5-pro",
      "gemini-2.5-flash",
      "跟随环境（默认）",
    ]) expect(html).toContain(text);
    expect(html).toContain('value="gemini-3.8-flash"');
    expect(html).toContain('aria-pressed="true"');
    expect(html).not.toContain("跟随系统");
    expect(html).not.toMatch(/<details[^>]*\bopen(?:=|[ >])/);

    // Editing a saved Gemini model with a custom model ID still offers suggestions without restricting manual input
    const savedGemini = model({
      id: 7, name: "gemini-2.5-flash-lite", provider: "gemini",
      apiUrl: "https://generativelanguage.googleapis.com", callMethod: "gemini-native", isDefaultChat: false,
    });
    const editState = modelEditorReducer(createModelEditorState(), { type: "edit", model: savedGemini });
    const editHtml = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [savedGemini], isLoading: false, startupNotice: null, reloadDashboard: async () => {}, initialEditor: editState,
    }));
    expect(editHtml).toContain('value="gemini-2.5-flash-lite"');
    expect(editHtml).toContain("常用 Google AI Studio 模型");
    expect(editHtml).toContain("已保存密钥。留空保留原值");

    // Inline warning for ?key= in API URL
    const leakyState = modelEditorReducer(geminiState, {
      type: "update",
      update: (draft) => ({ ...draft, apiUrl: "https://generativelanguage.googleapis.com/v1beta?key=AIzaSySynthetic" }),
    });
    const leakyHtml = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [], isLoading: false, startupNotice: null, reloadDashboard: async () => {}, initialEditor: leakyState,
    }));
    expect(leakyHtml).toContain("请将 API Key 填入密钥栏，不要放在 API 地址参数中。");

    // Inline mismatch warning with one-click protocol fix action
    const mismatchState = modelEditorReducer(geminiState, {
      type: "update",
      update: (draft) => ({ ...draft, apiUrl: "https://generativelanguage.googleapis.com/v1beta/openai", callMethod: "gemini-native" }),
    });
    const mismatchHtml = renderToStaticMarkup(createElement(ModelSetupPanel, {
      models: [], isLoading: false, startupNotice: null, reloadDashboard: async () => {}, initialEditor: mismatchState,
    }));
    expect(mismatchHtml).toContain("OpenAI 兼容端点");
    expect(mismatchHtml).toContain("切换为「OpenAI Chat Completions 兼容」");
  });

  it("preserves unknown legacy callMethod values until the user explicitly changes them", () => {
    const legacy = model({ callMethod: "legacy-provider-custom" });
    expect(modelInputFromSummary(legacy).callMethod).toBe("legacy-provider-custom");
    expect(modelProtocolOptions(legacy.callMethod)).toContainEqual({ value: "legacy-provider-custom", label: "保留现有设置 · legacy-provider-custom" });
    expect(modelInputFromSummary(model({ callMethod: null })).callMethod).toBeNull();
    expect(modelProtocolOptions(null).map((option) => option.value)).toEqual(["auto", "openai-chat", "anthropic-messages", "gemini-native", "ollama-native", "jev-systemone"]);
  });

  it("keeps Jev decisions separate from text generation and rejects mismatched purposes", () => {
    const draft = createModelDraft("jev");
    expect(draft).toMatchObject({ name: "jev-1.13.0", apiUrl: "https://api.typesafe.ai", callMethod: "jev-systemone", modelType: "DECISION", apiKey: null });
    expect(validateModelDraft(draft)).toBeNull();
    expect(validateModelDraft({ ...draft, modelType: "CHAT" })).toContain("剧情判定");
    expect(validateModelDraft({ ...draft, callMethod: "openai-chat" })).toContain("剧情判定");
    const decision = model({ id: 9, name: draft.name, modelType: "DECISION", callMethod: draft.callMethod, isDefaultChat: false });
    expect(isAvailableChatModel(decision)).toBe(false);
    expect(defaultChatModel([decision, model()])?.id).toBe(1);
    const binding = renderToStaticMarkup(createElement(ModelBindingSelect, { models: [decision, model()], value: null, onChange: () => {} }));
    expect(binding).not.toContain("jev-1.13.0");
    const html = renderToStaticMarkup(createElement(ModelSetupPanel, { models: [decision, model()], isLoading: false, startupNotice: null, reloadDashboard: async () => {} }));
    expect(html).toContain("当前判定模型");
    expect(html).toContain("Jev 用于 NPC 言语刺激分类、核对是否说出了任务指定线索");
    expect(html).toContain("人物状态和任务推进由本地规则决定");
    expect(calls.testModelConnection).not.toHaveBeenCalled();
  });
});
