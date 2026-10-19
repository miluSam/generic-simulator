#!/usr/bin/env node
// 自动试玩（架构重设计阶段 0）：通过调试端口驱动正在运行的调试版应用，由默认文字模型扮演玩家
// （应用的调试命令 playtest_player_line 代为调用，密钥不经过本脚本），像玩家一样在界面上输入、点按钮、
// 开启下一章，记录对不上的输入、旁白、步骤完成、章节开启的等待与被拒。
//
// 前提：调试版应用以 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 启动。
// 只玩为测试新建的世界：会在该世界的当前分支上真实推进剧情。
//
// 用法：node scripts/playtest/run.mjs --world "<世界名>" [--chapters 3] [--max-turns 60] [--report <路径>]
import fs from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const option = (name, fallback) => { const index = args.indexOf(`--${name}`); return index >= 0 ? args[index + 1] : fallback; };
const worldName = option("world");
if (!worldName) { console.error("需要 --world <世界名>"); process.exit(2); }
const targetChapters = Number(option("chapters", "3"));
const maxTurns = Number(option("max-turns", "60"));
const reportPath = option("report", path.join(".codex-tmp", "playtest", `${worldName}-${new Date().toISOString().replace(/[:.]/g, "-")}.json`));
const port = option("port", "9333");

// ── 调试端口 ──
const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const ws = new WebSocket(pages.find((page) => page.type === "page").webSocketDebuggerUrl);
let nextId = 0;
const pending = new Map();
ws.onmessage = (event) => { const message = JSON.parse(event.data); pending.get(message.id)?.(message); pending.delete(message.id); };
await new Promise((resolve) => (ws.onopen = resolve));
const evaluate = (expression) => new Promise((resolve) => {
  const id = ++nextId;
  pending.set(id, (message) => resolve(message.result?.result?.value ?? (message.result?.exceptionDetails ? { __error: message.result.exceptionDetails.exception?.description } : undefined)));
  ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
});
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// ── 页面读写 ──
const SYSTEM_BUTTONS = new Set(["状态栏", "剧情与任务", "角色与背包", "人物与地点", "更多", "查看本轮进展", "查看步骤与材料", "匹配这段输入（AI）",
  "查看行动选项", "发送", "收起", "显示", "按当前目标调查", "待确认", "处理中…", "查看已有资料", "◐", "修订这份预案", "不修订，重新生成一份", "开启下一段剧情"]);
const INPUT = `document.querySelector('main textarea[placeholder^="描述具体行动"]')`;
const SEND = `[...document.querySelectorAll('main button')].find(b => /^(发送|待确认|处理中…|按当前目标调查|查看行动选项|查看已有资料)$/.test(b.textContent.trim()))`;
const BUSY = `(!!document.querySelector('.turn-phase, .play-waiting') || /正在接上备好的下一段|正在生成|正在核验/.test(document.querySelector('main')?.innerText || ''))`;

async function openWorld() {
  const found = await evaluate(`(() => { const b = [...document.querySelectorAll('aside button, button')].find(x => x.innerText.split('\\n').includes(${JSON.stringify(worldName)})); b?.click(); return !!b })()`);
  if (!found) throw new Error(`侧栏里没有世界「${worldName}」`);
  for (let i = 0; i < 30; i++) { await sleep(500); if (await evaluate("!!document.querySelector('.play-turn')")) return; }
  throw new Error("没有进入游玩页");
}

async function readScreen() {
  return evaluate(`(() => {
    const main = document.querySelector('main');
    const turns = [...document.querySelectorAll('.play-turn')].slice(-2).map(t => t.innerText.replace(/查看本轮进展|查看步骤与材料/g, '').trim());
    const actions = [...new Set([...main.querySelectorAll('button')].map(b => b.textContent.trim().replace(/(低|中|高)$/, ''))
      .filter(t => t && !${JSON.stringify([...SYSTEM_BUTTONS])}.includes(t)))];
    const pick = (selector) => document.querySelector(selector)?.innerText?.trim() || '';
    const feedback = [...main.querySelectorAll('p, div')].map(e => e.childElementCount ? '' : e.textContent.trim())
      .filter(t => /对不上|没有直接|当前没有|这里能做的有|一次做一件|尚不明确|多个目标|请明确|尚未发送/.test(t)).slice(-2);
    const text = main.innerText;
    return {
      turns, actions, feedback,
      nextStep: pick('.play-next-step'), notice: pick('.play-notice'),
      chapterDone: /这一段已完成/.test(text), canOpen: [...main.querySelectorAll('button')].some(b => /^(开启下一段剧情|修订这份预案|不修订，重新生成一份)$/.test(b.textContent.trim())),
      busy: ${BUSY},
    };
  })()`);
}

function screenText(screen) {
  return [
    "【最近的剧情】", ...screen.turns,
    screen.nextStep && `【下一步提示】${screen.nextStep.replace(/\n+/g, " ")}`,
    screen.notice && `【提示】${screen.notice}`,
    ...screen.feedback.map((text) => `【你的上一句】${text}`),
    screen.chapterDone && "【这一段已完成】可以开启下一段剧情",
    `【可以做的动作】${screen.actions.join("、")}`,
  ].filter(Boolean).join("\n");
}

async function playerLine(screen, recent) {
  const result = await evaluate(`window.__TAURI_INTERNALS__.invoke('playtest_player_line', { input: ${JSON.stringify({ worldbookId: null, screen: screenText(screen), recent })} }).then(v => ({ ok: v }), e => ({ error: String(e) }))`);
  if (!result || result.error) throw new Error(`扮演玩家失败：${result?.error ?? "无响应"}`);
  return result.ok;
}

async function waitIdle(limitSeconds = 300) {
  const start = Date.now();
  for (let i = 0; i < limitSeconds * 2; i++) {
    await sleep(500);
    const state = await evaluate(`({ busy: ${BUSY}, typing: !!document.querySelector('[data-typing], .typewriter-caret'), send: (${SEND})?.textContent.trim() || null })`);
    if (state.send === "待确认") { await evaluate(`(${SEND}).click()`); continue; }
    if (i > 3 && !state.busy && !state.typing && state.send !== "处理中…") break;
  }
  return Math.round((Date.now() - start) / 100) / 10;
}

async function lastTurn() {
  return evaluate(`(() => { const turns = document.querySelectorAll('.play-turn'); const t = turns[turns.length - 1]?.innerText || '';
    return { stepDone: /目标步骤已完成|本章步骤已完成/.test(t), noChange: /本轮未记录状态变化/.test(t), chapterDone: /本章步骤已完成/.test(t),
      prose: (document.querySelectorAll('.play-turn')[turns.length - 1]?.querySelector('.play-prose')?.innerText || '').slice(0, 300) } })()`);
}

async function openChapter() {
  const attempts = [];
  for (let attempt = 0; attempt < 3; attempt++) {
    const label = await evaluate(`(() => { const bs = [...document.querySelectorAll('main button')]; const b = bs.find(x => x.textContent.trim() === '修订这份预案')
      || bs.find(x => x.textContent.trim() === '开启下一段剧情') || bs.find(x => x.textContent.trim() === '不修订，重新生成一份'); b?.click(); return b?.textContent.trim() || null })()`);
    if (!label) break;
    const seconds = await waitIdle(600);
    const notice = await evaluate(`document.querySelector('.play-notice')?.innerText?.slice(0, 300) || null`);
    const opened = !(await evaluate(`/这一段已完成/.test(document.querySelector('main').innerText)`));
    attempts.push({ clicked: label, seconds, opened, notice });
    if (opened) break;
  }
  return attempts;
}

// ── 试玩 ──
await openWorld();
const report = { kind: "PLAYTEST_RUN", world: worldName, startedAt: new Date().toISOString(), targetChapters, maxTurns, turns: [], chapters: [], summary: null };
const save = () => { fs.mkdirSync(path.dirname(reportPath), { recursive: true }); fs.writeFileSync(reportPath, JSON.stringify(report, null, 1)); };
const recent = [];
let chaptersOpened = 0;
for (let turn = 1; turn <= maxTurns && chaptersOpened < targetChapters; turn++) {
  const screen = await readScreen();
  if (screen.busy) { await waitIdle(); continue; }
  // 扮演玩家偶尔给不出可用的一句（盐埕澳第 28 轮）：重试一次，仍不行就结束本局并照常写总结
  let line;
  try { line = await playerLine(screen, recent); } catch {
    try { line = await playerLine(screen, recent); } catch (error) { report.stoppedBy = String(error.message); break; }
  }
  recent.push(line);
  const entry = { turn, line, nextStep: screen.nextStep.replace(/\n+/g, " ").slice(0, 120) };
  if (/开启下一段剧情/.test(line) && screen.canOpen) {
    entry.mode = "OPEN_CHAPTER";
    const attempts = await openChapter();
    report.chapters.push({ afterTurn: turn, attempts, opened: attempts.some((item) => item.opened), seconds: attempts.reduce((sum, item) => sum + item.seconds, 0) });
    if (attempts.some((item) => item.opened)) chaptersOpened++;
  } else if (screen.actions.includes(line.trim())) {
    entry.mode = "BUTTON";
    await evaluate(`[...document.querySelectorAll('main button')].find(b => b.textContent.trim().replace(/(低|中|高)$/, '') === ${JSON.stringify(line.trim())})?.click()`);
    entry.seconds = await waitIdle();
    Object.assign(entry, await lastTurn());
  } else {
    await evaluate(`(() => { const t = ${INPUT}; const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set; set.call(t, ${JSON.stringify(line)}); t.dispatchEvent(new Event('input', { bubbles: true })); return 1 })()`);
    await sleep(400);
    const send = await evaluate(`(${SEND})?.textContent.trim() || null`);
    entry.sendLabel = send;
    if (send === "查看行动选项" || !send) {
      entry.mode = "UNMATCHED";
      entry.feedback = (await readScreen()).feedback;
    } else {
      entry.mode = send === "按当前目标调查" ? "STEP_CONFIRM" : "SENT";
      await evaluate(`(${SEND}).click()`);
      entry.seconds = await waitIdle();
      Object.assign(entry, await lastTurn());
    }
  }
  report.turns.push(entry);
  console.log(JSON.stringify(entry));
  save();
}

const turns = report.turns.filter((item) => item.mode !== "OPEN_CHAPTER");
report.summary = {
  turns: turns.length,
  unmatched: turns.filter((item) => item.mode === "UNMATCHED").length,
  pickedButton: turns.filter((item) => item.mode === "BUTTON").length,
  stepConfirm: turns.filter((item) => item.mode === "STEP_CONFIRM").length,
  sentNoChange: turns.filter((item) => item.mode === "SENT" && item.noChange).length,
  stepsDone: turns.filter((item) => item.stepDone).length,
  chaptersOpened,
  chapterAttempts: report.chapters.reduce((sum, item) => sum + item.attempts.length, 0),
  chapterSeconds: report.chapters.map((item) => item.seconds),
  meanTurnSeconds: turns.length ? Math.round(turns.filter((item) => item.seconds).reduce((sum, item) => sum + item.seconds, 0) / Math.max(1, turns.filter((item) => item.seconds).length) * 10) / 10 : null,
};
report.finishedAt = new Date().toISOString();
save();
console.log("总结", JSON.stringify(report.summary));
console.log("报告", reportPath);
ws.close();
