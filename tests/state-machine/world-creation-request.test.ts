import { afterEach, describe, expect, it, vi } from "vitest";
import type { StreamProgress, StreamWorldbuildingDialogueTurnInput, WorldbuildingDialogueTurn } from "@app/tauri/types";
import { createWorldCreationRequest, WORLD_REQUEST_DETACHED_NOTICE } from "@app/components/world-creation-request";
import { emptyWorldCreationSession, reviewedWorldCreation, worldCreationSessionReducer, type WorldCreationSessionAction } from "@app/components/world-creation-session";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
const reviewedTurn = (name = "书屋"): WorldbuildingDialogueTurn => ({ assistantReply: "已整理草案", readyToCreate: true,
  missingFields: [], worldDraft: { world: { name } }, authoringReviewId: 73 });

function harness() {
  let session = emptyWorldCreationSession(), database: string | null = "actual-a.sqlite", nextId = 0;
  const receive = new Map<string, (value: StreamProgress) => void>(), releases = new Map<string, ReturnType<typeof vi.fn>>();
  const dispatch = (action: WorldCreationSessionAction) => { session = worldCreationSessionReducer(session, action); };
  const invoke = vi.fn(async (input: StreamWorldbuildingDialogueTurnInput) => input.requestId);
  const register = vi.fn(async (event: string, callback: (value: StreamProgress) => void) => {
    receive.set(event, callback); const release = vi.fn(); releases.set(event, release); return release;
  });
  const controller = createWorldCreationRequest({ read: () => session, dispatch, databaseKey: () => database,
    requestId: () => `request-${++nextId}`, invoke, listen: register, decodeChunk: raw => JSON.parse(raw).assistantReply });
  const setInput = (value: string) => dispatch({ type: "input", epoch: session.epoch, value });
  const emit = (id: string, body: Partial<StreamProgress>) => receive.get(`world-chat-progress-${id}`)!({ requestId: id,
    stage: "done", chunk: null, content: null, error: null, ...body });
  const reset = () => { controller.invalidate(); dispatch({ type: "reset", notice: WORLD_REQUEST_DETACHED_NOTICE }); };
  return { read: () => session, dispatch, invoke, register, receive, releases, controller, setInput, emit, reset,
    switchDatabase: (value: string | null) => { controller.invalidate(); database = value; dispatch({ type: "reset", notice: WORLD_REQUEST_DETACHED_NOTICE }); } };
}

afterEach(() => vi.useRealTimers());

describe("App-owned world creation request", () => {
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
