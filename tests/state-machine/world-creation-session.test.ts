import { describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { emptyWorldCreationSession, enterCreatedWorld, restoreWorldCreation, reviewedWorldCreation, serializeWorldCreation, worldCreationSessionReducer, worldInputAfterReview } from "@app/components/world-creation-session";
import { WorldDraftRevisionCard, withoutListedIssues } from "@app/components/WorldDraftRevisionCard";
import type { WorldbuildingDialogueTurn } from "@app/tauri/types";

const turn = (name: string): WorldbuildingDialogueTurn => ({ assistantReply: `${name}的世界草案`, worldDraft: { world: { name } }, readyToCreate: true, missingFields: [], authoringReviewId: 7 });

describe("world creation session", () => {
  it("starts a new world with no previous history, draft or create permission", () => {
    let session = emptyWorldCreationSession();
    session = worldCreationSessionReducer(session, { type: "append", epoch: 0, message: { role: "user", content: "创造A" } });
    session = worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("A") });
    const before = session;
    expect(session.ready).toBe(true);
    session = worldCreationSessionReducer(session, { type: "reset" });
    expect(session).toEqual({ epoch: 1, messages: [], input: "", draft: null, blueprint: null, ready: false, missingFields: [], authoringReviewId: null, createdWorldId: null, request: null, creation: null, notice: null });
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
  it("creates only the exact reviewed AI draft and never falls back to manual template import", () => {
    const ready = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("A") });
    expect(reviewedWorldCreation(ready)).toEqual({ mode: "AI_REVIEWED_JSON", templateJson: ready.draft, authoringReviewId: 7 });
    for (const authoringReviewId of [null, undefined, 0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
      const legacy = { ...ready, authoringReviewId } as typeof ready;
      expect(reviewedWorldCreation(legacy)).toBeNull();
      expect(worldInputAfterReview("  请保留修订方向\n不要提前下结论。  ", legacy)).toBe("  请保留修订方向\n不要提前下结论。  ");
    }
    expect(reviewedWorldCreation({ ...ready, ready: false })).toBeNull();
    expect(reviewedWorldCreation({ ...ready, missingFields: ["阶段结论材料不足"] })).toBeNull();
    expect(worldInputAfterReview("已审核的方向", ready)).toBe("");
  });
  it("keeps draft and revision reasons, revokes the old approval, and ignores late decisions", () => {
    let session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("A") });
    const oldDraft = session.draft;
    session = worldCreationSessionReducer(session, { type: "append", epoch: 0, message: { role: "user", content: "结论改为待核实" } });
    expect(session).toMatchObject({ draft: oldDraft, ready: false, authoringReviewId: null });
    expect(reviewedWorldCreation(session)).toBeNull();
    const rejected = { ...turn("A修订"), readyToCreate: false, authoringReviewId: undefined, missingFields: ["数量缺少材料依据", "保留人物说法的归属"] };
    session = worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: rejected });
    expect(session).toMatchObject({ missingFields: rejected.missingFields, authoringReviewId: null });
    expect(session.draft).toContain("A修订");
    expect(worldInputAfterReview("结论改为待核实", session)).toBe("结论改为待核实");
    const html = renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session }));
    expect(html).toContain("数量缺少材料依据");
    expect(html).toContain("草案已保留");
    expect(html).not.toContain("<button");
    session = worldCreationSessionReducer(session, { type: "reset" });
    expect(worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("迟到审核") })).toBe(session);
  });
  it("treats a draft that ends with the assistant's question as waiting for the player, not as a failure", () => {
    const asking = { ...turn("草原"), assistantReply: "先问一句：你希望这孩子是男孩还是女孩？", readyToCreate: false, authoringReviewId: undefined };
    const session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: asking });
    const html = renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session }));
    expect(html).toContain("回答上面的问题就能继续");
    expect(html).not.toContain("尚未完成创建审核");
    const statement = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: { ...asking, assistantReply: "草案已经写好。" } });
    expect(renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session: statement }))).toContain("尚未完成创建审核");
  });
  it("takes a failed send back out of the conversation so a resend is not shown twice", () => {
    let session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "input", epoch: 0, value: "我想放羊" });
    session = worldCreationSessionReducer(session, { type: "request_start", epoch: 0, requestId: "r1", submittedInput: "我想放羊" });
    session = worldCreationSessionReducer(session, { type: "request_error", epoch: 0, requestId: "r1", message: "无法连接模型服务" });
    expect(session.messages).toEqual([]);
    expect(session).toMatchObject({ input: "我想放羊", notice: "无法连接模型服务" });
    session = worldCreationSessionReducer(session, { type: "request_start", epoch: 0, requestId: "r2", submittedInput: "我想放羊" });
    expect(session.messages.filter((message) => message.content === "我想放羊")).toHaveLength(1);
  });
  it("survives an app restart, but never revives a half-finished request or a created world", () => {
    let session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("草原") });
    const restored = restoreWorldCreation(serializeWorldCreation(session));
    expect(restored).toMatchObject({ messages: session.messages, draft: session.draft, ready: true, authoringReviewId: 7, request: null });
    expect(reviewedWorldCreation(restored)).not.toBeNull();

    session = worldCreationSessionReducer(session, { type: "request_start", epoch: 0, requestId: "r1", submittedInput: "把孩子改成女孩" });
    const interrupted = restoreWorldCreation(serializeWorldCreation({ ...session, input: "" }));
    expect(interrupted.messages.at(-1)?.role).toBe("assistant");
    expect(interrupted.input).toBe("把孩子改成女孩");
    expect(interrupted).toMatchObject({ ready: false, authoringReviewId: null, request: null });
    expect(interrupted.notice).toContain("那一轮没有完成");

    expect(serializeWorldCreation(emptyWorldCreationSession())).toBeNull();
    const created = worldCreationSessionReducer(session, { type: "created", epoch: 0, worldbookId: 3 });
    expect(serializeWorldCreation(created)).toBeNull();
    for (const broken of ["not json", JSON.stringify({ version: 2 }), JSON.stringify({ version: 1, draft: "{bad" })]) {
      expect(restoreWorldCreation(broken)).toMatchObject({ draft: null, ready: false, authoringReviewId: null });
    }
  });
  it("explains that old ready sessions need review, without exposing a create action", () => {
    const legacy = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: { ...turn("旧草案"), authoringReviewId: undefined } });
    const html = renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session: legacy }));
    expect(html).toContain("旧草案还没有可用的审核凭据");
    expect(html).toContain("每次发送会调用模型");
    expect(reviewedWorldCreation(legacy)).toBeNull();
    const ready = worldCreationSessionReducer(legacy, { type: "turn", epoch: 0, turn: turn("审核后草案") });
    expect(renderToStaticMarkup(createElement(WorldDraftRevisionCard, { session: ready }))).toBe("");
  });
  it("retains editable revision input when the creation page leaves and returns, and after failure", () => {
    const text = "  保留数量待核实，不要补写答案。\n";
    let session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "turn", epoch: 0, turn: turn("A") });
    session = worldCreationSessionReducer(session, { type: "input", epoch: 0, value: text });
    session = worldCreationSessionReducer(session, { type: "append", epoch: 0, message: { role: "user", content: text.trim() } });
    const parentWhilePageUnmounted = session;
    // Navigation remounts the page from the same parent session, without reset.
    expect(parentWhilePageUnmounted.input).toBe(text);
    expect(parentWhilePageUnmounted.draft).toContain("A");
    session = worldCreationSessionReducer(parentWhilePageUnmounted, { type: "turn", epoch: 0,
      turn: { ...turn("A修订"), readyToCreate: false, authoringReviewId: null, missingFields: ["材料不足"] }, submittedInput: text });
    expect(session.input).toBe(text);
    expect(session.missingFields).toEqual(["材料不足"]);
    expect(reviewedWorldCreation(session)).toBeNull();
    // A transport error does not dispatch a new turn or erase the parent input.
    expect({ ...session }.input).toBe(text);
  });
  it("clears only the reviewed submitted input and ignores old-epoch edits or replies", () => {
    let session = worldCreationSessionReducer(emptyWorldCreationSession(), { type: "input", epoch: 0, value: "旧修订" });
    session = worldCreationSessionReducer(session, { type: "input", epoch: 0, value: "后来写的新修订" });
    session = worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("A"), submittedInput: "旧修订" });
    expect(session.input).toBe("后来写的新修订");
    session = worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("A2"), submittedInput: "后来写的新修订" });
    expect(session.input).toBe("");
    session = worldCreationSessionReducer(session, { type: "reset" });
    session = worldCreationSessionReducer(session, { type: "input", epoch: 1, value: "新世界的方向" });
    expect(worldCreationSessionReducer(session, { type: "input", epoch: 0, value: "旧世界" })).toBe(session);
    expect(worldCreationSessionReducer(session, { type: "turn", epoch: 0, turn: turn("旧世界"), submittedInput: "新世界的方向" })).toBe(session);
    expect(session.input).toBe("新世界的方向");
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

describe("assistant reply next to the issue card", () => {
  it("drops only the trailing issue paragraph the card already lists", () => {
    const issues = "\n\n创建前还需处理：第 1 章 · 阶段归纳：……。草案已保留，未自动修改或重发。";
    expect(withoutListedIssues(`改好了。${issues}`)).toBe("改好了。");
    expect(withoutListedIssues("改好了。\n\n创建前还需要补充：可创建的世界草案。")).toBe("改好了。");
    expect(withoutListedIssues("正文里提到创建前还需处理的事也保留")).toBe("正文里提到创建前还需处理的事也保留");
    expect(withoutListedIssues(issues)).toBe(issues);
  });
});
