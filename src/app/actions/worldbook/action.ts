"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { toInteger, toOptionalString } from "@/lib/utils";
import { ensurePlatformPromptDefaults } from "@/lib/prompt/runtime";
import { generateWorldbookTemplateFromDialogue } from "@/lib/worldbook/dialogue";
import { persistWorldbookSeed } from "@/lib/worldbook/persist";
import { parseWorldbookTemplate } from "@/lib/worldbook/template";
import {
  buildWorldbookSeedFromBrief,
  buildWorldbookSeedFromTemplate,
  parseBriefWorldbookInput,
  parseWorldbookTemplateJson,
} from "@/lib/worldbook/seed";

export async function createWorldbookAction(formData: FormData) {
  const projectId = toInteger(formData.get("projectId"));
  const mode = String(formData.get("mode") ?? "TEXT_BRIEF");

  if (!projectId) {
    throw new Error("项目 ID 无效");
  }

  const project = await prisma.simulationProject.findUnique({
    where: { id: projectId },
    select: { id: true, slug: true },
  });

  if (!project) {
    throw new Error("项目不存在");
  }

  const seed =
    mode === "TEMPLATE_JSON"
      ? buildWorldbookSeedFromTemplate(
          parseWorldbookTemplateJson(String(formData.get("templateJson") ?? "").trim()),
        )
      : buildWorldbookSeedFromBrief(
          parseBriefWorldbookInput({
            worldName: String(formData.get("worldName") ?? "").trim(),
            worldSummary: String(formData.get("worldSummary") ?? "").trim(),
            worldTone: String(formData.get("worldTone") ?? "").trim(),
            worldBackground: String(formData.get("worldBackground") ?? "").trim(),
            currentLocation: String(formData.get("currentLocation") ?? "").trim(),
            currentTask: String(formData.get("currentTask") ?? "").trim(),
            playableActorName: String(formData.get("playableActorName") ?? "").trim(),
            playableActorRole: String(formData.get("playableActorRole") ?? "").trim(),
            playableActorBiography: String(formData.get("playableActorBiography") ?? "").trim(),
            sourceBrief: String(formData.get("sourceBrief") ?? "").trim(),
            genre: toOptionalString(formData.get("genre")) ?? undefined,
            timeScale: toOptionalString(formData.get("timeScale")) ?? undefined,
            geographyText: toOptionalString(formData.get("geographyText")) ?? undefined,
            factionsText: toOptionalString(formData.get("factionsText")) ?? undefined,
            rulesText: toOptionalString(formData.get("rulesText")) ?? undefined,
            actorTagsText: toOptionalString(formData.get("actorTagsText")) ?? undefined,
          }),
        );

  await persistWorldbookSeed(projectId, seed);

  revalidatePath(`/projects/${project.slug}`);
}

export async function generateWorldbookFromDialogueAction(formData: FormData) {
  const projectId = toInteger(formData.get("projectId"));
  const brief = String(formData.get("brief") ?? "").trim();

  if (!projectId) {
    throw new Error("项目 ID 无效");
  }

  if (!brief) {
    throw new Error("请先输入世界观设定");
  }

  const project = await prisma.simulationProject.findUnique({
    where: { id: projectId },
    select: {
      id: true,
      slug: true,
      name: true,
      genre: true,
    },
  });

  if (!project) {
    throw new Error("项目不存在");
  }

  await ensurePlatformPromptDefaults();
  const runtimeResult = await generateWorldbookTemplateFromDialogue({
    projectName: project.name,
    genre: project.genre,
    brief,
  });

  const seed = buildWorldbookSeedFromTemplate(parseWorldbookTemplate(runtimeResult.data));
  const persisted = await persistWorldbookSeed(project.id, seed);

  await prisma.llmCallLog.create({
    data: {
      projectId: project.id,
      worldbookVersionId: persisted.worldbookVersion.id,
      promptKey: runtimeResult.promptKey,
      promptVersion: runtimeResult.promptVersion,
      modelName: runtimeResult.modelName,
      providerName: runtimeResult.providerName,
      prompt: `${runtimeResult.renderedSystemPrompt}\n\n${runtimeResult.renderedUserPrompt}`,
      response: runtimeResult.rawContent,
      inputTokens: runtimeResult.inputTokens,
      outputTokens: runtimeResult.outputTokens,
      latencyMs: runtimeResult.latencyMs,
      errorType: runtimeResult.errorType,
      errorMessage: runtimeResult.errorMessage,
    },
  });

  revalidatePath(`/projects/${project.slug}`);
}
