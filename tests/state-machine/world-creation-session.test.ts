import { describe, expect, it, vi } from "vitest";
import { emptyWorldCreationSession, enterCreatedWorld, worldCreationSessionReducer } from "@app/components/world-creation-session";
import type { WorldbuildingDialogueTurn } from "@app/tauri/types";

const turn = (name: string): WorldbuildingDialogueTurn => ({ assistantReply: `${name}的世界草案`, worldDraft: { world: { name } }, readyToCreate: true });

describe("world creation session", () => {
  it("starts a new world with no previous history, draft or create permission", () => {
    let session = emptyWorldCreationSession();
    session = worldCreationSessionReducer(session, { type: "append", epoch: 0, message: { role: "user", content: "创造A" } });
    session = worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("A") });
    const before = session;
    expect(session.ready).toBe(true);
    session = worldCreationSessionReducer(session, { type: "reset" });
    expect(session).toEqual({ epoch: 1, messages: [], draft: null, ready: false, createdWorldId: null });
    // Navigation itself does not dispatch reset: the original state remains resumable.
    expect(before.draft).toContain("A");
    session = worldCreationSessionReducer(session, { type: "append", epoch: 1, message: { role: "user", content: "创造B" } });
    expect(session.messages).toEqual([{ role: "user", content: "创造B" }]);
    expect(session.draft).toBeNull();
  });
  it("ignores old stream replies, errors and creation completions after a reset", () => {
    const session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "reset" });
    expect(worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("迟到的A") })).toBe(session);
    expect(worldCreationSessionReducer(session, { type: "append", epoch: 0, message: { role: "assistant", content: "旧请求错误" } })).toBe(session);
    expect(worldCreationSessionReducer(session, { type: "created", epoch: 0, worldbookId: 10 })).toBe(session);
  });
  it("retires a durable created draft immediately, even before navigation finishes", () => {
    const ready = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("A") });
    const created = worldCreationSessionReducer(ready, { type: "created", epoch: 0, worldbookId: 10 });
    expect(created).toMatchObject({ createdWorldId: 10, draft: null, ready: false });
    expect(worldCreationSessionReducer(created, { type: "turn", epoch: 0, turn: turn("旧回复") })).toBe(created);
    expect(worldCreationSessionReducer(created, { type: "reset" })).toEqual(emptyWorldCreationSession(1));
  });
  it("enters a created world after retiring its draft without preparing paid custom modules", async () => {
    const events: string[] = [], enter = vi.fn();
    await enterCreatedWorld({ worldbookId: 10, retire: () => events.push("retired"), isCurrent: () => true,
      reload: async () => { events.push("reload"); }, enter });
    expect(events).toEqual(["retired", "reload"]);
    expect(enter).toHaveBeenCalledOnce();
    expect(enter).toHaveBeenCalledWith(10, expect.stringContaining("可直接使用默认文字模型"));
  });
  it("keeps the durable world but does not navigate a departed creation session", async () => {
    let current = true; const retire = vi.fn(), enter = vi.fn();
    await enterCreatedWorld({ worldbookId: 10, retire, isCurrent: () => current,
      reload: async () => { current = false; }, enter });
    expect(retire).toHaveBeenCalledOnce(); expect(enter).not.toHaveBeenCalled();
  });
  it("does not report an already-created world as failed when refreshing the list fails", async () => {
    const enter = vi.fn();
    await enterCreatedWorld({ worldbookId: 10, retire: () => {}, isCurrent: () => true,
      reload: async () => { throw Error("offline refresh"); }, enter });
    expect(enter).toHaveBeenCalledWith(10, expect.stringContaining("世界已创建；列表刷新失败"));
  });
});
