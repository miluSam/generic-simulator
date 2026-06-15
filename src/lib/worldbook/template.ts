import { z } from "zod";

export const ResourceSchema = z.object({
  currency: z.string().min(1, "资源名称不能为空"),
  amount: z.number().finite(),
  description: z.string().optional(),
});

export const ActorSeedSchema = z.object({
  name: z.string().min(1, "角色名称不能为空"),
  role: z.string().min(1, "角色身份不能为空"),
  biography: z.string().min(1, "角色背景不能为空"),
  relationshipHints: z.array(z.string()).default([]),
  initialResources: z.array(ResourceSchema).default([]),
  tags: z.array(z.string()).default([]),
});

export const WorldRuleSchema = z.object({
  key: z.string().min(1),
  description: z.string().min(1),
  priority: z.enum(["low", "medium", "high"]).default("medium"),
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
    geography: z.array(z.string()).min(1, "至少要有一个地区"),
    factions: z.array(z.string()).default([]),
    rules: z.array(WorldRuleSchema).min(1, "至少要有一条世界规则"),
  }),
  playableActor: ActorSeedSchema,
  supportingActors: z.array(ActorSeedSchema).default([]),
  initialState: z.object({
    location: z.string().min(1),
    task: z.string().min(1),
    resources: z.array(ResourceSchema).default([]),
    flags: z.record(z.string(), z.union([z.string(), z.number(), z.boolean()])).default({}),
  }),
});

export type WorldbookTemplate = z.infer<typeof WorldbookTemplateSchema>;

export function parseWorldbookTemplate(input: unknown): WorldbookTemplate {
  return WorldbookTemplateSchema.parse(input);
}
