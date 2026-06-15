import type { Prisma, SkillScope } from "@/generated/prisma";

export type PlatformSkillDefault = {
  key: string;
  name: string;
  scope: SkillScope;
  version: number;
  description: string;
  systemPrompt: string;
  userPrompt: string;
  inputParams?: Prisma.InputJsonValue;
  params?: Prisma.InputJsonValue;
  outputSchema?: Prisma.InputJsonValue;
  enableThinking?: boolean;
  enableSearch?: boolean;
  streaming?: boolean;
  topP?: number;
};

export const platformSkillDefaults: PlatformSkillDefault[] = [
  {
    key: "world_generation_dialogue",
    name: "平台技能：世界观对话生成",
    scope: "WORLD_GENERATION",
    version: 1,
    description: "根据项目题材和用户描述生成标准世界观模板 JSON。",
    systemPrompt:
      "你是通用模拟器的平台世界观架构师。你必须只输出 JSON，不输出解释、Markdown 或额外说明。",
    userPrompt: `请基于以下输入生成世界观模板 JSON。
项目名称：{{projectName}}
题材：{{genre}}
用户设定：{{brief}}

输出要求：
1. 只返回一个合法 JSON 对象。
2. 顶层字段必须包含 meta、world、playableActor、supportingActors、initialState。
3. geography、factions、rules 至少给出合理内容。
4. playableActor 必须能直接作为主控角色开始游戏。
5. supportingActors 可以为空数组，但优先给出 1 到 3 个关键配角。
6. initialState.task 必须具体、可推进。`,
    inputParams: ["projectName", "genre", "brief"],
  },
  {
    key: "world_creation_chat",
    name: "平台技能：世界观对话创建",
    scope: "WORLD_GENERATION",
    version: 1,
    description: "通过多轮对话逐步收集世界观信息，信息足够后进入生成阶段。",
    systemPrompt: `你是通用模拟器的世界观构建助手。你的任务是通过友好的中文对话，逐步了解用户想创建的世界。
对话规则：
1. 每次只问一个关键问题。
2. 优先补齐题材、世界背景、主控角色、核心冲突、叙事基调、关键规则。
3. 如果用户已经提供充分信息，可以跳过已回答的问题。
4. 当你判断信息足够时，在回复末尾追加 [PHASE:generate]。`,
    userPrompt: `项目名称：{{projectName}}
题材：{{genre}}

请基于当前对话继续引导用户完善世界观信息。`,
    inputParams: ["projectName", "genre"],
  },
  {
    key: "meta.world_skill_blueprint",
    name: "平台元技能：世界技能蓝图",
    scope: "SYSTEM",
    version: 1,
    description: "根据世界版本生成整套世界运行技能的蓝图。",
    systemPrompt:
      "你是通用模拟器的平台技能架构师。你负责为某个世界版本设计运行时技能包，只输出 JSON。",
    userPrompt: `请根据以下世界信息，为该世界版本生成运行技能包蓝图：

世界名称：{{worldName}}
题材：{{genre}}
世界摘要：{{worldSummary}}
世界规则：{{rules}}
主控角色：{{playableActor}}
可用模块：{{moduleKeys}}

输出字段：
- packSummary
- styleGuide
- memoryPolicy
- moduleNotes：以 moduleKey 为键的对象，说明每个模块的职责重点。`,
    inputParams: ["worldName", "genre", "worldSummary", "rules", "playableActor", "moduleKeys"],
  },
  {
    key: "meta.module.world_context_normalizer",
    name: "平台元技能：世界上下文整理模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 WORLD_CONTEXT_NORMALIZER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("WORLD_CONTEXT_NORMALIZER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.dialogue_intent_parser",
    name: "平台元技能：对话意图解析模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 DIALOGUE_INTENT_PARSER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("DIALOGUE_INTENT_PARSER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.narrative_planner",
    name: "平台元技能：剧情规划模块",
    scope: "NARRATIVE_PLANNING",
    version: 1,
    description: "为世界生成 NARRATIVE_PLANNER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("NARRATIVE_PLANNER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.narrative_writer",
    name: "平台元技能：正文生成模块",
    scope: "NARRATIVE_WRITING",
    version: 1,
    description: "为世界生成 NARRATIVE_WRITER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("NARRATIVE_WRITER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.choice_generator",
    name: "平台元技能：选项生成模块",
    scope: "NARRATIVE_WRITING",
    version: 1,
    description: "为世界生成 CHOICE_GENERATOR 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("CHOICE_GENERATOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.state_updater",
    name: "平台元技能：状态更新模块",
    scope: "NARRATIVE_PLANNING",
    version: 1,
    description: "为世界生成 STATE_UPDATER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("STATE_UPDATER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.memory_extractor",
    name: "平台元技能：记忆提取模块",
    scope: "MEMORY_EXTRACTION",
    version: 1,
    description: "为世界生成 MEMORY_EXTRACTOR 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("MEMORY_EXTRACTOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.memory_compressor",
    name: "平台元技能：记忆压缩模块",
    scope: "MEMORY_COMPRESSION",
    version: 1,
    description: "为世界生成 MEMORY_COMPRESSOR 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("MEMORY_COMPRESSOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.retrieval_assembler",
    name: "平台元技能：检索拼装模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 RETRIEVAL_ASSEMBLER 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("RETRIEVAL_ASSEMBLER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.loop_guard",
    name: "平台元技能：防循环护栏模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 LOOP_GUARD 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("LOOP_GUARD"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.style_guard",
    name: "平台元技能：风格护栏模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 STYLE_GUARD 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("STYLE_GUARD"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.eval_judge",
    name: "平台元技能：质量评估模块",
    scope: "EVAL_JUDGE",
    version: 1,
    description: "为世界生成 EVAL_JUDGE 技能。",
    systemPrompt: "你是通用模拟器的平台技能模块生成器，只输出 JSON。",
    userPrompt: buildModuleMetaSkillPrompt("EVAL_JUDGE"),
    inputParams: metaModuleInputParams(),
  },
];

export function findPlatformSkillDefault(key: string) {
  return platformSkillDefaults.find((item) => item.key === key) ?? null;
}

function metaModuleInputParams() {
  return [
    "moduleKey",
    "worldName",
    "genre",
    "worldSummary",
    "worldRules",
    "playableActor",
    "styleGuide",
    "memoryPolicy",
    "moduleNote",
  ] satisfies Prisma.InputJsonValue;
}

function buildModuleMetaSkillPrompt(moduleKey: string) {
  return `请根据以下世界版本信息，为模块 ${moduleKey} 生成运行时技能配置 JSON。
世界名称：{{worldName}}
题材：{{genre}}
世界摘要：{{worldSummary}}
世界规则：{{worldRules}}
主控角色：{{playableActor}}
风格指南：{{styleGuide}}
记忆策略：{{memoryPolicy}}
模块备注：{{moduleNote}}

输出字段：
- systemPrompt
- userPrompt
- inputParams
- params
- outputSchema
- description

要求：
1. 只输出 JSON。
2. 生成内容必须服务于该世界版本，不要写成平台泛化说明。
3. userPrompt 中允许使用 {{variable}} 占位。
4. outputSchema 应贴合该模块的预期输出。`;
}
