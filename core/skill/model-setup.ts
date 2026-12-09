import type { ModelConnectionTestResult, ModelSummary, ModelThinkingMode, SaveModelInput, WorldSkillModuleDetail, CreateWorldSkillVersionInput } from "../../app/tauri/types";

export const modelPresets = [
  { id: "deepseek", label: "DeepSeek", provider: "deepseek", apiUrl: "https://api.deepseek.com", name: "deepseek-flash", callMethod: "openai-chat" },
  { id: "openai", label: "OpenAI", provider: "openai", apiUrl: "https://api.openai.com/v1", name: "", callMethod: "openai-chat" },
  { id: "anthropic", label: "Claude · Anthropic 官方", provider: "anthropic", apiUrl: "https://api.anthropic.com", name: "", callMethod: "anthropic-messages" },
  { id: "gemini", label: "Gemini · Google AI Studio", provider: "gemini", apiUrl: "https://generativelanguage.googleapis.com", name: "gemini-3.8-flash", callMethod: "gemini-native" },
  { id: "ollama", label: "Ollama · 本地模型", provider: "ollama", apiUrl: "http://localhost:11434", name: "", callMethod: "ollama-native" },
  { id: "jev", label: "Jev · 剧情判定", provider: "jev", apiUrl: "https://api.typesafe.ai", name: "jev-1.13.0", callMethod: "jev-systemone" },
  { id: "custom", label: "自定义兼容接口 / 网关", provider: null, apiUrl: null, name: "", callMethod: "auto" },
] as const;

export type ModelPresetId = typeof modelPresets[number]["id"];

export const geminiSuggestedModels = [
  { id: "gemini-3.8-flash", hint: "默认推荐" },
  { id: "gemini-3.1-pro-preview", hint: "旗舰预览" },
  { id: "gemini-2.5-pro", hint: "深度推理" },
  { id: "gemini-2.5-flash", hint: "经典均衡" },
] as const;

export const modelProtocols = [
  { value: "auto", label: "自动识别" },
  { value: "openai-chat", label: "OpenAI Chat Completions 兼容" },
  { value: "anthropic-messages", label: "Anthropic Messages 原生" },
  { value: "gemini-native", label: "Gemini 原生" },
  { value: "ollama-native", label: "Ollama 原生" },
  { value: "jev-systemone", label: "Jev System One 判定" },
];

export function modelProtocolOptions(current: string | null): { value: string; label: string }[] {
  return current && !modelProtocols.some((protocol) => protocol.value === current)
    ? [...modelProtocols, { value: current, label: `保留现有设置 · ${current}` }]
    : modelProtocols;
}

export const modelThinkingModes: { value: ModelThinkingMode; label: string; badge: string }[] = [
  { value: "DEFAULT", label: "跟随模型默认", badge: "默认" },
  { value: "OFF", label: "关闭思考（纯正文直出，更快）", badge: "思考：关" },
  { value: "LOW", label: "低思考（轻度推理）", badge: "思考：低" },
  { value: "MEDIUM", label: "中思考（均衡推理）", badge: "思考：中" },
  { value: "HIGH", label: "高思考（深度推理）", badge: "思考：高" },
];

export const modelMaxTokenPresets: { value: number | null; label: string }[] = [
  { value: null, label: "自动" },
  { value: 2048, label: "2048" },
  { value: 4096, label: "4096" },
  { value: 8192, label: "8192" },
  { value: 16384, label: "16384" },
  { value: 32768, label: "32768" },
];

export function modelThinkingModeBadge(mode: ModelThinkingMode | null | undefined): string | null {
  if (!mode || mode === "DEFAULT") return null;
  return modelThinkingModes.find((item) => item.value === mode)?.badge ?? null;
}

export function createModelDraft(preset: ModelPresetId = "custom"): SaveModelInput {
  const configuration = modelPresets.find((candidate) => candidate.id === preset)!;
  return {
    id: null, name: configuration.name, apiUrl: configuration.apiUrl, provider: configuration.provider,
    apiKey: null, accessKeyId: null, secretAccessKey: null, authType: null,
    callMethod: configuration.callMethod, modelVersion: null, region: null, modelType: preset === "jev" ? "DECISION" : "CHAT",
    networkMode: "DEFAULT", maxTokens: null, thinkingMode: "DEFAULT", isActive: true,
  };
}

export function modelInputFromSummary(model: ModelSummary): SaveModelInput {
  const { id, name, provider, apiUrl, authType, callMethod, modelVersion, region, modelType, isActive } = model;
  return { id, name, provider, apiUrl, authType, callMethod, modelVersion, region, modelType, isActive,
    networkMode: model.networkMode ?? "DEFAULT",
    maxTokens: model.maxTokens ?? null,
    thinkingMode: model.thinkingMode ?? "DEFAULT",
    apiKey: null, accessKeyId: null, secretAccessKey: null };
}

export function modelDraftWithProtocol(draft: SaveModelInput, callMethod: string): SaveModelInput {
  return { ...draft, callMethod, modelType: callMethod === "jev-systemone" ? "DECISION" : draft.modelType === "DECISION" ? "CHAT" : draft.modelType };
}

export function modelDraftWithType(draft: SaveModelInput, modelType: string): SaveModelInput {
  return { ...draft, modelType, callMethod: modelType === "DECISION" ? "jev-systemone" : draft.callMethod === "jev-systemone" ? "auto" : draft.callMethod };
}

function parseHttpUrl(raw: string | null | undefined): URL | null {
  const trimmed = raw?.trim();
  if (!trimmed) return null;
  try {
    const url = new URL(trimmed);
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname) return null;
    return url;
  } catch {
    return null;
  }
}

export function isGoogleAiStudioUrl(apiUrl: string | null | undefined): boolean {
  const url = parseHttpUrl(apiUrl);
  return url?.hostname.toLowerCase() === "generativelanguage.googleapis.com";
}

export function isOpenAiCompatibleUrl(apiUrl: string | null | undefined): boolean {
  const url = parseHttpUrl(apiUrl);
  if (!url) return false;
  const segments = url.pathname.replace(/\/+$/, "").split("/").filter(Boolean).map((segment) => segment.toLowerCase());
  return segments.includes("openai") || `/${segments.join("/")}`.endsWith("/chat/completions");
}

export function hasApiKeyInUrl(apiUrl: string | null | undefined): boolean {
  const url = parseHttpUrl(apiUrl);
  if (!url) return false;
  return Array.from(url.searchParams.entries()).some(([param, value]) => {
    const lower = param.toLowerCase();
    return lower === "key" || lower === "api_key" || lower === "apikey" || value.startsWith("AIza");
  });
}

export function isGeminiModelDraft(draft: Pick<SaveModelInput, "provider" | "apiUrl" | "callMethod">): boolean {
  const protocol = draft.callMethod?.trim().toLowerCase() ?? "";
  if (protocol === "gemini-native" || protocol === "gemini") return true;
  if (draft.provider?.trim().toLowerCase() === "gemini") return true;
  return isGoogleAiStudioUrl(draft.apiUrl);
}

export type ModelProtocolUrlMismatch = {
  message: string;
  suggestedProtocol: "openai-chat" | "gemini-native";
  suggestedLabel: string;
};

export function modelProtocolUrlMismatch(
  draft: Pick<SaveModelInput, "apiUrl" | "callMethod" | "modelType">,
): ModelProtocolUrlMismatch | null {
  if (draft.modelType === "DECISION") return null;
  const protocol = draft.callMethod?.trim().toLowerCase() ?? "";
  if (!protocol || protocol === "auto") return null;
  if ((protocol === "gemini-native" || protocol === "gemini") && isOpenAiCompatibleUrl(draft.apiUrl)) {
    return {
      message: "当前 API 地址是 OpenAI 兼容端点，请将调用协议改为「OpenAI Chat Completions 兼容」或「自动识别」，或改用 https://generativelanguage.googleapis.com。",
      suggestedProtocol: "openai-chat",
      suggestedLabel: "OpenAI Chat Completions 兼容",
    };
  }
  if ((protocol === "openai-chat" || protocol === "openai" || protocol === "openai-compatible" || protocol === "chat-completions")
    && isGoogleAiStudioUrl(draft.apiUrl)
    && !isOpenAiCompatibleUrl(draft.apiUrl)) {
    return {
      message: "当前 API 地址是 Google AI Studio 原生端点，请将调用协议改为「Gemini 原生」或「自动识别」，或改用 https://generativelanguage.googleapis.com/v1beta/openai。",
      suggestedProtocol: "gemini-native",
      suggestedLabel: "Gemini 原生",
    };
  }
  return null;
}

export function modelDraftWithApiUrl(draft: SaveModelInput, apiUrl: string): SaveModelInput {
  const next: SaveModelInput = { ...draft, apiUrl: apiUrl || null };
  if (draft.modelType !== "CHAT") return next;
  const protocol = draft.callMethod?.trim().toLowerCase() ?? "";
  if ((protocol === "gemini-native" || protocol === "gemini") && isOpenAiCompatibleUrl(apiUrl)) {
    return { ...next, callMethod: "openai-chat" };
  }
  if ((protocol === "openai-chat" || protocol === "openai" || protocol === "openai-compatible" || protocol === "chat-completions")
    && isGoogleAiStudioUrl(apiUrl)
    && !isOpenAiCompatibleUrl(apiUrl)) {
    return { ...next, callMethod: "gemini-native" };
  }
  return next;
}

export function modelDraftHasUnsavedChanges(draft: SaveModelInput, model: ModelSummary): boolean {
  if (draft.id !== model.id) return false;
  if ([draft.apiKey, draft.accessKeyId, draft.secretAccessKey].some((secret) => Boolean(secret?.trim()))) return true;
  const fields = ["name", "provider", "apiUrl", "authType", "callMethod", "modelVersion", "region", "modelType"] as const;
  return fields.some((field) => (draft[field] ?? "") !== (model[field] ?? ""))
    || draft.isActive !== model.isActive
    // Omitted update fields preserve the saved setting; old summaries predate this field.
    || (draft.networkMode ?? model.networkMode ?? "DEFAULT") !== (model.networkMode ?? "DEFAULT")
    || (draft.maxTokens ?? null) !== (model.maxTokens ?? null)
    || (draft.thinkingMode ?? model.thinkingMode ?? "DEFAULT") !== (model.thinkingMode ?? "DEFAULT");
}

export function modelConnectionTestBlockReason(model: ModelSummary, draft: SaveModelInput): string | null {
  if (modelDraftHasUnsavedChanges(draft, model)) return "此接入有未保存的修改，请先保存再测试连接。";
  if (!["CHAT", "DECISION"].includes(model.modelType)) return "此用途暂不支持连接测试。";
  if (!model.apiUrl?.trim()) return "请先保存 API 地址，再测试连接。";
  return null;
}

const connectionFailureMessages = new Set([
  "认证失败，请检查 API Key 及模型访问权限。",
  "服务地址或模型 ID 不存在，请检查 API 地址与模型名称。",
  "服务限流或额度不足，请稍后重试并检查账户额度。",
  "模型连接测试超时，请检查网络或稍后重试。",
  "连接失败，请检查 API 地址、代理服务或高级设置中的网络连接方式。",
  "服务已响应，但模型没有返回正文，请检查模型的推理模式及接入配置。",
  "无法解密已保存的密钥，请重新填写 API Key。",
  "Jev 服务响应未通过判定协议校验，请检查模型 ID、服务版本及 API 地址。",
  "服务响应不是兼容的聊天 JSON，请检查 API 地址。",
]);

export function modelConnectionFailureMessage(error: unknown): string {
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  return connectionFailureMessages.has(message)
    || /^模型服务返回 HTTP [1-5]\d{2}，请检查服务状态和接入配置。$/.test(message)
    ? message : "无法完成模型连接测试，请检查 API 地址、模型名称、API Key 和网络。";
}

export type ModelConnectionFeedback = { text: string; error?: boolean };

/** The probe accepts only a saved ID; never test stale configuration behind a dirty editor. */
export async function testSavedModelConnection(
  model: ModelSummary,
  draft: SaveModelInput,
  probe: (modelId: number) => Promise<ModelConnectionTestResult>,
): Promise<ModelConnectionFeedback> {
  const blocked = modelConnectionTestBlockReason(model, draft);
  if (blocked) return { text: blocked, error: true };
  try {
    const result = await probe(model.id);
    if (result.modelId !== model.id || !Number.isFinite(result.latencyMs) || result.latencyMs < 0) {
      return { text: "连接测试结果无法对应当前接入，请稍后重新测试。", error: true };
    }
    return { text: `连接成功 · ${result.latencyMs} ms` };
  } catch (error) {
    return { text: modelConnectionFailureMessage(error), error: true };
  }
}

export function isAvailableChatModel(model: ModelSummary): boolean {
  return model.isActive && model.modelType === "CHAT" && Boolean(model.apiUrl?.trim());
}

export function defaultChatModel(models: readonly ModelSummary[]): ModelSummary | null {
  return models.find((model) => model.isDefaultChat && isAvailableChatModel(model)) ?? null;
}

export function validateModelDraft(draft: SaveModelInput): string | null {
  if (draft.networkMode !== undefined && !["DEFAULT", "DIRECT"].includes(draft.networkMode)) {
    return "请选择有效的网络连接方式。";
  }
  if (draft.thinkingMode !== undefined && !["DEFAULT", "OFF", "LOW", "MEDIUM", "HIGH"].includes(draft.thinkingMode)) {
    return "请选择有效的思考程度。";
  }
  if (draft.maxTokens !== undefined && draft.maxTokens !== null) {
    if (!Number.isInteger(draft.maxTokens) || draft.maxTokens < 256 || draft.maxTokens > 131072) {
      return "最大回复长度（Max Tokens）需为 256 到 131072 之间的整数，或留空使用自动设置。";
    }
  }
  if ((draft.callMethod === "jev-systemone") !== (draft.modelType === "DECISION")) {
    return "Jev 判定协议须与「剧情判定」用途配合；它不能用作文本生成模型。";
  }
  if (!draft.name.trim()) return "请填写服务商提供的模型 ID。";
  if (!draft.apiUrl?.trim()) return "请填写 API 地址。";
  try {
    const url = new URL(draft.apiUrl.trim());
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname) return "API 地址需要以 http:// 或 https:// 开头。";
    if (url.username || url.password) return "请将密钥填入密钥栏，不要放在 API 地址中。";
    if (hasApiKeyInUrl(draft.apiUrl)) return "请将 API Key 填入密钥栏，不要放在 API 地址参数中。";
  } catch {
    return "API 地址格式不正确，请填写完整的 http:// 或 https:// 地址。";
  }
  const mismatch = modelProtocolUrlMismatch(draft);
  if (mismatch) return mismatch.message;
  return null;
}

export function worldSkillDraftFromPublished(detail: WorldSkillModuleDetail): CreateWorldSkillVersionInput {
  const version = detail.versions.find((candidate) => candidate.isPublished)
    ?? [...detail.versions].sort((a, b) => b.version - a.version)[0];
  return {
    moduleId: detail.id, selectedModelId: version?.selectedModelId ?? null,
    systemPrompt: version?.systemPrompt ?? null, userPrompt: version?.userPrompt ?? "",
    inputParams: version?.inputParams ?? null, params: version?.params ?? null,
    outputSchema: version?.outputSchema ?? null,
  };
}
