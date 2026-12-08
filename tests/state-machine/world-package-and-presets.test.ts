import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import {
  EMPTY_MODULES_MASK,
  WORLD_MODULE_PRESETS,
  WorldModulePresetBar,
  hasAnyEnabledModule,
  suggestGenrePreset,
} from "@app/components/WorldModulePresetBar";
import { WorldPackageImportModal } from "@app/components/WorldPackageImportModal";
import { ModelArchiveDrawer } from "@app/components/model-play-drawers";
import type { ModelPlayState, WorldPackagePreview } from "@app/tauri/types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

describe("Phase B genre preset bar and .yidian world package UI", () => {
  it("recommends genre module presets from first-line keywords without altering empty daily default", () => {
    expect(hasAnyEnabledModule(EMPTY_MODULES_MASK)).toBe(false);
    expect(suggestGenrePreset("想写一个高中天文社一起看月食的日常故事")).toBeNull();
    expect(suggestGenrePreset("凡人流散修在太南谷求取筑基丹")?.id).toBe("XIANXIA_CULTIVATION");
    expect(suggestGenrePreset("蒸汽朋克诡秘调查，序列9占卜家理智检定")?.id).toBe("ELDRITCH_HORROR");
    expect(suggestGenrePreset("暴风雪山庄密室推理侦探案")?.id).toBe("MYSTERY_DETECTIVE");

    const dailyHtml = renderToStaticMarkup(createElement(WorldModulePresetBar, {
      mask: EMPTY_MODULES_MASK,
      draftInput: "凡人散修求筑基丹",
      disabled: false,
      onChange: vi.fn(),
      onOpenImportPackage: vi.fn(),
    }));
    for (const expected of [
      "玩法模块",
      "日常 · 简洁",
      "修仙 · 玄幻",
      "诡秘 · 调查",
      "推理 · 检定",
      "导入 .yidian 世界包",
      "一键装配 修仙 · 玄幻",
    ]) {
      expect(dailyHtml).toContain(expected);
    }

    const xianxiaMask = WORLD_MODULE_PRESETS.find((p) => p.id === "XIANXIA_CULTIVATION")!.mask;
    const xianxiaHtml = renderToStaticMarkup(createElement(WorldModulePresetBar, {
      mask: xianxiaMask,
      draftInput: "凡人散修求筑基丹",
      disabled: false,
      onChange: vi.fn(),
    }));
    expect(xianxiaHtml).toContain("自选 (6/7)");
    expect(xianxiaHtml).not.toContain("一键装配");
  });

  it("renders .yidian import preview modal (valid & blocked) and archive drawer export buttons", () => {
    const validPreview: WorldPackagePreview = {
      valid: true,
      packageKind: "SAVE_ARCHIVE",
      schemaVersion: 1,
      contentSha256: "abc123",
      manifest: {
        title: "廷根夜巡",
        genre: "诡秘悬疑",
        summary: "蒸汽时代的非凡调查。",
        modelVersion: 2,
        requiredModules: ["attributes", "vitals", "progression", "dice"],
        directorEnabled: false,
      },
      chapterCount: 2,
      turnCount: 6,
      eventCount: 14,
      resolvedTitle: "廷根夜巡（导入 #2）",
      preflight: { ok: true, issues: [] },
      errors: [],
    };
    const modalHtml = renderToStaticMarkup(createElement(WorldPackageImportModal, {
      onClose: vi.fn(),
      onImported: vi.fn(),
      initialPreview: validPreview,
    }));
    for (const expected of [
      "导入 .yidian 世界包",
      "廷根夜巡",
      "预检通过",
      "时间线存档包",
      "2 章 · 6 回合 · 14 事件",
      "廷根夜巡（导入 #2）",
      "确认导入并进入世界",
    ]) {
      expect(modalHtml).toContain(expected);
    }

    const blockedHtml = renderToStaticMarkup(createElement(WorldPackageImportModal, {
      onClose: vi.fn(),
      onImported: vi.fn(),
      initialPreview: {
        valid: false,
        chapterCount: 0,
        turnCount: 0,
        eventCount: 0,
        preflight: { ok: false, issues: [] },
        errors: ["安全拦截：压缩包包含非法路径穿越条目"],
      },
    }));
    expect(blockedHtml).toContain("预检拦截");
    expect(blockedHtml).toContain("非法路径穿越条目");
    expect(blockedHtml).not.toContain("确认导入并进入世界");

    const archiveView: ModelPlayState = {
      worldbookId: 1,
      branchId: 1,
      name: "河湾磨坊",
      summary: "修好磨坊水轮",
      player: "阿潮",
      location: { name: "磨坊院子", description: "" },
      resources: {},
      held: [],
      chapter: { number: 1, title: "水轮停了", opening: "", steps: [], current: 0, finished: false },
      actions: [],
      turns: [],
      eventCount: 0,
      earlierChapters: [],
    };
    const drawerHtml = renderToStaticMarkup(createElement(ModelArchiveDrawer, {
      view: archiveView,
      worldBranches: [],
      worldSnapshots: [],
      submitting: false,
      worldTheme: null,
      themeOverride: null,
      onCreateSnapshot: vi.fn(),
      onLoadSnapshot: vi.fn(),
      onSwitchBranch: vi.fn(),
      onExportPackage: vi.fn(),
      onClose: vi.fn(),
    }));
    for (const expected of [
      "导出 .yidian 世界包",
      "连同当前时间线游玩进度一起导出（SAVE_ARCHIVE）",
      "导出 .yidian.json",
      "导出 .yidian.zip",
    ]) {
      expect(drawerHtml).toContain(expected);
    }
  });
});
