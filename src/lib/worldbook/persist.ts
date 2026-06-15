import prisma from "@/lib/prisma";
import { createPermanentMemory } from "@/lib/memory/service";
import { indexWorldFactsAsync } from "@/lib/vector/knowledge-service";
import type { WorldbookCreationSeed } from "@/lib/worldbook/seed";

export async function persistWorldbookSeed(projectId: number, seed: WorldbookCreationSeed) {
  const { worldbook, worldbookVersion, playableActor } = await prisma.$transaction(async (tx) => {
    const createdWorldbook = await tx.worldbook.create({
      data: {
        projectId,
        name: seed.worldbook.name,
        sourceType: seed.worldbook.sourceType,
        summary: seed.worldbook.summary,
        rules: seed.worldbook.rules,
        regions: seed.worldbook.regions,
        factions: seed.worldbook.factions,
        economy: seed.worldbook.economy,
        rawDefinition: seed.worldbook.rawDefinition,
      },
    });

    const createdWorldbookVersion = await tx.worldbookVersion.create({
      data: {
        worldbookId: createdWorldbook.id,
        version: 1,
        isPublished: true,
        name: seed.worldbook.name,
        sourceType: seed.worldbook.sourceType,
        sourceTemplateId: null,
        summary: seed.worldbook.summary,
        rules: seed.worldbook.rules,
        regions: seed.worldbook.regions,
        factions: seed.worldbook.factions,
        economy: seed.worldbook.economy,
        rawDefinition: seed.worldbook.rawDefinition,
      },
    });

    await tx.worldbook.update({
      where: { id: createdWorldbook.id },
      data: {
        publishedVersionId: createdWorldbookVersion.id,
      },
    });

    const createdPlayableActor = await tx.actor.create({
      data: {
        projectId,
        worldbookId: createdWorldbook.id,
        name: seed.playableActor.name,
        role: seed.playableActor.role,
        biography: seed.playableActor.biography,
        profile: seed.playableActor.profile,
        resources: seed.playableActor.resources,
        isPlayable: true,
      },
    });

    for (const actor of seed.supportingActors) {
      await tx.actor.create({
        data: {
          projectId,
          worldbookId: createdWorldbook.id,
          name: actor.name,
          role: actor.role,
          biography: actor.biography,
          profile: actor.profile,
          resources: actor.resources,
          isPlayable: false,
        },
      });
    }

    await tx.simulationState.create({
      data: {
        projectId,
        worldbookId: createdWorldbook.id,
        worldbookVersionId: createdWorldbookVersion.id,
        currentScene: seed.initialState.currentScene,
        currentTask: seed.initialState.currentTask,
        currentTime: seed.initialState.currentTime,
        globalState: seed.initialState.globalState,
        resourceState: seed.initialState.resourceState,
      },
    });

    return {
      worldbook: createdWorldbook,
      worldbookVersion: createdWorldbookVersion,
      playableActor: createdPlayableActor,
    };
  });

  await createPermanentMemory({
    projectId,
    actorId: playableActor.id,
    memoryKey: `world-core-${worldbook.id}`,
    title: "世界核心设定",
    content: `${worldbook.name}：${worldbook.summary || "暂无摘要"}`,
  });

  await createPermanentMemory({
    projectId,
    actorId: playableActor.id,
    memoryKey: `playable-actor-${playableActor.id}`,
    title: "主控角色身份",
    content: `${playableActor.name}${playableActor.role ? ` / ${playableActor.role}` : ""}：${playableActor.biography || "暂无背景"}`,
  });

  // Fire-and-forget: 索引世界知识到向量数据库
  indexWorldFactsAsync(projectId, seed);

  return {
    worldbook,
    worldbookVersion,
    playableActor,
  };
}
