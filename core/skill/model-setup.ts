import type { ModelSummary, SaveModelInput, WorldSkillModuleDetail, CreateWorldSkillVersionInput } from "../../app/tauri/types";

export const modelPresets = [
  { id: "deepseek", label: "DeepSeek", provider: "deepseek", apiUrl: "https://api.deepseek.com", name: "deepseek-flash", callMethod: "openai-chat" },
  { id: "openai", label: "OpenAI", provider: "openai", apiUrl: "https://api.openai.com/v1", name: "", callMethod: "openai-chat" },
  { id: "anthropic", label: "Claude · Anthropic 官方", provider: "anthropic", apiUrl: "https://api.anthropic.com", name: "", callMethod: "anthropic-messages" },
  { id: "gemini", label: "Gemini · Google 官方", provider: "gemini", apiUrl: "https://generativelanguage.googleapis.com", name: "", callMethod: "gemini-native" },
  { id: "ollama", label: "Ollama · 本地模型", provider: "ollama", apiUrl: "http://localhost:11434", name: "", callMethod: "ollama-native" },
  { id: "jev", label: "Jev · 剧情判定", provider: "jev", apiUrl: "https://api.typesafe.ai", name: "jev-1.13.0", callMethod: "jev-systemone" },
  { id: "custom", label: "自定义兼容接口 / 网关", provider: null, apiUrl: null, name: "", callMethod: "auto" },
] as const;

export type ModelPresetId = typeof modelPresets[number]["id"];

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

export function createModelDraft(preset: ModelPresetId = "custom"): SaveModelInput {
  const configuration = modelPresets.find((candidate) => candidate.id === preset)!;
  return {
    id: null, name: configuration.name, apiUrl: configuration.apiUrl, provider: configuration.provider,
    apiKey: null, accessKeyId: null, secretAccessKey: null, authType: null,
    callMethod: configuration.callMethod, modelVersion: null, region: null, modelType: preset === "jev" ? "DECISION" : "CHAT", isActive: true,
  };
}

export function modelInputFromSummary(model: ModelSummary): SaveModelInput {
  const { id, name, provider, apiUrl, authType, callMethod, modelVersion, region, modelType, isActive } = model;
  return { id, name, provider, apiUrl, authType, callMethod, modelVersion, region, modelType, isActive,
    apiKey: null, accessKeyId: null, secretAccessKey: null };
}

export function isAvailableChatModel(model: ModelSummary): boolean {
  return model.isActive && model.modelType === "CHAT" && Boolean(model.apiUrl?.trim());
}

export function defaultChatModel(models: readonly ModelSummary[]): ModelSummary | null {
  return models.find((model) => model.isDefaultChat && isAvailableChatModel(model)) ?? null;
}

export function validateModelDraft(draft: SaveModelInput): string | null {
  if ((draft.callMethod === "jev-systemone") !== (draft.modelType === "DECISION")) {
    return "Jev 判定协议须与「剧情判定」用途配合；它不能用作文本生成模型。";
  }
  if (!draft.name.trim()) return "请填写服务商提供的模型 ID。";
  if (!draft.apiUrl?.trim()) return "请填写 API 地址。";
  try {
    const url = new URL(draft.apiUrl.trim());
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname) return "API 地址需要以 http:// 或 https:// 开头。";
    if (url.username || url.password) return "请将密钥填入密钥栏，不要放在 API 地址中。";
  } catch {
    return "API 地址格式不正确，请填写完整的 http:// 或 https:// 地址。";
  }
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
