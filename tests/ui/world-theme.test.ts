import { describe, expect, it } from "vitest";
import { inferWorldThemeId, resolveWorldTheme, worldThemeVariables, WORLD_THEMES } from "@core/ui/world-theme";

describe("世界风格解析", () => {
  it("按世界名称与简介推断风格", () => {
    expect(inferWorldThemeId("雾港旧事", "")).toBe("fog");
    expect(inferWorldThemeId("长安·不夜坊", "")).toBe("ink");
    expect(inferWorldThemeId("第七号列车上的失物招领处", "")).toBe("sepia");
    expect(inferWorldThemeId("某地", "一个关于魔法与龙的王国")).toBe("dusk");
    expect(inferWorldThemeId("某地", "")).toBeNull();
  });

  it("玩家选择优先，其次是世界数据声明", () => {
    const payload = { presentation: { theme: "neon" } };
    expect(resolveWorldTheme({ worldbookId: 1, name: "雾港旧事", worldPayload: payload }).theme.id).toBe("neon");
    expect(resolveWorldTheme({ worldbookId: 1, name: "雾港旧事", worldPayload: payload, override: "bloom" }).reason).toBe("override");
    expect(resolveWorldTheme({ worldbookId: 1, name: "雾港旧事", override: "不存在" }).theme.id).toBe("fog");
  });

  it("没有线索时按世界 ID 稳定分配", () => {
    const a = resolveWorldTheme({ worldbookId: 42, name: "无名" });
    const b = resolveWorldTheme({ worldbookId: 42, name: "无名" });
    expect(a.theme.id).toBe(b.theme.id);
    expect(a.reason).toBe("stable");
  });

  it("世界数据里的颜色覆盖只接受安全的颜色值", () => {
    const resolved = resolveWorldTheme({ worldbookId: 1, name: "雾港旧事", worldPayload: { presentation: { tokens: {
      light: { accent: "#123456", bg: "url(javascript:alert(1))" },
    } } } });
    const vars = worldThemeVariables(resolved, "light");
    expect(vars["--play-accent"]).toBe("#123456");
    expect(vars["--app-bg"]).toBe(WORLD_THEMES.find((theme) => theme.id === "fog")!.light.bg);
  });

  it("每个风格都提供浅色与深色两套完整配色", () => {
    for (const theme of WORLD_THEMES) {
      for (const mode of ["light", "dark"] as const) {
        const vars = worldThemeVariables({ theme, reason: "stable", tokens: {} }, mode);
        expect(Object.values(vars).every((value) => typeof value === "string" && value.length > 0)).toBe(true);
      }
    }
  });
});
