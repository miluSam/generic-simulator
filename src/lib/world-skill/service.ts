import { z } from "zod";
import type {
  Prisma,
  SkillTemplate,
  WorldSkillModuleKey,
  WorldSkillPack,
} from "@/generated/prisma";
import { findConfigServiceLocalModelForSkill } from "@/lib/config-service-binding";
import prisma from "@/lib/prisma";
import {
  buildWorldSkillFallbackDraft,
  WORLD_SKILL_META_KEY_MAP,
  WORLD_SKILL_MODULE_KEYS,
} from "@/lib/world-skill/defaults";
import {
  ensurePlatformSkillDefaults,
  executeStructuredSkill,
  renderSkillTemplate,
  resolvePlatformSkill,
} from "@/lib/skill/runtime";

const worldSkillModuleDraftSchema = z.object({
  description: z.string().min(1),
  systemPrompt: z.string().optional().nullable(),
  userPrompt: z.string().min(1),
  inputParams: z.unknown().optional(),
  params: z.unknown().optional(),
  outputSchema: z.unknown().optional(),
});

export type WorldRuntimeSkillResolution = {
  worldbookVersionId: number;
  worldSkillPackId: number;
  worldSkillModuleKey: WorldSkillModuleKey;
  worldSkillModuleVersionId: number;
  skillVersion: number;
  systemPrompt: string;
  userPrompt: string;
  params: Prisma.JsonValue | null;
  selectedModelId: number | null;
  selectedModel: Awaited<ReturnType<typeof prisma.modelConfig.findUnique>>;
  generatedFromMetaSkillKey: string | null;
  generatedFromMetaSkillVersion: number | null;
};

export async function resolveWorldRuntimeSkill(
  worldbookVersionId: number,
  moduleKey: WorldSkillModuleKey,
) {
  const published = await findPublishedWorldRuntimeSkill(worldbookVersionId, moduleKey);
  if (published) {
    return published;
  }

  await generateWorldSkillModule(worldbookVersionId, moduleKey);
  const resolved = await findPublishedWorldRuntimeSkill(worldbookVersionId, moduleKey);
  if (!resolved) {
    throw new Error(`世界运行技能解析失败：${moduleKey}`);
  }
  return resolved;
}

export async function generateWorldSkillModule(
  worldbookVersionId: number,
  moduleKey: WorldSkillModuleKey,
  force = false,
) {
  await ensurePlatformSkillDefaults();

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
  const pack = await ensureWorldSkillPack(worldbookVersionId);
  const existingModule = await prisma.worldSkillModule.findUnique({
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

  const metaSkillKey = WORLD_SKILL_META_KEY_MAP[moduleKey];
  const blueprint = await buildWorldSkillBlueprint(worldbookVersionId);
  const platformSkill = await resolvePlatformSkill(metaSkillKey);
  const fallbackDraft = buildWorldSkillFallbackDraft(moduleKey, {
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

  const generated = await executeStructuredSkill({
    skillKey: metaSkillKey,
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
    schema: worldSkillModuleDraftSchema,
    fallback: () => fallbackDraft,
  });

  const moduleRow =
    existingModule ??
    (await prisma.worldSkillModule.create({
      data: {
        packId: pack.id,
        moduleKey,
        status: "DRAFT",
      },
    }));

  const nextVersion = (existingModule?.versions[0]?.version ?? 0) + 1;

  const createdVersion = await prisma.worldSkillModuleVersion.create({
    data: {
      moduleId: moduleRow.id,
      version: nextVersion,
      systemPrompt: generated.data.systemPrompt || fallbackDraft.systemPrompt,
      userPrompt: generated.data.userPrompt,
      inputParams: toNullableJson(generated.data.inputParams ?? fallbackDraft.inputParams),
      params: toNullableJson(generated.data.params ?? fallbackDraft.params),
      outputSchema: toNullableJson(generated.data.outputSchema ?? fallbackDraft.outputSchema),
      selectedModelId: platformSkill.selectedModel?.id ?? null,
      generatedFromMetaSkillKey: metaSkillKey,
      generatedFromMetaSkillVersion: platformSkill.skillVersion,
      generationError: generated.usedFallback && generated.errorMessage ? generated.errorMessage : null,
      isPublished: true,
    },
  });

  await prisma.$transaction([
    prisma.worldSkillModuleVersion.updateMany({
      where: {
        moduleId: moduleRow.id,
        NOT: { id: createdVersion.id },
      },
      data: {
        isPublished: false,
      },
    }),
    prisma.worldSkillModule.update({
      where: { id: moduleRow.id },
      data: {
        status: generated.errorMessage ? "FAILED" : "PUBLISHED",
        activeVersion: createdVersion.version,
      },
    }),
    prisma.worldSkillPack.update({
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
      worldSkillPackId: pack.id,
      worldSkillModuleKey: moduleKey,
      worldSkillModuleVersionId: createdVersion.id,
      skillKey: generated.skillKey,
      skillVersion: generated.skillVersion,
      modelName: generated.modelName,
      providerName: generated.providerName,
      skill: `${generated.renderedSystemPrompt}\n\n${generated.renderedUserPrompt}`,
      response: generated.rawContent,
      inputTokens: generated.inputTokens,
      outputTokens: generated.outputTokens,
      latencyMs: generated.latencyMs,
      errorType: generated.errorType,
      errorMessage: generated.errorMessage,
      generatedFromMetaSkillKey: metaSkillKey,
      generatedFromMetaSkillVersion: platformSkill.skillVersion,
    },
  });

  return prisma.worldSkillModule.findUnique({
    where: { id: moduleRow.id },
    include: {
      versions: {
        orderBy: [{ version: "desc" }],
      },
    },
  });
}

export async function executeWorldRuntimeStructuredSkill<T>({
  worldbookVersionId,
  moduleKey,
  variables,
  schema,
  fallback,
}: {
  worldbookVersionId: number;
  moduleKey: WorldSkillModuleKey;
  variables: Record<string, unknown>;
  schema: z.ZodType<T>;
  fallback: () => T;
}) {
  const resolved = await resolveWorldRuntimeSkill(worldbookVersionId, moduleKey);
  const renderedSystemPrompt = renderSkillTemplate(resolved.systemPrompt, variables);
  const renderedUserPrompt = renderSkillTemplate(resolved.userPrompt, variables);

  const result = await executeStructuredSkill({
    skillKey: resolved.generatedFromMetaSkillKey || `world.module.${moduleKey.toLowerCase()}`,
    variables,
    schema,
    fallback,
    resolvedOverride: {
      skillKey: resolved.generatedFromMetaSkillKey || `world.module.${moduleKey.toLowerCase()}`,
      skillVersion: resolved.generatedFromMetaSkillVersion ?? resolved.skillVersion,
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
    worldSkillPackId: resolved.worldSkillPackId,
    worldSkillModuleKey: resolved.worldSkillModuleKey,
    worldSkillModuleVersionId: resolved.worldSkillModuleVersionId,
    generatedFromMetaSkillKey: resolved.generatedFromMetaSkillKey,
    generatedFromMetaSkillVersion: resolved.generatedFromMetaSkillVersion,
  };
}

export async function listWorldSkillPackMatrix(worldbookVersionId: number) {
  const pack = await prisma.worldSkillPack.findFirst({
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
    moduleKeys: WORLD_SKILL_MODULE_KEYS,
  };
}

async function findPublishedWorldRuntimeSkill(
  worldbookVersionId: number,
  moduleKey: WorldSkillModuleKey,
) {
  const module = await prisma.worldSkillModule.findFirst({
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

  let selectedModel = version.selectedModel;
  if (!selectedModel && version.generatedFromMetaSkillKey) {
    selectedModel = await findConfigServiceLocalModelForSkill(version.generatedFromMetaSkillKey);

    if (selectedModel) {
      await prisma.worldSkillModuleVersion
        .update({
          where: { id: version.id },
          data: {
            selectedModelId: selectedModel.id,
          },
        })
        .catch(() => undefined);
    }
  }

  return {
    worldbookVersionId,
    worldSkillPackId: module.packId,
    worldSkillModuleKey: module.moduleKey,
    worldSkillModuleVersionId: version.id,
    skillVersion: version.version,
    systemPrompt: version.systemPrompt || "",
    userPrompt: version.userPrompt,
    params: version.params,
    selectedModelId: selectedModel?.id ?? version.selectedModelId ?? null,
    selectedModel,
    generatedFromMetaSkillKey: version.generatedFromMetaSkillKey,
    generatedFromMetaSkillVersion: version.generatedFromMetaSkillVersion,
  } satisfies WorldRuntimeSkillResolution;
}

async function ensureWorldSkillPack(worldbookVersionId: number): Promise<WorldSkillPack> {
  const existing = await prisma.worldSkillPack.findFirst({
    where: {
      worldbookVersionId,
      status: "PUBLISHED",
    },
    orderBy: [{ updatedAt: "desc" }],
  });

  if (existing) {
    return existing;
  }

  const blueprintSkill = await resolvePlatformSkill("meta.world_skill_blueprint");

  return prisma.worldSkillPack.create({
    data: {
      worldbookVersionId,
      status: "DRAFT",
      generatedFromBlueprintKey: blueprintSkill.skillKey,
      generatedFromBlueprintVersion: blueprintSkill.skillVersion,
    },
  });
}

async function buildWorldSkillBlueprint(worldbookVersionId: number) {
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

  const result = await executeStructuredSkill({
    skillKey: "meta.world_skill_blueprint",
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
      moduleKeys: WORLD_SKILL_MODULE_KEYS,
    },
    schema: blueprintSchema,
    fallback: () => ({
      packSummary: `${worldbookVersion.name} 的世界运行技能包`,
      styleGuide: "保持连续小说 prose，紧贴当前任务，避免标题和列表化输出。",
      memoryPolicy: "优先永久记忆，其次摘要记忆，最后读取必要的近期上下文。",
      moduleNotes: Object.fromEntries(
        WORLD_SKILL_MODULE_KEYS.map((key) => [
          key,
          `${key} 负责服务 ${worldbookVersion.name} 的该阶段运行。`,
        ]),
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
