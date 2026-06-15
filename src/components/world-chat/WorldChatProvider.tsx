"use client";

import { createContext, useContext, useState, useCallback, useRef, type ReactNode } from "react";

export type WorldChatMessage = {
  id: string;
  role: "user" | "assistant" | "system";
  content: string;
  timestamp: number;
  isStreaming?: boolean;
};

export type WorldChatPhase = "questioning" | "generating" | "complete";

type WorldChatState = {
  messages: WorldChatMessage[];
  isStreaming: boolean;
  phase: WorldChatPhase;
  generatedTemplate: string | null;
  error: string | null;
  questionCount: number;
};

type WorldChatContextValue = {
  state: WorldChatState;
  sendMessage: (content: string) => Promise<void>;
  uploadFile: (file: File) => Promise<void>;
  startGeneration: () => Promise<void>;
  clearError: () => void;
};

let messageCounter = 0;
function nextId(): string {
  messageCounter += 1;
  return `wc-${Date.now()}-${messageCounter}`;
}

const WorldChatContext = createContext<WorldChatContextValue | null>(null);

export function useWorldChat(): WorldChatContextValue {
  const ctx = useContext(WorldChatContext);
  if (!ctx) throw new Error("useWorldChat 必须在 WorldChatProvider 内部使用");
  return ctx;
}

type WorldChatProviderProps = {
  children: ReactNode;
  projectId: number;
  projectName: string;
  genre: string;
};

export function WorldChatProvider({
  children,
  projectId,
  projectName,
  genre,
}: WorldChatProviderProps) {
  const [state, setState] = useState<WorldChatState>({
    messages: [],
    isStreaming: false,
    phase: "questioning",
    generatedTemplate: null,
    error: null,
    questionCount: 0,
  });

  const abortRef = useRef<AbortController | null>(null);

  const streamToState = useCallback(
    async (
      messages: Array<{ role: "user" | "assistant"; content: string }>,
      phase: WorldChatPhase,
    ) => {
      const controller = new AbortController();
      abortRef.current = controller;

      // 添加 AI 消息占位
      setState((prev) => ({
        ...prev,
        isStreaming: true,
        error: null,
        messages: [
          ...prev.messages,
          {
            id: nextId(),
            role: "assistant",
            content: "",
            timestamp: Date.now(),
            isStreaming: true,
          },
        ],
      }));

      let fullContent = "";

      try {
        const response = await fetch("/api/world-chat/stream", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ projectId, messages, phase }),
          signal: controller.signal,
        });

        if (!response.ok) {
          throw new Error(`请求失败：${response.status}`);
        }

        if (!response.body) {
          throw new Error("服务器返回了空的响应体");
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
                fullContent += event.content;
                setState((prev) => {
                  const msgs = [...prev.messages];
                  const last = msgs[msgs.length - 1];
                  if (last && last.isStreaming) {
                    msgs[msgs.length - 1] = { ...last, content: fullContent };
                  }
                  return { ...prev, messages: msgs };
                });
              } else if (event.type === "done") {
                // 完成
              } else if (event.type === "error") {
                throw new Error(event.message);
              }
            } catch {
              // 跳过
            }
          }
        }
      } catch (error) {
        if (error instanceof DOMException && error.name === "AbortError") return;
        setState((prev) => ({
          ...prev,
          error: error instanceof Error ? error.message : String(error),
        }));
      }

      // 完成流式输出
      setState((prev) => {
        const msgs = [...prev.messages];
        const last = msgs[msgs.length - 1];
        if (last && last.isStreaming) {
          msgs[msgs.length - 1] = { ...last, isStreaming: false, content: fullContent };
        }

        // 检测是否应该切换到生成阶段
        let newPhase = prev.phase;
        if (prev.phase === "questioning" && fullContent.includes("[PHASE:generate]")) {
          newPhase = "generating";
          // 移除标记
          if (msgs[msgs.length - 1]) {
            msgs[msgs.length - 1] = {
              ...msgs[msgs.length - 1],
              content: msgs[msgs.length - 1].content.replace("[PHASE:generate]", ""),
            };
          }
        }

        return {
          ...prev,
          messages: msgs,
          isStreaming: false,
          phase: newPhase,
          questionCount: prev.phase === "questioning" ? prev.questionCount + 1 : prev.questionCount,
        };
      });
    },
    [projectId],
  );

  const sendMessage = useCallback(
    async (content: string) => {
      if (state.isStreaming) return;

      const userMsg: WorldChatMessage = {
        id: nextId(),
        role: "user",
        content,
        timestamp: Date.now(),
      };

      const newMessages = [...state.messages, userMsg];
      setState((prev) => ({
        ...prev,
        messages: [...prev.messages, userMsg],
      }));

      const apiMessages = newMessages.map((msg) => ({
        role: msg.role as "user" | "assistant",
        content: msg.content,
      }));

      await streamToState(apiMessages, state.phase);
    },
    [state.isStreaming, state.messages, state.phase, streamToState],
  );

  const uploadFile = useCallback(
    async (file: File) => {
      if (state.isStreaming) return;

      let text: string;
      if (file.name.toLowerCase().endsWith(".txt")) {
        text = await file.text();
      } else {
        // 对于 .docx，使用 Server Action
        const formData = new FormData();
        formData.append("file", file);
        const { extractFileTextAction } = await import(
          "@/app/actions/worldbook/upload-action"
        );
        const result = await extractFileTextAction(formData);
        if ("error" in result) {
          setState((prev) => ({ ...prev, error: result.error }));
          return;
        }
        text = result.text;
      }

      const content = `[上传文件：${file.name}]\n\n${text.slice(0, 8000)}`;
      await sendMessage(content);
    },
    [state.isStreaming, sendMessage],
  );

  const startGeneration = useCallback(async () => {
    if (state.isStreaming) return;

    setState((prev) => ({ ...prev, phase: "generating" }));

    const apiMessages = state.messages.map((msg) => ({
      role: msg.role as "user" | "assistant",
      content: msg.content,
    }));

    await streamToState(apiMessages, "generating");
  }, [state.isStreaming, state.messages, streamToState]);

  const clearError = useCallback(() => {
    setState((prev) => ({ ...prev, error: null }));
  }, []);

  return (
    <WorldChatContext.Provider
      value={{ state, sendMessage, uploadFile, startGeneration, clearError }}
    >
      {children}
    </WorldChatContext.Provider>
  );
}