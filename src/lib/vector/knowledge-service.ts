/**
 * 世界知识向量服务
 *
 * 在世界创建时将世界设定、角色、规则等关键信息向量化索引，
 * 支持后续叙事中通过语义搜索检索相关世界知识。
 */

import { ensureTable, insertVectors, searchSimilar, deleteFromTable } from "@/lib/vector/db";
import { generateEmbedding, getEmbeddingDimension } from "@/lib/vector/embedding";
import type { WorldbookCreationSeed } from "@/lib/worldbook/seed";

function getKnowledgeTableName(projectId: number): string {
  return `world_knowledge_${projectId}`;
}

export async function indexWorldFacts(
  projectId: number,
  facts: Array<{
    id: string;
    text: string;
    category: "world" | "character" | "rule" | "geography" | "faction";
  }>,
): Promise<{ success: number; skipped: number }> {
  const dimension = await getEmbeddingDimension();
  const table = await ensureTable(
    getKnowledgeTableName(projectId),
    new Array(dimension).fill(0),
  );

  let success = 0;
  let skipped = 0;

  for (const fact of facts) {
    const embedding = await generateEmbedding(fact.text);
    if (!embedding) {
      skipped++;
      continue;
    }

    await deleteFromTable(table, `id = "${fact.id}"`).catch(() => {});
    await insertVectors(table, [
      {
        vector: embedding,
        id: fact.id,
        text: fact.text,
        category: fact.category,
        projectId,
      },
    ]);
    success++;
  }

  return { success, skipped };
}

export async function searchSimilarKnowledge(
  projectId: number,
  query: string,
  limit = 10,
): Promise<Array<{ factId: string; text: string; category: string; score: number }>> {
  try {
    const embedding = await generateEmbedding(query);
    if (!embedding) return [];

    const table = await ensureTable(
      getKnowledgeTableName(projectId),
      new Array(embedding.length).fill(0),
    );

    const results = await searchSimilar(table, embedding, limit);
    return results.map((r) => ({
      factId: r.id as string,
      text: r.text as string,
      category: r.category as string,
      score: r._distance as number,
    }));
  } catch (error) {
    console.warn("[vector] searchSimilarKnowledge failed:", error);
    return [];
  }
}

export function extractWorldFactsFromSeed(seed: WorldbookCreationSeed): Array<{
  id: string;
  text: string;
  category: "world" | "character" | "rule" | "geography" | "faction";
}> {
  const facts: ReturnType<typeof extractWorldFactsFromSeed> = [];

  // 世界名称和简介
  facts.push({
    id: "world-name",
    text: `世界名称：${seed.worldbook.name}`,
    category: "world",
  });
  facts.push({
    id: "world-summary",
    text: `世界简介：${seed.worldbook.summary}`,
    category: "world",
  });

  // 从 rawDefinition 提取更多世界信息
  const raw = seed.worldbook.rawDefinition as Record<string, unknown>;
  if (raw && typeof raw === "object") {
    if (typeof raw.worldTone === "string") {
      facts.push({
        id: "world-tone",
        text: `叙事基调：${raw.worldTone}`,
        category: "world",
      });
    }
    if (typeof raw.worldBackground === "string") {
      facts.push({
        id: "world-background",
        text: `时代背景：${raw.worldBackground}`,
        category: "world",
      });
    }
  }

  // 地区
  const regions = Array.isArray(seed.worldbook.regions) ? seed.worldbook.regions : [];
  regions.forEach((region, i) => {
    if (typeof region === "string") {
      facts.push({
        id: `geo-${i}`,
        text: `地区：${region}`,
        category: "geography",
      });
    }
  });

  // 势力
  const factions = Array.isArray(seed.worldbook.factions) ? seed.worldbook.factions : [];
  factions.forEach((faction, i) => {
    if (typeof faction === "string") {
      facts.push({
        id: `faction-${i}`,
        text: `势力：${faction}`,
        category: "faction",
      });
    }
  });

  // 规则
  const rules = Array.isArray(seed.worldbook.rules) ? seed.worldbook.rules : [];
  rules.forEach((rule, i) => {
    if (typeof rule === "object" && rule !== null) {
      const r = rule as { key?: string; description?: string };
      facts.push({
        id: `rule-${i}`,
        text: `世界规则：${r.key || ""} - ${r.description || ""}`,
        category: "rule",
      });
    }
  });

  // 主控角色
  facts.push({
    id: "playable-actor",
    text: `主控角色：${seed.playableActor.name}${seed.playableActor.role ? `，身份：${seed.playableActor.role}` : ""}${seed.playableActor.biography ? `，背景：${seed.playableActor.biography}` : ""}`,
    category: "character",
  });

  // 配角
  seed.supportingActors.forEach((actor, i) => {
    facts.push({
      id: `supporting-${i}`,
      text: `配角：${actor.name}${actor.role ? `，身份：${actor.role}` : ""}`,
      category: "character",
    });
  });

  return facts;
}

/** Fire-and-forget：异步索引世界知识 */
export function indexWorldFactsAsync(projectId: number, seed: WorldbookCreationSeed): void {
  setImmediate(async () => {
    try {
      const facts = extractWorldFactsFromSeed(seed);
      const result = await indexWorldFacts(projectId, facts);
      console.log(
        `[vector] Indexed ${result.success} world facts for project ${projectId}${result.skipped > 0 ? ` (${result.skipped} skipped)` : ""}`,
      );
    } catch (error) {
      console.warn(`[vector] Failed to index world facts for project ${projectId}:`, error);
    }
  });
}