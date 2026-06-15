"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { toBoolean, toInteger, toOptionalString } from "@/lib/utils";
import { encrypt } from "@/lib/crypto";

function encryptIfPresent(value: string | null): string | null {
  if (!value) return null;
  if (value.startsWith("enc:v1:")) return value; // 已经是密文，不再加密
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

  // 更新已有模型时，读取当前记录以保留未填写的敏感字段
  const existing = id
    ? await prisma.modelConfig.findUnique({ where: { id } })
    : null;

  const formApiKey = toOptionalString(formData.get("apiKey"));
  const formAccessKeyId = toOptionalString(formData.get("accessKeyId"));
  const formSecretAccessKey = toOptionalString(formData.get("secretAccessKey"));

  const data = {
    name,
    provider: toOptionalString(formData.get("provider")),
    apiUrl: toOptionalString(formData.get("apiUrl")),
    apiKey: formApiKey ? encrypt(formApiKey) : (existing?.apiKey ?? null),
    accessKeyId: formAccessKeyId ? encrypt(formAccessKeyId) : (existing?.accessKeyId ?? null),
    secretAccessKey: formSecretAccessKey ? encrypt(formSecretAccessKey) : (existing?.secretAccessKey ?? null),
    authType: toOptionalString(formData.get("authType")),
    callMethod: toOptionalString(formData.get("callMethod")),
    modelVersion: toOptionalString(formData.get("modelVersion")),
    region: toOptionalString(formData.get("region")),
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
  revalidatePath("/admin/prompts");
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
  revalidatePath("/admin/prompts");
}

export async function deleteModelAction(formData: FormData) {
  const id = toInteger(formData.get("id"));
  if (!id) {
    throw new Error("模型 ID 无效");
  }

  const usageCount = await prisma.promptTemplate.count({
    where: { selectedModelId: id },
  });

  if (usageCount > 0) {
    throw new Error("该模型仍被 Prompt 引用，不能删除");
  }

  await prisma.modelConfig.delete({
    where: { id },
  });

  revalidatePath("/admin/models");
  revalidatePath("/admin/prompts");
}
