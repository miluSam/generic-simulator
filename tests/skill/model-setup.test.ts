import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { createModelDraft, defaultChatModel, isAvailableChatModel, modelInputFromSummary, modelProtocolOptions, validateModelDraft, worldSkillDraftFromPublished, type ModelPresetId } from "@core/skill/model-setup";
import { ModelSetupPanel, SecretInput } from "@app/components/ModelSetupPanel";
import { ModelBindingSelect } from "@app/components/ModelBindingSelect";
import type { ModelSummary, WorldSkillModuleDetail } from "../../app/tauri/types";

const calls = vi.hoisted(() => ({ saveModel: vi.fn(), testModelConnection: vi.fn(), setDefaultChatModel: vi.fn() }));
vi.mock("../../app/tauri/api", () => ({ desktopApi: calls }));

function model(overrides: Partial<ModelSummary> = {}): ModelSummary {
  return {
    id: 1, name: "deepseek-flash", provider: "deepseek", apiUrl: "https://api.deepseek.com",
    authType: null, callMethod: null, modelVersion: null, region: null, modelType: "CHAT",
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
    expect(draft.apiKey).toBeNull();
    expect(draft.accessKeyId).toBeNull();
    expect(draft.secretAccessKey).toBeNull();
    expect(createModelDraft().apiUrl).toBeNull();
  });

  it("preserves advanced configuration while leaving saved secrets unchanged on edit", () => {
    const source = model({ authType: "custom", callMethod: "chat", modelVersion: "v2", region: "region-a", provider: "private" });
    const draft = modelInputFromSummary(source);
    expect(draft).toMatchObject({ id: 1, authType: "custom", callMethod: "chat", modelVersion: "v2", region: "region-a", provider: "private" });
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
      models: [model()], isLoading: false, startupNotice: null, reloadDashboard: async () => {},
    }));
    for (const text of ["选择服务商", "模型 ID", "高级设置", "Access Key ID", "Secret Key", "认证方式", "调用协议", "区域", "测试连接"]) expect(html).toContain(text);
    expect(html).not.toMatch(/<details[^>]*\bopen(?:=|[ >])/);
    expect(html).not.toContain("textarea");
    expect(calls.saveModel).not.toHaveBeenCalled();
    expect(calls.testModelConnection).not.toHaveBeenCalled();
    expect(calls.setDefaultChatModel).not.toHaveBeenCalled();
  });

  it("shows inheritance and preserves an existing independent binding", () => {
    const models = [model(), model({ id: 2, name: "custom-writer", isDefaultChat: false })];
    const independent = renderToStaticMarkup(createElement(ModelBindingSelect, { models, value: 2, onChange: () => {} }));
    expect(independent).toContain('value="2" selected=""');
    expect(independent).toContain("不随默认模型切换");
    const inherited = renderToStaticMarkup(createElement(ModelBindingSelect, { models, value: null, onChange: () => {} }));
    expect(inherited).toContain("跟随默认 · deepseek-flash");
    expect(inherited).toContain('value="" selected=""');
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
    ["gemini", "https://generativelanguage.googleapis.com", "gemini-native"],
    ["ollama", "http://localhost:11434", "ollama-native"],
    ["custom", null, "auto"],
  ] as [ModelPresetId, string | null, string][])("maps the %s preset to its native or compatible protocol", (preset, apiUrl, callMethod) => {
    const draft = createModelDraft(preset);
    expect(draft).toMatchObject({ apiUrl, callMethod, name: "", apiKey: null, accessKeyId: null, secretAccessKey: null });
    expect(modelProtocolOptions(draft.callMethod).some((option) => option.value === callMethod)).toBe(true);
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
