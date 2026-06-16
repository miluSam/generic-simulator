import { z } from "zod";

export const ResourceSchema = z.object({
  currency: z.string().min(1, "资源名称不能为空"),
  amount: z.number().finite(),
  description: z.string().optional(),
});

export const CoreConflictSchema = z.object({
  description: z.string().min(1, "核心冲突描述不能为空"),
  history: z.string().min(1, "冲突历史背景不能为空"),
  stakes: z.string().min(1, "冲突代价不能为空"),
  keyFactions: z.array(z.string()).default([]),
});

export const ActorMotivationSchema = z.object({
  primaryGoal: z.string().min(1, "主要目标不能为空"),
  hiddenGoals: z.array(z.string()).default([]),
  fears: z.array(z.string()).default([]),
  values: z.array(z.string()).default([]),
});

export const ActorSeedSchema = z.object({
  name: z.string().min(1, "角色名称不能为空"),
  role: z.string().min(1, "角色身份不能为空"),
  biography: z.string().min(1, "角色背景不能为空"),
  relationshipHints: z.array(z.string()).default([]),
  initialResources: z.array(ResourceSchema).default([]),
  tags: z.array(z.string()).default([]),
  motivation: ActorMotivationSchema.optional(),
  relationshipWithPlayable: z.string().optional(),
  agenda: z.string().optional(),
  secrets: z.array(z.string()).default([]),
  initialStatus: z
    .object({
      health: z.string().default("正常"),
      mood: z.string().default("平静"),
      condition: z.array(z.string()).default([]),
    })
    .optional(),
});

export const WorldRuleSchema = z.object({
  key: z.string().min(1),
  description: z.string().min(1),
  priority: z.enum(["low", "medium", "high"]).default("medium"),
});

export const FactionDetailSchema = z.object({
  name: z.string().min(1),
  type: z.enum(["ally", "enemy", "neutral", "ambiguous"]).default("neutral"),
  description: z.string().min(1),
  agenda: z.string().optional(),
  keyMembers: z.array(z.string()).default([]),
  resources: z.string().optional(),
  relationToPlayable: z.string().optional(),
});

export const RegionDetailSchema = z.object({
  name: z.string().min(1),
  type: z.enum(["safe", "dangerous", "neutral", "restricted"]).default("neutral"),
  description: z.string().optional(),
  atmosphere: z.string().optional(),
  notableFeatures: z.array(z.string()).default([]),
});

export const WorldbookTemplateSchema = z.object({
  meta: z.object({
    templateVersion: z.string().min(1),
    genre: z.string().min(1),
    language: z.string().default("zh-CN"),
  }),
  world: z.object({
    name: z.string().min(1, "世界名称不能为空"),
    summary: z.string().min(1, "世界简介不能为空"),
    tone: z.string().min(1, "叙事基调不能为空"),
    background: z.string().min(1, "时代背景不能为空"),
    timeScale: z.string().min(1, "时间尺度不能为空"),
    geography: z.array(z.union([z.string(), RegionDetailSchema])).min(1, "至少要有一个地区"),
    factions: z.array(z.union([z.string(), FactionDetailSchema])).default([]),
    rules: z.array(WorldRuleSchema).min(1, "至少要有一条世界规则"),
    coreConflict: CoreConflictSchema.optional(),
    atmosphereDetails: z.string().optional(),
    keyEvents: z.array(z.string()).default([]),
    worldSecrets: z.array(z.string()).default([]),
  }),
  playableActor: ActorSeedSchema,
  supportingActors: z.array(ActorSeedSchema).default([]),
  initialState: z.object({
    location: z.string().min(1),
    task: z.string().min(1),
    taskContext: z.string().optional(),
    resources: z.array(ResourceSchema).default([]),
    initialItems: z
      .array(
        z.object({
          name: z.string().min(1),
          quantity: z.number().default(1),
          description: z.string().optional(),
          category: z.string().optional(),
        }),
      )
      .default([]),
    flags: z.record(z.string(), z.union([z.string(), z.number(), z.boolean()])).default({}),
  }),
});

export type WorldbookTemplate = z.infer<typeof WorldbookTemplateSchema>;
export type CoreConflict = z.infer<typeof CoreConflictSchema>;
export type ActorMotivation = z.infer<typeof ActorMotivationSchema>;
export type FactionDetail = z.infer<typeof FactionDetailSchema>;
export type RegionDetail = z.infer<typeof RegionDetailSchema>;

export function parseWorldbookTemplate(input: unknown): WorldbookTemplate {
  return WorldbookTemplateSchema.parse(input);
}
