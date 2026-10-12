import { describe, expect, it } from "vitest";
import { emptyWorldCreationSession, worldCreationSessionReducer } from "@app/components/world-creation-session";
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
  it("retires a durable created draft immediately, even before bootstrap/navigation finishes", () => {
    const ready = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("A") });
    const created = worldCreationSessionReducer(ready, { type: "created", epoch: 0, worldbookId: 10 });
    expect(created).toMatchObject({ createdWorldId: 10, draft: null, ready: false });
    expect(worldCreationSessionReducer(created, { type: "turn", epoch: 0, turn: turn("旧回复") })).toBe(created);
    expect(worldCreationSessionReducer(created, { type: "reset" })).toEqual(emptyWorldCreationSession(1));
  });
});
