#!/usr/bin/env node
// 创作度量（架构重设计阶段 0 的基线）：从应用数据库的只读副本统计建世界与续章的来回次数、
// 核验被拒与等待。只读，不调用模型。
//
// 用法：node scripts/metrics/authoring-stats.cjs <数据库路径> [--since 2026-10-17] [--json]
//
// 建世界：未绑定世界的共创调用（world_generation_dialogue、蓝图、核验、措辞修订）按时间切成会话，
// 相邻两次调用间隔超过 30 分钟、或两次调用之间建成了一个世界，算新会话；会话结束后 15 分钟内有新世界创建，算建成。
// 新模型共创里本地检查不通过时自动交回作者的修正调用（不经过玩家）不算玩家回合，单独计数。
// 续章：按（世界、分支、章节来源节点 headNodeId）分组；该来源节点下有 CHAPTER 节点算开启成功。
// 后台预备失败（CONTINUATION_PREPARATION_REJECTED）单独计数，不算玩家等待。
"use strict";
const { DatabaseSync } = require("node:sqlite");

const args = process.argv.slice(2);
const dbPath = args.find((arg) => !arg.startsWith("--"));
if (!dbPath) {
  console.error("用法：node scripts/metrics/authoring-stats.cjs <数据库路径> [--since YYYY-MM-DD] [--json]");
  process.exit(2);
}
const sinceIndex = args.indexOf("--since");
const since = sinceIndex >= 0 ? args[sinceIndex + 1] : "0000-00-00";
const asJson = args.includes("--json");
const db = new DatabaseSync(dbPath, { readOnly: true });

const time = (text) => Date.parse(`${text.replace(" ", "T")}Z`);
const seconds = (ms) => Math.round(ms / 100) / 10;
const sum = (items, pick) => items.reduce((total, item) => total + (pick(item) || 0), 0);
const mean = (values) => (values.length ? Math.round((values.reduce((a, b) => a + b, 0) / values.length) * 10) / 10 : null);

const REVIEW = "story.authoring_evidence_review";
const HEAD = /\\?"headNodeId\\?":(\d+)/;
const REVISION = /\\?"revisionOfReviewCallId\\?":(\d+)/;
const AUTO_FIX = "按上面的本地检查问题修正草案";
const CREATION_SKILLS = ["world_generation_dialogue", "meta.world_skill_blueprint", REVIEW, "story.authoring_span_repair"];

// ── 建世界 ──
const creationCalls = db.prepare(
  `SELECT id, skillKey, errorType, latencyMs, createdAt, instr(skill, '${AUTO_FIX}') > 0 AS autoFix FROM LlmCallLog
   WHERE worldbookId IS NULL AND skillKey IN (${CREATION_SKILLS.map(() => "?").join(",")}) AND createdAt >= ?
   ORDER BY createdAt, id`,
).all(...CREATION_SKILLS, since);
const worlds = db.prepare("SELECT id, name, createdAt FROM Worldbook WHERE createdAt >= ? ORDER BY createdAt").all(since);
const sessions = [];
for (const call of creationCalls) {
  const last = sessions.at(-1);
  const previous = last && time(last.calls.at(-1).createdAt);
  const builtBetween = last && worlds.some((world) => time(world.createdAt) >= previous && time(world.createdAt) <= time(call.createdAt));
  if (!last || time(call.createdAt) - previous > 30 * 60 * 1000 || builtBetween) sessions.push({ calls: [call] });
  else last.calls.push(call);
}
const claimed = new Set();
const creation = sessions.map((session) => {
  const start = time(session.calls[0].createdAt);
  const end = time(session.calls.at(-1).createdAt);
  const world = worlds.find((item) => !claimed.has(item.id) && time(item.createdAt) >= start && time(item.createdAt) - end <= 15 * 60 * 1000);
  if (world) claimed.add(world.id);
  const reviews = session.calls.filter((call) => call.skillKey === REVIEW);
  return {
    start: session.calls[0].createdAt,
    created: world ? { id: world.id, name: world.name } : null,
    playerRounds: session.calls.filter((call) => call.skillKey === "world_generation_dialogue" && !call.autoFix).length,
    autoFixes: session.calls.filter((call) => call.skillKey === "world_generation_dialogue" && call.autoFix).length,
    reviews: reviews.length,
    reviewRejected: reviews.filter((call) => call.errorType === "AUTHORING_REVIEW_REJECTED").length,
    spanRepairs: session.calls.filter((call) => call.skillKey === "story.authoring_span_repair").length,
    modelWaitSeconds: seconds(sum(session.calls, (call) => call.latencyMs)),
    reviewWaitSeconds: seconds(sum(reviews, (call) => call.latencyMs)),
    wallMinutes: Math.round((end - start) / 6000) / 10,
  };
});

// ── 续章 ──
const continuationCalls = db.prepare(
  `SELECT id, worldbookId, branchId, skillKey, errorType, latencyMs, createdAt, skill FROM LlmCallLog
   WHERE worldbookId IS NOT NULL AND (skillKey = 'story.continuation' OR (skillKey = ? AND worldSkillModuleKey = 'AUTHORING_REVIEW'))
     AND createdAt >= ? ORDER BY createdAt, id`,
).all(REVIEW, since);
const chapterNodes = db.prepare("SELECT id, parentId, worldbookId, branchId FROM NarrativeNode WHERE nodeType = 'CHAPTER'").all();
const groups = new Map();
for (const call of continuationCalls) {
  // 核验的输入作为 JSON 字符串嵌在提示里，引号是转义过的
  const head = (call.skill.match(HEAD) || [])[1];
  if (!head) continue;
  const key = `${call.worldbookId}/${call.branchId}/${head}`;
  if (!groups.has(key)) groups.set(key, { worldbookId: call.worldbookId, branchId: call.branchId, headNodeId: Number(head), calls: [] });
  groups.get(key).calls.push({ ...call, revisionOf: (call.skill.match(REVISION) || [])[1] ?? null });
}
const continuation = [...groups.values()].map((group) => {
  const background = group.calls.filter((call) => call.errorType === "CONTINUATION_PREPARATION_REJECTED");
  const foreground = group.calls.filter((call) => !background.includes(call));
  const authors = foreground.filter((call) => call.skillKey === "story.continuation");
  const reviews = foreground.filter((call) => call.skillKey === REVIEW);
  const opened = chapterNodes.some((node) => node.parentId === group.headNodeId && node.branchId === group.branchId);
  return {
    worldbookId: group.worldbookId,
    branchId: group.branchId,
    headNodeId: group.headNodeId,
    opened,
    authorAttempts: authors.length,
    structureRejected: authors.filter((call) => call.errorType === "CONTINUATION_STRUCTURE_REJECTED").length,
    reviewRejected: reviews.filter((call) => call.errorType === "AUTHORING_REVIEW_REJECTED").length,
    manualRevisions: new Set(foreground.map((call) => call.revisionOf).filter(Boolean)).size,
    backgroundPrepRejected: background.length,
    playerWaitSeconds: seconds(sum(foreground, (call) => call.latencyMs)),
  };
});

const built = creation.filter((session) => session.created);
const opened = continuation.filter((chapter) => chapter.opened);
const summary = {
  database: dbPath,
  since,
  creation: {
    sessions: creation.length,
    built: built.length,
    meanPlayerRounds: mean(built.map((s) => s.playerRounds)),
    meanReviews: mean(built.map((s) => s.reviews)),
    meanReviewRejected: mean(built.map((s) => s.reviewRejected)),
    meanModelWaitSeconds: mean(built.map((s) => s.modelWaitSeconds)),
    meanWallMinutes: mean(built.map((s) => s.wallMinutes)),
  },
  continuation: {
    chapters: continuation.length,
    opened: opened.length,
    firstTryRate: opened.length ? Math.round((opened.filter((c) => c.authorAttempts === 1).length / opened.length) * 100) / 100 : null,
    meanAuthorAttempts: mean(opened.map((c) => c.authorAttempts)),
    totalStructureRejected: sum(continuation, (c) => c.structureRejected),
    totalReviewRejected: sum(continuation, (c) => c.reviewRejected),
    totalManualRevisions: sum(continuation, (c) => c.manualRevisions),
    totalBackgroundPrepRejected: sum(continuation, (c) => c.backgroundPrepRejected),
    meanPlayerWaitSeconds: mean(opened.map((c) => c.playerWaitSeconds)),
  },
};

if (asJson) {
  console.log(JSON.stringify({ summary, creation, continuation }, null, 1));
} else {
  console.log("建世界：", JSON.stringify(summary.creation));
  for (const session of creation) console.log("  ", JSON.stringify(session));
  console.log("续章：", JSON.stringify(summary.continuation));
  for (const chapter of continuation) console.log("  ", JSON.stringify(chapter));
}
