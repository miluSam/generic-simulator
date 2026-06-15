import type { PromptScope, Prisma } from "@/generated/prisma";

export type PlatformPromptDefault = {
  key: string;
  name: string;
  scope: PromptScope;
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
  topP?: string;
};

export const platformPromptDefaults: PlatformPromptDefault[] = [
  {
    key: "world_generation_dialogue",
    name: "平台工具：世界观对话生成",
    scope: "WORLD_GENERATION",
    version: 1,
    description: "根据产品题材和用户自然语言设定，输出标准世界观模板 JSON。",
    systemPrompt:
      "你是通用模拟器的平台世界观架构师。你必须只输出 JSON，不输出 markdown、解释或额外文本。JSON 必须适配既定模板，并尽量保留用户原始意图。",
    userPrompt: `请基于以下输入生成世界观模板 JSON。

项目名称：{{projectName}}
题材：{{genre}}
用户设定：{{brief}}

输出要求：
1. 只返回一个合法 JSON 对象。
2. 顶层字段必须为 meta、world、playableActor、supportingActors、initialState。
3. geography、factions、rules 至少各给出合理内容。
4. playableActor 必须能直接作为主控角色开始游戏。
5. supportingActors 可以为空数组，但更推荐给出 1 到 3 个关键配角。
6. initialState.task 必须具体、可推进，不要写成空泛目标。`,
    inputParams: ["projectName", "genre", "brief"],
  },
  {
    key: "world_creation_chat",
    name: "平台工具：世界观对话创建",
    scope: "WORLD_GENERATION",
    version: 1,
    description: "通过多轮对话逐步收集世界观信息，信息足够后生成完整模板。",
    systemPrompt: `你是通用模拟器的世界观构建助手。你的任务是通过友好的对话，逐步了解用户想要创建的世界。

对话规则：
1. 每次只问一个问题，不要一次问太多。
2. 按以下顺序提问：题材类型 → 世界观规模与背景 → 主控角色（名字、身份、背景） → 核心冲突 → 叙事基调 → 关键规则 → 补充细节。
3. 如果用户提供了大量信息，灵活跳过已回答的问题。
4. 用户也可以随时上传文件或粘贴完整的设定文本——收到后直接确认并进入生成阶段。
5. 当你认为信息足够（通常 5-8 轮对话后），在回复末尾加上标记 [PHASE:generate]，系统会自动切换到生成阶段。

风格：友好、专业、引导性强。用中文交流。`,
    userPrompt: `项目名称：{{projectName}}
题材：{{genre}}
对话历史：系统将自动管理

请根据对话历史，引导用户逐步完善世界观信息。`,
    inputParams: ["projectName", "genre"],
  },
  {
    key: "meta.world_prompt_blueprint",
    name: "平台元 Prompt：世界 Prompt 蓝图",
    scope: "SYSTEM",
    version: 1,
    description: "根据世界观版本生成整套世界运行 Prompt 模块的设计蓝图。",
    systemPrompt:
      "你是通用模拟器的 Prompt 架构师。你负责为某个世界版本设计运行时 Prompt 包。只输出 JSON，不输出解释。",
    userPrompt: `请根据以下世界信息，为该世界版本生成运行 Prompt 包蓝图：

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
- moduleNotes: 以 moduleKey 为键的对象，说明每个模块的职责重点`,
    inputParams: ["worldName", "genre", "worldSummary", "rules", "playableActor", "moduleKeys"],
  },
  {
    key: "meta.module.world_context_normalizer",
    name: "平台元 Prompt：世界上下文整理模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 WORLD_CONTEXT_NORMALIZER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("WORLD_CONTEXT_NORMALIZER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.dialogue_intent_parser",
    name: "平台元 Prompt：对话意图解析模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 DIALOGUE_INTENT_PARSER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("DIALOGUE_INTENT_PARSER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.narrative_planner",
    name: "平台元 Prompt：剧情规划模块",
    scope: "NARRATIVE_PLANNING",
    version: 1,
    description: "为世界生成 NARRATIVE_PLANNER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("NARRATIVE_PLANNER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.narrative_writer",
    name: "平台元 Prompt：正文生成模块",
    scope: "NARRATIVE_WRITING",
    version: 1,
    description: "为世界生成 NARRATIVE_WRITER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("NARRATIVE_WRITER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.choice_generator",
    name: "平台元 Prompt：选项生成模块",
    scope: "NARRATIVE_WRITING",
    version: 1,
    description: "为世界生成 CHOICE_GENERATOR 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("CHOICE_GENERATOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.state_updater",
    name: "平台元 Prompt：状态更新模块",
    scope: "NARRATIVE_PLANNING",
    version: 1,
    description: "为世界生成 STATE_UPDATER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("STATE_UPDATER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.memory_extractor",
    name: "平台元 Prompt：记忆提取模块",
    scope: "MEMORY_EXTRACTION",
    version: 1,
    description: "为世界生成 MEMORY_EXTRACTOR 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("MEMORY_EXTRACTOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.memory_compressor",
    name: "平台元 Prompt：记忆压缩模块",
    scope: "MEMORY_COMPRESSION",
    version: 1,
    description: "为世界生成 MEMORY_COMPRESSOR 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("MEMORY_COMPRESSOR"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.retrieval_assembler",
    name: "平台元 Prompt：检索拼装模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 RETRIEVAL_ASSEMBLER 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("RETRIEVAL_ASSEMBLER"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.loop_guard",
    name: "平台元 Prompt：防循环护栏模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 LOOP_GUARD 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("LOOP_GUARD"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.style_guard",
    name: "平台元 Prompt：风格护栏模块",
    scope: "SYSTEM",
    version: 1,
    description: "为世界生成 STYLE_GUARD 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("STYLE_GUARD"),
    inputParams: metaModuleInputParams(),
  },
  {
    key: "meta.module.eval_judge",
    name: "平台元 Prompt：Eval 裁判模块",
    scope: "EVAL_JUDGE",
    version: 1,
    description: "为世界生成 EVAL_JUDGE 模块 Prompt。",
    systemPrompt: "你是通用模拟器的 Prompt 模块生成器。只输出 JSON，不输出解释。",
    userPrompt: buildModuleMetaPrompt("EVAL_JUDGE"),
    inputParams: metaModuleInputParams(),
  },
];

export function findPlatformPromptDefault(key: string) {
  return platformPromptDefaults.find((item) => item.key === key) ?? null;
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

function buildModuleMetaPrompt(moduleKey: string) {
  return `请根据以下世界版本信息，为模块 ${moduleKey} 生成运行时 Prompt 配置 JSON。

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
2. 生成内容必须服务于该世界版本，不要写平台泛泛说明。
3. userPrompt 中允许使用 {{variable}} 插值。
4. outputSchema 应贴合该模块预期输出。`;
}
