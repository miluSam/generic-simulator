import { describe, expect, it } from "vitest";
import { buildCompressedMemoryFallback } from "@/shared/state-machine/memory/fallback";
import { resolveMemoryCompressionPolicy } from "@/shared/state-machine/memory/policy";

describe("resolveMemoryCompressionPolicy", () => {
  it("永久记忆不可压缩", () => {
    const policy = resolveMemoryCompressionPolicy("RECENT_CONTEXT", 50, true);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBe(100);
  });

  it("PERMANENT_MEMORY 类型不可压缩", () => {
    const policy = resolveMemoryCompressionPolicy("PERMANENT_MEMORY", 50);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBe(100);
  });

  it("SUMMARY_MEMORY 不可压缩", () => {
    const policy = resolveMemoryCompressionPolicy("SUMMARY_MEMORY", 84);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBe(84);
  });

  it("SUMMARY_MEMORY 优先级至少为 80", () => {
    const policy = resolveMemoryCompressionPolicy("SUMMARY_MEMORY", 50);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBe(80);
  });

  it("低重要性可压缩", () => {
    const policy = resolveMemoryCompressionPolicy("RECENT_CONTEXT", 72);
    expect(policy.shouldCompress).toBe(true);
    expect(policy.priority).toBe(72);
  });

  it("高重要性不可压缩", () => {
    const policy = resolveMemoryCompressionPolicy("RECENT_CONTEXT", 85);
    expect(policy.shouldCompress).toBe(false);
    expect(policy.priority).toBe(85);
  });
});

describe("buildCompressedMemoryFallback", () => {
  it("字符串数组合并", () => {
    const result = buildCompressedMemoryFallback(["事件A", "事件B", "事件C"]);
    expect(result.summary).toContain("事件A");
    expect(result.summary).toContain("事件B");
    expect(result.keyFacts).toHaveLength(3);
  });

  it("对象数组转换为字符串", () => {
    const result = buildCompressedMemoryFallback([
      { summary: "事件A" },
      { summary: "事件B" },
    ]);
    expect(result.summary.length).toBeGreaterThan(0);
    expect(result.keyFacts).toHaveLength(2);
  });

  it("空数组使用默认摘要", () => {
    const result = buildCompressedMemoryFallback([]);
    expect(result.summary).toContain("近期剧情已压缩");
    expect(result.keyFacts).toHaveLength(0);
  });
});
