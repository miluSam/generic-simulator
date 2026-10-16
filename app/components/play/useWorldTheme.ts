import { useEffect, useSyncExternalStore } from "react";
import {
  readWorldThemeOverride, WORLD_THEME_EVENT, WORLD_THEME_VARIABLES, worldThemeVariables,
  type ResolvedWorldTheme, type ThemeMode,
} from "@core/ui/world-theme";

function subscribe(onChange: () => void) {
  window.addEventListener(WORLD_THEME_EVENT, onChange);
  window.addEventListener("storage", onChange);
  return () => {
    window.removeEventListener(WORLD_THEME_EVENT, onChange);
    window.removeEventListener("storage", onChange);
  };
}

/** 读取玩家为某个世界手动选择的风格；其他组件修改后会同步刷新。 */
export function useWorldThemeOverride(worldbookId: number | null): string | null {
  return useSyncExternalStore(subscribe, () => (worldbookId ? readWorldThemeOverride(worldbookId) : null));
}

/** 所有世界手动选择的快照字符串；任一世界改变风格时侧边栏随之刷新。 */
export function useWorldThemeOverrideVersion(): string {
  return useSyncExternalStore(subscribe, () => {
    try {
      return Object.keys(localStorage).filter((key) => key.startsWith("eden.world-theme.")).sort()
        .map((key) => `${key}=${localStorage.getItem(key)}`).join("|");
    } catch { return ""; }
  });
}

function currentMode(): ThemeMode {
  return document.documentElement.dataset.theme === "dark" ? "dark" : "light";
}

/** 进入世界时把风格写到根元素；离开世界或卸载时恢复默认主题。 */
export function useApplyWorldTheme(resolved: ResolvedWorldTheme | null) {
  useEffect(() => {
    const root = document.documentElement;
    const clear = () => {
      for (const name of WORLD_THEME_VARIABLES) root.style.removeProperty(name);
      delete root.dataset.worldTheme;
    };
    if (!resolved) { clear(); return; }
    const apply = () => {
      const vars = worldThemeVariables(resolved, currentMode());
      for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
      root.dataset.worldTheme = resolved.theme.id;
    };
    apply();
    // 白天/夜间切换时重新套用对应的配色
    const observer = new MutationObserver(apply);
    observer.observe(root, { attributes: true, attributeFilter: ["data-theme"] });
    return () => { observer.disconnect(); clear(); };
  }, [resolved?.theme.id, JSON.stringify(resolved?.tokens ?? null)]);
}
