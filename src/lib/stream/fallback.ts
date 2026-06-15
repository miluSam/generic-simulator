/**
 * Fallback 流生成器
 *
 * 当模型不可用或无 API Key 配置时，生成模拟流式输出的 ReadableStream，
 * 逐词输出 fallback 文本，保持与正常流式响应一致的 SSE 格式。
 */

import { encodeSSE } from "@/lib/stream/sse";

/**
 * 创建一个模拟流式效果的 ReadableStream，逐词输出 fallback 文本
 *
 * 中间插入微小延迟，模拟真实的 token-by-token 输出体验。
 * 每个 SSE 事件以 token 类型发送，最后以 done 事件结束。
 *
 * @param text 要输出的完整文本
 * @param chunkDelayMs 每个 chunk 之间的延迟（毫秒），默认 30ms
 */
export function createFallbackStream(
  text: string,
  chunkDelayMs = 30,
): ReadableStream<Uint8Array> {
  // 按字符边界切分，以 2-5 个字符为一组模拟 token
  const chunks = splitIntoChunks(text, 2, 5);

  let index = 0;
  let cancelled = false;

  return new ReadableStream({
    async pull(controller) {
      if (cancelled || index >= chunks.length) {
        controller.close();
        return;
      }

      const chunk = chunks[index];
      index += 1;

      controller.enqueue(encodeSSE({ type: "token", content: chunk }));

      if (index >= chunks.length) {
        controller.enqueue(encodeSSE({ type: "done" }));
        controller.close();
        return;
      }

      // 模拟延迟
      await new Promise((resolve) => setTimeout(resolve, chunkDelayMs));
    },
    cancel() {
      cancelled = true;
    },
  });
}

/**
 * 将文本按一定粒度切分为 chunks
 *
 * 优先在标点符号和空格处断开，保持阅读体验。
 */
function splitIntoChunks(
  text: string,
  minSize: number,
  maxSize: number,
): string[] {
  const chunks: string[] = [];
  let remaining = text;

  while (remaining.length > 0) {
    // 如果剩余内容很短，直接作为一个 chunk
    if (remaining.length <= maxSize) {
      chunks.push(remaining);
      break;
    }

    // 在 maxSize 范围内寻找最佳断点
    let cutAt = maxSize;

    // 优先在标点符号后断开
    const punctMatch = remaining
      .slice(0, maxSize)
      .match(/[。！？，、；：\n](?!\w)/);
    if (punctMatch && punctMatch.index !== undefined) {
      cutAt = punctMatch.index + 1;
    } else {
      // 其次在空格处断开
      const spaceIdx = remaining.lastIndexOf(" ", maxSize - 1);
      if (spaceIdx > minSize) {
        cutAt = spaceIdx + 1;
      }
    }

    chunks.push(remaining.slice(0, cutAt));
    remaining = remaining.slice(cutAt);
  }

  return chunks;
}