// 本地结算正文（工具调查、章节收尾）的展示整理。
// 保存的正文保持原样：「后续线索（待验证）」等标记会进入后续续章上下文，用来防止模型把未核实的线索当成事实。
// 这里只决定玩家看到什么：叙述与发现照常显示，结局写成一段叙述，线索作为轻提示；
// 资源变化与「材料中的解答」已在本轮结果卡和「剧情与任务」中显示，正文里不再重复。

export type ProseSections = {
  /** 打字机与正文区显示的叙述 */
  story: string;
  /** 未核实的后续线索，作为轻提示显示 */
  hook: string | null;
};

const FINDING = /^调查发现：(.*)$/;
const RESOLUTION = /^阶段结局：(.*)$/;
const HOOK = /^后续线索（待验证）：(.*)$/;
const ANSWER = /^材料中的(?:部分|具体)解答：$/;
const CHANGES = /^本次行动的变化：$/;

export function proseSections(prose: string): ProseSections {
  const blocks = prose.split(/\n{2,}/);
  const story: string[] = [];
  let hook: string | null = null;
  let structured = false;
  for (const block of blocks) {
    const lines = block.split("\n");
    const head = lines[0].trim();
    if (CHANGES.test(head) || ANSWER.test(head)) { structured = true; continue; }
    const finding = FINDING.exec(head);
    if (finding) {
      structured = true;
      const content = lines.slice(1).join("\n").trim();
      if (content) story.push(content);
      continue;
    }
    const resolution = RESOLUTION.exec(head);
    if (resolution) {
      structured = true;
      const fresh = unseenSentences(resolution[1].trim(), story.join("\n"));
      if (fresh) story.push(fresh);
      const hookLine = lines.slice(1).map((line) => HOOK.exec(line.trim())).find(Boolean);
      if (hookLine?.[1].trim()) hook = hookLine[1].trim();
      continue;
    }
    story.push(block);
  }
  // 没有任何结构化段落时原样返回，避免改动模型写的普通正文
  return structured ? { story: story.join("\n\n"), hook } : { story: prose, hook: null };
}

const PUNCTUATION = /[\s，。、；：！？“”‘’（）《》,.;:!?"'()\-—]/g;

function bigrams(text: string): string[] {
  const chars = [...text.replace(PUNCTUATION, "")];
  return chars.slice(1).map((char, index) => chars[index] + char);
}

/** 章节结局常把刚揭示的发现再抄一遍；已读过的句子不再显示，只留下新的判断。
 *  结局也常把几句发现并成一句再加个开头（「你自己上坡看了，……，看样子不像放了好几天的。」），
 *  整句算重合度会漏掉，所以按小句比：重合的小句去掉；剩下的不到整句三分之一时整句不显示。 */
function unseenSentences(text: string, shown: string): string {
  if (!shown) return text;
  const seen = new Set(bigrams(shown));
  const familiar = (part: string) => {
    const pairs = bigrams(part);
    return pairs.length === 0 || pairs.filter((pair) => seen.has(pair)).length / pairs.length >= 0.8;
  };
  const sentences = text.match(/[^。！？]+[。！？]?/g) ?? [text];
  return sentences.map((sentence) => {
    if (familiar(sentence)) return "";
    const end = /[。！？]$/.test(sentence) ? sentence.slice(-1) : "";
    const clauses = sentence.slice(0, sentence.length - end.length).split(/[，；]/);
    const fresh = clauses.filter((clause) => !familiar(clause));
    if (fresh.length === clauses.length) return sentence;
    const kept = fresh.join("，");
    return [...kept.replace(PUNCTUATION, "")].length * 3 < [...sentence.replace(PUNCTUATION, "")].length ? "" : kept + end;
  }).join("").trim();
}
