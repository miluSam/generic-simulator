/**
 * SSE (Server-Sent Events) 解析和编码工具
 *
 * 用于处理 OpenAI 兼容 API 的流式响应格式，以及服务器到客户端的 SSE 编码。
 */

/** 统一的 SSE 事件类型 */
export type SSEEvent =
  | { type: "token"; content: string }
  | { type: "done" }
  | { type: "error"; message: string };

/**
 * 解析 OpenAI 兼容 API 的 SSE 流式响应
 *
 * 输入格式：data: {"choices":[{"delta":{"content":"token"}}]}\n\n
 * 结束标记：data: [DONE]\n\n
 *
 * 注意：OpenAI 的 SSE 格式中，每个 data 行可能包含多个 JSON 对象（以换行分隔），
 * 且 content 字段可能为 null（首帧或结束帧）。
 */
export async function* parseSSEStream(
  stream: ReadableStream<Uint8Array>,
): AsyncGenerator<SSEEvent> {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let buffer = "";

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;

      buffer += decoder.decode(value, { stream: true });
      const lines = buffer.split("\n");
      // 最后一行可能不完整，保留到下次处理
      buffer = lines.pop() || "";

      for (const line of lines) {
        const trimmed = line.trim();
        if (!trimmed || !trimmed.startsWith("data:")) continue;

        const data = trimmed.slice(5).trim();
        if (data === "[DONE]") {
          yield { type: "done" };
          return;
        }

        try {
          const parsed = JSON.parse(data);
          const delta = parsed?.choices?.[0]?.delta?.content;
          if (delta) {
            yield { type: "token", content: delta };
          }
        } catch {
          // 跳过无法解析的行（可能是空行或格式异常）
        }
      }
    }

    // 处理 buffer 中剩余的完整行
    if (buffer.trim()) {
      const trimmed = buffer.trim();
      if (trimmed.startsWith("data:") && trimmed.slice(5).trim() !== "[DONE]") {
        try {
          const parsed = JSON.parse(trimmed.slice(5).trim());
          const delta = parsed?.choices?.[0]?.delta?.content;
          if (delta) {
            yield { type: "token", content: delta };
          }
        } catch {
          // 忽略
        }
      }
    }
  } finally {
    reader.releaseLock();
  }
}

/**
 * 将单个事件编码为 SSE 格式的 Uint8Array
 *
 * 格式：data: <json>\n\n
 */
export function encodeSSE(event: SSEEvent): Uint8Array {
  const encoder = new TextEncoder();
  const json = JSON.stringify(event);
  return encoder.encode(`data: ${json}\n\n`);
}

/**
 * 创建 SSE 格式的 ReadableStream，用于服务器到客户端传输
 *
 * @param source 上游事件流（通常是 parseSSEStream 的输出）
 * @returns 适合作为 Response body 的 ReadableStream
 */
export function createSSEResponseStream(
  source: AsyncGenerator<SSEEvent>,
): ReadableStream<Uint8Array> {
  return new ReadableStream({
    async pull(controller) {
      try {
        const { value, done } = await source.next();
        if (done) {
          controller.close();
          return;
        }
        controller.enqueue(encodeSSE(value));
      } catch (error) {
        controller.error(error);
      }
    },
    cancel() {
      // 取消时无需额外清理
    },
  });
}