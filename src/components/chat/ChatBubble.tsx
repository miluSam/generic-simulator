"use client";

import { type ChatMessage } from "@/hooks/useChatReducer";
import { ChoiceButtons } from "./ChoiceButtons";
import type { ChoiceOption } from "@/hooks/useChatReducer";

type ChatBubbleProps = {
  message: ChatMessage;
  onSelectChoice?: (choice: ChoiceOption) => void;
  disabled?: boolean;
};

export function ChatBubble({ message, onSelectChoice, disabled }: ChatBubbleProps) {
  const isUser = message.role === "user";

  return (
    <div className={`flex ${isUser ? "justify-end" : "justify-start"} mb-4`}>
      <div className={`max-w-[80%] ${isUser ? "order-1" : "order-1"}`}>
        {/* 角色标签 */}
        <div
          className={`mb-1 text-xs font-medium ${
            isUser ? "text-right text-blue-600" : "text-left text-slate-500"
          }`}
        >
          {isUser ? "你" : "叙事"}
        </div>

        {/* 消息气泡 */}
        <div
          className={`rounded-2xl px-4 py-3 text-sm leading-7 whitespace-pre-wrap ${
            isUser
              ? "bg-blue-600 text-white rounded-br-md"
              : "bg-slate-100 text-slate-800 rounded-bl-md"
          } ${message.isStreaming ? "streaming-cursor" : ""}`}
        >
          {message.content || (message.isStreaming ? "" : "[空消息]")}
          {message.isStreaming && (
            <span className="inline-block w-1.5 h-4 bg-slate-400 ml-0.5 animate-pulse align-text-bottom" />
          )}
        </div>

        {/* 时间戳 */}
        <div
          className={`mt-1 text-xs text-slate-400 ${
            isUser ? "text-right" : "text-left"
          }`}
        >
          {formatTime(message.timestamp)}
        </div>

        {/* 选项按钮（仅 AI 消息） */}
        {!isUser && message.choices && message.choices.length > 0 && onSelectChoice && (
          <div className="mt-3">
            <ChoiceButtons
              choices={message.choices}
              onSelect={onSelectChoice}
              disabled={disabled || false}
            />
          </div>
        )}
      </div>
    </div>
  );
}

function formatTime(timestamp: number): string {
  const date = new Date(timestamp);
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}