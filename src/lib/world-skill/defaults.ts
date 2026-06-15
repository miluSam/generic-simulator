import type { Prisma, WorldSkillModuleKey } from "@/generated/prisma";

export type WorldSkillFallbackContext = {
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

export type WorldSkillModuleDraft = {
  description: string;
  systemPrompt: string;
  userPrompt: string;
  inputParams?: Prisma.InputJsonValue;
  params?: Prisma.InputJsonValue;
  outputSchema?: Prisma.InputJsonValue;
};

export const WORLD_SKILL_MODULE_KEYS: WorldSkillModuleKey[] = [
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

export const WORLD_SKILL_META_KEY_MAP: Record<WorldSkillModuleKey, string> = {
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

export function buildWorldSkillFallbackDraft(
  moduleKey: WorldSkillModuleKey,
  context: WorldSkillFallbackContext,
): WorldSkillModuleDraft {
  const playableActor = context.playableActor.name || "主控角色";
  const worldNote = `${context.worldName}（${context.genre}）`;

  switch (moduleKey) {
    case "WORLD_CONTEXT_NORMALIZER":
      return {
        description: "整理运行时上下文，供后续叙事技能消费。",
        systemPrompt: `你负责整理 ${worldNote} 的运行上下文，只输出 JSON。`,
        userPrompt: `请整理以下上下文为标准输入 JSON。

主控角色：${playableActor}
当前状态：{{currentState}}
结构化记忆：{{structuredMemories}}
摘要记忆：{{summaryMemories}}
永久记忆：{{permanentMemories}}`,
      };
    case "DIALOGUE_INTENT_PARSER":
      return {
        description: "解析玩家自由输入的意图与风险。",
        systemPrompt: `你负责解析 ${worldNote} 中用户的自由输入，只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}
当前任务：{{currentTask}}
用户输入：{{customInput}}

输出 actionType、target、tone、riskLevel、rewrittenAction。`,
      };
    case "NARRATIVE_PLANNER":
      return {
        description: "规划下一轮剧情推进重点。",
        systemPrompt: `你负责规划 ${worldNote} 的下一轮剧情，只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}
当前场景：{{currentScene}}
当前任务：{{currentTask}}
上一段正文：{{previousProse}}
本轮动作：{{actionText}}
Loop Guard：{{loopGuard}}

输出 summary、storyBeat、sceneOutcome、taskOutcome、risk。`,
      };
    case "NARRATIVE_WRITER":
      return {
        description: "生成连续小说风格的叙事正文与选项。",
        systemPrompt: `你是 ${context.worldName} 的专属叙事作者。只输出 JSON，正文必须是连续小说 prose。`,
        userPrompt: `题材：${context.genre}
主控角色：${playableActor}
世界规则：${JSON.stringify(context.worldRules)}
当前场景：{{currentScene}}
当前任务：{{currentTask}}
当前时间：{{currentTime}}
上一段正文：{{previousProse}}
本轮模式：{{mode}}
本轮动作：{{actionText}}
永久记忆：{{permanentMemories}}
摘要记忆：{{summaryMemories}}
最近状态记忆：{{activeStoryState}}
Loop Guard：{{loopGuard}}
风格护栏：{{styleGuide}}

输出字段：prose、summary、currentScene、currentTask、currentTime、choiceSet、stateDelta。`,
      };
    case "CHOICE_GENERATOR":
      return {
        description: "补充下一轮可执行选项。",
        systemPrompt: `你负责为 ${context.worldName} 生成下一轮选项，只输出 JSON。`,
        userPrompt: `当前场景：{{currentScene}}
当前任务：{{currentTask}}
本轮摘要：{{summary}}

输出 3 个 choiceSet 项。`,
      };
    case "STATE_UPDATER":
      return {
        description: "更新全局状态与资源变化。",
        systemPrompt: `你负责更新 ${context.worldName} 的通用状态，只输出 JSON。`,
        userPrompt: `当前状态：{{currentState}}
本轮摘要：{{summary}}
本轮动作：{{actionText}}

输出 stateDelta、resourceDelta、flags。`,
      };
    case "MEMORY_EXTRACTOR":
      return {
        description: "从正文中提取结构化记忆。",
        systemPrompt: `你负责为 ${context.worldName} 提取结构化记忆，只输出 JSON。`,
        userPrompt: `本轮正文：{{prose}}
本轮摘要：{{summary}}
状态变化：{{stateDelta}}

输出 storyState、task、location、relations、items。`,
      };
    case "MEMORY_COMPRESSOR":
      return {
        description: "压缩近期上下文，产出摘要记忆。",
        systemPrompt: `你负责压缩 ${context.worldName} 的近期记忆，只输出 JSON。`,
        userPrompt: `主控角色：${playableActor}
近期记忆：{{recentMemories}}

输出 summary 与 keyFacts。`,
      };
    case "RETRIEVAL_ASSEMBLER":
      return {
        description: "拼装检索上下文。",
        systemPrompt: `你负责拼装 ${context.worldName} 的检索上下文，只输出 JSON。`,
        userPrompt: `永久记忆：{{permanentMemories}}
摘要记忆：{{summaryMemories}}
状态记忆：{{activeStoryState}}
向量召回：{{vectorMemories}}

输出 runtimeContext。`,
      };
    case "LOOP_GUARD":
      return {
        description: "识别并阻止剧情原地循环。",
        systemPrompt: `你负责阻止 ${context.worldName} 的剧情原地循环，只输出 JSON。`,
        userPrompt: `最近行为：{{recentActions}}
最近场景：{{recentScenes}}
最近任务：{{recentTasks}}
失败尝试：{{failedAttempts}}

输出 loopGuard、blockedPatterns、mustAvoid。`,
      };
    case "STYLE_GUARD":
      return {
        description: "维持世界输出风格与措辞边界。",
        systemPrompt: `你负责维持 ${context.worldName} 的输出风格，只输出 JSON。`,
        userPrompt: `世界摘要：${context.worldSummary}
世界规则：${JSON.stringify(context.worldRules)}

输出 styleGuide、forbiddenPatterns、languageNotes。`,
      };
    case "EVAL_JUDGE":
      return {
        description: "评估候选输出质量。",
        systemPrompt: `你负责评估 ${context.worldName} 的输出质量，只输出 JSON。`,
        userPrompt: `世界规则：${JSON.stringify(context.worldRules)}
候选输出：{{candidateOutput}}

输出 score、issues、passed。`,
      };
    default:
      return {
        description: `${moduleKey} 的默认世界技能草稿。`,
        systemPrompt: `你负责 ${context.worldName} 的 ${moduleKey} 技能，只输出 JSON。`,
        userPrompt: `请围绕 ${context.worldName} 生成 ${moduleKey} 所需输出。`,
      };
  }
}
