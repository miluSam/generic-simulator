import { describe, expect, it } from "vitest";
import { resolveMemoryCompressionPolicy } from "@core/state-machine/memory/policy";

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
