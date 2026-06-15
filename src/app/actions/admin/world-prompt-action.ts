"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { generateWorldPromptModule } from "@/lib/world-prompt/service";
import { toInteger, toOptionalString } from "@/lib/utils";

export async function generateWorldPromptModuleAction(formData: FormData) {
  const worldbookVersionId = toInteger(formData.get("worldbookVersionId"));
  const moduleKey = String(formData.get("moduleKey") ?? "").trim();
  const force = String(formData.get("force") ?? "") === "true";

  if (!worldbookVersionId || !moduleKey) {
    throw new Error("世界 Prompt 模块参数无效");
  }

  await generateWorldPromptModule(worldbookVersionId, moduleKey as never, force);
  revalidatePath("/admin/world-prompts");
}

export async function publishWorldPromptModuleVersionAction(formData: FormData) {
  const moduleId = toInteger(formData.get("moduleId"));
  const versionId = toInteger(formData.get("versionId"));

  if (!moduleId || !versionId) {
    throw new Error("模块版本参数无效");
  }

  const version = await prisma.worldPromptModuleVersion.findUnique({
    where: { id: versionId },
  });

  if (!version || version.moduleId !== moduleId) {
    throw new Error("模块版本不存在");
  }

  await prisma.$transaction([
    prisma.worldPromptModuleVersion.updateMany({
      where: { moduleId },
      data: { isPublished: false },
    }),
    prisma.worldPromptModuleVersion.update({
      where: { id: versionId },
      data: { isPublished: true },
    }),
    prisma.worldPromptModule.update({
      where: { id: moduleId },
      data: {
        status: "PUBLISHED",
        activeVersion: version.version,
      },
    }),
  ]);

  revalidatePath("/admin/world-prompts");
}

export async function createWorldPromptModuleVersionAction(formData: FormData) {
  const moduleId = toInteger(formData.get("moduleId"));
  const selectedModelId = toInteger(formData.get("selectedModelId"));
  const systemPrompt = toOptionalString(formData.get("systemPrompt"));
  const userPrompt = String(formData.get("userPrompt") ?? "").trim();

  if (!moduleId) {
    throw new Error("模块 ID 无效");
  }

  if (!userPrompt) {
    throw new Error("用户提示词不能为空");
  }

  const moduleRow = await prisma.worldPromptModule.findUnique({
    where: { id: moduleId },
    include: {
      versions: {
        orderBy: [{ version: "desc" }],
        take: 1,
      },
    },
  });

  if (!moduleRow) {
    throw new Error("模块不存在");
  }

  const nextVersion = (moduleRow.versions[0]?.version ?? 0) + 1;
  const baseVersion = moduleRow.versions[0];

  await prisma.worldPromptModuleVersion.create({
    data: {
      moduleId,
      version: nextVersion,
      systemPrompt,
      userPrompt,
      inputParams: parseOptionalJsonField(formData.get("inputParams"), "输入参数 JSON"),
      params: parseOptionalJsonField(formData.get("params"), "模型参数 JSON"),
      outputSchema: parseOptionalJsonField(formData.get("outputSchema"), "输出结构 JSON"),
      selectedModelId,
      generatedFromMetaPromptKey: baseVersion?.generatedFromMetaPromptKey ?? null,
      generatedFromMetaPromptVersion: baseVersion?.generatedFromMetaPromptVersion ?? null,
      isPublished: false,
      generationError: null,
    },
  });

  await prisma.worldPromptModule.update({
    where: { id: moduleId },
    data: {
      status: "DRAFT",
    },
  });

  revalidatePath("/admin/world-prompts");
}

function parseOptionalJsonField(value: FormDataEntryValue | null, fieldLabel: string) {
  const text = toOptionalString(value);
  if (!text) {
    return undefined;
  }

  try {
    return JSON.parse(text);
  } catch {
    throw new Error(`${fieldLabel} 不是合法 JSON`);
  }
}
