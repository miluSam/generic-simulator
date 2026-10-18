import { afterEach, describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { StreamProgress, StreamWorldbuildingDialogueTurnInput, WorldbuildingDialogueTurn, WorldSkillBlueprint } from "@app/tauri/types";
import { createWorldCreationRequest, WORLD_REQUEST_DETACHED_NOTICE } from "@app/components/world-creation-request";
import { extractWorldCreationReply } from "@core/state-machine/world-creation-stream";
import { emptyWorldCreationSession, reviewedWorldCreation, worldCreationSessionReducer, type WorldCreationSessionAction } from "@app/components/world-creation-session";
import { WorldBlueprintCard, WorldCreationRequestStatus, WorldDraftRevisionCard, WORLD_CREATION_COST_NOTICE } from "@app/components/WorldDraftRevisionCard";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
const reviewedTurn = (name = "书屋"): WorldbuildingDialogueTurn => ({ assistantReply: "已整理草案", readyToCreate: true,
  missingFields: [], worldDraft: { world: { name } }, authoringReviewId: 73 });
const blueprint: WorldSkillBlueprint = { version: 1, name: "书页归档", experience: "在旧书屋辨认纸页，逐步核对材料。",
  narrativeGuidance: ["保留原话归属，不替模糊记载补结论。"], npcGuidance: ["人物可以谨慎、热情或有所保留。"],
  progressionGuidance: ["取得材料后再归纳。"], stageDirections: ["以后可以开放装订间；当前尚未开放。"],
  actionTemplates: [{ id: "inspect", label: "核对纸页", effects: [] }], payloadSchema: { player: { energy: { type: "number" } } } };

function harness() {
  let session = emptyWorldCreationSession(), database: string | null = "actual-a.sqlite", nextId = 0;
  const receive = new Map<string, (value: StreamProgress) => void>(), releases = new Map<string, ReturnType<typeof vi.fn>>();
  const dispatch = (action: WorldCreationSessionAction) => { session = worldCreationSessionReducer(session, action); };
  const invoke = vi.fn(async (input: StreamWorldbuildingDialogueTurnInput) => input.requestId);
  const register = vi.fn(async (event: string, callback: (value: StreamProgress) => void) => {
    receive.set(event, callback); const release = vi.fn(); releases.set(event, release); return release;
  });
  const controller = createWorldCreationRequest({ read: () => session, dispatch, databaseKey: () => database,
    requestId: () => `request-${++nextId}`, invoke, listen: register, decodeChunk: raw => extractWorldCreationReply(raw).text });
  const setInput = (value: string) => dispatch({ type: "input", epoch: session.epoch, value });
  const emit = (id: string, body: Partial<StreamProgress>) => receive.get(`world-chat-progress-${id}`)!({ requestId: id,
    stage: "done", chunk: null, content: null, error: null, ...body });
  const reset = () => { controller.invalidate(); dispatch({ type: "reset", notice: WORLD_REQUEST_DETACHED_NOTICE }); };
  return { read: () => session, dispatch, invoke, register, receive, releases, controller, setInput, emit, reset,
    switchDatabase: (value: string | null) => { controller.invalidate(); database = value; dispatch({ type: "reset", notice: WORLD_REQUEST_DETACHED_NOTICE }); } };
}

afterEach(() => vi.useRealTimers());

describe("review-only retry", () => {
  const unavailable = (): WorldbuildingDialogueTurn => ({ assistantReply: "草案已整理", readyToCreate: false, worldDraft: { world: { name: "草原" } },
    missingFields: ["创作依据核验未能完成；草稿已保留，请检查模型服务后明确重新发送，未自动重试。"] });
  function retryHarness(reviewAgain: (draft: string) => Promise<WorldbuildingDialogueTurn>) {
    let session = emptyWorldCreationSession(), nextId = 0;
    const dispatch = (action: WorldCreationSessionAction) => { session = worldCreationSessionReducer(session, action); };
    const controller = createWorldCreationRequest({ read: () => session, dispatch, databaseKey: () => "db", requestId: () => `r-${++nextId}`,
      invoke: vi.fn(), listen: vi.fn(), decodeChunk: (raw) => raw, reviewAgain });
    dispatch({ type: "turn", epoch: 0, turn: unavailable() });
    return { read: () => session, controller };
  }

  it("offers to review the same draft again instead of asking the AI to rewrite it", () => {
    const { read } = retryHarness(vi.fn());
    const html = renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session: read(), onSuggest: () => {}, onRetryReview: () => {} }));
    expect(html).toContain("这次检查没有完成");
    expect(html).toContain("重新检查这份草案");
    expect(html).not.toContain("让 AI 按这些问题修正");
  });

  it("sends the unchanged draft, shows the review phase, and grants creation only from the new review", async () => {
    const pending = deferred<WorldbuildingDialogueTurn>();
    const reviewAgain = vi.fn(() => pending.promise);
    const { read, controller } = retryHarness(reviewAgain);
    const draft = read().draft;
    const started = controller.retryReview();
    expect(reviewAgain).toHaveBeenCalledWith(draft);
    expect(read().request).toMatchObject({ status: "RUNNING", phase: "REVIEWING" });
    expect(await controller.retryReview()).toBe(false);
    pending.resolve({ assistantReply: "草案没有改动，已重新提交检查。", readyToCreate: true, missingFields: [], worldDraft: { world: { name: "草原" } }, authoringReviewId: 81 });
    expect(await started).toBe(true);
    expect(reviewedWorldCreation(read())).toMatchObject({ authoringReviewId: 81 });
  });

  it("keeps the draft and takes the retry line back out when the retry itself fails", async () => {
    const { read, controller } = retryHarness(vi.fn(async () => { throw new Error("无法连接模型服务"); }));
    const before = read();
    expect(await controller.retryReview()).toBe(false);
    expect(read().draft).toBe(before.draft);
    expect(read().messages).toEqual(before.messages);
    expect(read().request?.status).toBe("FAILED");
  });
});

describe("App-owned world creation request", () => {
  it("shows real stages, preserves a blueprint checkpoint across navigation and author failure, and reuses it only on explicit send", async () => {
    const h = harness();
    const originalDraft = { world: { name: "原草案", background: "原世界背景完整保留" }, quests: [{ name: "未审核的原目标" }] };
    h.dispatch({ type: "turn", epoch: 0, turn: { ...reviewedTurn(), worldDraft: originalDraft } });
    h.setInput("  保留原世界，增加纸页核对玩法。\n");
    await h.controller.start();
    h.emit("request-1", { stage: "blueprint_started" });
    expect(renderToStaticMarkup(createElement(WorldCreationRequestStatus, { session: h.read() }))).toContain("设计玩法");
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    expect(JSON.parse(h.read().draft!)).toEqual({ ...originalDraft, worldSkillBlueprint: blueprint });
    expect(h.read()).toMatchObject({ blueprint, ready: false, authoringReviewId: null });
    expect(reviewedWorldCreation(h.read())).toBeNull();
    expect(h.read().request?.streamingText).toBe("");
    // The page may be absent; only App owns the stream. Blueprint data is not a chat chunk.
    h.emit("request-1", { stage: "world_authoring" });
    expect(renderToStaticMarkup(createElement(WorldCreationRequestStatus, { session: h.read() }))).toContain("构建世界");
    h.setInput("  后来补充：不要确定作者身份。\n");
    h.emit("request-1", { stage: "error", error: "transport raw private output" });
    const failed = h.read();
    expect(failed).toMatchObject({ input: "  后来补充：不要确定作者身份。\n", request: { status: "FAILED", phase: "AUTHORING" }, blueprint });
    expect(JSON.parse(failed.draft!)).toEqual({ ...originalDraft, worldSkillBlueprint: blueprint });
    expect(reviewedWorldCreation(failed)).toBeNull();
    expect(renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session: failed }))).toContain("玩法蓝图已保留，本次共创未完成");
    expect(h.invoke).toHaveBeenCalledOnce();
    // Explicit next send uses the checkpoint without creating a world or secretly retrying.
    await h.controller.start();
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke.mock.calls[1][0]).toMatchObject({ currentDraftJson: failed.draft,
      userMessage: "后来补充：不要确定作者身份。", history: failed.messages });
  });

  it("retains a first blueprint when no world draft exists, keeps its details collapsed, and never presents creation permission", async () => {
    const h = harness(); h.setInput("做一个书屋世界"); await h.controller.start();
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    h.emit("request-1", { stage: "error", error: "AUTHORING_REVIEW_UNAVAILABLE" });
    expect(JSON.parse(h.read().draft!)).toEqual({ worldSkillBlueprint: blueprint });
    const html = renderToStaticMarkup(createElement(WorldBlueprintCard, { session: h.read() }));
    expect(html).toContain("玩法蓝图 · 书页归档");
    for (const text of [blueprint.experience, ...blueprint.narrativeGuidance, ...blueprint.npcGuidance,
      ...blueprint.progressionGuidance, ...blueprint.stageDirections]) expect(html).toContain(text);
    expect(html).toContain("行动与属性设计");
    expect(html).not.toMatch(/<details[^>]*\sopen(?:=|\s|>)/);
    expect(html).not.toContain("<button");
    expect(WORLD_CREATION_COST_NOTICE).toMatch(/先设计玩法.*再构建世界.*按需审核.*自动只改那几句再审，最多两次.*计费/);
    h.dispatch({ type: "create_start", epoch: 0, requestId: "illegal-create" });
    expect(h.read().creation).toBeNull();
    expect(reviewedWorldCreation(h.read())).toBeNull();
  });

  it("grants creation only for the final exact reviewed draft, with its final blueprint unchanged", async () => {
    const h = harness(); h.setInput("完整方向"); await h.controller.start();
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    h.emit("request-1", { stage: "world_review" });
    expect(renderToStaticMarkup(createElement(WorldCreationRequestStatus, { session: h.read() }))).toContain("审核世界草案");
    expect(reviewedWorldCreation(h.read())).toBeNull();
    const worldDraft = { world: { name: "已审核世界" }, worldSkillBlueprint: blueprint };
    h.emit("request-1", { content: JSON.stringify({ ...reviewedTurn(), worldDraft }) });
    expect(h.read()).toMatchObject({ blueprint, ready: true, authoringReviewId: 73, input: "", request: { status: "SUCCEEDED" } });
    expect(reviewedWorldCreation(h.read())?.templateJson).toBe(JSON.stringify(worldDraft, null, 2));
    expect(renderToStaticMarkup(createElement(WorldCreationRequestStatus, { session: h.read() }))).toBe("");
    const saved = h.read();
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify({ ...blueprint, name: "迟到修改" }) });
    expect(h.read()).toBe(saved);
    h.dispatch({ type: "created", epoch: 0, worldbookId: 10 });
    expect(h.read()).toMatchObject({ blueprint: null, draft: null });
  });

  it.each(["request", "epoch", "database"])("ignores late blueprint and stage events for another %s", async (scope) => {
    const h = harness(); h.setInput("旧想法"); await h.controller.start();
    if (scope === "request") h.emit("request-1", { stage: "error", error: "failed" });
    else if (scope === "epoch") h.reset();
    else h.switchDatabase("actual-b.sqlite");
    h.setInput("新想法"); await h.controller.start();
    const current = h.read();
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    h.emit("request-1", { stage: "world_review" });
    h.emit("request-2", { requestId: "not-request-2", stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    expect(h.read()).toBe(current);
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });

  it.each(["not JSON", "[]", JSON.stringify({ ...blueprint, version: 2 }), JSON.stringify({ ...blueprint, npcGuidance: "wrong" }),
    JSON.stringify({ ...blueprint, progressionGuidance: [false] }), JSON.stringify({ ...blueprint, stageDirections: undefined }),
    JSON.stringify({ ...blueprint, actionTemplates: {} }), JSON.stringify({ ...blueprint, payloadSchema: [] })])(
    "rejects invalid blueprint checkpoints without losing the old draft or retrying: %s", async content => {
      const h = harness(); h.dispatch({ type: "turn", epoch: 0, turn: reviewedTurn("原草案") });
      const original = h.read().draft; h.setInput("不丢的修订"); await h.controller.start();
      h.emit("request-1", { stage: "blueprint_ready", content });
      expect(h.read()).toMatchObject({ draft: original, blueprint: null, input: "不丢的修订", ready: false, authoringReviewId: null, request: { status: "FAILED" } });
      expect(h.read().notice).not.toContain(content);
      expect(reviewedWorldCreation(h.read())).toBeNull();
      expect(h.invoke).toHaveBeenCalledOnce();
    });

  it("does not discard a valid checkpoint or unlock creation when done omits that blueprint", async () => {
    const h = harness(); h.setInput("保留玩法"); await h.controller.start();
    h.emit("request-1", { stage: "blueprint_ready", content: JSON.stringify(blueprint) });
    const draft = h.read().draft;
    h.emit("request-1", { content: JSON.stringify(reviewedTurn()) });
    expect(h.read()).toMatchObject({ blueprint, draft, input: "保留玩法", ready: false, authoringReviewId: null, request: { status: "FAILED" } });
    expect(h.invoke).toHaveBeenCalledOnce();
  });

  it("accepts a reviewed done while the creation page is absent, without a second provider call", async () => {
    const h = harness(); h.setInput("  小书屋，暂不确定旧信的作者。\n");
    await h.controller.start();
    // Switching to Models/existing worlds unmounts only the view, not App's controller.
    const viewBeforeLeaving = h.read();
    expect(viewBeforeLeaving.request?.status).toBe("RUNNING");
    h.emit("request-1", { content: JSON.stringify(reviewedTurn()) });
    const remountedView = h.read();
    expect(remountedView.request?.status).toBe("SUCCEEDED");
    expect(remountedView.input).toBe("");
    expect(reviewedWorldCreation(remountedView)).toMatchObject({ mode: "AI_REVIEWED_JSON", authoringReviewId: 73 });
    expect(remountedView.draft).toContain("书屋");
    expect(remountedView.messages).toHaveLength(2);
    expect(h.invoke).toHaveBeenCalledOnce();
    expect(h.invoke.mock.calls[0][0]).toMatchObject({ history: [], userMessage: "小书屋，暂不确定旧信的作者。", currentDraftJson: null });
    expect(h.releases.get("world-chat-progress-request-1")).toHaveBeenCalledOnce();
  });

  it("returns to the same pending stream and rejects duplicate clicks while awaiting acceptance", async () => {
    vi.useFakeTimers();
    const h = harness(), accepted = deferred<string>(); h.setInput("新世界");
    h.invoke.mockImplementationOnce(() => accepted.promise);
    const first = h.controller.start(); await Promise.resolve();
    expect(await h.controller.start()).toBe(false);
    h.emit("request-1", { stage: "chunk", chunk: '{"assistantReply":"正在整理"}' });
    await vi.advanceTimersByTimeAsync(40);
    expect(h.read().request).toMatchObject({ id: "request-1", status: "RUNNING", streamingText: "正在整理" });
    expect(reviewedWorldCreation(h.read())).toBeNull();
    expect(await h.controller.start()).toBe(false);
    accepted.resolve("request-1"); await first;
    h.emit("request-1", { content: JSON.stringify({ ...reviewedTurn(), readyToCreate: false, authoringReviewId: null, missingFields: ["请补材料"] }) });
    expect(h.read()).toMatchObject({ input: "新世界", ready: false, missingFields: ["请补材料"], authoringReviewId: null });
    expect(h.invoke).toHaveBeenCalledOnce();
    expect(h.register).toHaveBeenCalledOnce();
  });

  it("keeps the old draft and edited input on failure and stores only a safe message for reentry", async () => {
    const h = harness(); h.dispatch({ type: "turn", epoch: 0, turn: reviewedTurn("原草案") }); h.setInput("修订方向");
    await h.controller.start(); h.setInput("后来写的修订，不确认身份");
    h.emit("request-1", { stage: "error", error: "provider secret-token and raw candidate" });
    expect(h.read()).toMatchObject({ input: "后来写的修订，不确认身份", ready: false, authoringReviewId: null, request: { status: "FAILED" } });
    expect(h.read().draft).toContain("原草案");
    expect(h.read().notice).toContain("草案与输入已保留");
    expect(h.read().notice).not.toMatch(/provider|secret-token|raw candidate/);
    expect(h.invoke).toHaveBeenCalledOnce();
  });

  it.each([
    '```json\n{"worldDraft":{"secret":"PRIVATE"}}',
    '说明：{"worldDraft":{"secret":"PRIVATE"}}',
    '{"worldDraft":{"secret":{"assistantReply":"PRIVATE"}}}',
  ])("keeps draft text hidden during streaming and preserves the old draft on failure: %s", async raw => {
    vi.useFakeTimers();
    const h = harness(); h.dispatch({ type: "turn", epoch: 0, turn: reviewedTurn("旧草案") });
    const oldDraft = h.read().draft;
    h.setInput("保留我的方向"); await h.controller.start();
    for (const chunk of raw) {
      h.emit("request-1", { stage: "chunk", chunk });
      await vi.advanceTimersByTimeAsync(40);
      expect(h.read().request?.streamingText).toBe("");
    }
    h.emit("request-1", { stage: "error", error: "raw PRIVATE secret-token" });
    expect(h.read()).toMatchObject({ input: "保留我的方向", draft: oldDraft, ready: false,
      authoringReviewId: null, request: { status: "FAILED", streamingText: "" } });
    expect(h.read().notice).not.toMatch(/PRIVATE|secret-token/);
    expect(h.invoke).toHaveBeenCalledOnce();
  });

  it.each(["event", "invoke"])("reports blueprint failure from %s without blaming the connection or retrying", async transport => {
    const h = harness(); h.dispatch({ type: "turn", epoch: 0, turn: reviewedTurn("原草案") });
    const oldDraft = h.read().draft;
    h.setInput("我想当小狗狗");
    const error = "玩法蓝图未通过结构检查：private-draft secret-token。原始响应已记录，尚未开始构建世界。";
    if (transport === "invoke") h.invoke.mockRejectedValueOnce(new Error(error));
    await h.controller.start();
    if (transport === "event") {
      h.emit("request-1", { stage: "blueprint_started" });
      h.emit("request-1", { stage: "error", error });
    }
    expect(h.read()).toMatchObject({ input: "我想当小狗狗", draft: oldDraft, ready: false,
      authoringReviewId: null, request: { status: "FAILED" } });
    expect(h.read().notice).toContain("模型已返回，但玩法蓝图未通过结构检查");
    expect(h.read().notice).not.toMatch(/连接|private-draft|secret-token/);
    expect(h.invoke).toHaveBeenCalledOnce();
    expect(h.releases.get("world-chat-progress-request-1")).toHaveBeenCalledOnce();
  });

  it("does not let a late IPC rejection overwrite done or the next explicit request", async () => {
    const h = harness(), accepted = deferred<string>(); h.setInput("第一版");
    h.invoke.mockImplementationOnce(() => accepted.promise);
    const first = h.controller.start(); await Promise.resolve();
    h.emit("request-1", { content: JSON.stringify(reviewedTurn("第一版")) });
    h.setInput("第二版"); await h.controller.start();
    accepted.reject(new Error("late IPC failure")); await first;
    expect(h.read()).toMatchObject({ input: "第二版", notice: null, request: { id: "request-2", status: "RUNNING" } });
    h.emit("request-1", { stage: "error", error: "AUTHORING_REVIEW_UNAVAILABLE" });
    expect(h.read().request?.id).toBe("request-2");
    h.emit("request-2", { content: JSON.stringify(reviewedTurn("第二版")) });
    expect(h.read().draft).toContain("第二版");
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });

  it.each(["new world", "database"])("invalidates a %s scope and ignores queued old replies without retry", async (kind) => {
    const h = harness(); h.setInput("旧世界"); await h.controller.start();
    if (kind === "database") h.switchDatabase("actual-b.sqlite"); else h.reset();
    h.setInput("新世界"); await h.controller.start();
    h.emit("request-1", { content: JSON.stringify(reviewedTurn("旧世界")) });
    h.emit("request-1", { stage: "error", error: "AUTHORING_REVIEW_UNAVAILABLE" });
    expect(h.read()).toMatchObject({ epoch: 1, input: "新世界", draft: null, request: { id: "request-2", status: "RUNNING" } });
    h.emit("request-2", { content: JSON.stringify(reviewedTurn("新世界")) });
    expect(h.read().draft).toContain("新世界");
    expect(h.releases.get("world-chat-progress-request-1")).toHaveBeenCalledOnce();
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });

  it("releases delayed listener registration after reset and never dispatches the old call", async () => {
    const h = harness(), registered = deferred<() => void>(), release = vi.fn();
    h.register.mockImplementationOnce(() => registered.promise); h.setInput("旧输入");
    const first = h.controller.start(); h.reset();
    registered.resolve(release); expect(await first).toBe(false);
    expect(h.invoke).not.toHaveBeenCalled(); expect(release).toHaveBeenCalledOnce();
    expect(h.read().notice).toContain("仍可能在后台完成");
    expect(h.read().request).toBeNull();
  });

  it("requires the exact event owner and rejects empty/bad done without exposing its text", async () => {
    const h = harness(); h.setInput("保留我"); await h.controller.start();
    h.emit("request-1", { requestId: "other-request", content: JSON.stringify(reviewedTurn("别人的")) });
    expect(h.read().request?.status).toBe("RUNNING");
    h.emit("request-1", { content: "raw-private-candidate" });
    expect(h.read()).toMatchObject({ input: "保留我", draft: null, request: { status: "FAILED" } });
    expect(h.read().notice).not.toContain("raw-private-candidate");
    h.emit("request-1", { content: JSON.stringify(reviewedTurn("迟到")) });
    expect(h.read().draft).toBeNull();
    expect(h.releases.get("world-chat-progress-request-1")).toHaveBeenCalledOnce();
  });

  it("keeps newer input after an approved response and clears pending chunk timers on App teardown", async () => {
    vi.useFakeTimers();
    const h = harness(); h.setInput("已提交"); await h.controller.start(); h.setInput("未提交新输入");
    h.emit("request-1", { content: JSON.stringify(reviewedTurn()) });
    expect(h.read().input).toBe("未提交新输入");
    await h.controller.start();
    h.emit("request-2", { stage: "chunk", chunk: '{"assistantReply":"迟到流"}' });
    h.controller.invalidate(); await vi.advanceTimersByTimeAsync(100);
    expect(h.read().request?.streamingText).toBe("");
    expect(h.releases.get("world-chat-progress-request-2")).toHaveBeenCalledOnce();
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });
});
