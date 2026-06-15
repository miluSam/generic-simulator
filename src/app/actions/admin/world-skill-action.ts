"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { generateWorldSkillModule } from "@/lib/world-skill/service";
import { toInteger, toOptionalString } from "@/lib/utils";

export async function generateWorldSkillModuleAction(formData: FormData) {
  const worldbookVersionId = toInteger(formData.get("worldbookVersionId"));
  const moduleKey = String(formData.get("moduleKey") ?? "").trim();
  const force = String(formData.get("force") ?? "") === "true";

  if (!worldbookVersionId || !moduleKey) {
    throw new Error("世界技能模块参数无效");
  }

  await generateWorldSkillModule(worldbookVersionId, moduleKey as never, force);
  revalidatePath("/admin/world-skills");
}

export async function publishWorldSkillModuleVersionAction(formData: FormData) {
  const moduleId = toInteger(formData.get("moduleId"));
  const versionId = toInteger(formData.get("versionId"));

  if (!moduleId || !versionId) {
    throw new Error("模块版本参数无效");
  }

  const version = await prisma.worldSkillModuleVersion.findUnique({
    where: { id: versionId },
  });

  if (!version || version.moduleId !== moduleId) {
    throw new Error("模块版本不存在");
  }

  await prisma.$transaction([
    prisma.worldSkillModuleVersion.updateMany({
      where: { moduleId },
      data: { isPublished: false },
    }),
    prisma.worldSkillModuleVersion.update({
      where: { id: versionId },
      data: { isPublished: true },
    }),
    prisma.worldSkillModule.update({
      where: { id: moduleId },
      data: {
        status: "PUBLISHED",
        activeVersion: version.version,
      },
    }),
  ]);

  revalidatePath("/admin/world-skills");
}

export async function createWorldSkillModuleVersionAction(formData: FormData) {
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

  const moduleRow = await prisma.worldSkillModule.findUnique({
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

  await prisma.worldSkillModuleVersion.create({
    data: {
      moduleId,
      version: nextVersion,
      systemPrompt,
      userPrompt,
      inputParams: parseOptionalJsonField(formData.get("inputParams"), "输入参数 JSON"),
      params: parseOptionalJsonField(formData.get("params"), "模型参数 JSON"),
      outputSchema: parseOptionalJsonField(formData.get("outputSchema"), "输出结构 JSON"),
      selectedModelId,
      generatedFromMetaSkillKey: baseVersion?.generatedFromMetaSkillKey ?? null,
      generatedFromMetaSkillVersion: baseVersion?.generatedFromMetaSkillVersion ?? null,
      isPublished: false,
      generationError: null,
    },
  });

  await prisma.worldSkillModule.update({
    where: { id: moduleId },
    data: {
      status: "DRAFT",
    },
  });

  revalidatePath("/admin/world-skills");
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
