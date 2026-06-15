"use client";

import { useCallback, useRef } from "react";
import type { ChatMessage, ChoiceOption, NarrativeState } from "@/hooks/useChatReducer";

// ----- 类型定义 -----

type SendMessageParams = {
  projectId: number;
  worldbookVersionId: number;
  messages: Array<{ role: "user" | "assistant"; content: string }>;
  context: {
    projectName?: string;
    genre?: string;
    worldName?: string;
    worldSummary?: string;
    worldTone?: string | null;
    worldBackground?: string | null;
    currentScene: string;
    currentTask: string;
    currentTime: string;
    playableActorName?: string;
    playableActorRole?: string | null;
    playableActorBiography?: string | null;
    previousProse?: string;
    mode?: string;
    actionText?: string;
  };
  memoryContext?: {
    permanentMemories: unknown[];
    summaryMemories: unknown[];
    activeStoryState: unknown;
  };
  loopGuard?: string;
  styleGuide?: string;
};

type ChatStreamCallbacks = {
  onToken: (token: string) => void;
  onDone: () => void;
  onError: (error: string) => void;
};

type GenerateChoicesParams = {
  worldbookVersionId: number;
  currentScene: string;
  currentTask: string;
  summary: string;
};

export function useChatStream() {
  const abortRef = useRef<AbortController | null>(null);

  const sendMessage = useCallback(async (
    params: SendMessageParams,
    callbacks: ChatStreamCallbacks,
  ): Promise<void> => {
    // 取消前一个请求
    if (abortRef.current) {
      abortRef.current.abort();
    }

    const controller = new AbortController();
    abortRef.current = controller;

    try {
      const response = await fetch("/api/chat/stream", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(params),
        signal: controller.signal,
      });

      if (!response.ok) {
        const errorData = await response.json().catch(() => ({ error: `HTTP ${response.status}` }));
        callbacks.onError(errorData.error || `请求失败：${response.status}`);
        return;
      }

      if (!response.body) {
        callbacks.onError("服务器返回了空的响应体");
        return;
      }

      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      while (true) {
        const { done, value } = await reader.read();
        if (done) break;

        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split("\n");
        buffer = lines.pop() || "";

        for (const line of lines) {
          const trimmed = line.trim();
          if (!trimmed || !trimmed.startsWith("data:")) continue;

          try {
            const event = JSON.parse(trimmed.slice(5).trim());
            if (event.type === "token") {
              callbacks.onToken(event.content);
            } else if (event.type === "done") {
              callbacks.onDone();
              return;
            } else if (event.type === "error") {
              callbacks.onError(event.message);
              return;
            }
          } catch {
            // 跳过无法解析的行
          }
        }
      }

      // 流结束但未收到 done 事件
      callbacks.onDone();
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") {
        return; // 用户取消，不报错
      }
      callbacks.onError(error instanceof Error ? error.message : String(error));
    }
  }, []);

  const abort = useCallback(() => {
    if (abortRef.current) {
      abortRef.current.abort();
      abortRef.current = null;
    }
  }, []);

  return { sendMessage, abort };
}

/**
 * 在正文流结束后，调用 CHOICE_GENERATOR 生成选项
 */
export async function generateChoices(
  params: GenerateChoicesParams,
): Promise<ChoiceOption[]> {
  try {
    const response = await fetch("/api/chat/choices", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(params),
    });

    if (!response.ok) {
      return buildDefaultChoices(params.currentScene, params.currentTask);
    }

    const data = await response.json();
    if (Array.isArray(data) && data.length > 0) {
      return data;
    }

    return buildDefaultChoices(params.currentScene, params.currentTask);
  } catch {
    return buildDefaultChoices(params.currentScene, params.currentTask);
  }
}

/**
 * 当 LLM 不可用时，生成默认选项
 */
function buildDefaultChoices(currentScene: string, currentTask: string): ChoiceOption[] {
  return [
    {
      id: "observe",
      label: `留在${currentScene}继续观察，拆解"${currentTask}"里的关键线索`,
      intent: "观察",
      difficulty: "低",
    },
    {
      id: "engage",
      label: `主动接触相关人物，尝试为"${currentTask}"打开突破口`,
      intent: "交涉",
      difficulty: "中",
    },
    {
      id: "risk",
      label: `冒险深入推进，以更激烈的方式逼近"${currentTask}"`,
      intent: "冒险",
      difficulty: "高",
    },
  ];
}