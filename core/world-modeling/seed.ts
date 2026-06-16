import { z } from "zod";
import type { JsonValue } from "@core/state-machine/core/json";
import {
  parseWorldbookTemplate,
  type WorldbookTemplate,
} from "@core/world-modeling/template/schema";

const BriefWorldbookSchema = z.object({
  worldName: z.string().min(1, "世界名称不能为空"),
  worldSummary: z.string().min(1, "世界简介不能为空"),
  worldTone: z.string().min(1, "叙事基调不能为空"),
  worldBackground: z.string().min(1, "时代背景不能为空"),
  currentLocation: z.string().min(1, "初始地点不能为空"),
  currentTask: z.string().min(1, "初始任务不能为空"),
  playableActorName: z.string().min(1, "主控角色名称不能为空"),
  playableActorRole: z.string().min(1, "主控角色身份不能为空"),
  playableActorBiography: z.string().min(1, "主控角色背景不能为空"),
  sourceBrief: z.string().min(1, "至少需要一段世界观设定说明"),
  genre: z.string().optional(),
  timeScale: z.string().optional(),
  geographyText: z.string().optional(),
  factionsText: z.string().optional(),
  rulesText: z.string().optional(),
  actorTagsText: z.string().optional(),
});

export type BriefWorldbookInput = z.infer<typeof BriefWorldbookSchema>;

export type WorldbookCreationSeed = {
  worldbook: {
    name: string;
    sourceType: "TEMPLATE_JSON" | "TEXT_BRIEF";
    summary: string;
    rules: JsonValue;
    regions: JsonValue;
    factions: JsonValue;
    economy: JsonValue;
    rawDefinition: JsonValue;
  };
  playableActor: {
    name: string;
    role: string;
    biography: string;
    profile: JsonValue;
    resources: JsonValue;
  };
  supportingActors: Array<{
    name: string;
    role: string;
    biography: string;
    profile: JsonValue;
    resources: JsonValue;
  }>;
  initialState: {
    currentScene: string;
    currentTask: string;
    currentTime: string;
    globalState: JsonValue;
    resourceState: JsonValue;
    initialItems?: JsonValue;
  };
};

export function parseBriefWorldbookInput(input: unknown): BriefWorldbookInput {
  return BriefWorldbookSchema.parse(input);
}

export function parseWorldbookTemplateJson(input: string): WorldbookTemplate {
  let parsed: unknown;

  try {
    parsed = JSON.parse(input);
  } catch {
    throw new Error("模板 JSON 解析失败，请检查格式是否正确");
  }

  return parseWorldbookTemplate(parsed);
}

export function buildWorldbookSeedFromTemplate(template: WorldbookTemplate): WorldbookCreationSeed {
  return {
    worldbook: {
      name: template.world.name,
      sourceType: "TEMPLATE_JSON",
      summary: template.world.summary,
      rules: template.world.rules,
      regions: template.world.geography,
      factions: template.world.factions,
      economy: template.initialState.resources,
      rawDefinition: template,
    },
    playableActor: {
      name: template.playableActor.name,
      role: template.playableActor.role,
      biography: template.playableActor.biography,
      profile: {
        relationshipHints: template.playableActor.relationshipHints ?? [],
        tags: template.playableActor.tags ?? [],
        genre: template.meta.genre ?? null,
        motivation: template.playableActor.motivation ?? null,
        initialStatus: template.playableActor.initialStatus ?? null,
        secrets: template.playableActor.secrets ?? [],
      },
      resources: template.playableActor.initialResources,
    },
    supportingActors: template.supportingActors.map((actor) => ({
      name: actor.name,
      role: actor.role,
      biography: actor.biography,
      profile: {
        relationshipHints: actor.relationshipHints ?? [],
        tags: actor.tags ?? [],
        relationshipWithPlayable: actor.relationshipWithPlayable ?? null,
        agenda: actor.agenda ?? null,
        secrets: actor.secrets ?? [],
        motivation: actor.motivation ?? null,
      },
      resources: actor.initialResources,
    })),
    initialState: {
      currentScene: template.initialState.location,
      currentTask: template.initialState.task,
      currentTime: template.world.timeScale,
      globalState: {
        worldTone: template.world.tone,
        worldBackground: template.world.background,
        flags: template.initialState.flags ?? {},
        coreConflict: template.world.coreConflict ?? null,
        atmosphereDetails: template.world.atmosphereDetails ?? null,
        keyEvents: template.world.keyEvents ?? [],
        worldSecrets: template.world.worldSecrets ?? [],
        taskContext: template.initialState.taskContext ?? null,
      },
      resourceState: template.initialState.resources,
      initialItems: template.initialState.initialItems,
    },
  };
}

export function buildWorldbookSeedFromBrief(input: BriefWorldbookInput): WorldbookCreationSeed {
  const parsed = parseBriefWorldbookInput(input);
  const geography = splitByLineOrComma(parsed.geographyText);
  const factions = splitByLineOrComma(parsed.factionsText);
  const rules = splitByLineOrComma(parsed.rulesText).map((description, index) => ({
    key: `rule_${index + 1}`,
    description,
    priority: "medium" as const,
  }));
  const actorTags = splitByLineOrComma(parsed.actorTagsText);

  return {
    worldbook: {
      name: parsed.worldName,
      sourceType: "TEXT_BRIEF",
      summary: parsed.worldSummary,
      rules,
      regions: geography,
      factions,
      economy: [],
      rawDefinition: {
        sourceBrief: parsed.sourceBrief,
        genre: parsed.genre || null,
        worldTone: parsed.worldTone,
        worldBackground: parsed.worldBackground,
      },
    },
    playableActor: {
      name: parsed.playableActorName,
      role: parsed.playableActorRole,
      biography: parsed.playableActorBiography,
      profile: {
        tags: actorTags,
        sourceBrief: parsed.sourceBrief,
      },
      resources: [],
    },
    supportingActors: [],
    initialState: {
      currentScene: parsed.currentLocation,
      currentTask: parsed.currentTask,
      currentTime: parsed.timeScale || "按场景推进",
      globalState: {
        worldTone: parsed.worldTone,
        worldBackground: parsed.worldBackground,
        sourceBrief: parsed.sourceBrief,
      },
      resourceState: [],
    },
  };
}

function splitByLineOrComma(value?: string) {
  if (!value) {
    return [];
  }

  return value
    .split(/[\n,，]/)
    .map((item) => item.trim())
    .filter(Boolean);
}
