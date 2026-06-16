export function buildCompressedMemoryFallback(contents: unknown[]) {
  const normalized = contents
    .map((item) => {
      if (typeof item === "string") {
        return item;
      }

      return JSON.stringify(item);
    })
    .filter(Boolean);

  return {
    summary: normalized.slice(0, 4).join("；").slice(0, 600) || "近期剧情已压缩为一条摘要记忆。",
    keyFacts: normalized.slice(0, 4),
  };
}
