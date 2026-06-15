import { z } from "zod";
import type {
  Prisma,
  PromptTemplate,
  WorldPromptModuleKey,
  WorldPromptModuleVersion,
  WorldPromptPack,
} from "@/generated/prisma";
import prisma from "@/lib/prisma";
import {
  buildWorldPromptFallbackDraft,
  WORLD_PROMPT_META_KEY_MAP,
  WORLD_PROMPT_MODULE_KEYS,
} from "@/lib/world-prompt/defaults";
import { ensurePlatformPromptDefaults, executeStructuredPrompt, renderPromptTemplate, resolvePlatformPrompt } from "@/lib/prompt/runtime";

const worldPromptModuleDraftSchema = z.object({
  description: z.string().min(1),
  systemPrompt: z.string().optional().nullable(),
  userPrompt: z.string().min(1),
  inputParams: z.unknown().optional(),
  params: z.unknown().optional(),
  outputSchema: z.unknown().optional(),
});

export type WorldRuntimePromptResolution = {
  worldbookVersionId: number;
  worldPromptPackId: number;
  worldPromptModuleKey: WorldPromptModuleKey;
  worldPromptModuleVersionId: number;
  promptVersion: number;
  systemPrompt: string;
  userPrompt: string;
  params: Prisma.JsonValue | null;
  selectedModelId: number | null;
  selectedModel: Awaited<ReturnType<typeof prisma.modelConfig.findUnique>>;
  generatedFromMetaPromptKey: string | null;
  generatedFromMetaPromptVersion: number | null;
};

export async function resolveWorldRuntimePrompt(worldbookVersionId: number, moduleKey: WorldPromptModuleKey) {
  const published = await findPublishedWorldRuntimePrompt(worldbookVersionId, moduleKey);
  if (published) {
    return published;
  }

  await generateWorldPromptModule(worldbookVersionId, moduleKey);
  const resolved = await findPublishedWorldRuntimePrompt(worldbookVersionId, moduleKey);
  if (!resolved) {
    throw new Error(`世界运行 Prompt 解析失败：${moduleKey}`);
  }
  return resolved;
}

export async function generateWorldPromptModule(worldbookVersionId: number, moduleKey: WorldPromptModuleKey, force = false) {
  await ensurePlatformPromptDefaults();

  const worldbookVersion = await prisma.worldbookVersion.findUnique({
    where: { id: worldbookVersionId },
    include: {
      worldbook: {
        include: {
          project: true,
          actors: {
            where: { isPlayable: true },
            take: 1,
            orderBy: [{ updatedAt: "desc" }],
          },
        },
      },
    },
  });

  if (!worldbookVersion) {
    throw new Error("世界版本不存在");
  }

  const playableActor = worldbookVersion.worldbook.actors[0];
  const pack = await ensureWorldPromptPack(worldbookVersionId);
  const existingModule = await prisma.worldPromptModule.findUnique({
    where: {
      packId_moduleKey: {
        packId: pack.id,
        moduleKey,
      },
    },
    include: {
      versions: {
        orderBy: [{ version: "desc" }],
        take: 1,
      },
    },
  });

  if (existingModule && existingModule.status === "PUBLISHED" && !force) {
    return existingModule;
  }

  const metaPromptKey = WORLD_PROMPT_META_KEY_MAP[moduleKey];
  const blueprint = await buildWorldPromptBlueprint(worldbookVersionId);
  const platformPrompt = await resolvePlatformPrompt(metaPromptKey);
  const fallbackDraft = buildWorldPromptFallbackDraft(moduleKey, {
    worldName: worldbookVersion.name,
    genre: worldbookVersion.worldbook.project.genre,
    worldSummary: worldbookVersion.summary || "暂无世界摘要",
    worldRules: worldbookVersion.rules,
    playableActor: {
      name: playableActor?.name || "主控角色",
      role: playableActor?.role || null,
      biography: playableActor?.biography || null,
    },
  });

  const moduleNotes = blueprint.moduleNotes ?? {};

  const generated = await executeStructuredPrompt({
    promptKey: metaPromptKey,
    variables: {
      moduleKey,
      worldName: worldbookVersion.name,
      genre: worldbookVersion.worldbook.project.genre,
      worldSummary: worldbookVersion.summary || "",
      worldRules: worldbookVersion.rules ?? [],
      playableActor: playableActor
        ? {
            name: playableActor.name,
            role: playableActor.role,
            biography: playableActor.biography,
          }
        : null,
      styleGuide: blueprint.styleGuide,
      memoryPolicy: blueprint.memoryPolicy,
      moduleNote: moduleNotes[moduleKey] || null,
    },
    schema: worldPromptModuleDraftSchema,
    fallback: () => fallbackDraft,
  });

  const moduleRow =
    existingModule ??
    (await prisma.worldPromptModule.create({
      data: {
        packId: pack.id,
        moduleKey,
        status: "DRAFT",
      },
    }));

  const nextVersion = (existingModule?.versions[0]?.version ?? 0) + 1;

  const createdVersion = await prisma.worldPromptModuleVersion.create({
    data: {
      moduleId: moduleRow.id,
      version: nextVersion,
      systemPrompt: generated.data.systemPrompt || fallbackDraft.systemPrompt,
      userPrompt: generated.data.userPrompt,
      inputParams: toNullableJson(generated.data.inputParams ?? fallbackDraft.inputParams),
      params: toNullableJson(generated.data.params ?? fallbackDraft.params),
      outputSchema: toNullableJson(generated.data.outputSchema ?? fallbackDraft.outputSchema),
      selectedModelId: platformPrompt.selectedModel?.id ?? null,
      generatedFromMetaPromptKey: metaPromptKey,
      generatedFromMetaPromptVersion: platformPrompt.promptVersion,
      generationError: generated.usedFallback && generated.errorMessage ? generated.errorMessage : null,
      isPublished: true,
    },
  });

  await prisma.$transaction([
    prisma.worldPromptModuleVersion.updateMany({
      where: {
        moduleId: moduleRow.id,
        NOT: { id: createdVersion.id },
      },
      data: {
        isPublished: false,
      },
    }),
    prisma.worldPromptModule.update({
      where: { id: moduleRow.id },
      data: {
        status: generated.errorMessage ? "FAILED" : "PUBLISHED",
        activeVersion: createdVersion.version,
      },
    }),
    prisma.worldPromptPack.update({
      where: { id: pack.id },
      data: {
        status: "PUBLISHED",
      },
    }),
  ]);

  await prisma.llmCallLog.create({
    data: {
      projectId: worldbookVersion.worldbook.projectId,
      worldbookVersionId,
      worldPromptPackId: pack.id,
      worldPromptModuleKey: moduleKey,
      worldPromptModuleVersionId: createdVersion.id,
      promptKey: generated.promptKey,
      promptVersion: generated.promptVersion,
      modelName: generated.modelName,
      providerName: generated.providerName,
      prompt: `${generated.renderedSystemPrompt}\n\n${generated.renderedUserPrompt}`,
      response: generated.rawContent,
      inputTokens: generated.inputTokens,
      outputTokens: generated.outputTokens,
      latencyMs: generated.latencyMs,
      errorType: generated.errorType,
      errorMessage: generated.errorMessage,
      generatedFromMetaPromptKey: metaPromptKey,
      generatedFromMetaPromptVersion: platformPrompt.promptVersion,
    },
  });

  return prisma.worldPromptModule.findUnique({
    where: { id: moduleRow.id },
    include: {
      versions: {
        orderBy: [{ version: "desc" }],
      },
    },
  });
}

export async function executeWorldRuntimeStructuredPrompt<T>({
  worldbookVersionId,
  moduleKey,
  variables,
  schema,
  fallback,
}: {
  worldbookVersionId: number;
  moduleKey: WorldPromptModuleKey;
  variables: Record<string, unknown>;
  schema: z.ZodType<T>;
  fallback: () => T;
}) {
  const resolved = await resolveWorldRuntimePrompt(worldbookVersionId, moduleKey);
  const renderedSystemPrompt = renderPromptTemplate(resolved.systemPrompt, variables);
  const renderedUserPrompt = renderPromptTemplate(resolved.userPrompt, variables);

  const result = await executeStructuredPrompt({
    promptKey: resolved.generatedFromMetaPromptKey || `world.module.${moduleKey.toLowerCase()}`,
    variables,
    schema,
    fallback,
    resolvedOverride: {
      promptKey: resolved.generatedFromMetaPromptKey || `world.module.${moduleKey.toLowerCase()}`,
      promptVersion: resolved.generatedFromMetaPromptVersion ?? resolved.promptVersion,
      systemPrompt: resolved.systemPrompt,
      userPrompt: resolved.userPrompt,
      params: resolved.params,
      selectedModel: resolved.selectedModel,
      source: "world-runtime",
    },
  });

  return {
    ...result,
    renderedSystemPrompt,
    renderedUserPrompt,
    worldbookVersionId: resolved.worldbookVersionId,
    worldPromptPackId: resolved.worldPromptPackId,
    worldPromptModuleKey: resolved.worldPromptModuleKey,
    worldPromptModuleVersionId: resolved.worldPromptModuleVersionId,
    generatedFromMetaPromptKey: resolved.generatedFromMetaPromptKey,
    generatedFromMetaPromptVersion: resolved.generatedFromMetaPromptVersion,
  };
}

export async function listWorldPromptPackMatrix(worldbookVersionId: number) {
  const pack = await prisma.worldPromptPack.findFirst({
    where: {
      worldbookVersionId,
    },
    orderBy: [{ updatedAt: "desc" }],
    include: {
      modules: {
        orderBy: [{ moduleKey: "asc" }],
        include: {
          versions: {
            orderBy: [{ version: "desc" }],
            take: 3,
            include: {
              selectedModel: true,
            },
          },
        },
      },
    },
  });

  return {
    pack,
    moduleKeys: WORLD_PROMPT_MODULE_KEYS,
  };
}

async function findPublishedWorldRuntimePrompt(worldbookVersionId: number, moduleKey: WorldPromptModuleKey) {
  const module = await prisma.worldPromptModule.findFirst({
    where: {
      moduleKey,
      pack: {
        worldbookVersionId,
        status: "PUBLISHED",
      },
    },
    orderBy: [{ updatedAt: "desc" }],
    include: {
      pack: true,
      versions: {
        where: { isPublished: true },
        orderBy: [{ version: "desc" }],
        take: 1,
        include: {
          selectedModel: true,
        },
      },
    },
  });

  const version = module?.versions[0];
  if (!module || !version) {
    return null;
  }

  return {
    worldbookVersionId,
    worldPromptPackId: module.packId,
    worldPromptModuleKey: module.moduleKey,
    worldPromptModuleVersionId: version.id,
    promptVersion: version.version,
    systemPrompt: version.systemPrompt || "",
    userPrompt: version.userPrompt,
    params: version.params,
    selectedModelId: version.selectedModelId ?? null,
    selectedModel: version.selectedModel,
    generatedFromMetaPromptKey: version.generatedFromMetaPromptKey,
    generatedFromMetaPromptVersion: version.generatedFromMetaPromptVersion,
  } satisfies WorldRuntimePromptResolution;
}

async function ensureWorldPromptPack(worldbookVersionId: number): Promise<WorldPromptPack> {
  const existing = await prisma.worldPromptPack.findFirst({
    where: {
      worldbookVersionId,
      status: "PUBLISHED",
    },
    orderBy: [{ updatedAt: "desc" }],
  });

  if (existing) {
    return existing;
  }

  const blueprintPrompt = await resolvePlatformPrompt("meta.world_prompt_blueprint");

  return prisma.worldPromptPack.create({
    data: {
      worldbookVersionId,
      status: "DRAFT",
      generatedFromBlueprintKey: blueprintPrompt.promptKey,
      generatedFromBlueprintVersion: blueprintPrompt.promptVersion,
    },
  });
}

async function buildWorldPromptBlueprint(worldbookVersionId: number) {
  const worldbookVersion = await prisma.worldbookVersion.findUnique({
    where: { id: worldbookVersionId },
    include: {
      worldbook: {
        include: {
          project: true,
          actors: {
            where: { isPlayable: true },
            take: 1,
            orderBy: [{ updatedAt: "desc" }],
          },
        },
      },
    },
  });

  if (!worldbookVersion) {
    throw new Error("世界版本不存在");
  }

  const playableActor = worldbookVersion.worldbook.actors[0];

  const blueprintSchema = z.object({
    packSummary: z.string().min(1),
    styleGuide: z.string().min(1),
    memoryPolicy: z.string().min(1),
    moduleNotes: z.record(z.string(), z.string()).default({}),
  });

  const result = await executeStructuredPrompt({
    promptKey: "meta.world_prompt_blueprint",
    variables: {
      worldName: worldbookVersion.name,
      genre: worldbookVersion.worldbook.project.genre,
      worldSummary: worldbookVersion.summary || "",
      rules: worldbookVersion.rules ?? [],
      playableActor: playableActor
        ? {
            name: playableActor.name,
            role: playableActor.role,
            biography: playableActor.biography,
          }
        : null,
      moduleKeys: WORLD_PROMPT_MODULE_KEYS,
    },
    schema: blueprintSchema,
    fallback: () => ({
      packSummary: `${worldbookVersion.name} 的世界运行 Prompt 包`,
      styleGuide: "保持连续小说 prose、紧贴当前任务、避免结构化小节标题。",
      memoryPolicy: "优先永久记忆，再读摘要记忆，最后读取最近结构化状态与必要的短期上下文。",
      moduleNotes: Object.fromEntries(
        WORLD_PROMPT_MODULE_KEYS.map((key) => [key, `${key} 负责服务 ${worldbookVersion.name} 的该阶段运行。`]),
      ),
    }),
  });

  return result.data;
}

function toNullableJson(value: unknown) {
  if (value === undefined) {
    return undefined;
  }

  return value as Prisma.InputJsonValue;
}
