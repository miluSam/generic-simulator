// 剧情回合的阶段进度与打字机节奏。
// 阶段只描述宿主正在做哪一步，不含正文；正文仍在验收和提交之后才显示。

export type TurnPhase = "preparing" | "npc" | "writing" | "reviewing" | "saving";

const PHASE_ORDER: TurnPhase[] = ["preparing", "npc", "writing", "reviewing", "saving"];

/** 解析后端 `stage: "phase"` 事件的 content；未知值返回 null，不猜测。 */
export function parseTurnPhase(content: string | null | undefined): TurnPhase | null {
  return PHASE_ORDER.includes(content as TurnPhase) && content !== "preparing" ? content as TurnPhase : null;
}

/** 阶段只前进不后退：迟到或重复的事件不会让进度条倒退。 */
export function advanceTurnPhase(current: TurnPhase | null, next: TurnPhase): TurnPhase {
  if (!current) return next;
  return PHASE_ORDER.indexOf(next) > PHASE_ORDER.indexOf(current) ? next : current;
}

export type TurnPhaseStep = { key: TurnPhase; label: string; state: "done" | "active" | "pending" };

/**
 * 进度条步骤。「人物反应」只在本轮确实发生时出现；
 * 续章的撰写与核对使用章节措辞。被跳过的步骤（例如本地结算无需核对）视为已完成。
 */
export function turnPhaseSteps(current: TurnPhase, options: { npcInvolved: boolean; continuingStory: boolean }): TurnPhaseStep[] {
  const labels: Record<TurnPhase, string> = {
    preparing: "整理局面",
    npc: "人物反应",
    writing: options.continuingStory ? "构思新章" : "撰写正文",
    reviewing: options.continuingStory ? "核对章节" : "核对正文",
    saving: "保存进度",
  };
  const currentIndex = PHASE_ORDER.indexOf(current);
  return PHASE_ORDER
    .filter((key) => key !== "npc" || options.npcInvolved || current === "npc")
    .map((key) => {
      const index = PHASE_ORDER.indexOf(key);
      return { key, label: labels[key], state: index < currentIndex ? "done" : index === currentIndex ? "active" : "pending" };
    });
}

/** 当前阶段的一句状态说明，供读屏和窄屏使用。 */
export function turnPhaseStatusText(current: TurnPhase, continuingStory: boolean): string {
  switch (current) {
    case "preparing": return "正在整理当前局面与可用行动…";
    case "npc": return "人物正在对你的行动作出反应…";
    case "writing": return continuingStory ? "正在构思下一段剧情…" : "正在撰写这一轮的正文…";
    case "reviewing": return continuingStory ? "正在核对新章节的线索与结论…" : "正在核对内容是否与世界事实一致…";
    case "saving": return "已通过核对，正在保存进度…";
  }
}

/**
 * 等待预期：续章要构思并核对整章，实测约一分钟（撰写约30秒、核对约30–60秒）；
 * 普通回合约十余秒。超出常见时长时说明仍在等待、不会重复发送，避免玩家以为卡住。
 */
export function turnWaitHint(current: TurnPhase, continuingStory: boolean, seconds: number): string | null {
  if (continuingStory) {
    if (seconds >= 150) return "比平时久一些，仍在等待结果；不会重复发送或自动重试。";
    if (seconds >= 60 && current === "reviewing") return "正在逐条核对整章的线索与结论，较长的章节可能需要两分钟左右。";
    return "续章需要构思并核对一整章，通常约一分钟。";
  }
  if (seconds >= 30) return "比平时久一些，仍在等待结果；不会重复发送或自动重试。";
  return null;
}

/**
 * 打字机节奏：至少每秒 40 字，长文在约 6 秒内显示完，避免玩家久等。
 * 返回 elapsedMs 时应显示的字符数（按 Unicode 码点计，不切断汉字或表情）。
 */
export function typewriterVisibleCount(totalChars: number, elapsedMs: number): number {
  if (totalChars <= 0) return 0;
  const charsPerSecond = Math.max(40, totalChars / 6);
  return Math.min(totalChars, Math.max(0, Math.floor((elapsedMs / 1000) * charsPerSecond)));
}
