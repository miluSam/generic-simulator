import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { desktopApi } from "@app/tauri/api";
import type { NarrativeNodeSummary, NpcClueRecheckDto, NpcClueRecheckResult } from "@app/tauri/types";
import { NpcClueRecheckCard, NpcClueRecheckPanel } from "@app/components/NpcClueRecheckPanel";
import { createNpcClueRecheckReader, npcClueRecheckSources, prepareNpcClueRecheck, npcClueRecheckResultMatches,
  npcClueRecheckMessage, type NpcClueRecheckView, type NpcClueRecheckState } from "@core/state-machine/npc-clue-recheck";
import { createPlaySessionStore, createPlayRequestGuard } from "@core/state-machine/play-session";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const view: NpcClueRecheckView = { worldbookId: 20, branchId: 61, headNodeId: 350, sceneVersion: 8,
  taskKey: "pages", taskName: "核对页数", objectiveId: "ask" };
function preview(extra: Partial<NpcClueRecheckDto> = {}): NpcClueRecheckDto {
  return { worldbookId: 20, branchId: 61, sourceNodeId: 335, expectedHeadNodeId: 350, revision: "opaque-revision",
    npcName: "林巧", taskName: "核对页数", objectiveText: "向林巧询问登记情况", npcReply: "  我可能把两册页数记串。\n还不能确定。  ", available: true, reason: null, ...extra };
}
function result(extra: Partial<NpcClueRecheckResult> = {}): NpcClueRecheckResult {
  return { worldbookId: 20, branchId: 61, sourceNodeId: 335, status: "CONFIRMED", nodeId: 351, message: "raw message not for UI", progress: null, ...extra };
}
function node(id: number, extra: Partial<NarrativeNodeSummary> = {}): NarrativeNodeSummary {
  return { worldbookId: 20, branchId: 61, id, nodeType: "DIALOGUE", mode: "DIALOGUE", currentTask: "核对页数", currentScene: "修复台",
    prosePreview: "历史正文不能用来猜复核资格", inputText: null, selectedChoice: null, choiceSet: [], createdAt: null, ...extra };
}
function deferred<T>() { let resolve!: (v: T) => void; let reject!: (e: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }

describe("saved NPC utterance recheck", () => {
  it("uses an explicit read-only scope and sends only the native receipt on confirmation", async () => {
    vi.mocked(invoke).mockClear(); vi.mocked(invoke).mockResolvedValueOnce(preview()).mockResolvedValueOnce(result());
    const saved = await desktopApi.getNpcClueRecheck(20, 61, 335);
    expect(invoke).toHaveBeenNthCalledWith(1, "get_npc_clue_recheck", { worldbookId: 20, branchId: 61, sourceNodeId: 335 });
    const input = prepareNpcClueRecheck(saved, view, view)!;
    expect(input).toEqual({ worldbookId: 20, branchId: 61, sourceNodeId: 335, expectedHeadNodeId: 350, revision: "opaque-revision" });
    expect(await desktopApi.recheckNpcClue(input)).toEqual(result());
    expect(invoke).toHaveBeenNthCalledWith(2, "recheck_npc_clue", { input });
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("searches earlier choice/mixed/narrative replies in this task without trusting their prose", () => {
    const nodes = [node(350, { nodeType: "LOCAL_ITEM_RECORD_RESULT" }), node(349, { outcome: "NOT_EXECUTED" }),
      node(348, { branchId: 62 }), node(347, { worldbookId: 21 }), node(346, { currentTask: "别的任务" }),
      node(345, { nodeType: "CHOICE" }), node(344, { nodeType: "MIXED" }), node(343, { nodeType: "NARRATIVE" }), node(335), node(335)];
    expect(npcClueRecheckSources(nodes, view)).toEqual([345, 344, 343, 335]);
    expect(npcClueRecheckSources(Array.from({ length: 100 }, (_, n) => node(n + 1)), view)).toHaveLength(50);
  });

  it("skips ineligible recent history and presents an older native-confirmed reply with its exact original text", async () => {
    const states: NpcClueRecheckState[] = [];
    const read = vi.fn().mockResolvedValueOnce(preview({ sourceNodeId: 348, available: false, npcReply: "", reason: "not a candidate" }))
      .mockResolvedValueOnce(preview());
    await createNpcClueRecheckReader(read, value => states.push(value)).load(view, [348, 335, 334]);
    expect(read.mock.calls.map(call => call[1])).toEqual([348, 335]);
    expect(states.at(-1)).toEqual({ status: "ready", view, preview: preview() });
  });

  it("hides a restored or absent source without claiming any judgement rejected it", async () => {
    const states: NpcClueRecheckState[] = [];
    await createNpcClueRecheckReader(async (_, id) => preview({ sourceNodeId: id, available: false, npcReply: "", reason: "private diagnostic" }), value => states.push(value))
      .load(view, [350, 335]);
    expect(states.at(-1)).toEqual({ status: "hidden" });
    expect(JSON.stringify(states)).not.toContain("private diagnostic");
  });

  it("offers a proven snapshot-head copy using only its current-branch node id", async () => {
    // Restore preserves the frozen node's original type/mode; the browser does
    // not derive an ancestor id or decide whether provenance is sufficient.
    const restored = { ...view, branchId: 62, headNodeId: 360 };
    const candidates = npcClueRecheckSources([node(360, { branchId: 62, nodeType: "CHOICE" }), node(335)], restored);
    expect(candidates).toEqual([360]);
    expect(npcClueRecheckSources([node(360, { branchId: 62, nodeType: "SNAPSHOT_RESTORE" })], restored)).toEqual([360]);
    const read = vi.fn().mockResolvedValue(preview({ branchId: 62, sourceNodeId: 360, expectedHeadNodeId: 360 }));
    const states: NpcClueRecheckState[] = [];
    await createNpcClueRecheckReader(read, value => states.push(value)).load(restored, candidates);
    expect(read).toHaveBeenCalledExactlyOnceWith(restored, 360);
    const state = states.at(-1);
    expect(state?.status).toBe("ready");
    if (state?.status === "ready") expect(prepareNpcClueRecheck(state.preview, state.view, restored)?.sourceNodeId).toBe(360);
  });

  it.each(["resolve", "reject"] as const)("ignores late %s when leaving and reopening the same scope", async completion => {
    const old = deferred<NpcClueRecheckDto>(), states: NpcClueRecheckState[] = [];
    const read = vi.fn().mockReturnValueOnce(old.promise).mockResolvedValueOnce(preview({ revision: "new-read" }));
    const reader = createNpcClueRecheckReader(read, value => states.push(value));
    const pending = reader.load(view, [335]); reader.cancel(); await reader.load(view, [335]);
    const latest = states.at(-1);
    if (completion === "resolve") old.resolve(preview()); else old.reject(new Error("raw secret"));
    await pending;
    expect(states.at(-1)).toBe(latest);
    expect(states.filter(state => state.status === "ready")).toHaveLength(1);
  });

  it.each([{ branchId: 62 }, { sourceNodeId: 334 }, { expectedHeadNodeId: 349 }])("does not expose mismatched native data %j", async extra => {
    const states: NpcClueRecheckState[] = [];
    await createNpcClueRecheckReader(async () => preview({ ...extra, npcReply: "wrong-scope private text" }), value => states.push(value)).load(view, [335]);
    expect(states.at(-1)?.status).toBe("error");
    expect(JSON.stringify(states)).not.toContain("wrong-scope");
  });

  it("requires the same head, scene epoch, task and objective on explicit confirmation", () => {
    for (const change of [{ worldbookId: 21 }, { branchId: 62 }, { headNodeId: 351 }, { sceneVersion: 9 }, { taskKey: "other" }, { objectiveId: "next" }])
      expect(prepareNpcClueRecheck(preview(), view, { ...view, ...change })).toBeNull();
    expect(prepareNpcClueRecheck(preview(), view, null)).toBeNull();
    for (const change of [{ available: false }, { revision: " " }, { npcReply: "" }, { sourceNodeId: 0 }])
      expect(prepareNpcClueRecheck(preview(change), view, view)).toBeNull();
  });

  it("accepts only a matching success node or a matching no-change result; draft and NPC selection remain separate", () => {
    const drafts = createPlaySessionStore(); drafts.update(view, "chatInput", "下一句话不要发送\n  保留原样  ");
    drafts.setDialogueTarget(view, { actionId: "ask_linqiao", targetKey: "linqiao" });
    const input = prepareNpcClueRecheck(preview(), view, view)!;
    expect(npcClueRecheckResultMatches(result(), input)).toBe(true);
    for (const status of ["NOT_CONFIRMED", "UNAVAILABLE"] as const) expect(npcClueRecheckResultMatches(result({ status, nodeId: null }), input)).toBe(true);
    for (const changed of [{ sourceNodeId: 334 }, { branchId: 62 }, { nodeId: 350 }, { nodeId: null }, { status: "NOT_CONFIRMED" as const }])
      expect(npcClueRecheckResultMatches(result(changed), input)).toBe(false);
    expect(drafts.pending(view)).toBeNull();
    expect(drafts.read(view).chatInput).toBe("下一句话不要发送\n  保留原样  ");
    expect(drafts.dialogueTarget(view)).toEqual({ actionId: "ask_linqiao", targetKey: "linqiao" });
    const guard = createPlayRequestGuard(), request = guard.begin(view);
    guard.invalidate(); expect(request.isCurrent(view)).toBe(false); // late paid result cannot refresh a later visit
  });
});

describe("NPC recheck presentation", () => {
  it("keeps complete original speech in a fold, explains one paid judgement, and never dispatches on render", () => {
    vi.mocked(invoke).mockClear(); const confirm = vi.fn(), reload = vi.fn();
    const html = renderToStaticMarkup(createElement(NpcClueRecheckCard, { preview: preview({ npcReply: "<script>不能执行</script>\n" + "原话。".repeat(1500) + "末尾原句" }),
      disabled: false, busy: false, attempted: false, feedback: null, onConfirm: confirm }));
    expect(html).toContain("复核这段对话"); expect(html).toContain("可能产生模型费用"); expect(html).toContain("末尾原句");
    expect(html).toContain("&lt;script&gt;"); expect(html).not.toContain("原话记录 335"); expect(html).not.toContain(" open=");
    renderToStaticMarkup(createElement(NpcClueRecheckPanel, { view, sourceIds: [335], disabled: false, onConfirm: confirm, onReload: reload }));
    expect(invoke).not.toHaveBeenCalled(); expect(confirm).not.toHaveBeenCalled(); expect(reload).not.toHaveBeenCalled();
  });
  it("disables completed attempts and offers an explicitly read-only reload after uncertain failure", () => {
    const html = renderToStaticMarkup(createElement(NpcClueRecheckCard, { preview: preview(), disabled: false, busy: false, attempted: true,
      feedback: npcClueRecheckMessage("UNAVAILABLE"), onConfirm: vi.fn(), onReload: vi.fn() }));
    expect(html).toMatch(/disabled=""[^>]*>本次复核已结束/);
    expect(html).toContain("重新查看复核条件"); expect(html).toContain("不会调用模型");
    expect(npcClueRecheckMessage("NOT_CONFIRMED")).toContain("不必反复复核");
    expect(npcClueRecheckMessage("NOT_CONFIRMED")).not.toContain("错误");
  });
  it("describes successful rechecking as satisfying a dialogue step, without certifying the authored goal as truth", () => {
    const html = renderToStaticMarkup(createElement(NpcClueRecheckCard, { preview: preview({ objectiveText: "确认页片数量这类信息记在哪里。", npcReply: "按日期登记，每册书都有编号。" }),
      disabled: false, busy: false, attempted: true, feedback: npcClueRecheckMessage("CONFIRMED"), onConfirm: vi.fn() }));
    expect(html).toContain("确认页片数量这类信息记在哪里。");
    expect(html).toContain("按日期登记，每册书都有编号。");
    expect(html).toContain("原话已满足交谈步骤"); expect(html).toContain("没有重新生成对白");
    expect(html).not.toMatch(/确认当前交谈目标|已证实|事实已确认/);
  });
});
