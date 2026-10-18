import type {
  GenerateNarrativeTurnInput,
  InteractionAction,
  InteractionActionGroup,
  InteractionEntity,
  InteractionTargetType,
  NarrativeChoice,
  SceneInteractionModel,
} from "../../../app/tauri/types";
import { asRecord } from "../types";

export type SceneInteraction = { group: InteractionActionGroup; action: InteractionAction };
export function isNpcDialogueInteraction(interaction: SceneInteraction): boolean {
  return interaction.group.targetType === "ACTOR"
    && ["talk", "dialogue", "ask", "chat"].includes(interaction.action.intent.toLowerCase());
}

/** Mirrors task INSPECT permission. Untargeted SELF observations may narrate,
 * but do not establish an investigation of the task's physical site. */
export function isCurrentSceneObservation({ group, action }: SceneInteraction, model: SceneInteractionModel): boolean {
  return Boolean(model.location) && ["inspect", "observe", "investigate", "inspect_location"].includes(action.intent.toLowerCase())
    && group.targetType === "LOCATION" && group.targetKey === model.location!.entityKey;
}

function currentLocationTravel(interaction: SceneInteraction, model: SceneInteractionModel | null): string | null {
  return interaction.group.targetType === "LOCATION"
    && interaction.group.targetKey === model?.location?.entityKey
    && ["travel", "move"].includes(interaction.action.intent.toLowerCase())
    ? `你已经在${model.location.name}，请选择其他地点或当前地点行动。` : null;
}
export type InteractionInference =
  | ({ status: "matched" } & SceneInteraction)
  | { status: "blocked"; message: string; reasonCode?: "SCENE_LOCKED" | "ACTION_UNAVAILABLE" }
  | { status: "ambiguous"; message: string }
  | { status: "no-match" };

type IntentRule = { words: RegExp; types: InteractionTargetType[]; intents: string[] };
const intentRules: IntentRule[] = [
  { words: /前往|进入|走到|移动到|去(?!问|询问|追问|提问|发问|找|和|跟|聊天|交谈|打听)/g, types: ["LOCATION"], intents: ["travel", "move"] },
  { words: /询问|追问|提问|发问|问问|问|打听|聊天|交谈|对话|告诉|说|聊/g, types: ["ACTOR"], intents: ["talk", "dialogue", "ask", "chat"] },
  { words: /调查|查看|察看|观察|检查|追查|研究|看看|看一看|看一下|瞧瞧/g, types: ["TASK", "LOCATION", "ITEM", "ACTOR"], intents: ["inspect_task", "inspect", "investigate", "observe", "inspect_location"] },
  { words: /使用|拿出|打开|装备|用/g, types: ["ITEM"], intents: ["use_item", "use"] },
  { words: /攻击|袭击|殴打|打倒/g, types: ["ACTOR"], intents: ["attack"] },
  { words: /交易|买卖|购买/g, types: ["ACTOR"], intents: ["trade"] },
  { words: /接触|接近|找/g, types: ["ACTOR"], intents: ["engage"] },
];

function normalize(value: string): string {
  return value.replace(/\s+/g, "").toLowerCase();
}

/** Read only explicit name fields, never descriptions or arbitrary payload strings. */
export function interactionEntityNames(entity: InteractionEntity): string[] {
  const payload = asRecord(entity.payload);
  const values: unknown[] = [entity.name];
  for (const key of ["alias", "aliases", "nickname", "nicknames"]) {
    const value = payload[key];
    values.push(...(Array.isArray(value) ? value : [value]));
  }
  return [...new Set(values.filter((value): value is string => typeof value === "string")
    .map(normalize).filter(Boolean))];
}

export function sceneFreeInputBlockReason(model: SceneInteractionModel | null): string | null {
  if (model?.mode === "STORY_LOCKED") return model.lockedReason || "当前剧情锁定，请选择剧情选项。";
  if (model?.freeInputAllowed === false) return model.lockedReason || "当前事件暂时锁定自由输入，请选择可用行动。";
  return null;
}

type Mention = { entity: InteractionEntity; type: InteractionTargetType; start: number; end: number };

function namedTargets(model: SceneInteractionModel): { entity: InteractionEntity; type: InteractionTargetType }[] {
  const entities: { entity: InteractionEntity; type: InteractionTargetType }[] = [
    ...model.visibleActors.map((entity) => ({ entity, type: "ACTOR" as const })),
    ...model.activeEvents.map((entity) => ({ entity, type: "TASK" as const })),
    ...model.exits.map((entity) => ({ entity, type: "LOCATION" as const })),
    ...model.usableItems.map((entity) => ({ entity, type: "ITEM" as const })),
    ...(model.location ? [{ entity: model.location, type: "LOCATION" as const }] : []),
  ];
  // The native scene exposes locked destinations as disabled action groups,
  // while exits contains only unlocked destinations. Use those already-public
  // names too, so typing a disabled chip cannot fall through to free dialogue.
  const keys = new Set(entities.map(({ entity, type }) => `${type}:${entity.entityKey}`));
  for (const group of model.actionGroups) {
    if (group.targetType === "SELF" || !group.targetKey || !group.targetName.trim()) continue;
    const key = `${group.targetType}:${group.targetKey}`;
    if (keys.has(key)) continue;
    entities.push({ type: group.targetType, entity: {
      entityType: group.targetType, entityKey: group.targetKey, name: group.targetName,
      summary: null, status: "UNKNOWN", payload: {},
    } });
    keys.add(key);
  }
  return entities;
}

function mentionsIn(text: string, model: SceneInteractionModel): Mention[] {
  const entities = namedTargets(model);
  const mentions = entities.flatMap(({ entity, type }) => interactionEntityNames(entity).flatMap((name) => {
    const found: Mention[] = [];
    let start = text.indexOf(name);
    while (start >= 0) {
      found.push({ entity, type, start, end: start + name.length });
      start = text.indexOf(name, start + name.length);
    }
    return found;
  }));
  // A shorter name embedded in a longer one is not a second target. Identical
  // aliases on different entities remain ambiguous.
  return mentions.filter((mention) => !mentions.some((other) => other.start <= mention.start
    && other.end >= mention.end && other.end - other.start > mention.end - mention.start));
}

function distinctTargets(mentions: Mention[]): Mention[] {
  return [...new Map(mentions.map((mention) => [`${mention.type}:${mention.entity.entityKey}`, mention])).values()];
}

// A quoted instruction is speech, not permission to consume an item. Quoted
// entity names remain usable (使用“温茶”); offsets stay aligned for targeting.
function withoutQuotedInstructions(text: string, model: SceneInteractionModel): string {
  const names = new Set(namedTargets(model).flatMap(({ entity }) => interactionEntityNames(entity)));
  return text.replace(/“[^”]*”|‘[^’]*’|「[^」]*」|『[^』]*』|"[^"]*"|'[^']*'/g, (quoted) => {
    const content = quoted.slice(1, -1);
    return names.has(content) ? ` ${content} ` : " ".repeat(quoted.length);
  });
}

const casualLookWords = /^(?:看看|看一看|观察)$/;
const routineWords =/饮用|喝|服用|吞服|吃|使用|用|休息|歇息|歇会儿|调息|打坐|整理|收拾|等待|等候/;
const routineIntents: Record<string, string[]> = {
  喝: ["drink", "consume", "use", "use_item"], 饮用: ["drink", "consume", "use", "use_item"],
  吃: ["eat", "consume", "use", "use_item"], 服用: ["eat", "consume", "use", "use_item"], 吞服: ["eat", "consume", "use", "use_item"],
  使用: ["use", "use_item", "drink", "eat", "consume"], 用: ["use", "use_item", "drink", "eat", "consume"],
  休息: ["rest", "recover", "relax"], 歇息: ["rest", "recover", "relax"], 歇会儿: ["rest", "recover", "relax"],
  调息: ["recover", "rest", "meditate"], 打坐: ["meditate", "recover", "rest"],
  整理: ["arrange", "tidy", "organize"], 收拾: ["arrange", "tidy", "organize"],
  等待: ["wait"], 等候: ["wait"],
};

function actionCommand(text: string): string {
  return text.trim().replace(/^(?:我(?:想要|想|要|准备)?|现在|先|接着|然后|再|请)+/, "")
    .replace(/^继续(?=等待|等候)/, "")
    .replace(/^(?:稍微|稍作|坐下来|坐下)(?=休息|歇息|歇一会)/, "")
    .replace(/^歇一会儿?/, "休息一会儿")
    .replace(/^(整理|收拾)一下/, "$1")
    .replace(/[。！!，,\s]+$/, "").trim();
}

function actionLabelCommand(label: string): string {
  // A terminal signed resource display is button decoration. Parentheses that
  // identify an object or condition remain part of the authored command.
  const text = normalize(label).replace(/[（(][\p{L}_][\p{L}\p{N}_]*[:：]?[+＋−-]\d+(?:\.\d+)?(?:[，,、/][\p{L}_][\p{L}\p{N}_]*[:：]?[+＋−-]\d+(?:\.\d+)?)*[）)]$/u, "");
  return actionCommand(text);
}

function isActionQuestion(text: string): boolean {
  return /[？?]|(?:吗|么|呢)[。！!，,]*$|会不会|能不能|可不可以|是否|能否|可否|是不是|为什么|怎么办|多少|多久/.test(text);
}

function isUnconfirmedAction(text: string): boolean {
  return isActionQuestion(text)
    || /(?:先不|暂不|暂时不|不要|不用|不必|别急着|稍后再|以后再|回头再)|(?:这件事|这个行动).*?(?:不做|不执行)|(?:之前|以前|前)[，,]?(?:我)?(?:先)?(?:去|问|询问|喝|吃|使用|休息|整理)/.test(text);
}

function hasCompoundActions(text: string): boolean {
  return /(?:然后|接着|再|并且|并|且|顺便|同时|和|以及|[，,；;])(?:我)?(?:先)?(?:继续(?=等待|等候))?(?:喝|饮用|吃|服用|使用|休息|调息|打坐|整理|收拾|去|问|观察|查看|检查|调查|看看|看一看|等待|等候)/.test(text);
}

/** An explicit confirmation may bind an investigation's focus to a real site,
 * never turn a denied/questioned action or another positive step into consent.
 * Negative limits remain in the submitted original text. */
const APPROACH_CLAUSE = /^(?:走到|走近|走过去|凑到|凑近|挪到|蹲到|站到|靠到)[^，,。]{0,10}?(?:边|旁|前|跟前|边上|旁边|附近|那儿|那里|门口|门前|门外|门边|墙角|角落|门后)$/;
const LOOKING_POSTURE = /^(?:弯下腰|弯腰|蹲下身?|俯下身子?|俯身|探身|低下头|抬起头|抬头|仰头|凑近(?:些|点)?)(?:来|去)?/;
const POSTURE_CLAUSE = /^(?:(?:弯下腰|弯腰|蹲下身?|俯下身子?|俯身|探身|低下头|抬起头|抬头|仰头|凑近(?:些|点)?)(?:来|去)?|(?:顺着|沿着)?[^，,。]{0,8}?(?:往前|往里)?走了?(?:几|两|一)步)$/;

const PREPARE_CLAUSE = /^(?:把[^，,。]{1,12}?(?:翻到|翻开|摊开|摊在|拿起来?|捧起来?|拿近|凑近)[^，,。]{0,10})$/;
const OPEN_CLAUSE =/^(?:轻轻)?(?:拉开|打开|掀开|翻开|揭开|推开)(.{2,12})$/;

export function canConfirmInspectionInput(input: string, model: SceneInteractionModel, targetKey: string, stepDescription = ""): boolean {
  if (sceneFreeInputBlockReason(model)) return false;
  const text = withoutQuotedInstructions(normalize(input), model);
  let clauses = text.split(/[，,。.!！；;]/).map((clause) => clause.trim()).filter(Boolean);
  // 「我走到柜台边，弯下腰仔细看看里侧…」：在同一处挪近、弯腰只是看的姿势，不是移动到别的地点
  // （真实茶馆世界：这句原先只能「查看行动选项」）。挪近的小句不能点名人物、物品或要进去的地点，
  // 只能是「某处门口」这样的站位。
  // 「我蹲下身，仔细看看…」：单独成句的弯腰、蹲下也一样
  // 「我拉开工作台的抽屉，看看里面有什么」：这一步本身写着要拉开的东西（白鸥角灯塔第三章：
  // 「拉开工作台抽屉，查看里面的纸边和墨痕」），拉开只是看的前一个动作
  const opensStepObject = (clause: string) => {
    const opened = OPEN_CLAUSE.exec(actionCommand(clause))?.[1].replace(/的/g, "");
    return Boolean(opened) && stepDescription.replace(/的/g, "").includes(opened!);
  };
  // 「我把日志翻到缺页那里，仔细看看……」：翻到、摊开、拿起是看之前的准备（白鸥角灯塔第五章原先
  // 交给了普通旁白，这一步没完成）
  while (clauses.length > 1 && (APPROACH_CLAUSE.test(actionCommand(clauses[0]))
      || POSTURE_CLAUSE.test(actionCommand(clauses[0])) || opensStepObject(clauses[0])
      || PREPARE_CLAUSE.test(actionCommand(clauses[0])))
    && mentionsIn(clauses[0], model).every((mention) => isDoorway(clauses[0], mention)
      || mention.entity.entityKey === model.location?.entityKey)) {
    clauses = clauses.slice(1);
  }
  let first = actionCommand(clauses[0] ?? "");
  let explicitCurrentPlace = false;
  if (first.startsWith("在")) {
    if (!model.location || model.location.entityKey !== targetKey) return false;
    const place = interactionEntityNames(model.location).sort((a, b) => b.length - a.length)
      .find(name => first.startsWith(`在${name}`));
    if (!place) return false;
    const named = distinctTargets(mentionsIn(`在${place}`, model));
    if (named.length !== 1 || named[0].type !== "LOCATION" || named[0].entity.entityKey !== targetKey) return false;
    first = first.slice(1 + place.length);
    explicitCurrentPlace = true;
  }
  first = first.replace(/^(?:只|仅)/, "").replace(LOOKING_POSTURE, "").replace(/^(?:仔细|认真|细细|好好)地?/, "")
    // 「把木箱底下那堆旧纸翻一翻」：动词在后的把字句（白鸥角灯塔第三章：原先当成普通旁白，写了一大段
    // 「字迹看不清」，这一步却没有完成）
    .replace(/^把(.{2,20}?)(?:都|仔细|好好)?(翻一翻|翻翻|看一看|看看|查看一下|检查一下|翻看一下)$/, "$2$1")
    // 「看看柜肚里有什么」是要看，不是在问
    .replace(/(?<=^(?:观察|查看|检查|调查|看看|看一看|翻看|翻一翻|翻翻).+?)(?:里|上|下)?(?:都)?(?:有|留下了?|留着|放着|搁着|沾着?了?|写着?了?|剩下?了?)(?:些)?什么(?:东西)?$/, "");
  // Reading a carried archive can already be a distinct SELF action. The new
  // “翻看” form therefore needs an explicit, unambiguous current place here;
  // this confirmation path does not expand automatic action inference.
  const verb = (explicitCurrentPlace ? /^(?:观察|查看|检查|调查|看看|看一看|核对|翻查|翻看)/
    : /^(?:观察|查看|检查|调查|看看|看一看|核对|翻查|翻一翻|翻翻)/).exec(first);
  if (!verb || !first.slice(verb[0].length).trim() || isUnconfirmedAction(first) || hasCompoundActions(clauses.join("，"))) return false;
  const focus = first.slice(verb[0].length);
  if (/然后|接着|之后|之前|以前|以后|再|顺便|同时|前往|进入|离开|移动|走到|拿出|拿走|取走|打开|关闭|使用|喝|吃|询问|追问|攻击|交易/.test(focus)) return false;
  if (explicitCurrentPlace && /修理|修复|替换|启动|操作|写入|签字/.test(focus)) return false;
  const allowedKeys = new Set([targetKey, model.location?.entityKey]);
  // 「靠茶库那面墙根」只拿相邻地点当方位，看的仍是这里；「茶库里」才是别处。
  // 这一步本身写明要看的物件（灯塔：「查看工具间里的擦镜布和灯油罐」），点名它就是在看这一步
  const stepItem = (mention: Mention) => mention.type === "ITEM"
    && interactionEntityNames(mention.entity).some((name) => stepDescription.includes(name));
  if (mentionsIn(first, model).some((mention) => !(mention.type === "LOCATION" && /^(?:那面|这面|那边|这边|一侧|的?门|的?墙|旁|边)/.test(first.slice(mention.end)))
    && !stepItem(mention)
    && (!allowedKeys.has(mention.entity.entityKey) || !["LOCATION", "TASK"].includes(mention.type)))) return false;
  return clauses.slice(1).every((clause) => {
    if (/^(?:到此为止|看完停下|随后停下|只看不动)$/.test(clause)) return true;
    // A tightly bounded elaboration of the same reading operation, with no
    // named second target or positive operation. Keep every character in the
    // eventual submission; this is not an instruction-removal transform.
    if (explicitCurrentPlace && /^(?:查看|核对|翻查|翻看)$/.test(verb[0])
      && /记录|记载|登记册|登记本|档案|栏目|条目|文书|文字|字迹/.test(focus)
      && /^(?:只|仅)(?:核对|查看|阅读)(?:已有|相关|其中|上面)?的?(?:记载|记录|文字|内容|栏目|条目)$/.test(clause)
      && mentionsIn(clause, model).every(mention => allowedKeys.has(mention.entity.entityKey)
        && ["LOCATION", "TASK"].includes(mention.type))) return true;
    // The rest must be a direct limitation, not “don't X, but do Y”.
    const denial = /^(?:请)?(?:也|并|且)?(?:先|暂时)?(?:不要|不用|不|别|勿)/.exec(clause);
    const limit = denial ? clause.slice(denial[0].length) : "";
    return Boolean(limit) && !/^(?:不|没|未|别|勿)/.test(limit) && !isActionQuestion(clause)
      && !/但|却|而是|不过|然后|接着|之后|之前|再|同时|顺便|以及|或者|否则|就/.test(limit);
  });
}

/** A separate passive narration can explain why no action is being performed.
 * Do not infer a target from the explicitly negated clauses in that narration.
 * This is deliberately narrower than a general negation/intent classifier. */
function isNonExecutingNarration(text: string, model: SceneInteractionModel): boolean {
  if (isActionQuestion(text) || /如果|假如|假设|要是/.test(text)) return false;
  const clauses = text.split(/[，,。.!！；;]/).map((clause) => clause.trim()).filter(Boolean);
  if (clauses.length < 2) return false;
  let hasPassiveDescription = false;
  let hasDenial = false;
  const currentPlaces = new Set(["原地", "这里", "此处", "当前地点", "当前场景",
    ...(model.location ? interactionEntityNames(model.location) : []),
  ]);
  for (const clause of clauses) {
    const mentions = mentionsIn(clause, model);
    const actionWords = [...intentRules.map((rule) => rule.words), new RegExp(routineWords.source, "g"),
      /操作|执行|消耗|补充|扣除|增加|减少|恢复|拿走|丢掉|卸下|拆卸|修复|拧动/g,
    ];
    const matches = actionWords.flatMap((words) => [...clause.matchAll(words)])
      .filter((match) => !mentions.some((mention) => match.index! >= mention.start && match.index! < mention.end))
      .map((match) => ({ start: match.index!, end: match.index! + match[0].length }));
    const predicates = matches.filter((match, index) => !matches.some((other, otherIndex) =>
      other.start <= match.start && other.end >= match.end
      && (other.start < match.start || other.end > match.end || otherIndex < index)));
    const denial = /^(?:我)?(?:也|并|且)?(?:先|暂时|仍然|仍|还)?(?:不|没有|没|未)/.exec(clause);
    if (denial) {
      // A contrast or another coordinated predicate may introduce an actual
      // action. Keep such mixed statements on the normal conservative path.
      if (/但|却|而是|不过|然后|接着|再|并|同时|以及|和|也|或者/.test(clause.slice(denial[0].length))) return false;
      // Negation must apply directly to the single recognized predicate:
      // e.g. "不停地使用" or "不接触物品就打开瓶子" is not a denial of all actions.
      if (predicates.length !== 1 || !/^(?:想|要|会|准备|打算)?$/.test(clause.slice(denial[0].length, predicates[0].start))) return false;
      hasDenial = true;
      continue;
    }
    if (predicates.length) return false;
    const description = clause.replace(/^(?:我)?(?:(?:仍然|仍|继续|只是|只|正|先))*/, "");
    const stationary = /^(?:留|停留|停|待|站|坐)在(.+)$/.exec(description);
    const listening = /^(?:(?:安静地?|静静地?))?(?:听|聆听|倾听)(?:着|一会儿?|一下)?.+$/.test(description);
    if (!(stationary && currentPlaces.has(stationary[1])) && !listening) return false;
    hasPassiveDescription = true;
  }
  return hasPassiveDescription && hasDenial;
}

function inferCurrentSceneObservation(text: string, model: SceneInteractionModel, mentions: Mention[]): InteractionInference | null {
  if (!model.location) return null;
  if (mentions.some((mention) => mention.type !== "LOCATION" || mention.entity.entityKey !== model.location!.entityKey)) return null;
  const command = normalize(actionCommand(text));
  const match = /^(?:观察|查看|检查|调查|看看|看一看)(?:一下|一眼)?(.+?)(?:一下|一眼|吧)*$/.exec(command);
  if (!match) return null;
  const target = match[1];
  const deictic = /^(?:周围|四周|这里|此处|现场|当前地点|当前场景|附近|当前房间)$/.test(target);
  const explicit = interactionEntityNames(model.location).includes(target);
  if (!deictic && !explicit) return null;
  const candidates = model.actionGroups.flatMap((group) => group.actions.map((action) => ({ group, action })))
    .filter((item) => isCurrentSceneObservation(item, model) || (item.group.targetType === "SELF"
      && ["inspect", "observe", "investigate", "inspect_location"].includes(item.action.intent.toLowerCase())));
  // For an explicit place name its own authored action is more specific. Never
  // skip a disabled place action in favor of a generic SELF alternative.
  const locationActions = candidates.filter((item) => item.group.targetType === "LOCATION");
  return chooseRoutine(explicit && locationActions.length ? locationActions : candidates);
}

function chooseRoutine(candidates: SceneInteraction[]): InteractionInference {
  if (!candidates.length) return { status: "blocked", message: "当前没有匹配的日常行动，请从人物与地点或角色与背包选择可用行动。" };
  if (candidates.length > 1) return { status: "ambiguous", message: `有多个匹配行动：${candidates.map(({ action }) => action.label).join("、")}。请明确选择一个。` };
  const selected = candidates[0];
  return selected.action.available ? { status: "matched", ...selected }
    : { status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: selected.action.reasons.filter(Boolean).join("；") || "这个行动当前不可用。" };
}

/** Bind ordinary text to the same authored action as its button. Never invent
 * an action from a verb, or discard unavailable candidates in favor of chat. */
/** 这里能做的日常动作（按钮上的字）。对不上时把它们列出来，玩家知道该点哪个、怎么写（灯塔：
 *  「我先用擦镜布把透镜擦干净，再点上灯」只得到「当前没有匹配的日常行动」）。 */
function choresHint(model: SceneInteractionModel): string {
  const labels = [...new Set(model.actionGroups.filter((group) => group.targetType === "SELF" || group.targetType === "ITEM")
    .flatMap((group) => group.actions.filter((action) => action.available && !["dialogue", "talk", "ask", "chat"].includes(action.intent.toLowerCase()))
      .map((action) => action.label)))].slice(0, 6);
  return labels.length ? `这里能做的有：${labels.join("、")}。一次做一件，点下方按钮或直接写其中一个。` : "";
}

function inferRoutineInteraction(text: string, model: SceneInteractionModel, mentions: Mention[]): InteractionInference | null {
  // An addressed NPC keeps the whole utterance, including suggestions to rest
  // or eat. This must run before matching names of the player's own actions.
  const addressed = distinctTargets(mentions.filter((mention) => mention.type === "ACTOR" && (
    (mention.start === 0 && /^[，,:：]/.test(text.slice(mention.end)))
    || (/^(?:我)?(?:向|对)$/.test(text.slice(0, mention.start)) && /^(?:说|说道|表示|说声)/.test(text.slice(mention.end)))
  )));
  if (addressed.length) {
    if (addressed.length > 1) return { status: "ambiguous", message: "这句话可能指向多个人物，请明确交谈对象。" };
    return chooseRoutine(model.actionGroups.filter((group) => group.targetType === "ACTOR" && group.targetKey === addressed[0].entity.entityKey)
      .flatMap((group) => group.actions.map((action) => ({ group, action }))).filter(isNpcDialogueInteraction));
  }
  if (mentions.some((mention) => mention.type === "ACTOR" && mention.start === 0)
    && routineWords.test(text)) return { status: "no-match" };
  if (mentions.some((mention) => mention.type === "ACTOR" && (
    mention.start === 0
    || /^(?:我)?(?:向|对|和|跟|问|询问|追问|告诉)$/.test(text.slice(0, mention.start))
  ))) return null;
  const command = actionCommand(text);
  const ordinary = model.actionGroups.filter((group) => group.targetType === "SELF" || group.targetType === "ITEM")
    .flatMap((group) => group.actions.filter((action) => !["dialogue", "talk", "ask", "chat"].includes(action.intent.toLowerCase()))
      .map((action) => ({ group, action })));
  const exact = ordinary.filter(({ action }) => actionLabelCommand(action.label) === command
    || actionCommand(normalize(action.label)) === command);
  // The command may start with a place/item name such as 整理桌 or 休息台.
  // Match predicates outside full public names; retain offsets and keep looking
  // for a real verb after a name. actionCommand removed prefixes, so its name
  // spans must be computed from this same command rather than the original text.
  const commandMentions = mentionsIn(command, model);
  const firstVerb = [...command.matchAll(new RegExp(routineWords.source, "g"))].find((match) =>
    !commandMentions.some((mention) => match.index! >= mention.start
      && match.index! + match[0].length <= mention.end));
  const verb = firstVerb?.index === 0 ? firstVerb[0] : undefined;
  if (!exact.length && !verb) {
    const mentionedVerb = firstVerb;
    const prefix = mentionedVerb ? command.slice(0, mentionedVerb.index) : "";
    if (mentionedVerb && /不|别|没|未|如果|假如|假设|要是|是否|能否|能不能|可以|能|昨天|前天|刚才|已经|曾经|上次/.test(prefix)) {
      return { status: "blocked", message: "这句话是否执行行动尚不明确，请明确本次要做的动作；否定、假设或询问不会直接结算。" };
    }
    if (mentionedVerb && /^(?:他|她|它|他们|她们|它们|有人|别人|对方)/.test(prefix)) return { status: "no-match" };
    return null;
  }
  // A leading verb is not enough to authorize settlement: the rest may ask
  // about the action, defer it, or require another action first.
  if (isUnconfirmedAction(command)) {
    return { status: "blocked", message: "这句话是否现在执行尚不明确，请明确本次动作；询问、暂缓或有前置步骤时不会直接结算。" };
  }
  if (hasCompoundActions(command)) {
    return { status: "ambiguous", message: `请明确一次要执行的一个行动；多个连续行动不会一起结算。${choresHint(model)}` };
  }
  if (exact.length) return chooseRoutine(exact);
  const intents = routineIntents[verb!];
  const isItem = ["喝", "饮用", "吃", "服用", "吞服", "使用", "用"].includes(verb!);
  if (isItem) {
    const targets = distinctTargets(mentions.filter((mention) => mention.type === "ITEM"));
    if (targets.length > 1) return { status: "ambiguous", message: "这句话包含多个物品，请选择本次实际使用的一个。" };
    if (!targets.length) return { status: "blocked", message: "请明确当前持有的物品名称，不能使用未确认持有的物品。" };
    if (mentions.some((mention) => mention.type === "ACTOR" && mention.end <= targets[0].start
      && text.slice(mention.end, targets[0].start).includes("的"))) {
      return { status: "blocked", message: "描述中的物品归属不明确，不能用自己的同名物品代替他人物品。请明确选择当前持有的物品。" };
    }
    const forItem = ordinary.filter(({ group, action }) => group.targetType === "ITEM"
      && group.targetKey === targets[0].entity.entityKey && intents.includes(action.intent.toLowerCase()));
    if (!forItem.length) return { status: "blocked", message: `没有直接使用「${targets[0].entity.name}」的行动。${choresHint(model)}` };
    return chooseRoutine(forItem);
  }
  const candidates = ordinary.filter(({ group, action }) => group.targetType === "SELF" && intents.includes(action.intent.toLowerCase()));
  const waiting = verb === "等待" || verb === "等候";
  // An intention to wait does not create a timed action in worlds without one.
  if (waiting && !candidates.length) return null;
  // For named chores, a verb alone must not choose a different object. A full
  // label prefix may have a harmless purpose suffix; otherwise require choice.
  // Waiting for a person/event or for an authored duration requires its complete
  // label; a generic wait must not absorb arbitrary conditions or time spans.
  const named = waiting ? [] : candidates.filter(({ action }) => {
    const label = actionLabelCommand(action.label);
    // A bare verb is not a named chore: “休息间旁听窗声” must not settle
    // “稍作休息”. Bare verbs still require the harmless remainder below.
    return label.length > verb!.length && command.startsWith(label);
  });
  if (named.length) return chooseRoutine(named);
  const remainder = command.slice(verb!.length);
  if (!/^(?:一下|一会儿?|会儿?|片刻|一阵|吧|一下吧)*$/.test(remainder)) {
    return { status: "blocked", message: `这次描述未匹配明确的日常行动，请选择对应动作，避免操作错误对象。${choresHint(model)}` };
  }
  return chooseRoutine(candidates);
}

function directTargets(text: string, mentions: Mention[], start: number, end: number): Mention[] {
  const after = mentions.filter((mention) => mention.start >= end)
    .sort((a, b) => a.start - b.start || b.end - a.end);
  const first = after.find((mention) => /^(?:一下|一问|向|对|和|跟|到|往|那位|这位|那个|这个)*$/.test(text.slice(end, mention.start)));
  if (first) {
    const direct = after.filter((mention) => mention.start === first.start);
    let cursor = Math.max(...direct.map((mention) => mention.end));
    for (const mention of after) {
      if (mention.start >= cursor && /^(?:和|与|及|、|还有|以及|或者|或|跟)$/.test(text.slice(cursor, mention.start))) {
        direct.push(...after.filter((other) => other.start === mention.start));
        cursor = mention.end;
      }
    }
    return distinctTargets(direct);
  }
  const before = mentions.filter((mention) => mention.end <= start)
    .sort((a, b) => b.end - a.end || a.start - b.start);
  const last = before.find((mention) => /^[，,：:]*$/.test(text.slice(mention.end, start)));
  if (!last) return distinctTargets(mentions);
  const direct = before.filter((mention) => mention.end === last.end);
  let cursor = Math.min(...direct.map((mention) => mention.start));
  for (const mention of before) {
    if (mention.end <= cursor && /^(?:和|与|及|、|还有|以及|或者|或|跟)$/.test(text.slice(mention.end, cursor))) {
      direct.push(...before.filter((other) => other.end === mention.end));
      cursor = mention.start;
    }
  }
  return distinctTargets(direct);
}

/** 场上只有一个能交谈的人时，带问号或「你/您」的话就是对他说的（「师傅早。今天先做什么？还有……
 *  那把壶还没找着吗？」不点名也是问周师傅）。原先这类话里的「找」被当成动作、又因「没」被挡下，
 *  玩家只能花钱让 AI 匹配。点名、选中目标、对上可执行动作或提到物品地点的情况不受影响。 */
function soleListener(text: string, model: SceneInteractionModel): SceneInteraction | null {
  if (!/[？?]|你|您/.test(text)) return null;
  const listeners = model.actionGroups.filter((group) => group.targetType === "ACTOR")
    .flatMap((group) => group.actions.filter((action) => action.available && action.intent.toLowerCase() === "talk")
      .map((action) => ({ group, action })));
  return listeners.length === 1 ? listeners[0] : null;
}

export function inferSceneInteraction(input: string, model: SceneInteractionModel | null): InteractionInference {
  const inferred = inferFromText(input, model);
  if (inferred.status === "matched" || (inferred.status === "blocked" && inferred.reasonCode) || !model) return inferred;
  // 提到物品、地点或事件时仍按原规则处理：否定、询问或假设不会变成对这些对象的行动或旁白
  const text = normalize(input);
  if (mentionsIn(withoutQuotedInstructions(text, model), model).some((mention) => mention.type !== "ACTOR")) return inferred;
  const listener = soleListener(text, model);
  return listener ? { status: "matched", ...listener } : inferred;
}

/** 「茶库门口」「库房门前」是站的位置，不是要进去：真实茶馆世界「我走到茶库门口，凑近些看看门上的锁」
 *  原先直接走进了茶库，而要查的门在天井。 */
function isDoorway(text: string, mention: Mention): boolean {
  return mention.type === "LOCATION" && /^的?(?:门口|门前|门外|门边)/.test(text.slice(mention.end));
}

function inferFromText(input: string, model: SceneInteractionModel | null): InteractionInference {
  const original = normalize(input);
  if (!original || !model) return { status: "no-match" };
  const locked = sceneFreeInputBlockReason(model);
  if (locked) return { status: "blocked", reasonCode: "SCENE_LOCKED", message: locked };
  const text = withoutQuotedInstructions(original, model);
  const allMentions = mentionsIn(text, model);
  const doorways = allMentions.filter((mention) => isDoorway(text, mention));
  const mentions = allMentions.filter((mention) => !doorways.includes(mention));
  if (isNonExecutingNarration(text, model)) return { status: "no-match" };
  const routine = inferRoutineInteraction(text, model, mentions);
  if (routine) return routine;
  const observation = inferCurrentSceneObservation(text, model, mentions);
  if (observation) return observation;
  // Match the earliest action verb, not a noun's type. "问老陈怎么去院子"
  // targets the person being asked, rather than turning into travel.
  const verbs = intentRules.flatMap((rule) => [...text.matchAll(rule.words)]
    .filter((match) => !mentions.some((mention) => match.index! >= mention.start && match.index! < mention.end))
    .map((match) => ({ rule, start: match.index!, end: match.index! + match[0].length }))
    .filter((verb) => !(verb.rule.intents.includes("travel") && doorways.some((mention) => mention.start === verb.end))));
  verbs.sort((a, b) => a.start - b.start || b.end - a.end);
  const verb = verbs[0];
  if (verb && !verb.rule.intents.some((intent) => ["talk", "dialogue", "ask", "chat"].includes(intent))) {
    const prefix = text.slice(0, verb.start);
    if (/不|别|没|未|如果|假如|假设|要是|能否|能不能|可以|昨天|前天|刚才|已经|曾经|上次/.test(prefix)
      || isUnconfirmedAction(text)) {
      return { status: "blocked", message: "这句话是否现在执行尚不明确；否定、询问或假设不会直接触发行动。" };
    }
    if (hasCompoundActions(text)) return { status: "ambiguous", message: "请一次明确执行一个行动，多个步骤不会部分结算。" };
    if (/^(?:他|她|它|他们|她们|它们|有人|别人|对方)/.test(prefix)
      || mentions.some((mention) => mention.type === "ACTOR" && mention.end <= verb.start)) return { status: "no-match" };
  }
  // Mentioning an item or place is not an instruction to operate it. This also
  // applies to unavailable objects and to descriptions naming several objects.
  // Direct NPC greetings and authored action labels still resolve as before.
  const actorGreeting = !verb && mentions.some((mention) => mention.type === "ACTOR" && mention.start === 0);
  if (!verb && !actorGreeting) return { status: "no-match" };
  if (!mentions.length) {
    // 随意看看窗外、天花板这类未建模的环境细节只是感官描写，不产生机械结果；
    // 交给普通旁白与正文验收（不得补造发现），而不是挡在「查看行动选项」。
    // 调查、检查、使用、移动等仍要求已知目标，避免为不存在的对象开出行动。
    if (verb && casualLookWords.test(text.slice(verb.start, verb.end))) return { status: "no-match" };
    return verb && !verb.rule.intents.some((intent) => ["talk", "dialogue", "ask", "chat"].includes(intent))
      ? { status: "blocked", message: "当前场景没有与这次行动匹配的已知目标，请从人物与地点选择实际可用的行动。" }
      : { status: "no-match" };
  }
  const candidates = verb
    ? directTargets(text, mentions.filter((mention) => verb.rule.types.includes(mention.type)), verb.start, verb.end)
    : distinctTargets(mentions.filter((mention) => actorGreeting ? mention.type === "ACTOR" : true));
  if (!candidates.length) return verb && !verb.rule.intents.some((intent) => ["talk", "dialogue", "ask", "chat"].includes(intent))
    ? { status: "blocked", message: "这次动作没有匹配的目标，请选择当前场景中的实际行动。" }
    : { status: "no-match" };
  if (candidates.length > 1) {
    return { status: "ambiguous", message: `这句话可能指向多个目标：${candidates.map(({ entity }) => entity.name).join("、")}。请明确本次行动的目标。` };
  }
  const { entity, type } = candidates[0];
  if (type === "LOCATION" && entity.entityKey === model.location?.entityKey
    && verb?.rule.intents.some((intent) => ["travel", "move"].includes(intent))) {
    return { status: "blocked", message: `你已经在${entity.name}，请选择其他地点或当前地点行动。` };
  }
  const groups = model.actionGroups.filter((group) => group.targetType === type && group.targetKey === entity.entityKey);
  const allActions = groups.flatMap((group) => group.actions.map((action) => ({ group, action })));
  const intents = verb?.rule.intents ?? (actorGreeting ? ["talk", "dialogue", "ask", "chat"] : []);
  if (!intents.length && allActions.some(({ action }) => action.available)) return { status: "no-match" };
  let actions = allActions.filter(({ action }) => intents.includes(action.intent.toLowerCase()));
  // 看、翻一件物品时，世界自己定义的阅读动作（白鸥角灯塔「翻阅灯塔日志」的 intent 是 read_logbook）
  // 也算；宿主的「查看…的已有资料」不在其内
  if (!actions.length && type === "ITEM" && verb?.rule.intents.includes("inspect")) {
    actions = allActions.filter(({ action }) => !action.id.startsWith("host:")
      && (/^(?:read|examine|inspect|look|study)/.test(action.intent.toLowerCase()) || /^(?:翻阅|阅读|翻看)/.test(action.label)));
  }
  if (!actions.length) {
    return { status: "blocked", message: `当前没有与“${entity.name}”及这次意图匹配的行动，请选择该目标的可用行动。` };
  }
  if (actions.length > 1) {
    return { status: "ambiguous", message: `“${entity.name}”有多个匹配行动：${actions.map(({ action }) => action.label).join("、")}。请直接选择一个行动。` };
  }
  const selected = actions[0];
  if (!selected.action.available) {
    return { status: "blocked", reasonCode: "ACTION_UNAVAILABLE", message: selected.action.reasons.filter(Boolean).join("；") || `当前无法${selected.action.label}。` };
  }
  return { status: "matched", ...selected };
}

type SubmissionFields = Omit<GenerateNarrativeTurnInput, "worldbookId" | "branchId">;
export type PreparedSceneSubmission =
  | { status: "ready"; submission: SubmissionFields }
  | { status: "blocked" | "ambiguous"; message: string };

/** The same guard and payload builder is used by typing, choices and buttons. */
const DIALOGUE_INTENTS = ["talk", "dialogue", "ask", "chat"];

export function prepareSceneSubmission({ input, model, choice, interaction, dialogueTarget, isFirstTurn = false }: {
  input: string;
  model: SceneInteractionModel | null;
  choice?: NarrativeChoice;
  interaction?: SceneInteraction;
  dialogueTarget?: SceneInteraction;
  isFirstTurn?: boolean;
}): PreparedSceneSubmission {
  let resolved: SceneInteraction | undefined;
  if (!choice && !interaction) {
    const locked = sceneFreeInputBlockReason(model);
    if (locked) return { status: "blocked", message: locked };
  }
  if (choice) {
    if (!choice.available) return { status: "blocked", message: choice.reasons.join("；") || "当前选项不可用。" };
  } else if (interaction || dialogueTarget) {
    const selected = interaction ?? dialogueTarget!;
    if (model?.mode === "STORY_LOCKED") return { status: "blocked", message: sceneFreeInputBlockReason(model)! };
    if (dialogueTarget && !interaction) {
      if (!isNpcDialogueInteraction(dialogueTarget)) return { status: "blocked", message: "请选择一个可交谈的人物。" };
      if (!input.trim()) return { status: "blocked", message: `请输入想对${dialogueTarget.group.targetName}说的话。` };
    }
    const group = model?.actionGroups.find((group) => group.targetType === selected.group.targetType && group.targetKey === selected.group.targetKey);
    const action = group?.actions.find((action) => action.id === selected.action.id);
    if (!group || !action) return { status: "blocked", message: "当前场景已没有这个行动，请重新选择。" };
    if (!action.available) return { status: "blocked", message: action.reasons.join("；") || "当前行动不可用。" };
    resolved = { group, action };
    if (dialogueTarget && !interaction && !isNpcDialogueInteraction(resolved)) return { status: "blocked", message: "当前行动已不再是人物交谈，请重新选择。" };
    const travelBlock = currentLocationTravel(resolved, model);
    if (travelBlock) return { status: "blocked", message: travelBlock };
  } else if (input.trim() || !isFirstTurn) {
    if (!model) return { status: "blocked", message: "地点交互尚未加载，请稍后再试。" };
    if (!input.trim()) return { status: "blocked", message: "请选择一个选项或输入你的行动。" };
    const inference = inferSceneInteraction(input, model);
    if (inference.status === "blocked" || inference.status === "ambiguous") return inference;
    if (inference.status === "matched") resolved = inference;
    // 没对上行动的自由输入由宿主按对话行动执行：人物交谈或世界自带的「说点什么」。当前一个可用的
    // 对话行动都没有时宿主一定拒绝（草原世界河湾没有人、也没有「说点什么」：「蹲到水边看看泥地上
    // 有什么印子」只得到「本轮生成未完成」）。在这里就说清楚，不发请求。
    const canSpeakFreely = model.actionGroups.some((group) => group.actions.some((action) =>
      action.available && DIALOGUE_INTENTS.includes(action.intent.toLowerCase())));
    if (!resolved && !canSpeakFreely) {
      const here = model.actionGroups.find((group) => group.targetType === "LOCATION" && group.targetKey === model.location?.entityKey)
        ?.actions.find((action) => action.available && action.intent.toLowerCase().startsWith("inspect"));
      const example = here ? `例如写“${here.label}”或点下方按钮` : "或从下方行动里选一个";
      return { status: "blocked", message: `这里没有可以交谈的人，这句话也没对上可做的行动。请写明要做的动作（${example}）。草稿已保留。` };
    }
  }
  return {
    status: "ready",
    submission: {
      mode: choice || resolved ? "CHOICE" : "DIALOGUE",
      selectedChoice: resolved?.action.label ?? (choice ? choice.id || choice.label : null),
      customInput: choice || interaction ? null : input.trim() ? input : null,
      targetEntityType: resolved?.group.targetType === "SELF" ? null : resolved?.group.targetType ?? null,
      targetEntityKey: resolved?.group.targetType === "SELF" ? null : resolved?.group.targetKey ?? null,
      actionId: resolved?.action.id ?? null,
      interactionMode: model?.mode ?? null,
    },
  };
}
