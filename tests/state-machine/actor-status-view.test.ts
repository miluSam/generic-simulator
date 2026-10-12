import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ActorStatusView } from "@app/components/play/ActorStatusView";
import { actorAttributeOutsideRange, actorAttributeRange, actorStatusDisplay, formatActorAttribute,
  type ActorStatusAttribute, type ActorStatusDisplay } from "@core/state-machine/actor-status-view";

function attribute(input: Partial<ActorStatusAttribute> = {}): ActorStatusAttribute {
  return { key: "focus", name: "专注", type: "number", value: 0, min: 0, max: 10, source: "CURRENT", ...input };
}

function display(input: Partial<ActorStatusDisplay> = {}): ActorStatusDisplay {
  return { worldbookId: 3, branchId: 14, worldbookVersionId: 5, name: "林舟", role: "书店学徒",
    attributes: [attribute()], inventorySource: "CURRENT", items: [], warnings: [], ...input };
}

function render(status: unknown): string {
  return renderToStaticMarkup(createElement(ActorStatusView, { status }));
}

describe("world-specific player status display", () => {
  it("renders each world's declared names and properties without a universal stat list", () => {
    const bookshop = render({ display: display({ attributes: [attribute({ name: "熟客信任", key: "regularTrust", value: 7 })] }) });
    const cultivation = render({ display: display({ worldbookId: 4, branchId: 17, attributes: [
      attribute({ key: "realm", name: "境界", type: "enum", value: "筑基", values: ["炼气", "筑基"], min: null, max: null }),
      attribute({ key: "spirit", name: "灵力", value: 70, min: 20, max: 80 }),
    ] }) });
    expect(bookshop).toContain("熟客信任");
    expect(bookshop).not.toMatch(/灵力|境界|regularTrust|体力|金钱/);
    expect(cultivation).toContain("境界");
    expect(cultivation).toContain("筑基");
    expect(cultivation).toContain("范围 20–80");
    expect(cultivation).not.toContain("熟客信任");
  });

  it("distinguishes zero, false and missing values and never fills defaults", () => {
    const result = actorStatusDisplay({ display: display({ attributes: [
      attribute(), attribute({ key: "wet", name: "受潮", type: "boolean", value: false }),
      { ...attribute({ key: "charge", name: "电量", value: null, source: "UNRECORDED" }), default: 100 },
    ] }) })!;
    expect(result.attributes.map(formatActorAttribute)).toEqual(["0", "否", "未记录"]);
    expect(result.attributes[2].value).toBeNull();
    expect(formatActorAttribute(attribute({ value: 0.000000001 }))).toBe("1e-9");
  });

  it("shows actual bag entries and per-world item characteristics", () => {
    const html = render({ display: display({ items: [{ key: "lamp", name: "旧矿灯", quantity: 1,
      description: "黄铜外壳。", status: "EQUIPPED", attributes: [
        attribute({ key: "battery", name: "剩余电量", value: 0, max: 60 }),
        attribute({ key: "waterproof", name: "防水", type: "boolean", value: false }),
      ] }] }), resources: [{ name: "过时物品" }] });
    expect(html).toContain("旧矿灯");
    expect(html).toContain("×1");
    expect(html).toContain("已装备");
    expect(html).toContain("黄铜外壳。");
    expect(html).toContain("剩余电量");
    expect(html).toContain("防水");
    expect(html).toContain("否");
    expect(html).not.toContain("过时物品");
  });

  it("keeps unknown item quantities unrecorded and preserves legacy property provenance", () => {
    const source = { display: display({ inventorySource: "LEGACY", items: [
      { key: "old-lamp", name: "旧存档矿灯", quantity: null, status: "LEGACY", attributes: [attribute({ name: "耐久", source: "LEGACY", value: 3 })] },
      { key: "old-note", name: "旧存档便签", status: "LEGACY", attributes: [] },
    ] }) };
    const normalized = actorStatusDisplay(source)!;
    expect(normalized.items.map((item) => item.quantity)).toEqual([null, null]);
    expect(normalized.items[0].attributes[0].source).toBe("LEGACY");
    const html = render(source);
    expect(html).toContain("旧存档矿灯");
    expect(html).toContain("旧存档便签");
    expect(html).toContain("耐久：旧版记录");
    expect(html).toContain("旧存档的初始物品");
    expect(html).toContain('aria-label="初始物品记录"');
    expect(html).toContain("当前是否持有尚未确认");
    expect(html).not.toContain('aria-label="随身物品"');
    expect(html).not.toMatch(/×|undefined|null|LEGACY|耐久：当前记录/);
  });

  it("shows only recorded item characteristics from a shared schema while keeping unknown actor attributes", () => {
    const fillLevel = attribute({ key: "fillLevel", name: "充装等级", type: "enum", values: ["满", "空"], value: "满" });
    const spec = attribute({ key: "spec", name: "规格", type: "text", value: "密封垫片" });
    const source = { display: display({ attributes: [attribute({ name: "维修经验", value: null, source: "UNRECORDED" })], items: [
      { key: "spare_bottle", name: "备用气瓶", quantity: 1, status: "AVAILABLE", attributes: [
        fillLevel, { ...spec, value: null, source: "UNRECORDED", default: "工具标准" },
      ] },
      { key: "spare_gaskets", name: "备用垫片", quantity: 2, status: "AVAILABLE", attributes: [
        { ...fillLevel, value: null, source: "UNRECORDED", default: "满" }, spec,
        attribute({ key: "wear", name: "磨损", value: 0 }),
        attribute({ key: "used", name: "已使用", type: "boolean", value: false, source: "LEGACY" }),
      ] },
    ] }) };
    const original = structuredClone(source);
    const normalized = actorStatusDisplay(source)!;
    expect(normalized.items.map((item) => item.attributes.map((property) => property.key)))
      .toEqual([["fillLevel"], ["spec", "wear", "used"]]);
    expect(normalized.items[1].attributes.map(formatActorAttribute)).toEqual(["密封垫片", "0", "否"]);
    expect(normalized.attributes.map(formatActorAttribute)).toEqual(["未记录"]);
    const html = render(source);
    const cards = [...html.matchAll(/<article\b[^>]*>([\s\S]*?)<\/article>/g)].map((match) => match[1]);
    expect(cards[0]).toContain("充装等级");
    expect(cards[0]).not.toContain("规格");
    expect(cards[1]).toContain("规格");
    expect(cards[1]).not.toMatch(/充装等级|未记录|尚未记录/);
    expect(html).toContain("维修经验");
    expect(html).toContain("未记录");
    expect(source).toEqual(original);
  });

  it("never resurrects template items when the current bag is empty or display is absent", () => {
    const legacy = { name: "旧模板姓名", profile: { secret: "人物隐秘" }, entityPayload: { secret: "实体隐秘" },
      resources: [{ name: "已消耗的药丸" }], ownedItems: [{ name: "原始物品" }] };
    expect(actorStatusDisplay(legacy)).toBeNull();
    const absent = render(legacy);
    const empty = render({ ...legacy, display: display() });
    expect(absent).toContain("暂无可展示的角色状态");
    expect(empty).toContain("目前没有随身物品");
    expect(empty).toContain('aria-label="随身物品"');
    expect(empty).not.toContain("当前是否持有尚未确认");
    for (const html of [absent, empty]) expect(html).not.toMatch(/人物隐秘|实体隐秘|已消耗的药丸|原始物品|旧模板姓名/);
    expect(actorStatusDisplay({ display: display({ inventorySource: "UNAVAILABLE", items: [
      { key: "old", name: "不可信物品", status: "AVAILABLE", attributes: [] },
    ] }) })!.items).toEqual([]);
  });

  it("does not stringify complex values or expose extra fields in the display object", () => {
    const html = render({ display: { ...display(), profile: { secret: "嵌套秘密" }, rawDefinition: "世界秘密",
      attributes: [{ ...attribute(), value: { secret: "复杂值秘密" } }],
      items: [{ key: "letter", name: "信封", status: "AVAILABLE", attributes: [],
        description: { secret: "隐藏信件内容" }, payload: { secret: "隐藏物品载荷" } }],
    } });
    expect(html).toContain("未记录");
    expect(html).not.toMatch(/嵌套秘密|世界秘密|复杂值秘密|隐藏信件内容|隐藏物品载荷|\[object Object\]|entityPayload|rawDefinition/);
  });

  it("rejects a response from another world or branch rather than showing stale state", () => {
    const status = { display: display() };
    expect(actorStatusDisplay(status, { worldbookId: 3, branchId: 14 })).not.toBeNull();
    expect(actorStatusDisplay(status, { worldbookId: 4, branchId: 14 })).toBeNull();
    expect(actorStatusDisplay(status, { worldbookId: 3, branchId: 15 })).toBeNull();
    expect(actorStatusDisplay(status, { worldbookId: 3, branchId: null })).not.toBeNull();
    for (const patch of [{ worldbookId: 0 }, { branchId: 0 }, { worldbookVersionId: undefined }]) {
      expect(actorStatusDisplay({ display: { ...display(), ...patch } })).toBeNull();
    }
  });

  it("keeps out-of-range recorded values visible and diagnoses malformed numeric bounds", () => {
    const over = attribute({ value: 140, min: 20, max: 80 });
    expect(formatActorAttribute(over)).toBe("140");
    expect(actorAttributeOutsideRange(over)).toBe(true);
    expect(actorAttributeRange(over)).toBe("范围 20–80");
    const result = actorStatusDisplay({ display: display({ attributes: [
      attribute({ min: 80, max: 20 }), attribute({ key: "invalid", name: "温度", value: Number.NaN }),
      attribute({ key: "huge", name: "压力", value: Number.POSITIVE_INFINITY }),
    ] }) })!;
    expect(result.attributes[0].min).toBeNull();
    expect(result.attributes[0].max).toBeNull();
    expect(result.attributes.slice(1).map(formatActorAttribute)).toEqual(["未记录", "未记录"]);
    expect(result.warnings.some((warning) => warning.includes("范围定义"))).toBe(true);
  });

  it("keeps source labels and diagnostics collapsed and uses a responsive item layout", () => {
    const html = render({ display: display({ attributes: [attribute({ source: "LEGACY" })], warnings: ["旧记录缺少一些属性。"] }) });
    expect(html).toContain("查看记录说明");
    expect(html).toContain("旧版记录");
    expect(html).toContain("旧记录缺少一些属性");
    expect(html).not.toMatch(/<details[^>]*\bopen(?:=|\s|>)/u);
    expect(html).not.toMatch(/LEGACY|CURRENT|UNRECORDED|profile|entityPayload/);
    expect(html).toContain("sm:grid-cols-2");
  });
});
