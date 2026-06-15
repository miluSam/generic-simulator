type ChoiceOption = {
  id: string;
  label: string;
  intent: "observe" | "engage" | "risk";
  difficulty: "低" | "中" | "高";
};

type NarrativeContext = {
  projectName: string;
  genre: string;
  worldName: string;
  worldSummary: string;
  worldTone?: string | null;
  worldBackground?: string | null;
  currentScene: string;
  currentTask: string;
  currentTime?: string | null;
  playableActorName: string;
  playableActorRole?: string | null;
  playableActorBiography?: string | null;
  actorTags: string[];
  regions: string[];
  factions: string[];
};

type AdvanceInput = {
  mode: "CHOICE" | "DIALOGUE";
  selectedChoice?: string | null;
  customInput?: string | null;
};

export type NarrativeDraft = {
  prose: string;
  summary: string;
  currentScene: string;
  currentTask: string;
  currentTime: string;
  choiceSet: ChoiceOption[];
  stateDelta: {
    sceneChanged: boolean;
    taskChanged: boolean;
    roundAdvanced: boolean;
  };
  memory: {
    latestChoice: string | null;
    latestInput: string | null;
    currentScene: string;
    currentTask: string;
    summary: string;
  };
};

export function buildOpeningNarrative(context: NarrativeContext): NarrativeDraft {
  const prose = [
    `${context.playableActorName}${context.playableActorRole ? `以${context.playableActorRole}的身份` : ""}站在${context.currentScene}，`,
    `眼前展开的是${context.worldName}最真实的一角。`,
    `${context.worldSummary}`,
    context.playableActorBiography ? `对${context.playableActorName}来说，这一切并不抽象，${context.playableActorBiography}` : "",
    context.worldBackground ? `此刻的时代背景是${context.worldBackground}。` : "",
    `当前最紧迫的事情，是${context.currentTask}。`,
    context.worldTone ? `整个局面带着明显的${context.worldTone}气息，任何迟疑都可能让线索从指缝间滑走。` : "",
  ]
    .filter(Boolean)
    .join("");

  return {
    prose,
    summary: `${context.playableActorName}在${context.currentScene}面对开场任务：${context.currentTask}`,
    currentScene: context.currentScene,
    currentTask: context.currentTask,
    currentTime: context.currentTime || "第一幕",
    choiceSet: buildChoiceSet(context),
    stateDelta: {
      sceneChanged: false,
      taskChanged: false,
      roundAdvanced: true,
    },
    memory: {
      latestChoice: null,
      latestInput: null,
      currentScene: context.currentScene,
      currentTask: context.currentTask,
      summary: `${context.playableActorName}正式进入剧情，目标是${context.currentTask}`,
    },
  };
}

export function buildAdvancedNarrative(context: NarrativeContext, input: AdvanceInput): NarrativeDraft {
  const actionText = (input.selectedChoice || input.customInput || "继续推进").trim();
  const normalized = actionText.toLowerCase();
  const sceneChanged = normalized.includes("前往") || normalized.includes("去") || normalized.includes("转移");
  const nextScene = pickNextScene(context, actionText, sceneChanged);
  const taskChanged = normalized.includes("调查") || normalized.includes("追查") || normalized.includes("谈判") || normalized.includes("说服") || normalized.includes("潜入");
  const nextTask = pickNextTask(context, actionText, taskChanged);
  const currentTime = advanceTimeLabel(context.currentTime);
  const consequence = describeConsequence(context, input, nextScene, nextTask, sceneChanged);

  const prose = [
    `${context.playableActorName}${input.mode === "CHOICE" ? "做出了决定" : "主动开口试探局势"}：${actionText}。`,
    consequence,
    `新的落点回到${nextScene}，而眼下最明确的目标已经收束为${nextTask}。`,
    `局势没有真正变轻，只是从模糊的不安，变成了更具体的压力。`,
  ].join("");

  return {
    prose,
    summary: `${context.playableActorName}执行“${actionText}”后，当前任务变为：${nextTask}`,
    currentScene: nextScene,
    currentTask: nextTask,
    currentTime,
    choiceSet: buildChoiceSet({
      ...context,
      currentScene: nextScene,
      currentTask: nextTask,
      currentTime,
    }),
    stateDelta: {
      sceneChanged,
      taskChanged,
      roundAdvanced: true,
    },
    memory: {
      latestChoice: input.selectedChoice?.trim() || null,
      latestInput: input.customInput?.trim() || null,
      currentScene: nextScene,
      currentTask: nextTask,
      summary: `${context.playableActorName}推进到${nextScene}，当前要处理：${nextTask}`,
    },
  };
}

function buildChoiceSet(context: NarrativeContext): ChoiceOption[] {
  const ally = context.factions[0] || "潜在线人";
  const adjacentScene = context.regions.find((region) => region !== context.currentScene) || context.currentScene;

  return [
    {
      id: "observe",
      label: `留在${context.currentScene}继续观察，拆解“${context.currentTask}”里的关键线索`,
      intent: "observe",
      difficulty: "低",
    },
    {
      id: "engage",
      label: `主动接触${ally}相关人物，尝试为“${context.currentTask}”打开突破口`,
      intent: "engage",
      difficulty: "中",
    },
    {
      id: "risk",
      label: `前往${adjacentScene}冒险推进，以更激烈的方式逼近“${context.currentTask}”`,
      intent: "risk",
      difficulty: "高",
    },
  ];
}

function pickNextScene(context: NarrativeContext, actionText: string, sceneChanged: boolean) {
  if (!sceneChanged) {
    return context.currentScene;
  }

  const matched = context.regions.find((region) => actionText.includes(region));
  if (matched) {
    return matched;
  }

  return context.regions.find((region) => region !== context.currentScene) || context.currentScene;
}

function pickNextTask(context: NarrativeContext, actionText: string, taskChanged: boolean) {
  if (!taskChanged) {
    return `${context.currentTask}，并确认下一步真正的阻力来自谁`;
  }

  if (actionText.includes("谈判") || actionText.includes("说服")) {
    return `说服关键人物配合，并为“${context.currentTask}”换取时间`;
  }

  if (actionText.includes("调查") || actionText.includes("追查")) {
    return `追查新暴露的线索，并验证它是否会改写“${context.currentTask}”`;
  }

  if (actionText.includes("潜入") || actionText.includes("冒险")) {
    return `压着风险继续深入，争取直接撬开“${context.currentTask}”的核心真相`;
  }

  return `${context.currentTask}，但现在需要先处理“${actionText}”带来的连锁反应`;
}

function describeConsequence(
  context: NarrativeContext,
  input: AdvanceInput,
  nextScene: string,
  nextTask: string,
  sceneChanged: boolean,
) {
  const actionText = (input.selectedChoice || input.customInput || "继续推进").trim();
  const modeText =
    input.mode === "CHOICE"
      ? "这个决定让原本悬而未决的局势终于开始收束"
      : "这段对话没有白费，局面在试探与回应之间悄悄偏转";
  const moveText = sceneChanged
    ? `行动很快把你从${context.currentScene}推向${nextScene}。`
    : `你仍然停留在${context.currentScene}，但局势已经不再和刚才一样。`;

  return `${modeText}。围绕“${actionText}”展开的反馈逐渐显形，${moveText}你意识到，真正需要处理的重心已经变成“${nextTask}”。`;
}

function advanceTimeLabel(currentTime?: string | null) {
  if (!currentTime) {
    return "第二幕";
  }

  const match = currentTime.match(/第(\d+)幕/);
  if (match) {
    return `第${Number(match[1]) + 1}幕`;
  }

  return `${currentTime}之后`;
}
