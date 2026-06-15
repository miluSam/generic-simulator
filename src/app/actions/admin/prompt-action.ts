"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { PromptScope } from "@/generated/prisma";
import { ensurePlatformPromptDefaults } from "@/lib/prompt/runtime";
import { toBoolean, toInteger, toOptionalString } from "@/lib/utils";

function parsePromptScope(value: string) {
  const scopes = new Set(Object.values(PromptScope));
  return scopes.has(value as PromptScope) ? (value as PromptScope) : PromptScope.SYSTEM;
}

export async function createPromptTemplateAction(formData: FormData) {
  const key = String(formData.get("key") ?? "").trim();
  const name = String(formData.get("name") ?? "").trim();
  const scope = parsePromptScope(String(formData.get("scope") ?? "SYSTEM"));
  const description = toOptionalString(formData.get("description"));
  const category = toOptionalString(formData.get("category"));
  const selectedModelId = toInteger(formData.get("selectedModelId"));

  if (!key) {
    throw new Error("Prompt Key 不能为空");
  }

  if (!name) {
    throw new Error("Prompt 名称不能为空");
  }

  await prisma.promptTemplate.create({
    data: {
      key,
      name,
      scope,
      description,
      category,
      selectedModelId,
      activeVersion: 1,
    },
  });

  revalidatePath("/admin/prompts");
}

export async function updatePromptTemplateAction(formData: FormData) {
  const id = toInteger(formData.get("templateId"));
  if (!id) {
    throw new Error("模板 ID 无效");
  }

  await prisma.promptTemplate.update({
    where: { id },
    data: {
      name: String(formData.get("name") ?? "").trim(),
      scope: parsePromptScope(String(formData.get("scope") ?? "SYSTEM")),
      description: toOptionalString(formData.get("description")),
      category: toOptionalString(formData.get("category")),
      selectedModelId: toInteger(formData.get("selectedModelId")),
    },
  });

  revalidatePath("/admin/prompts");
}

export async function createPromptVersionAction(formData: FormData) {
  const templateId = toInteger(formData.get("templateId"));
  if (!templateId) {
    throw new Error("模板 ID 无效");
  }

  const userPrompt = String(formData.get("userPrompt") ?? "").trim();
  if (!userPrompt) {
    throw new Error("用户提示词不能为空");
  }

  const template = await prisma.promptTemplate.findUnique({
    where: { id: templateId },
    include: {
      versions: {
        orderBy: { version: "desc" },
        take: 1,
      },
    },
  });

  if (!template) {
    throw new Error("模板不存在");
  }

  const nextVersion = (template.versions[0]?.version ?? 0) + 1;
  const topPValue = toOptionalString(formData.get("topP"));

  await prisma.promptVersion.create({
    data: {
      templateId,
      version: nextVersion,
      systemPrompt: toOptionalString(formData.get("systemPrompt")),
      userPrompt,
      inputParams: parseOptionalJsonField(formData.get("inputParams"), "输入参数 JSON"),
      params: parseOptionalJsonField(formData.get("params"), "模型参数 JSON"),
      outputSchema: parseOptionalJsonField(formData.get("outputSchema"), "输出结构 JSON"),
      enableThinking: toBoolean(formData.get("enableThinking")),
      enableSearch: toBoolean(formData.get("enableSearch")),
      streaming: toBoolean(formData.get("streaming")),
      topP: topPValue ? topPValue : undefined,
      isPublished: false,
    },
  });

  revalidatePath("/admin/prompts");
}

export async function seedRuntimePromptDefaultsAction() {
  await ensurePlatformPromptDefaults();
  revalidatePath("/admin/prompts");
}

export async function publishPromptVersionAction(formData: FormData) {
  const templateId = toInteger(formData.get("templateId"));
  const versionId = toInteger(formData.get("versionId"));

  if (!templateId || !versionId) {
    throw new Error("版本参数无效");
  }

  const version = await prisma.promptVersion.findUnique({
    where: { id: versionId },
  });

  if (!version || version.templateId !== templateId) {
    throw new Error("版本不存在");
  }

  await prisma.$transaction([
    prisma.promptVersion.updateMany({
      where: { templateId },
      data: { isPublished: false },
    }),
    prisma.promptVersion.update({
      where: { id: versionId },
      data: { isPublished: true },
    }),
    prisma.promptTemplate.update({
      where: { id: templateId },
      data: { activeVersion: version.version },
    }),
  ]);

  revalidatePath("/admin/prompts");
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
