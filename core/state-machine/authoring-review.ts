const issueMessages = {
  QUANTITY_UNSUPPORTED: "数量或读数缺少材料依据，请补充对应材料或缩小结论范围。",
  IDENTITY_UNSUPPORTED: "材料不足以确定人物身份，请保留身份待核实。",
  CAUSE_UNSUPPORTED: "因果结论超出材料所能支持的范围，请保留为待核实的推断。",
  CERTAINTY_INFLATED: "可能或不确定的信息被写成了确定结论，请保留原有的不确定程度。",
  UNOBSERVED_AS_ABSENCE: "没有观察到某事，不代表它没有发生，请只描述材料实际显示的内容。",
  ACTION_EFFECT_UNSUPPORTED: "预案承诺了尚无行动规则支持的效果，请补充玩法规则或调整阶段目标。",
  SOURCE_ATTRIBUTION_LOST: "结论丢失了人物说法或记录的来源归属，请明确是谁说的、哪份材料记载的。",
  OTHER_UNSUPPORTED: "阶段归纳仍有材料无法支持的内容，请补充依据或保留为待核实线索。",
} as const;

export type AuthoringReviewFeedback = { kind: "revision" | "unavailable"; title: string; message: string; issues: string[] };

/** Only host-owned exact codes become a revision explanation. Never echo quotes,
 * provider bodies, hidden findings or suffixes attached to an error envelope. */
export function authoringReviewFeedback(error: unknown): AuthoringReviewFeedback | null {
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  if (message === "AUTHORING_REVIEW_UNAVAILABLE") return {
    kind: "unavailable", title: "作者预案审核未完成", issues: [],
    message: "本次未能完成作者预案审核，并不表示你的方向有问题。原进度没有变化，输入已保留；可稍后明确再试一次，不会自动重试。",
  };
  const match = /^AUTHORING_REVIEW_REJECTED:([A-Z_]+(?:,[A-Z_]+)*)$/.exec(message);
  if (!match || match[0] !== message) return null;
  const codes = match[1].split(",");
  if (codes.length > 8 || codes.some((code) => !Object.prototype.hasOwnProperty.call(issueMessages, code))) return null;
  return { kind: "revision", title: "这一版还没通过检查",
    message: "AI 写好的这一版没有通过一致性检查，原进度没有变化，输入已保留。可以让 AI 按下面的问题修订这一版，也可以补充一个方向再试；再次生成会调用模型，不会自动重试。",
    issues: [...new Set(codes)].map((code) => issueMessages[code as keyof typeof issueMessages]),
  };
}

export function authoringReviewMessage(error: unknown): string | null {
  const feedback = authoringReviewFeedback(error);
  return feedback ? [feedback.title, feedback.message, ...feedback.issues].join("\n") : null;
}
