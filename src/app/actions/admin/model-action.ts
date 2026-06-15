"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { encrypt } from "@/lib/crypto";
import { toBoolean, toInteger, toOptionalString } from "@/lib/utils";

function encryptIfPresent(value: string | null): string | null {
  if (!value) return null;
  if (value.startsWith("enc:v1:")) return value;
  return encrypt(value);
}

export async function saveModelAction(formData: FormData) {
  const id = toInteger(formData.get("id"));
  const name = String(formData.get("name") ?? "").trim();

  if (!name) {
    throw new Error("模型名称不能为空");
  }

  const duplicate = await prisma.modelConfig.findFirst({
    where: {
      name,
      ...(id ? { NOT: { id } } : {}),
    },
  });

  if (duplicate) {
    throw new Error("模型名称已存在");
  }

  const existing = id ? await prisma.modelConfig.findUnique({ where: { id } }) : null;

  const formApiKey = toOptionalString(formData.get("apiKey"));
  const formAccessKeyId = toOptionalString(formData.get("accessKeyId"));
  const formSecretAccessKey = toOptionalString(formData.get("secretAccessKey"));

  const data = {
    name,
    provider: toOptionalString(formData.get("provider")),
    apiUrl: toOptionalString(formData.get("apiUrl")),
    apiKey: encryptIfPresent(formApiKey) ?? existing?.apiKey ?? null,
    accessKeyId: encryptIfPresent(formAccessKeyId) ?? existing?.accessKeyId ?? null,
    secretAccessKey: encryptIfPresent(formSecretAccessKey) ?? existing?.secretAccessKey ?? null,
    authType: toOptionalString(formData.get("authType")),
    callMethod: toOptionalString(formData.get("callMethod")),
    modelVersion: toOptionalString(formData.get("modelVersion")),
    region: toOptionalString(formData.get("region")),
    modelType: (toOptionalString(formData.get("modelType")) as "CHAT" | "EMBEDDING" | null) ?? "CHAT",
    isActive: toBoolean(formData.get("isActive")),
  };

  if (id) {
    await prisma.modelConfig.update({
      where: { id },
      data,
    });
  } else {
    await prisma.modelConfig.create({
      data,
    });
  }

  revalidatePath("/admin/models");
  revalidatePath("/admin/skills");
}

export async function toggleModelAction(formData: FormData) {
  const id = toInteger(formData.get("id"));
  if (!id) {
    throw new Error("模型 ID 无效");
  }

  const model = await prisma.modelConfig.findUnique({
    where: { id },
  });

  if (!model) {
    throw new Error("模型不存在");
  }

  await prisma.modelConfig.update({
    where: { id },
    data: { isActive: !model.isActive },
  });

  revalidatePath("/admin/models");
  revalidatePath("/admin/skills");
}

export async function deleteModelAction(formData: FormData) {
  const id = toInteger(formData.get("id"));
  if (!id) {
    throw new Error("模型 ID 无效");
  }

  const usageCount = await prisma.skillTemplate.count({
    where: { selectedModelId: id },
  });

  if (usageCount > 0) {
    throw new Error("该模型仍被技能模板引用，不能删除");
  }

  await prisma.modelConfig.delete({
    where: { id },
  });

  revalidatePath("/admin/models");
  revalidatePath("/admin/skills");
}
