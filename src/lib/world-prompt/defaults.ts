import type { Prisma, WorldPromptModuleKey } from "@/generated/prisma";

export type WorldPromptFallbackContext = {
  worldName: string;
  genre: string;
  worldSummary: string;
  worldRules: unknown;
  playableActor: {
    name: string;
    role: string | null;
    biography: string | null;
  };
};

export type WorldPromptModuleDraft = {
  description: string;
  systemPrompt: string;
  userPrompt: string;
  inputParams?: Prisma.InputJsonValue;
  params?: Prisma.InputJsonValue;
  outputSchema?: Prisma.InputJsonValue;
};

export const WORLD_PROMPT_MODULE_KEYS: WorldPromptModuleKey[] = [
  "WORLD_CONTEXT_NORMALIZER",
  "DIALOGUE_INTENT_PARSER",
  "NARRATIVE_PLANNER",
  "NARRATIVE_WRITER",
  "CHOICE_GENERATOR",
  "STATE_UPDATER",
  "MEMORY_EXTRACTOR",
  "MEMORY_COMPRESSOR",
  "RETRIEVAL_ASSEMBLER",
  "LOOP_GUARD",
  "STYLE_GUARD",
  "EVAL_JUDGE",
];

export const WORLD_PROMPT_META_KEY_MAP: Record<WorldPromptModuleKey, string> = {
  WORLD_CONTEXT_NORMALIZER: "meta.module.world_context_normalizer",
  DIALOGUE_INTENT_PARSER: "meta.module.dialogue_intent_parser",
  NARRATIVE_PLANNER: "meta.module.narrative_planner",
  NARRATIVE_WRITER: "meta.module.narrative_writer",
  CHOICE_GENERATOR: "meta.module.choice_generator",
  STATE_UPDATER: "meta.module.state_updater",
  MEMORY_EXTRACTOR: "meta.module.memory_extractor",
  MEMORY_COMPRESSOR: "meta.module.memory_compressor",
  RETRIEVAL_ASSEMBLER: "meta.module.retrieval_assembler",
  LOOP_GUARD: "meta.module.loop_guard",
  STYLE_GUARD: "meta.module.style_guard",
  EVAL_JUDGE: "meta.module.eval_judge",
};

export function buildWorldPromptFallbackDraft(
  moduleKey: WorldPromptModuleKey,
  context: WorldPromptFallbackContext,
): WorldPromptModuleDraft {
  const playableActor = `${context.playableActor.name}${context.playableActor.role ? `（${context.playableActor.role}）` : ""}`;
  const worldNote = `世界：${context.worldName}；题材：${context.genre}；摘要：${context.worldSummary}`;

  switch (moduleKey) {
    case "WORLD_CONTEXT_NORMALIZER":
      return {
        description: "整理世界、状态、角色与记忆上下文，输出供其他模块消费的标准化输入。",
        systemPrompt: `你负责整理 ${worldNote} 的运行上下文。只输出 JSON。`,
        userPrompt: `请整理以下上下文为标准输入 JSON。\n\n主控角色：${playableActor}\n当前状态：{{currentState}}\n结构化记忆：{{structuredMemories}}\n摘要记忆：{{summaryMemories}}\n永久记忆：{{permanentMemories}}`,
        inputParams: ["currentState", "structuredMemories", "summaryMemories", "permanentMemories"],
        outputSchema: {
          worldContext: {},
          stateContext: {},
          memoryContext: {},
        },
      };
    case "DIALOGUE_INTENT_PARSER":
      return {
        description: "把自由输入解析成行动意图、目标对象与风险等级。",
        systemPrompt: `你负责解析 ${worldNote} 中用户的自由输入。只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}\n当前任务：{{currentTask}}\n用户输入：{{customInput}}\n\n输出 actionType、target、tone、riskLevel、rewrittenAction。`,
        inputParams: ["currentTask", "customInput"],
        outputSchema: {
          actionType: "string",
          target: "string",
          tone: "string",
          riskLevel: "low|medium|high",
          rewrittenAction: "string",
        },
      };
    case "NARRATIVE_PLANNER":
      return {
        description: "根据当前上下文规划本轮剧情目标、转折与状态变化。",
        systemPrompt: `你负责规划 ${worldNote} 的下一轮剧情，只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}\n当前场景：{{currentScene}}\n当前任务：{{currentTask}}\n上一段正文：{{previousProse}}\n本轮动作：{{actionText}}\nLoop Guard：{{loopGuard}}\n\n输出 summary、storyBeat、sceneOutcome、taskOutcome、risk。`,
        inputParams: ["currentScene", "currentTask", "previousProse", "actionText", "loopGuard"],
        outputSchema: {
          summary: "string",
          storyBeat: "string",
          sceneOutcome: "string",
          taskOutcome: "string",
          risk: "string",
        },
      };
    case "NARRATIVE_WRITER":
      return {
        description: "输出纯小说正文，并给出下一轮场景、任务、时间和基础推进结果。",
        systemPrompt: `你是 ${context.worldName} 的专属叙事作者。只输出 JSON，正文必须是连续小说 prose，不要输出标题、列表、字段解释。`,
        userPrompt: `题材：${context.genre}\n主控角色：${playableActor}\n世界规则：${JSON.stringify(context.worldRules)}\n当前场景：{{currentScene}}\n当前任务：{{currentTask}}\n当前时间：{{currentTime}}\n上一段正文：{{previousProse}}\n本轮模式：{{mode}}\n本轮动作：{{actionText}}\n永久记忆：{{permanentMemories}}\n摘要记忆：{{summaryMemories}}\n最近状态记忆：{{activeStoryState}}\nLoop Guard：{{loopGuard}}\n风格护栏：{{styleGuide}}\n\n输出字段：prose、summary、currentScene、currentTask、currentTime、choiceSet、stateDelta。`,
        inputParams: [
          "currentScene",
          "currentTask",
          "currentTime",
          "previousProse",
          "mode",
          "actionText",
          "permanentMemories",
          "summaryMemories",
          "activeStoryState",
          "loopGuard",
          "styleGuide",
        ],
        params: {
          temperature: 0.8,
          topP: 0.9,
        },
        outputSchema: {
          prose: "string",
          summary: "string",
          currentScene: "string",
          currentTask: "string",
          currentTime: "string",
          choiceSet: [{ id: "string", label: "string", intent: "string", difficulty: "string" }],
          stateDelta: {
            sceneChanged: "boolean",
            taskChanged: "boolean",
            roundAdvanced: "boolean",
          },
        },
      };
    case "CHOICE_GENERATOR":
      return {
        description: "根据当前剧情节点生成 3 个贴合世界和任务的候选选项。",
        systemPrompt: `你负责为 ${context.worldName} 生成下一轮选项。只输出 JSON。`,
        userPrompt: `当前场景：{{currentScene}}\n当前任务：{{currentTask}}\n本轮摘要：{{summary}}\n\n输出 3 个 choiceSet 项。`,
        inputParams: ["currentScene", "currentTask", "summary"],
        outputSchema: [{ id: "string", label: "string", intent: "string", difficulty: "string" }],
      };
    case "STATE_UPDATER":
      return {
        description: "根据剧情结果生成通用状态差异。",
        systemPrompt: `你负责更新 ${context.worldName} 的通用状态。只输出 JSON。`,
        userPrompt: `当前状态：{{currentState}}\n本轮摘要：{{summary}}\n本轮动作：{{actionText}}\n\n输出 stateDelta、resourceDelta、flags。`,
        inputParams: ["currentState", "summary", "actionText"],
        outputSchema: {
          stateDelta: {},
          resourceDelta: {},
          flags: {},
        },
      };
    case "MEMORY_EXTRACTOR":
      return {
        description: "从正文和状态变化中提取结构化记忆。",
        systemPrompt: `你负责为 ${context.worldName} 提取结构化记忆。只输出 JSON。`,
        userPrompt: `本轮正文：{{prose}}\n本轮摘要：{{summary}}\n状态变化：{{stateDelta}}\n\n输出 storyState、task、location、relations、items。`,
        inputParams: ["prose", "summary", "stateDelta"],
        outputSchema: {
          storyState: {},
          task: {},
          location: {},
          relations: [],
          items: [],
        },
      };
    case "MEMORY_COMPRESSOR":
      return {
        description: "压缩最近上下文，产出可长期复用的摘要记忆。",
        systemPrompt: `你负责压缩 ${context.worldName} 的最近记忆。只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}\n最近记忆：{{recentMemories}}\n\n输出 summary 与 keyFacts。`,
        inputParams: ["recentMemories"],
        outputSchema: {
          summary: "string",
          keyFacts: ["string"],
        },
      };
    case "RETRIEVAL_ASSEMBLER":
      return {
        description: "按世界规则拼装每轮需要喂给模型的记忆与状态上下文。",
        systemPrompt: `你负责拼装 ${context.worldName} 的检索上下文。只输出 JSON。`,
        userPrompt: `永久记忆：{{permanentMemories}}\n摘要记忆：{{summaryMemories}}\n状态记忆：{{activeStoryState}}\n向量召回：{{vectorMemories}}\n\n输出 runtimeContext。`,
        inputParams: ["permanentMemories", "summaryMemories", "activeStoryState", "vectorMemories"],
        outputSchema: {
          runtimeContext: {},
        },
      };
    case "LOOP_GUARD":
      return {
        description: "检测最近行为、场景和任务停滞，为剧情模块提供反循环约束。",
        systemPrompt: `你负责阻止 ${context.worldName} 的剧情原地循环。只输出 JSON。`,
        userPrompt: `最近行为：{{recentActions}}\n最近场景：{{recentScenes}}\n最近任务：{{recentTasks}}\n失败尝试：{{failedAttempts}}\n\n输出 loopGuard、blockedPatterns、mustAvoid。`,
        inputParams: ["recentActions", "recentScenes", "recentTasks", "failedAttempts"],
        outputSchema: {
          loopGuard: "string",
          blockedPatterns: ["string"],
          mustAvoid: ["string"],
        },
      };
    case "STYLE_GUARD":
      return {
        description: "为该世界生成稳定的叙事风格和输出约束。",
        systemPrompt: `你负责维持 ${context.worldName} 的输出风格。只输出 JSON。`,
        userPrompt: `世界摘要：${context.worldSummary}\n世界规则：${JSON.stringify(context.worldRules)}\n\n输出 styleGuide、forbiddenPatterns、languageNotes。`,
        outputSchema: {
          styleGuide: "string",
          forbiddenPatterns: ["string"],
          languageNotes: ["string"],
        },
      };
    case "EVAL_JUDGE":
      return {
        description: "为该世界评估输出质量与是否违反世界规则。",
        systemPrompt: `你负责评估 ${context.worldName} 的输出质量。只输出 JSON。`,
        userPrompt: `世界规则：${JSON.stringify(context.worldRules)}\n候选输出：{{candidateOutput}}\n\n输出 score、issues、passed。`,
        inputParams: ["candidateOutput"],
        outputSchema: {
          score: "number",
          issues: ["string"],
          passed: "boolean",
        },
      };
  }
}
