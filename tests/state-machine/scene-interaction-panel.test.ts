import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { SceneInteractionPanel } from "@app/components/play/SceneInteractionPanel";
import type { InteractionEntity, SceneInteractionModel } from "@app/tauri/types";

const entity = (entityType: string, entityKey: string, status = "ACTIVE"): InteractionEntity => ({
  entityType, entityKey, name: entityKey, status, summary: null, payload: {},
});

function scene(): SceneInteractionModel {
  return {
    worldbookId: 3, branchId: 7, mode: "FREE_ROAM", freeInputAllowed: true, lockedReason: null,
    location: entity("LOCATION", "收件台"), visibleActors: [entity("ACTOR", "林巧")],
    activeEvents: [], exits: [entity("LOCATION", "检验室")], usableItems: [entity("ITEM", "紫外灯")],
    actionGroups: [{ targetType: "ACTOR", targetKey: "林巧", targetName: "林巧", actions: [
      { id: "talk-lin", label: "询问来件", intent: "talk", kind: "INTERACT", difficulty: "低", available: true, reasons: [] },
    ] }, { targetType: "ITEM", targetKey: "紫外灯", targetName: "紫外灯", actions: [
      { id: "use-lamp", label: "使用紫外灯检查（电量 −2）", intent: "use_item", kind: "ITEM", difficulty: "中", available: false, reasons: ["电量不足，至少需要 2 点"] },
    ] }],
  };
}

function render(model: SceneInteractionModel | null, options: { disabled?: boolean; editorDisabled?: boolean; message?: string; expanded?: boolean } = {}) {
  const onAction = vi.fn();
  const onEditNpc = vi.fn();
  const html = renderToStaticMarkup(createElement(SceneInteractionPanel, {
    model, message: options.message ?? "", disabled: options.disabled ?? false,
    editorDisabled: options.editorDisabled ?? false, expanded: options.expanded ?? true, onClose: vi.fn(), onAction, onEditNpc,
  }));
  return { html, onAction, onEditNpc };
}

describe("scene interaction presentation", () => {
  it("folds only explicit terminal events while keeping failed and legacy recovery paths visible", () => {
    const model = scene();
    model.activeEvents = [
      entity("TASK", "已归档", "COMPLETED"), entity("EVENT", "旧事件", "RESOLVED"),
      entity("TASK", "已取消", "CANCELLED"), entity("TASK", "待修复", "FAILED"),
      entity("TASK", "需核对", "INVALID"), entity("TASK", "旧任务", "OPEN"),
    ];
    model.actionGroups.push({ targetType: "TASK", targetKey: "已归档", targetName: "已归档", actions: [
      { id: "read-archive", label: "查看归档", intent: "inspect_task", kind: "INTERACT", difficulty: "低", available: true, reasons: [] },
    ] });
    const { html, onAction } = render(model);
    const folded = html.slice(html.indexOf('<details class="play-scene-past">'));
    const main = html.slice(0, html.indexOf('<details class="play-scene-past">'));
    expect(folded).toContain("已归档"); expect(folded).toContain("旧事件"); expect(folded).toContain("已取消");
    expect(folded).toContain("查看归档"); expect(folded).not.toMatch(/<details[^>]*\sopen(?:[\s=>])/u);
    for (const name of ["待修复", "需核对", "旧任务"]) { expect(main).toContain(name); expect(folded).not.toContain(name); }
    expect(main.indexOf('aria-label="在场人物"')).toBeLessThan(main.indexOf('aria-label="相邻地点"'));
    expect(onAction).not.toHaveBeenCalled();
  });

  it("keeps the optional scene drawer hidden until opened without dispatching actions", () => {
    const closed = render(scene(), { expanded: false });
    expect(closed.html).toMatch(/<aside\b[^>]*\bhidden=""/u);
    expect(closed.onAction).not.toHaveBeenCalled();
    const opened = render(scene(), { expanded: true });
    expect(opened.html).not.toMatch(/<aside\b[^>]*\bhidden=""/u);
    expect(opened.html).toContain('aria-label="关闭人物与地点"');
    expect(opened.html).toContain("电量不足，至少需要 2 点");
    expect(opened.onAction).not.toHaveBeenCalled();
  });

  it("keeps the real tool cost and unavailable reason visible without enabling it", () => {
    const { html, onAction } = render(scene());
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*class="play-scene-action"[^>]*><span[^>]*>使用紫外灯检查（电量 −2）/u);
    expect(html).toContain('<p class="play-scene-action-reason">电量不足，至少需要 2 点</p>');
    expect(html).toContain("询问来件");
    expect(onAction).not.toHaveBeenCalled();
  });

  it("folds repeated task detail while keeping its real actions and restrictions outside the disclosure", () => {
    const model = scene();
    const task = entity("TASK", "登记核对");
    task.summary = "完整的公开任务简介";
    task.payload = { progression: { version: 1, completedObjectiveIds: [], objectives: [
      { id: "read", description: "核对七月十二日这一栏，不取走材料" },
    ] } };
    model.activeEvents = [task];
    model.actionGroups.push({ targetType: "TASK", targetKey: task.entityKey, targetName: task.name, actions: [
      { id: "inspect-task", label: "查看任务记录", kind: "INTERACT", intent: "inspect_task", difficulty: "低", available: false, reasons: ["须先完成交接"] },
    ] });
    const { html, onAction } = render(model);
    const start = html.indexOf('<details class="play-scene-task-details">');
    const end = html.indexOf("</details>", start);
    const detail = html.slice(start, end);
    expect(start).toBeGreaterThan(-1);
    expect(detail).toContain(task.summary); expect(detail).toContain("不取走材料");
    expect(detail).not.toContain("<button"); expect(detail).not.toContain("open=");
    expect(html.indexOf("查看任务记录", end)).toBeGreaterThan(end);
    expect(html.indexOf("须先完成交接", end)).toBeGreaterThan(end);
    expect(onAction).not.toHaveBeenCalled();
  });

  it("keeps actions disabled during refresh and preserves the independent NPC editing gate", () => {
    const { html, onEditNpc } = render(scene(), { disabled: true, editorDisabled: true });
    const buttons = html.match(/<button\b[^>]*>.*?<\/button>/gu) ?? [];
    expect(buttons.find((button) => button.includes("询问来件"))).toContain('disabled=""');
    expect(buttons.find((button) => button.includes("编辑本时间线 NPC"))).toContain('disabled=""');
    expect(html).toContain("调整本时间线的角色设定，不是对角色采取行动");
    expect(onEditNpc).not.toHaveBeenCalled();
    const playable = scene(); playable.visibleActors[0].payload = { isPlayable: true };
    expect(render(playable).html).not.toContain("编辑本时间线 NPC");
  });

  it("retains complete supplied descriptions without rendering private payload or inventing targets", () => {
    const model = scene();
    model.visibleActors[0].summary = "这是一段有来源的公开简介。".repeat(100) + "完整结尾";
    model.visibleActors[0].payload = { hiddenSecret: "不可展示的秘密" };
    const { html } = render(model);
    expect(html).toContain(model.visibleActors[0].summary!);
    expect(html).toContain('<details class="play-scene-description">');
    expect(html).not.toContain("不可展示的秘密");
    expect(html).not.toContain("line-clamp");
  });

  it("shows loading or lock information rather than stale playable controls", () => {
    const empty = render(null, { message: "当前进度加载失败，请重试。" });
    expect(empty.html).toContain('role="status"'); expect(empty.html).toContain("当前进度加载失败，请重试。");
    expect(empty.html).not.toContain('class="play-scene-action"');
    const model = scene(); model.mode = "EVENT_LOCKED"; model.freeInputAllowed = false; model.lockedReason = "请先处理来件事件";
    const locked = render(model, { disabled: true });
    expect(locked.html).toContain("行动锁定"); expect(locked.html).toContain("请先处理来件事件");
    expect(locked.onAction).not.toHaveBeenCalled();
  });
});
