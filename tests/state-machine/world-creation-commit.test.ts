import { describe, expect, it, vi } from "vitest";
import type { CreateWorldbookInput } from "@app/tauri/types";
import { createWorldCreationCommit } from "@app/components/world-creation-commit";
import { createWorldCreationRequest } from "@app/components/world-creation-request";
import { emptyWorldCreationSession, reviewedWorldCreation, worldCreationSessionReducer, type WorldCreationSessionAction } from "@app/components/world-creation-session";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function harness() {
  let session = emptyWorldCreationSession(), database: string | null = "a.sqlite", viewing = true, id = 0;
  const dispatch = (action: WorldCreationSessionAction) => { session = worldCreationSessionReducer(session, action); };
  const approve = (name = "A") => {
    dispatch({ type: "append", epoch: session.epoch, message: { role: "user", content: `创建${name}` } });
    dispatch({ type: "turn", epoch: session.epoch, turn: { worldDraft: { world: { name } },
      assistantReply: "已审核", readyToCreate: true, missingFields: [], authoringReviewId: 7 } });
    dispatch({ type: "input", epoch: session.epoch, value: "保留的修订方向" });
  };
  const invoke = vi.fn(async (_input: CreateWorldbookInput) => ({ worldbookId: 10 }));
  const reload = vi.fn(async () => {}), enter = vi.fn();
  const controller = createWorldCreationCommit({ read: () => session, dispatch, databaseKey: () => database,
    requestId: () => `create-${++id}`, invoke, reload, enter, isViewingCreation: () => viewing });
  approve();
  return { read: () => session, dispatch, approve, invoke, reload, enter, controller,
    navigate: (onCreationPage: boolean) => { viewing = onCreationPage; },
    switchDatabase: (value: string | null) => { controller.invalidate(); database = value; dispatch({ type: "reset" }); },
    reset: () => { controller.invalidate(); dispatch({ type: "reset" }); } };
}

describe("App-owned reviewed world creation", () => {
  it("keeps the creation lock across page unmount/remount and sends the exact reviewed draft only once", async () => {
    const h = harness(), response = deferred<{ worldbookId: number }>(), original = h.read();
    h.invoke.mockImplementationOnce(() => response.promise);
    const first = h.controller.start();
    expect(h.read().creation).toEqual({ id: "create-1", status: "RUNNING" });
    h.navigate(false); h.navigate(true);
    expect(reviewedWorldCreation(h.read())).toBeNull();
    expect(await h.controller.start()).toBe(false);
    h.dispatch({ type: "input", epoch: 0, value: "不可修改在途创建" });
    expect(h.read().input).toBe(original.input);
    expect(h.invoke).toHaveBeenCalledOnce();
    expect(h.invoke.mock.calls[0][0]).toMatchObject({ mode: "AI_REVIEWED_JSON", templateJson: original.draft,
      authoringReviewId: 7, sourceBrief: "创建A" });
    response.resolve({ worldbookId: 10 }); await first;
    expect(h.enter).toHaveBeenCalledOnce();
    expect(h.read()).toMatchObject({ createdWorldId: 10, draft: null, input: "", creation: null });
  });

  it("retains a result received off-page for later entry without taking over navigation", async () => {
    const h = harness(), response = deferred<{ worldbookId: number }>();
    h.invoke.mockImplementationOnce(() => response.promise);
    const first = h.controller.start(); h.navigate(false);
    response.resolve({ worldbookId: 10 }); await first;
    expect(h.reload).toHaveBeenCalledOnce(); expect(h.enter).not.toHaveBeenCalled();
    h.navigate(true);
    expect(h.read().createdWorldId).toBe(10);
    expect(await h.controller.start()).toBe(false);
    expect(h.invoke).toHaveBeenCalledOnce();
  });

  it("retains the draft, direction and receipt after a failure and retries only on an explicit second start", async () => {
    const h = harness(), before = h.read();
    h.invoke.mockRejectedValueOnce(Error("untrusted transport detail"));
    expect(await h.controller.start()).toBe(false);
    expect(h.read()).toMatchObject({ creation: { status: "FAILED" }, input: before.input,
      draft: before.draft, authoringReviewId: 7, ready: true });
    expect(h.read().notice).toContain("请先核对世界列表");
    expect(h.read().notice).not.toContain("untrusted");
    h.navigate(false); h.navigate(true);
    expect(h.invoke).toHaveBeenCalledOnce();
    expect(reviewedWorldCreation(h.read())).not.toBeNull();
    expect(await h.controller.start()).toBe(true);
    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(h.invoke.mock.calls[1][0]).toEqual(h.invoke.mock.calls[0][0]);
  });

  it.each(["resolve", "reject"] as const)("ignores a stale %s without unlocking or replacing a new session's creation", async (completion) => {
    const h = harness(), old = deferred<{ worldbookId: number }>(), newer = deferred<{ worldbookId: number }>();
    h.invoke.mockImplementationOnce(() => old.promise).mockImplementationOnce(() => newer.promise);
    const first = h.controller.start(); h.reset(); h.approve("B");
    const second = h.controller.start(), pending = h.read();
    if (completion === "resolve") old.resolve({ worldbookId: 10 }); else old.reject(Error("old error"));
    await first;
    expect(h.read()).toEqual(pending);
    expect(await h.controller.start()).toBe(false);
    newer.resolve({ worldbookId: 20 }); await second;
    expect(h.read().createdWorldId).toBe(20);
    expect(h.enter).toHaveBeenCalledTimes(1);
    expect(h.enter).toHaveBeenCalledWith(20, expect.any(String));
  });

  it("does not deliver an old database result into a new database's draft", async () => {
    const h = harness(), response = deferred<{ worldbookId: number }>();
    h.invoke.mockImplementationOnce(() => response.promise);
    const first = h.controller.start(); h.switchDatabase("b.sqlite"); h.approve("B");
    const next = h.read(); response.resolve({ worldbookId: 10 }); await first;
    expect(h.read()).toEqual(next);
    expect(h.reload).not.toHaveBeenCalled(); expect(h.enter).not.toHaveBeenCalled();
  });

  it("retires the saved draft before refreshing and does not navigate if the view changes during refresh", async () => {
    const h = harness(), refresh = deferred<void>();
    h.reload.mockImplementationOnce(() => refresh.promise);
    const first = h.controller.start(); await Promise.resolve();
    expect(h.read().createdWorldId).toBe(10);
    expect(await h.controller.start()).toBe(false);
    h.navigate(false); refresh.resolve(); await first;
    expect(h.enter).not.toHaveBeenCalled(); expect(h.read().createdWorldId).toBe(10);
  });

  it("keeps a durable world on refresh failure instead of permitting another create", async () => {
    const h = harness(); h.reload.mockRejectedValueOnce(Error("refresh failed"));
    expect(await h.controller.start()).toBe(true);
    expect(h.read().createdWorldId).toBe(10);
    expect(h.enter).toHaveBeenCalledWith(10, expect.stringContaining("世界已创建；列表刷新失败"));
    expect(await h.controller.start()).toBe(false);
  });

  it("does not reopen a saved world after a new creation session starts during list refresh", async () => {
    const h = harness(), refresh = deferred<void>();
    h.reload.mockImplementationOnce(() => refresh.promise);
    const first = h.controller.start(); await Promise.resolve();
    expect(h.read().createdWorldId).toBe(10);
    h.reset(); h.approve("B");
    const next = h.read(); refresh.resolve(); await first;
    expect(h.read()).toEqual(next);
    expect(h.enter).not.toHaveBeenCalled();
    expect(reviewedWorldCreation(h.read())?.templateJson).toContain("B");
  });

  it("does not overlap coauthor and creation requests", async () => {
    const h = harness(), response = deferred<{ worldbookId: number }>();
    h.invoke.mockImplementationOnce(() => response.promise);
    const first = h.controller.start(), modelInvoke = vi.fn(), listen = vi.fn();
    const coauthor = createWorldCreationRequest({ read: h.read, dispatch: h.dispatch, databaseKey: () => "a.sqlite",
      requestId: () => "coauthor", invoke: modelInvoke, listen, decodeChunk: raw => raw });
    expect(await coauthor.start()).toBe(false);
    expect(listen).not.toHaveBeenCalled(); expect(modelInvoke).not.toHaveBeenCalled();
    response.resolve({ worldbookId: 10 }); await first;
    h.reset(); h.approve();
    h.dispatch({ type: "request_start", epoch: h.read().epoch, requestId: "coauthor", submittedInput: "新修订" });
    expect(await h.controller.start()).toBe(false);
    expect(h.invoke).toHaveBeenCalledOnce();
  });
});
