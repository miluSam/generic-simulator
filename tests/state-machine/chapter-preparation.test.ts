import { describe, expect, it, vi } from "vitest";
import { createChapterPreparation, preparationScope } from "@app/components/chapter-preparation";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function harness() {
  const calls: Array<ReturnType<typeof deferred<boolean>>> = [];
  const prepare = vi.fn(() => { const call = deferred<boolean>(); calls.push(call); return call.promise; });
  const ready = vi.fn(async () => false);
  const onChange = vi.fn();
  return { calls, prepare, ready, controller: createChapterPreparation({ prepare, ready, onChange }) };
}

describe("background chapter preparation", () => {
  const scope = preparationScope(26, 81, 421);

  it("prepares each timeline position at most once and never retries a failure", async () => {
    const { calls, prepare, controller } = harness();
    expect(controller.start(scope, 26, 81)).toBe(true);
    expect(controller.status(scope)).toBe("preparing");
    expect(controller.start(scope, 26, 81)).toBe(false);
    calls[0].reject(new Error("无法连接模型服务"));
    await controller.settle(scope);
    expect(controller.status(scope)).toBe("failed");
    expect(controller.start(scope, 26, 81)).toBe(false);
    expect(prepare).toHaveBeenCalledTimes(1);
    // 新的时间线位置可以重新预备
    const next = preparationScope(26, 81, 422);
    expect(controller.start(next, 26, 81)).toBe(true);
  });

  it("lets a click wait for the running preparation instead of generating a second chapter", async () => {
    const { calls, controller } = harness();
    controller.start(scope, 26, 81);
    let settled = false;
    const waiting = controller.settle(scope).then(() => { settled = true; });
    await Promise.resolve();
    expect(settled).toBe(false);
    calls[0].resolve(true);
    await waiting;
    expect(controller.status(scope)).toBe("ready");
    controller.forget(scope);
    expect(controller.status(scope)).toBe("idle");
    await controller.settle(preparationScope(1, 2, 3));
  });

  it("learns after a restart that a chapter is already prepared, without starting another", async () => {
    const { prepare, ready, controller } = harness();
    ready.mockResolvedValueOnce(true);
    await controller.check(scope, 26, 81);
    expect(controller.status(scope)).toBe("ready");
    expect(controller.start(scope, 26, 81)).toBe(false);
    expect(prepare).not.toHaveBeenCalled();
    expect(controller.status(null)).toBe("idle");
  });
});
