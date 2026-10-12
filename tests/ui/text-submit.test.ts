import { describe, expect, it } from "vitest";
import { shouldSubmitTextOnEnter } from "@core/ui/text-submit";

describe("text submission keyboard intent", () => {
  it("sends a committed Enter and preserves Shift+Enter for a newline", () => {
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, isComposing: false, keyCode: 13 })).toBe(true);
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: true, isComposing: false, keyCode: 13 })).toBe(false);
  });

  it("does not send Chinese candidate confirmation while composition is active", () => {
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, isComposing: true, keyCode: 13 })).toBe(false);
    expect(shouldSubmitTextOnEnter({ key: "Process", shiftKey: false, isComposing: true, keyCode: 229 })).toBe(false);
  });

  it("does not send the composition-ending Enter when only the legacy IME signal remains", () => {
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, isComposing: false, keyCode: 229 })).toBe(false);
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, keyCode: 229 })).toBe(false);
    expect(shouldSubmitTextOnEnter({ key: "Enter", shiftKey: false, isComposing: false, keyCode: 13 })).toBe(true);
  });

  it("does not treat other editing keys as submission", () => {
    for (const key of [" ", "Escape", "Backspace", "ArrowDown"]) {
      expect(shouldSubmitTextOnEnter({ key, shiftKey: false, isComposing: false })).toBe(false);
    }
  });
});
