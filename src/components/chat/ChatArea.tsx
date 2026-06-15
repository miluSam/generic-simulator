"use client";

import { useRef, useEffect } from "react";
import { useChatContext, type ChoiceOption } from "@/hooks/useChatReducer";
import { ChatBubble } from "./ChatBubble";
import { TypingIndicator } from "./TypingIndicator";
import type { ChatMessage } from "@/hooks/useChatReducer";

type ChatAreaProps = {
  onSelectChoice?: (choice: ChoiceOption) => void;
  disabled?: boolean;
  /** 自定义空状态内容 */
  emptyState?: React.ReactNode;
};

export function ChatArea({ onSelectChoice, disabled, emptyState }: ChatAreaProps) {
  const { state } = useChatContext();
  const bottomRef = useRef<HTMLDivElement>(null);

  // 自动滚动到底部
  useEffect(() => {
    if (bottomRef.current) {
      bottomRef.current.scrollIntoView({ behavior: "smooth" });
    }
  }, [state.messages, state.streamContent]);

  if (state.messages.length === 0 && emptyState) {
    return (
      <div className="flex flex-1 items-center justify-center p-8">
        {emptyState}
      </div>
    );
  }

  return (
    <div className="flex-1 overflow-y-auto px-4 py-6">
      {state.messages.length === 0 && !emptyState && (
        <div className="flex h-full items-center justify-center">
          <div className="text-center text-sm text-slate-400">
            <div className="mb-2 text-3xl">💬</div>
            <div>发送第一条消息，开始你的冒险</div>
          </div>
        </div>
      )}

      {state.messages.map((message) => (
        <ChatBubble
          key={message.id}
          message={message}
          onSelectChoice={onSelectChoice}
          disabled={disabled || state.isStreaming}
        />
      ))}

      {/* 打字指示器（当最后一条消息正在流式输出时） */}
      {state.isStreaming &&
        state.messages.length > 0 &&
        state.messages[state.messages.length - 1]?.content === "" && (
          <div className="flex justify-start mb-4">
            <div className="rounded-2xl rounded-bl-md bg-slate-100 px-4 py-3">
              <TypingIndicator />
            </div>
          </div>
        )}

      <div ref={bottomRef} />
    </div>
  );
}