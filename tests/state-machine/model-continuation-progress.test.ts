import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import {
  MODEL_CONTINUATION_PROGRESS_EVENT,
  applyModelContinuationProgress,
  createModelContinuationProgress,
  formatModelContinuationStatus,
  modelContinuationSteps,
  modelContinuationWaitHint,
  startModelContinuation,
} from "@core/state-machine/model-continuation-progress";
import {
  ModelContinuationProgressView,
  ModelPlayPanel,
  describeModelInputReading,
} from "@app/components/ModelPlayPanel";
import type { ModelContinuationProgressEvent, ModelContinueResult, ModelPlayState } from "@app/tauri/types";

const tauriMocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: tauriMocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauriMocks.listen }));

import { desktopApi } from "@app/tauri/api";

function finishedWorldState(overrides: Partial<ModelPlayState> = {}): ModelPlayState {
  return {
    worldbookId: 42,
    branchId: 1,
    name: "水车磨坊",
    summary: "一座老磨坊",
    player: "林青",
    location: { name: "磨房", description: "木轮安静停着。" },
    resources: { 体力: 8 },
    held: ["铜钥匙"],
    time: "傍晚",
    people: [{ name: "周伯", mood: "平静" }],
    chapter: {
      number: 1,
      title: "停转的水轮",
      opening: "傍晚的磨房里只听见水声。",
      question: "水轮为何停转？",
      steps: [{ description: "查看闸门", done: true }],
      current: null,
      finished: true,
      closing: {
        resolution: "闸门里的木楔已经松开，水轮重新转了起来。",
        nextHook: "渠口下游似乎还卡着一只旧木箱。",
        answer: { status: "ANSWERED", values: [{ label: "停转原因", value: "旧木楔卡住闸口" }] },
      },
    },
    actions: [],
    turns: [],
    eventCount: 5,
    earlierChapters: [],
    ...overrides,
  };
}

describe("model continuation progress", () => {
  it("tracks all 7 backend stages, optional repair/recheck steps, and strict worldId isolation", () => {
    let state = createModelContinuationProgress(42, 1000);
    expect(state).toMatchObject({ worldId: 42, stage: "authoring", label: "正在编写下一章", round: null });
    expect(modelContinuationSteps(state)).toEqual([
      { key: "authoring", label: "编写下一章", state: "active" },
      { key: "local_check", label: "本地检查", state: "pending" },
      { key: "reviewing", label: "核验连续性", state: "pending" },
    ]);
    expect(formatModelContinuationStatus(state, 6)).toBe("正在编写下一章 · 6s");

    // Events for another world are ignored without mutating current world state.
    const ignored = applyModelContinuationProgress(state, { worldId: 99, stage: "reviewing", label: "核验连续性" });
    expect(ignored).toBe(state);

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "local_check", label: "本地检查与预演" })!;
    expect(modelContinuationSteps(state).map((step) => [step.key, step.state])).toEqual([
      ["authoring", "done"],
      ["local_check", "active"],
      ["reviewing", "pending"],
    ]);

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "local_fix", label: "按本地检查修正章节", round: 1 })!;
    expect(formatModelContinuationStatus(state, 15)).toBe("按本地检查修正章节（第 1 轮） · 15s");
    expect(modelContinuationSteps(state)[1]).toEqual({ key: "local_check", label: "修正章节", state: "active" });
    expect(modelContinuationWaitHint(state, 15)).toContain("本地预演");

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "reviewing", label: "核验连续性" })!;
    expect(formatModelContinuationStatus(state, 18)).toBe("核验连续性 · 18s");
    expect(modelContinuationSteps(state)).toEqual([
      { key: "authoring", label: "编写下一章", state: "done" },
      { key: "local_check", label: "本地检查", state: "done" },
      { key: "reviewing", label: "核验连续性", state: "active" },
    ]);

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "repairing", label: "按核验意见微调片段", round: 1 })!;
    expect(formatModelContinuationStatus(state, 32)).toBe("按核验意见微调片段（第 1 轮） · 32s");
    expect(modelContinuationSteps(state).map((step) => [step.key, step.state])).toEqual([
      ["authoring", "done"],
      ["local_check", "done"],
      ["reviewing", "done"],
      ["repairing", "active"],
    ]);
    expect(modelContinuationWaitHint(state, 32)).toContain("微调并复核");

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "rechecking", label: "复核改动", round: 1 })!;
    expect(modelContinuationSteps(state).map((step) => [step.key, step.state])).toEqual([
      ["authoring", "done"],
      ["local_check", "done"],
      ["reviewing", "done"],
      ["repairing", "done"],
      ["rechecking", "active"],
    ]);

    state = applyModelContinuationProgress(state, { worldId: 42, stage: "saving", label: "保存下一章" })!;
    expect(modelContinuationSteps(state).map((step) => [step.key, step.state])).toEqual([
      ["authoring", "done"],
      ["local_check", "done"],
      ["reviewing", "done"],
      ["repairing", "done"],
      ["rechecking", "done"],
      ["saving", "active"],
    ]);
    expect(modelContinuationWaitHint(state, 125)).toContain("不会重复发送或自动重试");

    // Unknown stage with custom label preserves step progress while updating display label.
    const custom = applyModelContinuationProgress(state, { worldId: 42, stage: "custom_step", label: "额外校验" })!;
    expect(custom.stage).toBe("saving");
    expect(custom.label).toBe("额外校验");
  });

  it("streams matching progress events, ticks elapsed seconds, and cleans up listener and timer on finish or error", async () => {
    vi.useFakeTimers();
    try {
      let currentTime = 10_000;
      let listener: ((payload: ModelContinuationProgressEvent) => void) | null = null;
      const unlisten = vi.fn();
      let resolveInvoke!: (value: ModelContinueResult) => void;
      const updates: string[] = [];

      const active = startModelContinuation({
        worldId: 42,
        now: () => currentTime,
        listen: async (receive) => {
          listener = receive;
          return unlisten;
        },
        invoke: () => new Promise<ModelContinueResult>((resolve) => { resolveInvoke = resolve; }),
        onProgress: (progress, seconds) => updates.push(formatModelContinuationStatus(progress, seconds)),
      });

      expect(updates).toEqual(["正在编写下一章 · 0s"]);
      await Promise.resolve();
      expect(listener).not.toBeNull();

      currentTime = 16_000;
      vi.advanceTimersByTime(1000);
      expect(updates.at(-1)).toBe("正在编写下一章 · 6s");

      // Wrong world event must not affect world 42.
      listener!({ worldId: 7, stage: "saving", label: "保存下一章" });
      expect(updates.at(-1)).toBe("正在编写下一章 · 6s");

      currentTime = 28_000;
      listener!({ worldId: 42, stage: "reviewing", label: "核验连续性" });
      expect(updates.at(-1)).toBe("核验连续性 · 18s");

      resolveInvoke({ continued: false, note: "未通过核验", problems: ["开场地点不符"], forAuthor: ["opening: 地点不符"] });
      const result = await active.promise;
      expect(result).toEqual({ continued: false, note: "未通过核验", problems: ["开场地点不符"], forAuthor: ["opening: 地点不符"] });
      expect(unlisten).toHaveBeenCalledTimes(1);

      // Timer is stopped after completion.
      const countAfterDone = updates.length;
      currentTime = 40_000;
      vi.advanceTimersByTime(5000);
      expect(updates.length).toBe(countAfterDone);
    } finally {
      vi.useRealTimers();
    }
  });

  it("releases listener immediately and ignores stale responses when cancelled on unmount or world switch", async () => {
    vi.useFakeTimers();
    try {
      let resolveListen!: (fn: () => void) => void;
      const unlisten = vi.fn();
      const invoke = vi.fn();
      const updates: string[] = [];

      const active = startModelContinuation({
        worldId: 42,
        listen: () => new Promise<() => void>((resolve) => { resolveListen = resolve; }),
        invoke,
        onProgress: (progress, seconds) => updates.push(formatModelContinuationStatus(progress, seconds)),
      });

      // Cancel before listen() even resolves (e.g. rapid world switch).
      active.cancel();
      resolveListen(unlisten);
      const result = await active.promise;
      expect(result).toBeNull();
      expect(unlisten).toHaveBeenCalledTimes(1);
      expect(invoke).not.toHaveBeenCalled();

      // Also verify cancellation while invoke() is in-flight.
      const unlisten2 = vi.fn();
      let resolveInvoke2!: (value: ModelContinueResult) => void;
      const active2 = startModelContinuation({
        worldId: 42,
        listen: async () => unlisten2,
        invoke: () => new Promise<ModelContinueResult>((resolve) => { resolveInvoke2 = resolve; }),
        onProgress: () => {},
      });
      await Promise.resolve();
      active2.cancel();
      expect(unlisten2).toHaveBeenCalledTimes(1);
      resolveInvoke2({ continued: false, note: "late", problems: [], forAuthor: [] });
      expect(await active2.promise).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("subscribes to model-world-continuation-progress through desktopApi", async () => {
    const unlisten = vi.fn();
    let capturedHandler: ((event: { payload: ModelContinuationProgressEvent }) => void) | null = null;
    tauriMocks.listen.mockImplementationOnce(async (_eventName: string, handler: (event: { payload: ModelContinuationProgressEvent }) => void) => {
      capturedHandler = handler;
      return unlisten;
    });

    const received: ModelContinuationProgressEvent[] = [];
    const release = await desktopApi.listenModelContinuationProgress((payload) => received.push(payload));
    expect(tauriMocks.listen).toHaveBeenCalledWith(MODEL_CONTINUATION_PROGRESS_EVENT, expect.any(Function));

    capturedHandler!({ payload: { worldId: 42, stage: "reviewing", label: "核验连续性" } });
    expect(received).toEqual([{ worldId: 42, stage: "reviewing", label: "核验连续性" }]);
    release();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("renders staged continuation progress and failure retry notice cleanly in ModelPlayPanel", () => {
    const view = finishedWorldState();

    // Active continuation stage with elapsed seconds and repair/recheck steps
    let progress = createModelContinuationProgress(42, 0);
    progress = applyModelContinuationProgress(progress, { worldId: 42, stage: "repairing", label: "按核验意见微调片段", round: 1 })!;
    const runningHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 42,
      initialView: view,
      initialContinuationProgress: progress,
      initialElapsedSeconds: 32,
      initialDirection: "顺着渠口下游查木箱",
    }));
    for (const expected of [
      'aria-label="续章进度"',
      "正在续写…",
      "按核验意见微调片段（第 1 轮）",
      "· 32s",
      "编写下一章",
      "本地检查",
      "核验连续性",
      "微调片段",
      'value="顺着渠口下游查木箱"',
    ]) expect(runningHtml).toContain(expected);

    // Rejected continuation shows Codex .play-notice, preserves direction, and explains retry behavior
    const failedHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 42,
      initialView: view,
      initialDirection: "顺着渠口下游查木箱",
      initialProblems: {
        note: "下一章没有通过核验，世界没有改变；可以补一句方向再试。",
        list: ["开场把熄着的马灯写成了点亮"],
        forAuthor: ["opening「马灯亮着」：此刻马灯是熄着的"],
      },
    }));
    for (const expected of [
      "play-notice",
      "再试一次",
      "下一章没有通过核验，世界没有改变；可以补一句方向再试。",
      "开场把熄着的马灯写成了点亮",
      "点「再试一次」会自动带上以上问题让作者避开",
      "不会自动重试",
      'value="顺着渠口下游查木箱"',
    ]) expect(failedHtml).toContain(expected);
    expect(failedHtml).not.toContain('aria-label="续章进度"');

    // Direct progress view render check for reviewing stage
    const reviewing = applyModelContinuationProgress(createModelContinuationProgress(42, 0), {
      worldId: 42, stage: "reviewing", label: "核验连续性",
    })!;
    const progressHtml = renderToStaticMarkup(createElement(ModelContinuationProgressView, { progress: reviewing, elapsedSeconds: 18 }));
    expect(progressHtml).toContain("核验连续性");
    expect(progressHtml).toContain("· 18s");
  });

  it("supports reroute mode progress, desktopApi.modelRerouteChapter, and mid-chapter reroute UI flows", async () => {
    // 1. IPC contract check for model_reroute_chapter
    tauriMocks.invoke.mockResolvedValueOnce({ continued: false, note: "未通过", problems: ["冲突"], forAuthor: ["opening: 冲突"] });
    const rerouteInput = {
      worldbookId: 18,
      playerIntent: "挤点一起看还能增进感情",
      previousProblems: ["opening: 冲突"],
      expectedEvents: 12,
    };
    await desktopApi.modelRerouteChapter(rerouteInput);
    expect(tauriMocks.invoke).toHaveBeenCalledWith("model_reroute_chapter", { input: rerouteInput });

    // 2. Reroute progress mode stages & hints
    let rerouteState = createModelContinuationProgress(18, 0, "reroute");
    expect(rerouteState).toMatchObject({ worldId: 18, mode: "reroute", stage: "authoring", label: "正在按你的想法重排本章" });
    expect(modelContinuationSteps(rerouteState).map((step) => step.label)).toEqual(["重排本章", "本地检查", "核验连续性"]);
    expect(modelContinuationWaitHint(rerouteState, 5)).toContain("重排本章剩余步骤");

    rerouteState = applyModelContinuationProgress(rerouteState, { worldId: 18, stage: "local_fix", label: "按本地检查调整走向", round: 1 })!;
    expect(modelContinuationSteps(rerouteState)[1]).toEqual({ key: "local_check", label: "调整走向", state: "active" });
    expect(formatModelContinuationStatus(rerouteState, 11)).toBe("按本地检查调整走向（第 1 轮） · 11s");

    rerouteState = applyModelContinuationProgress(rerouteState, { worldId: 18, stage: "saving", label: "保存新走向并结算" })!;
    expect(modelContinuationSteps(rerouteState).at(-1)).toEqual({ key: "saving", label: "保存并结算", state: "active" });

    // 3. Gentle hint text for NARRATION (no silent swallow)
    expect(describeModelInputReading({ kind: "NARRATION" })).toBe("→ 未对应现成动作：点「写下」可按这句话改写本章走向，或只作描写");

    // 4. Mid-chapter active play state (《临溪天文社》第 4 章《多一把椅子》)
    const activeView = finishedWorldState({
      worldbookId: 18,
      name: "临溪天文社",
      people: [{ name: "王悦", mood: "期待" }],
      chapter: {
        number: 4,
        title: "多一把椅子",
        opening: "傍晚的观测室只剩一张空椅。",
        question: null,
        steps: [
          { description: "向王悦打听折叠椅", done: false },
          { description: "去物理办公室借折叠椅", done: false },
        ],
        current: 0,
        finished: false,
        closing: null,
      },
      actions: [{ id: "talk:wangyue", label: "与王悦交谈", available: true, reason: null }],
    });

    // 4a. NARRATION opens confirmation bar with primary reroute button
    const narrationConfirmHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 18,
      initialView: activeView,
      initialText: "挤点一起看还能增进感情",
      initialChoices: { text: "挤点一起看还能增进感情", reading: { kind: "NARRATION" } },
    }));
    for (const expected of [
      'aria-label="确认这句话"',
      "按这句话推进剧情（改写本章走向）",
      "只描写，不改变世界",
      "取消",
    ]) expect(narrationConfirmHtml).toContain(expected);

    // 4b. STEP/ACTION confirmation bar offers matched action AND reroute side-by-side
    const stepConfirmHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 18,
      initialView: activeView,
      initialText: "挤点一起看还能增进感情",
      initialChoices: {
        text: "挤点一起看还能增进感情",
        reading: { kind: "STEP", action: { id: "talk:wangyue", label: "与王悦交谈", available: true } },
      },
    }));
    for (const expected of [
      "按当前目标：与王悦交谈",
      "按这句话改写本章走向",
      "只描写，不改变世界",
      "取消",
    ]) expect(stepConfirmHtml).toContain(expected);

    // 4c. Live reroute progress inside action area
    const reroutingHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 18,
      initialView: activeView,
      initialText: "挤点一起看还能增进感情",
      initialRerouteProgress: createModelContinuationProgress(18, 0, "reroute"),
      initialRerouteElapsedSeconds: 12,
    }));
    for (const expected of [
      'aria-label="章节改道进度"',
      "正在改写…",
      "正在按你的想法重排本章",
      "· 12s",
      "重排本章",
    ]) expect(reroutingHtml).toContain(expected);
    expect(reroutingHtml).not.toContain('aria-label="确认这句话"');

    // 4d. Failed reroute preserves player input and renders retry button
    const rerouteFailedHtml = renderToStaticMarkup(createElement(ModelPlayPanel, {
      worldbookId: 18,
      initialView: activeView,
      initialText: "挤点一起看还能增进感情",
      initialRerouteProblems: {
        intent: "挤点一起看还能增进感情",
        note: "新走向没有通过核验，世界没有改变。",
        list: ["开场提前写出了王悦的回答"],
        forAuthor: ["opening「王悦笑着答应」：尚未交谈"],
      },
    }));
    for (const expected of [
      "play-notice",
      'value="挤点一起看还能增进感情"',
      "新走向没有通过核验，世界没有改变。",
      "开场提前写出了王悦的回答",
      "按提示再试一次",
      "收起提示",
      "不会自动重试",
    ]) expect(rerouteFailedHtml).toContain(expected);
  });
});
