/**
 * Embedding 服务
 *
 * 封装 embedding 模型的发现、调用和 fallback 逻辑。
 * 所有函数在无可用 embedding 模型时静默返回 null / 空数组。
 */

import type { ModelConfig } from "@/generated/prisma";
import prisma from "@/lib/prisma";
import { callOpenAiCompatibleEmbedding } from "@/lib/skill/runtime";
import { EMBEDDING_DIMENSIONS } from "@/lib/vector/db";

export async function getEmbeddingModel(): Promise<ModelConfig | null> {
  return prisma.modelConfig.findFirst({
    where: { modelType: "EMBEDDING", isActive: true },
  });
}

export async function generateEmbedding(text: string): Promise<number[] | null> {
  const model = await getEmbeddingModel();
  if (!model) return null;
  try {
    const embeddings = await callOpenAiCompatibleEmbedding({
      model,
      input: text,
    });
    return embeddings[0] ?? null;
  } catch (error) {
    console.warn("[vector] generateEmbedding failed:", error);
    return null;
  }
}

export async function generateEmbeddings(texts: string[]): Promise<number[][] | null> {
  const model = await getEmbeddingModel();
  if (!model) return null;
  try {
    return await callOpenAiCompatibleEmbedding({ model, input: texts });
  } catch (error) {
    console.warn("[vector] generateEmbeddings failed:", error);
    return null;
  }
}

export async function getEmbeddingDimension(): Promise<number> {
  const model = await getEmbeddingModel();
  if (model) {
    const dim = EMBEDDING_DIMENSIONS[model.name];
    if (dim) return dim;
  }
  return EMBEDDING_DIMENSIONS.default;
}