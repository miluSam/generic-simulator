export type MemoryCompressionPolicy = {
  type: string;
  isPermanent: boolean;
  shouldCompress: boolean;
  priority: number;
};

export function resolveMemoryCompressionPolicy(
  type: string,
  importance: number,
  isPermanent = false,
): MemoryCompressionPolicy {
  if (isPermanent) {
    return {
      type,
      isPermanent: true,
      shouldCompress: false,
      priority: Math.max(importance, 100),
    };
  }

  if (type === "PERMANENT_MEMORY") {
    return {
      type,
      isPermanent: true,
      shouldCompress: false,
      priority: Math.max(importance, 100),
    };
  }

  if (type === "SUMMARY_MEMORY") {
    return {
      type,
      isPermanent: false,
      shouldCompress: false,
      priority: Math.max(importance, 80),
    };
  }

  return {
    type,
    isPermanent: false,
    shouldCompress: importance < 80,
    priority: importance,
  };
}
