import { performance } from "node:perf_hooks";
import { z } from "zod";
import type { ModelConfig, Prisma } from "@/generated/prisma";
import { syncLocalSkillModelBindingsFromConfigService } from "@/lib/config-service-binding";
import prisma from "@/lib/prisma";
import { findPlatformSkillDefault, platformSkillDefaults } from "@/lib/skill/defaults";
import { safeDecrypt } from "@/lib/crypto";

const openAiChatResponseSchema = z.object({
  choices: z
    .array(
      z.object({
        message: z.object({
          content: z.string().nullable().optional(),
        }),
      }),
    )
    .min(1),
  usage: z
    .object({
      prompt_tokens: z.number().optional(),
      completion_tokens: z.number().optional(),
    })
    .optional(),
});

export type SkillResolutionSource = "database" | "default" | "world-runtime";

export type PlatformSkillResolution = {
  skillKey: string;
  skillVersion: number;
  systemPrompt: string;
  userPrompt: string;
  params: Prisma.JsonValue | null;
  selectedModel: ModelConfig | null;
  source: SkillResolutionSource;
};

export type SkillExecutionResult<T> = {
  data: T;
  rawContent: string;
  skillKey: string;
  skillVersion: number;
  renderedSystemPrompt: string;
  renderedUserPrompt: string;
  modelName: string;
  providerName: string;
  usedFallback: boolean;
  latencyMs: number;
  inputTokens: number | null;
  outputTokens: number | null;
  errorType: string | null;
  errorMessage: string | null;
  source: SkillResolutionSource;
};

export async function executeStructuredSkill<T>({
  skillKey,
  variables,
  schema,
  fallback,
  resolvedOverride,
}: {
  skillKey: string;
  variables: Record<string, unknown>;
  schema: z.ZodType<T>;
  fallback: () => T;
  resolvedOverride?: PlatformSkillResolution;
}): Promise<SkillExecutionResult<T>> {
  const resolved = resolvedOverride ?? (await resolvePlatformSkill(skillKey));
  const renderedSystemPrompt = renderSkillTemplate(resolved.systemPrompt, variables);
  const renderedUserPrompt = renderSkillTemplate(resolved.userPrompt, variables);
  const startedAt = performance.now();

  if (
    !resolved.selectedModel ||
    !resolved.selectedModel.isActive ||
    !resolved.selectedModel.apiUrl ||
    !safeDecrypt(resolved.selectedModel.apiKey)
  ) {
    const fallbackData = fallback();
    return {
      data: fallbackData,
      rawContent: JSON.stringify(fallbackData),
      skillKey: resolved.skillKey,
      skillVersion: resolved.skillVersion,
      renderedSystemPrompt,
      renderedUserPrompt,
      modelName: resolved.selectedModel?.name || "fallback-rule-engine",
      providerName: resolved.selectedModel?.provider || "generic-simulator",
      usedFallback: true,
      latencyMs: Math.round(performance.now() - startedAt),
      inputTokens: null,
      outputTokens: null,
      errorType: null,
      errorMessage: null,
      source: resolved.source,
    };
  }

  try {
    const modelResponse = await callOpenAiCompatibleModel({
      model: resolved.selectedModel,
      systemPrompt: renderedSystemPrompt,
      userPrompt: renderedUserPrompt,
      params: resolved.params,
    });
    const parsed = schema.parse(extractJsonPayload(modelResponse.content));

    return {
      data: parsed,
      rawContent: modelResponse.content,
      skillKey: resolved.skillKey,
      skillVersion: resolved.skillVersion,
      renderedSystemPrompt,
      renderedUserPrompt,
      modelName: resolved.selectedModel.name,
      providerName: resolved.selectedModel.provider || "custom",
      usedFallback: false,
      latencyMs: Math.round(performance.now() - startedAt),
      inputTokens: modelResponse.usage?.prompt_tokens ?? null,
      outputTokens: modelResponse.usage?.completion_tokens ?? null,
      errorType: null,
      errorMessage: null,
      source: resolved.source,
    };
  } catch (error) {
    const fallbackData = fallback();
    return {
      data: fallbackData,
      rawContent: JSON.stringify(fallbackData),
      skillKey: resolved.skillKey,
      skillVersion: resolved.skillVersion,
      renderedSystemPrompt,
      renderedUserPrompt,
      modelName: resolved.selectedModel.name,
      providerName: resolved.selectedModel.provider || "custom",
      usedFallback: true,
      latencyMs: Math.round(performance.now() - startedAt),
      inputTokens: null,
      outputTokens: null,
      errorType: error instanceof Error ? error.name : "SkillExecutionError",
      errorMessage: error instanceof Error ? error.message : String(error),
      source: resolved.source,
    };
  }
}

export async function ensurePlatformSkillDefaults() {
  for (const definition of platformSkillDefaults) {
    const existing = await prisma.skillTemplate.findUnique({
      where: { key: definition.key },
      include: {
        versions: {
          where: { version: definition.version },
          take: 1,
        },
      },
    });

    if (!existing) {
      const created = await prisma.skillTemplate.create({
        data: {
          key: definition.key,
          name: definition.name,
          scope: definition.scope,
          description: definition.description,
          activeVersion: definition.version,
        },
      });

      await prisma.skillVersion.create({
        data: {
          templateId: created.id,
          version: definition.version,
          systemPrompt: definition.systemPrompt,
          userPrompt: definition.userPrompt,
          inputParams: definition.inputParams,
          params: definition.params,
          outputSchema: definition.outputSchema,
          enableThinking: definition.enableThinking ?? false,
          enableSearch: definition.enableSearch ?? false,
          streaming: definition.streaming ?? false,
          topP: definition.topP,
          isPublished: true,
        },
      });
      continue;
    }

    if (existing.versions.length === 0) {
      await prisma.skillVersion.create({
        data: {
          templateId: existing.id,
          version: definition.version,
          systemPrompt: definition.systemPrompt,
          userPrompt: definition.userPrompt,
          inputParams: definition.inputParams,
          params: definition.params,
          outputSchema: definition.outputSchema,
          enableThinking: definition.enableThinking ?? false,
          enableSearch: definition.enableSearch ?? false,
          streaming: definition.streaming ?? false,
          topP: definition.topP,
          isPublished: true,
        },
      });

      await prisma.skillTemplate.update({
        where: { id: existing.id },
        data: {
          activeVersion: definition.version,
        },
      });
    }
  }
}

export async function resolvePlatformSkill(skillKey: string): Promise<PlatformSkillResolution> {
  await syncLocalSkillModelBindingsFromConfigService();

  const template = await prisma.skillTemplate.findUnique({
    where: { key: skillKey },
    include: {
      selectedModel: true,
      versions: {
        where: { isPublished: true },
        orderBy: [{ version: "desc" }],
        take: 1,
      },
    },
  });

  if (template && template.versions[0]) {
    const version = template.versions[0];
    return {
      skillKey,
      skillVersion: version.version,
      systemPrompt: version.systemPrompt || "",
      userPrompt: version.userPrompt,
      params: version.params,
      selectedModel: template.selectedModel,
      source: "database",
    };
  }

  const fallback = findPlatformSkillDefault(skillKey);
  if (!fallback) {
    throw new Error(`未找到平台技能：${skillKey}`);
  }

  return {
    skillKey: fallback.key,
    skillVersion: fallback.version,
    systemPrompt: fallback.systemPrompt,
    userPrompt: fallback.userPrompt,
    params: (fallback.params as Prisma.JsonValue | undefined) ?? null,
    selectedModel: null,
    source: "default",
  };
}

export function renderSkillTemplate(template: string, variables: Record<string, unknown>) {
  return template.replace(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g, (_, key: string) =>
    formatVariable(variables[key]),
  );
}

async function callOpenAiCompatibleModel({
  model,
  systemPrompt,
  userPrompt,
  params,
}: {
  model: ModelConfig;
  systemPrompt: string;
  userPrompt: string;
  params: Prisma.JsonValue | null;
}) {
  const endpoint = buildChatCompletionsEndpoint(model.apiUrl || "");
  const requestBody = buildModelRequestBody({
    modelName: model.name,
    apiUrl: model.apiUrl || "",
    messages: [
      ...(systemPrompt ? [{ role: "system" as const, content: systemPrompt }] : []),
      { role: "user" as const, content: userPrompt },
    ],
    params,
    stream: false,
  });

  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${safeDecrypt(model.apiKey)}`,
    },
    body: JSON.stringify(requestBody),
  });

  if (!response.ok) {
    const errorBody = await response.text().catch(() => "");
    throw new Error(
      `模型调用失败：${response.status} ${response.statusText}${
        errorBody ? ` - ${errorBody.slice(0, 300)}` : ""
      }`,
    );
  }

  const parsed = openAiChatResponseSchema.parse(await response.json());
  return {
    content: parsed.choices[0]?.message.content || "{}",
    usage: parsed.usage,
  };
}

export async function callOpenAiCompatibleModelStreaming({
  model,
  messages,
  params,
}: {
  model: ModelConfig;
  messages: Array<{ role: "system" | "user" | "assistant"; content: string }>;
  params: Prisma.JsonValue | null;
}): Promise<ReadableStream<Uint8Array>> {
  const endpoint = buildChatCompletionsEndpoint(model.apiUrl || "");
  const requestBody = buildModelRequestBody({
    modelName: model.name,
    apiUrl: model.apiUrl || "",
    messages,
    params,
    stream: true,
  });

  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${safeDecrypt(model.apiKey)}`,
    },
    body: JSON.stringify(requestBody),
  });

  if (!response.ok) {
    const errorBody = await response.text().catch(() => "");
    throw new Error(
      `模型流式调用失败：${response.status} ${response.statusText}${
        errorBody ? ` - ${errorBody.slice(0, 200)}` : ""
      }`,
    );
  }

  if (!response.body) {
    throw new Error("模型返回了空的响应体");
  }

  return response.body;
}

function buildChatCompletionsEndpoint(apiUrl: string) {
  const normalized = apiUrl.trim().replace(/\/+$/, "");
  if (normalized.endsWith("/chat/completions")) {
    return normalized;
  }
  return `${normalized}/chat/completions`;
}

function buildEmbeddingsEndpoint(apiUrl: string) {
  const normalized = apiUrl.trim().replace(/\/+$/, "");
  if (normalized.endsWith("/embeddings")) {
    return normalized;
  }
  const base = normalized.replace(/\/chat\/completions$/, "");
  return `${base}/embeddings`;
}

export async function callOpenAiCompatibleEmbedding({
  model,
  input,
}: {
  model: ModelConfig;
  input: string | string[];
}): Promise<number[][]> {
  const endpoint = buildEmbeddingsEndpoint(model.apiUrl || "");
  const requestBody = {
    model: model.name,
    input,
  };

  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${safeDecrypt(model.apiKey)}`,
    },
    body: JSON.stringify(requestBody),
  });

  if (!response.ok) {
    const errorBody = await response.text().catch(() => "");
    throw new Error(
      `Embedding 调用失败：${response.status} ${response.statusText}${
        errorBody ? ` - ${errorBody.slice(0, 300)}` : ""
      }`,
    );
  }

  const parsed = await response.json();
  if (!Array.isArray(parsed.data)) {
    throw new Error("Embedding 响应格式无效：缺少 data 数组");
  }

  const sorted = [...parsed.data].sort(
    (a: { index: number }, b: { index: number }) => a.index - b.index,
  );
  return sorted.map((item: { embedding: number[] }) => item.embedding);
}

function buildModelRequestBody({
  modelName,
  apiUrl,
  messages,
  params,
  stream,
}: {
  modelName: string;
  apiUrl: string;
  messages: Array<{ role: "system" | "user" | "assistant"; content: string }>;
  params: Prisma.JsonValue | null;
  stream: boolean;
}) {
  const parameterObject = isRecord(params) ? { ...params } : {};
  const requestBody: Record<string, unknown> = {
    model: modelName,
    messages,
    ...parameterObject,
  };

  if (typeof requestBody.temperature !== "number") {
    requestBody.temperature = 0.7;
  }

  if (typeof parameterObject.topP === "number" && typeof requestBody.top_p !== "number") {
    requestBody.top_p = parameterObject.topP;
  }

  delete requestBody.topP;

  const isQwenCompatible = /qwen|dashscope|aliyun/i.test(`${modelName} ${apiUrl}`);
  if (isQwenCompatible && typeof requestBody.enable_thinking !== "boolean" && !stream) {
    requestBody.enable_thinking = false;
  }

  if (stream) {
    requestBody.stream = true;
  }

  return requestBody;
}

function extractJsonPayload(content: string) {
  const trimmed = content.trim();
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    return JSON.parse(trimmed);
  }

  const codeBlock =
    trimmed.match(/```json\s*([\s\S]*?)```/i) || trimmed.match(/```([\s\S]*?)```/i);
  if (codeBlock?.[1]) {
    return JSON.parse(codeBlock[1].trim());
  }

  const objectMatch = trimmed.match(/\{[\s\S]*\}/);
  if (objectMatch?.[0]) {
    return JSON.parse(objectMatch[0]);
  }

  throw new Error("模型输出中没有可解析的 JSON");
}

function formatVariable(value: unknown) {
  if (value === null || value === undefined) {
    return "";
  }

  if (typeof value === "string") {
    return value;
  }

  return JSON.stringify(value, null, 2);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
