"use client";

import { useCallback, useState, useRef } from "react";
import { useWorldChat, type WorldChatMessage } from "./WorldChatProvider";
import { FileUploadButton } from "./FileUploadButton";
import { TypingIndicator } from "@/components/chat/TypingIndicator";

export function WorldChatArea() {
  const { state, sendMessage, uploadFile, startGeneration } = useWorldChat();
  const [inputValue, setInputValue] = useState("");
  const bottomRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const handleSend = useCallback(() => {
    const trimmed = inputValue.trim();
    if (!trimmed || state.isStreaming) return;
    sendMessage(trimmed);
    setInputValue("");
    if (textareaRef.current) {
      textareaRef.current.style.height = "auto";
    }
  }, [inputValue, state.isStreaming, sendMessage]);

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault();
        handleSend();
      }
    },
    [handleSend],
  );

  const handleInput = useCallback(() => {
    const textarea = textareaRef.current;
    if (!textarea) return;
    textarea.style.height = "auto";
    textarea.style.height = `${Math.min(textarea.scrollHeight, 160)}px`;
  }, []);

  return (
    <div className="flex h-full flex-col">
      {/* 阶段指示器 */}
      <div className="border-b border-slate-200 bg-slate-50 px-4 py-2">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <span className="text-sm font-medium text-slate-700">世界观创建</span>
            <span className="rounded-full bg-blue-100 px-2 py-0.5 text-xs text-blue-700">
              {state.phase === "questioning"
                ? "信息收集"
                : state.phase === "generating"
                  ? "生成中"
                  : "已完成"}
            </span>
          </div>
          <div className="text-xs text-slate-500">
            {state.phase === "questioning" && `已交流 ${state.questionCount} 轮`}
          </div>
        </div>
      </div>

      {/* 消息列表 */}
      <div className="flex-1 overflow-y-auto px-4 py-6">
        {state.messages.length === 0 && (
          <div className="flex h-full items-center justify-center">
            <div className="max-w-md text-center">
              <div className="mb-4 text-5xl">🌍</div>
              <h3 className="text-lg font-semibold text-slate-700">
                让我们来构建你的世界
              </h3>
              <p className="mt-2 text-sm leading-6 text-slate-500">
                AI 会逐步了解你的想法，帮你创建完整的世界观。
                你可以在任何时候自由描述，或者上传文件。
              </p>
              <button
                type="button"
                onClick={() =>
                  sendMessage("你好，我想创建一个新的世界")
                }
                disabled={state.isStreaming}
                className="mt-6 rounded-xl bg-blue-600 px-6 py-3 text-sm font-medium text-white hover:bg-blue-500 transition-colors disabled:opacity-50"
              >
                开始对话
              </button>
            </div>
          </div>
        )}

        {state.messages.map((msg) => (
          <ChatBubble key={msg.id} message={msg} />
        ))}

        {state.isStreaming &&
          state.messages.length > 0 &&
          state.messages[state.messages.length - 1]?.content === "" && (
            <div className="mb-4 flex justify-start">
              <div className="rounded-2xl rounded-bl-md bg-slate-100 px-4 py-3">
                <TypingIndicator />
              </div>
            </div>
          )}

        <div ref={bottomRef} />
      </div>

      {/* 输入区 */}
      <div className="border-t border-slate-200 bg-white px-4 py-3">
        {/* 错误提示 */}
        {state.error && (
          <div className="mb-3 rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600">
            {state.error}
          </div>
        )}

        <div className="flex items-end gap-3">
          <FileUploadButton onFile={uploadFile} disabled={state.isStreaming} />
          <textarea
            ref={textareaRef}
            value={inputValue}
            onChange={(e) => setInputValue(e.target.value)}
            onKeyDown={handleKeyDown}
            onInput={handleInput}
            disabled={state.isStreaming || state.phase === "complete"}
            rows={1}
            placeholder={
              state.isStreaming
                ? "AI 正在回复..."
                : state.phase === "complete"
                  ? "世界观已创建完成"
                  : "描述你的世界..."
            }
            className="flex-1 resize-none rounded-xl border border-slate-200 bg-slate-50 px-4 py-3 text-sm leading-6 text-slate-900 placeholder-slate-400 outline-none transition-colors focus:border-blue-300 focus:bg-white focus:ring-2 focus:ring-blue-100 disabled:cursor-not-allowed disabled:opacity-50"
          />
          <button
            type="button"
            onClick={handleSend}
            disabled={state.isStreaming || !inputValue.trim() || state.phase === "complete"}
            className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-blue-600 text-white transition-colors hover:bg-blue-500 disabled:cursor-not-allowed disabled:bg-slate-300"
          >
            <svg
              width="18"
              height="18"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="M22 2L11 13" />
              <path d="M22 2L15 22L11 13L2 9L22 2Z" />
            </svg>
          </button>
        </div>

        {/* 强制生成按钮 */}
        {state.phase === "questioning" && state.messages.length >= 4 && (
          <div className="mt-3 text-center">
            <button
              type="button"
              onClick={startGeneration}
              disabled={state.isStreaming}
              className="text-xs text-blue-500 hover:text-blue-600 transition-colors disabled:opacity-50"
            >
              信息已足够，开始生成世界观 →
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function ChatBubble({ message }: { message: WorldChatMessage }) {
  const isUser = message.role === "user";

  return (
    <div className={`flex ${isUser ? "justify-end" : "justify-start"} mb-4`}>
      <div className="max-w-[80%]">
        <div
          className={`mb-1 text-xs font-medium ${
            isUser ? "text-right text-blue-600" : "text-left text-slate-500"
          }`}
        >
          {isUser ? "你" : "世界构建助手"}
        </div>
        <div
          className={`rounded-2xl px-4 py-3 text-sm leading-7 whitespace-pre-wrap ${
            isUser
              ? "bg-blue-600 text-white rounded-br-md"
              : "bg-slate-100 text-slate-800 rounded-bl-md"
          }`}
        >
          {message.content}
          {message.isStreaming && (
            <span className="inline-block w-1.5 h-4 bg-slate-400 ml-0.5 animate-pulse align-text-bottom" />
          )}
        </div>
      </div>
    </div>
  );
}