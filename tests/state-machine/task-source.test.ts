import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { desktopApi } from "@app/tauri/api";
import type { TaskObjectiveSourceDto } from "@app/tauri/types";
import { TaskSourcePanel } from "@app/components/TaskSourcePanel";
import { createTaskSourceReader, taskSourceMatchesRequest, type TaskSourceRequest, type TaskSourceState } from "@core/state-machine/task-source";
import { createPlaySessionStore } from "@core/state-machine/play-session";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const request: TaskSourceRequest = { worldbookId: 3, branchId: 36, taskKey: "warehouse-records", objectiveId: "inspect",
  kind: "INSPECT", targetKey: "warehouse", sourceNodeId: 267 };
function source(extra: Partial<TaskObjectiveSourceDto> = {}): TaskObjectiveSourceDto {
  return { ...request, sourceKind: "BRANCH_NODE", text: "第一段：柜内的旧单据。\n\n第二段：尚未查明签名。",
    claimScope: "GENERATED_NARRATIVE_CLAIM", evidenceText: "柜内的旧单据。", evidenceClaimScope: "ACTION_EVIDENCE",
    npcReply: null, createdAt: "2026-10-13 10:00:00", message: null, ...extra };
}
function deferred<T>() { let resolve!: (value: T) => void; let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }

describe("task source reads", () => {
  it("uses the read-only command with the exact explicit world, branch, task and objective", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(source());
    expect(await desktopApi.getTaskObjectiveSource(3, 36, "warehouse-records", "inspect")).toEqual(source());
    expect(invoke).toHaveBeenCalledWith("get_task_objective_source", { worldbookId: 3, branchId: 36, taskKey: "warehouse-records", objectiveId: "inspect" });
  });

  it("checks the completed evidence tuple as well as the visible branch", () => {
    expect(taskSourceMatchesRequest(source(), request)).toBe(true);
    for (const changed of [{ worldbookId: 4 }, { branchId: 37 }, { taskKey: "future" }, { objectiveId: "other" },
      { kind: "TALK" as const }, { targetKey: "npc" }, { sourceNodeId: 268 }]) {
      expect(taskSourceMatchesRequest(source(changed), request)).toBe(false);
    }
  });

  it("does not show a source from another target or consume a draft when a read fails", async () => {
    const states: TaskSourceState[] = [];
    const drafts = createPlaySessionStore();
    const scope = { worldbookId: 3, branchId: 36 };
    drafts.update(scope, "chatInput", "  待会再问\n这件事  ");
    drafts.setDialogueTarget(scope, { targetKey: "npc", actionId: "ask" });
    const read = vi.fn().mockResolvedValueOnce(source({ objectiveId: "other" })).mockRejectedValueOnce(new Error("存档来源缺失"));
    const reader = createTaskSourceReader(read, (value) => states.push(value));
    await reader.open(request);
    expect(states.at(-1)).toMatchObject({ status: "error", message: expect.stringContaining("不一致") });
    expect(states.some((state) => state.status === "ready")).toBe(false);
    reader.close();
    expect(read).toHaveBeenCalledTimes(1);
    await reader.open(request);
    expect(states.at(-1)).toMatchObject({ status: "error", message: "存档来源缺失" });
    reader.close();
    expect(drafts.read(scope).chatInput).toBe("  待会再问\n这件事  ");
    expect(drafts.dialogueTarget(scope)).toEqual({ targetKey: "npc", actionId: "ask" });
    expect(drafts.pending(scope)).toBeNull();
    expect(read).toHaveBeenCalledTimes(2); // Only the two explicit opens, no retry.
  });

  it.each(["resolve", "reject"] as const)("ignores a late %s after a different branch/objective has opened", async (completion) => {
    const first = deferred<TaskObjectiveSourceDto>();
    const states: TaskSourceState[] = [];
    const next = { ...request, branchId: 40, objectiveId: "second", sourceNodeId: 300 };
    const reader = createTaskSourceReader(vi.fn().mockReturnValueOnce(first.promise).mockResolvedValueOnce(source(next)), (value) => states.push(value));
    const pending = reader.open(request);
    await reader.open(next);
    const ready = states.at(-1);
    if (completion === "resolve") first.resolve(source()); else first.reject(new Error("old error"));
    await pending;
    expect(states.at(-1)).toBe(ready);
    expect(ready).toMatchObject({ status: "ready", request: next });
    expect(states.filter((state) => state.status === "ready")).toHaveLength(1);
  });

  it.each(["close", "cancel"] as const)("invalidates a read on %s, including leave and reopen of the same objective", async (exit) => {
    const first = deferred<TaskObjectiveSourceDto>();
    const states: TaskSourceState[] = [];
    const read = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValueOnce(source({ text: "重新打开读取的正文" }));
    const reader = createTaskSourceReader(read, (value) => states.push(value));
    const pending = reader.open(request);
    reader[exit]();
    await reader.open(request);
    first.resolve(source({ text: "不能再显示的旧回包" }));
    await pending;
    expect(states.at(-1)).toMatchObject({ status: "ready", source: { text: "重新打开读取的正文" } });
    expect(JSON.stringify(states)).not.toContain("不能再显示的旧回包");
  });
});

describe("task source presentation", () => {
  const render = (value: TaskObjectiveSourceDto) => renderToStaticMarkup(createElement(TaskSourcePanel, {
    state: { status: "ready", request: { ...request, kind: value.kind }, source: value },
    description: "查看交接记录", onBack: () => {}, onClose: () => {},
  }));
  it("keeps full paragraphs and the unverified narrator boundary, including snapshot sources", () => {
    const prose = "首段 <script>不能成为代码</script>\n\n" + "漫长的原记录。".repeat(900) + "末尾仍然可读";
    const html = render(source({ text: prose, sourceKind: "FROZEN_SNAPSHOT" }));
    expect(html).toContain("存档保留的原记录");
    expect(html).toContain("当时的剧情记录 · 完整正文");
    expect(html).toContain("未经独立核实");
    expect(html).toContain("\n\n");
    expect(html).toContain("末尾仍然可读");
    expect(html).toContain("overflow-y-auto");
    expect(html).toContain("whitespace-pre-wrap");
    expect(html).toContain("&lt;script&gt;");
    expect(html).not.toContain("<script>");
    expect(html).toContain("返回任务");
    expect(html).not.toContain("发送");
  });
  it("separates complete NPC speech from the narrative node and its added chapter ending", () => {
    const html = render(source({ kind: "TALK", evidenceClaimScope: "NPC_SAID", evidenceText: "短摘录", npcReply: "我只说过这段原话。\n未作保证。",
      text: "我只说过这段原话。\n本地章节结局：材料仍待核实。" }));
    expect(html).toContain("完整人物原话");
    expect(html).toContain("不代表已证实的世界事实");
    expect(html).toContain("不全是人物原话");
    const speech = html.split("<blockquote")[1].split("</blockquote>")[0];
    expect(speech).toContain("未作保证");
    expect(speech).not.toContain("本地章节结局");
  });
  it("does not call an old excerpt a complete reply or a full node", () => {
    const html = render(source({ kind: "TALK", sourceKind: "SAVED_EXCERPT", claimScope: "NPC_SAID",
      evidenceClaimScope: "NPC_SAID", npcReply: null, text: "已保存的小段", evidenceText: "已保存的小段" }));
    expect(html).toContain("已保存的人物原话摘录");
    expect(html).toContain("无法恢复完整人物原话");
    expect(html).not.toContain("完整正文");
    expect(html).not.toContain(">完整人物原话<");
    const unavailable = render(source({ sourceKind: "UNAVAILABLE", text: null, evidenceText: "" }));
    expect(unavailable).toContain("没有可显示的摘录");
    expect(unavailable).not.toContain("完整正文");
  });
});
