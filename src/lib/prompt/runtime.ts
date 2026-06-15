import { performance } from "node:perf_hooks";
import { z } from "zod";
import type { ModelConfig, Prisma } from "@/generated/prisma";
import prisma from "@/lib/prisma";
import { findPlatformPromptDefault, platformPromptDefaults } from "@/lib/prompt/defaults";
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

export type PromptResolutionSource = "database" | "default" | "world-runtime";

export type PlatformPromptResolution = {
  promptKey: string;
  promptVersion: number;
  systemPrompt: string;
  userPrompt: string;
  params: Prisma.JsonValue | null;
  selectedModel: ModelConfig | null;
  source: PromptResolutionSource;
};

export type PromptExecutionResult<T> = {
  data: T;
  rawContent: string;
  promptKey: string;
  promptVersion: number;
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
  source: PromptResolutionSource;
};

export async function executeStructuredPrompt<T>({
  promptKey,
  variables,
  schema,
  fallback,
  resolvedOverride,
}: {
  promptKey: string;
  variables: Record<string, unknown>;
  schema: z.ZodType<T>;
  fallback: () => T;
  resolvedOverride?: PlatformPromptResolution;
}): Promise<PromptExecutionResult<T>> {
  const resolved = resolvedOverride ?? (await resolvePlatformPrompt(promptKey));
  const renderedSystemPrompt = renderPromptTemplate(resolved.systemPrompt, variables);
  const renderedUserPrompt = renderPromptTemplate(resolved.userPrompt, variables);
  const startedAt = performance.now();

  if (!resolved.selectedModel || !resolved.selectedModel.isActive || !resolved.selectedModel.apiUrl || !safeDecrypt(resolved.selectedModel.apiKey)) {
    const fallbackData = fallback();
    return {
      data: fallbackData,
      rawContent: JSON.stringify(fallbackData),
      promptKey: resolved.promptKey,
      promptVersion: resolved.promptVersion,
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
      promptKey: resolved.promptKey,
      promptVersion: resolved.promptVersion,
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
      promptKey: resolved.promptKey,
      promptVersion: resolved.promptVersion,
      renderedSystemPrompt,
      renderedUserPrompt,
      modelName: resolved.selectedModel.name,
      providerName: resolved.selectedModel.provider || "custom",
      usedFallback: true,
      latencyMs: Math.round(performance.now() - startedAt),
      inputTokens: null,
      outputTokens: null,
      errorType: error instanceof Error ? error.name : "PromptExecutionError",
      errorMessage: error instanceof Error ? error.message : String(error),
      source: resolved.source,
    };
  }
}

export async function ensurePlatformPromptDefaults() {
  for (const definition of platformPromptDefaults) {
    const existing = await prisma.promptTemplate.findUnique({
      where: { key: definition.key },
      include: {
        versions: {
          where: { version: definition.version },
          take: 1,
        },
      },
    });

    if (!existing) {
      const created = await prisma.promptTemplate.create({
        data: {
          key: definition.key,
          name: definition.name,
          scope: definition.scope,
          description: definition.description,
          activeVersion: definition.version,
        },
      });

      await prisma.promptVersion.create({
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
      await prisma.promptVersion.create({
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

      await prisma.promptTemplate.update({
        where: { id: existing.id },
        data: {
          activeVersion: definition.version,
        },
      });
    }
  }
}

export async function resolvePlatformPrompt(promptKey: string): Promise<PlatformPromptResolution> {
  const template = await prisma.promptTemplate.findUnique({
    where: { key: promptKey },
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
      promptKey,
      promptVersion: version.version,
      systemPrompt: version.systemPrompt || "",
      userPrompt: version.userPrompt,
      params: version.params,
      selectedModel: template.selectedModel,
      source: "database",
    };
  }

  const fallback = findPlatformPromptDefault(promptKey);
  if (!fallback) {
    throw new Error(`未找到平台 Prompt：${promptKey}`);
  }

  return {
    promptKey: fallback.key,
    promptVersion: fallback.version,
    systemPrompt: fallback.systemPrompt,
    userPrompt: fallback.userPrompt,
    params: (fallback.params as Prisma.JsonValue | undefined) ?? null,
    selectedModel: null,
    source: "default",
  };
}

export function renderPromptTemplate(template: string, variables: Record<string, unknown>) {
  return template.replace(/\{\{\s*([a-zA-Z0-9_]+)\s*\}\}/g, (_, key: string) => formatVariable(variables[key]));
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
  const parameterObject = isRecord(params) ? params : {};
  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${safeDecrypt(model.apiKey)}`,
    },
    body: JSON.stringify({
      model: model.name,
      messages: [
        ...(systemPrompt ? [{ role: "system", content: systemPrompt }] : []),
        { role: "user", content: userPrompt },
      ],
      temperature: typeof parameterObject.temperature === "number" ? parameterObject.temperature : 0.7,
      top_p: typeof parameterObject.topP === "number" ? parameterObject.topP : undefined,
      response_format: { type: "json_object" },
    }),
  });

  if (!response.ok) {
    throw new Error(`模型调用失败：${response.status} ${response.statusText}`);
  }

  const parsed = openAiChatResponseSchema.parse(await response.json());
  return {
    content: parsed.choices[0]?.message.content || "{}",
    usage: parsed.usage,
  };
}

/**
 * 流式调用 OpenAI 兼容模型
 *
 * 与 callOpenAiCompatibleModel 使用相同的端点和认证逻辑，
 * 但请求体包含 stream: true，返回 ReadableStream 而非完整 JSON。
 *
 * 注意：流式模式下不支持 response_format: { type: "json_object" }，
 * 因此调用方需自行处理输出格式。
 */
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
  const parameterObject = isRecord(params) ? params : {};

  const response = await fetch(endpoint, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${safeDecrypt(model.apiKey)}`,
    },
    body: JSON.stringify({
      model: model.name,
      messages,
      temperature: typeof parameterObject.temperature === "number" ? parameterObject.temperature : 0.7,
      top_p: typeof parameterObject.topP === "number" ? parameterObject.topP : undefined,
      stream: true,
      // 流式模式下不支持 response_format 和 structured output
      stream_options: { include_usage: true },
    }),
  });

  if (!response.ok) {
    const errorBody = await response.text().catch(() => "");
    throw new Error(`模型流式调用失败：${response.status} ${response.statusText}${errorBody ? ` — ${errorBody.slice(0, 200)}` : ""}`);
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

function extractJsonPayload(content: string) {
  const trimmed = content.trim();
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) {
    return JSON.parse(trimmed);
  }

  const codeBlock = trimmed.match(/```json\s*([\s\S]*?)```/i) || trimmed.match(/```([\s\S]*?)```/i);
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
