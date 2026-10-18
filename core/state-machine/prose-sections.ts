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

const LOOK_LEAD = /^你在[^。\n]{1,20}仔细查看了一番。$/;
const ACTION_LABEL = /^(?:观察|查看|检查|调查)[^，,。\s]{1,16}$/;
const FINDING = /^调查发现：(.*)$/;
const RESOLUTION = /^阶段结局：(.*)$/;
const HOOK = /^后续线索（待验证）：(.*)$/;
const ANSWER = /^材料中的(?:部分|具体)解答：$/;
const CHANGES = /^本次行动的变化：$/;

/** earlier：前几轮已经显示过的正文。结局常把上一轮刚读到的发现再抄一遍，也一并去掉。 */
export function proseSections(prose: string, earlier = "", playerLine = ""): ProseSections {
  let blocks = prose.split(/\n{2,}/);
  let dropped = false;
  // 玩家自己写了怎么看（「我拉开工作台的抽屉，看看里面有什么」，就显示在上方），宿主的固定开头
  // 「你在工具间仔细查看了一番。」读起来像没听见，直接接发现；点按钮「观察工具间」时照常保留
  if (blocks.length > 1 && LOOK_LEAD.test(blocks[0].trim()) && playerLine.trim() && !ACTION_LABEL.test(playerLine.trim())) {
    blocks = blocks.slice(1);
    dropped = true;
  }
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
      const fresh = unseenSentences(resolution[1].trim(), story.join("\n"), earlier);
      if (fresh) story.push(fresh);
      const hookLine = lines.slice(1).map((line) => HOOK.exec(line.trim())).find(Boolean);
      if (hookLine?.[1].trim()) hook = hookLine[1].trim();
      continue;
    }
    story.push(block);
  }
  // 没有任何结构化段落时原样返回，避免改动模型写的普通正文
  return structured ? { story: story.join("\n\n"), hook } : { story: dropped ? blocks.join("\n\n") : prose, hook: null };
}

const PUNCTUATION = /[\s，。、；：！？“”‘’（）《》,.;:!?"'()\-—]/g;

function bigrams(text: string): string[] {
  const chars = [...text.replace(PUNCTUATION, "")];
  return chars.slice(1).map((char, index) => chars[index] + char);
}

/** 章节结局常把刚揭示的发现再抄一遍；已读过的句子不再显示，只留下新的判断。
 *  结局也常把几句发现并成一句再加个开头（「你自己上坡看了，……，看样子不像放了好几天的。」），
 *  整句算重合度会漏掉，所以按小句比：重合的小句去掉；剩下的不到整句三分之一时整句不显示。
 *  与前几轮的正文（earlier）比时只比整句和较长的小句（至少 8 个字对，门槛 0.7；整句仍是 0.8）：短小句和久远正文碰巧
 *  共用的字太多，会误删；较长的小句照抄上一轮的发现（第六章「簸箕里还剩一小撮干得发脆的碎茶梗」）要去掉。
 *  同一轮里按小句比用 0.7：结局常把发现缩写一遍（「门框下沿有一道浅划痕」对「门框下沿的木头上有一道浅浅的划痕」只有 0.78）。
 *  带疑问词的小句写的是还不知道的事（「窄道是什么踩出来的」），不当作重复。 */
function unseenSentences(text: string, shown: string, earlier: string): string {
  if (!shown && !earlier) return text;
  const overlap = (seen: Set<string>, part: string, threshold = 0.8) => {
    const pairs = bigrams(part);
    return pairs.length === 0 || pairs.filter((pair) => seen.has(pair)).length / pairs.length >= threshold;
  };
  const near = new Set(bigrams(shown));
  const all = new Set(bigrams(`${earlier}\n${shown}`));
  const sentences = text.match(/[^。！？]+[。！？]?/g) ?? [text];
  // 「这些只说明家什现在放在哪……」指着前一句说话；前一句已去掉时它也不显示（白鸥角灯塔第二章：
  // 结局的发现都已读过，只剩这句挂在鲁伯的话后面，看不出「这些」指什么）
  let previousDropped = false;
  return sentences.map((sentence) => {
    const result = freshPart(sentence);
    const dangling = previousDropped && BACK_REFERENCE.test(sentence.trim());
    previousDropped = !result || dangling;
    return dangling ? "" : result;
  }).join("").trim();

  function freshPart(sentence: string): string {
    if (overlap(all, sentence)) return "";
    const end = /[。！？]$/.test(sentence) ? sentence.slice(-1) : "";
    const clauses = sentence.slice(0, sentence.length - end.length).split(/[，；]/);
    const fresh = clauses.filter((clause) => QUESTION.test(clause)
      || !((shown && overlap(near, clause, 0.7)) || (bigrams(clause).length >= 8 && overlap(all, clause, 0.7))));
    if (fresh.length === clauses.length) return sentence;
    const kept = fresh.join("，");
    return [...kept.replace(PUNCTUATION, "")].length * 3 < [...sentence.replace(PUNCTUATION, "")].length ? "" : kept + end;
  }
}

const BACK_REFERENCE = /^(?:这些|这都|这只|以上|上述|它们)/;

const QUESTION = /什么|谁|哪|怎么|为什么|(?<!好)几[只个处道天]|多少|是否|有没有/;

const RECHECK_LEAD = /^【原话复核】/;
const RECHECK_BOILERPLATE = /本次没有重新对话，也没有重放人物或资源变化。?/;

/** 原话复核节点的第一段是系统说明，不是故事；拆出来作为轻提示，其余（如章节结局）照常显示。
 *  旧存档里的「【原话复核】……本次没有重新对话……」也按同样方式整理。 */
export function recheckNote(prose: string): { note: string; rest: string } {
  const [first, ...others] = prose.split(/\n{2,}/);
  const note = first.replace(RECHECK_LEAD, "").replace(RECHECK_BOILERPLATE, "").trim();
  return { note, rest: others.join("\n\n") };
}
