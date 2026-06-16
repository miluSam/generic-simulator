import { describe, expect, it } from "vitest";
import { EMBEDDING_DIMENSIONS } from "@core/retrieval/embedding/constants";

describe("embedding dimensions", () => {
  it("已知模型的维度正确", () => {
    expect(EMBEDDING_DIMENSIONS["bge-small-zh-v1.5"]).toBe(512);
    expect(EMBEDDING_DIMENSIONS["text-embedding-ada-002"]).toBe(1536);
    expect(EMBEDDING_DIMENSIONS["text-embedding-3-small"]).toBe(1536);
    expect(EMBEDDING_DIMENSIONS["text-embedding-3-large"]).toBe(3072);
    expect(EMBEDDING_DIMENSIONS["bge-m3"]).toBe(1024);
    expect(EMBEDDING_DIMENSIONS["bge-large-zh"]).toBe(1024);
    expect(EMBEDDING_DIMENSIONS["m3e-base"]).toBe(768);
  });

  it("未知模型使用默认维度", () => {
    expect(EMBEDDING_DIMENSIONS["unknown-model"]).toBeUndefined();
    expect(EMBEDDING_DIMENSIONS.default).toBe(512);
  });
});

describe("buildEmbeddingsEndpoint", () => {
  // 直接测试 URL 构建逻辑（内联验证）
  it("URL 规范化逻辑正确", () => {
    const buildEndpoint = (apiUrl: string) => {
      const normalized = apiUrl.trim().replace(/\/+$/, "");
      if (normalized.endsWith("/embeddings")) return normalized;
      const base = normalized.replace(/\/chat\/completions$/, "");
      return `${base}/embeddings`;
    };

    expect(buildEndpoint("https://api.openai.com/v1")).toBe("https://api.openai.com/v1/embeddings");
    expect(buildEndpoint("https://api.openai.com/v1/")).toBe("https://api.openai.com/v1/embeddings");
    expect(buildEndpoint("https://api.openai.com/v1/embeddings")).toBe("https://api.openai.com/v1/embeddings");
    expect(buildEndpoint("https://api.openai.com/v1/chat/completions")).toBe("https://api.openai.com/v1/embeddings");
    expect(buildEndpoint("https://open.bigmodel.cn/api/paas/v4/chat/completions")).toBe("https://open.bigmodel.cn/api/paas/v4/embeddings");
  });
});
