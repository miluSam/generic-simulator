"use client";

import { useReducer, useCallback } from "react";

// ----- 类型定义 -----

export type ChoiceOption = {
  id: string;
  label: string;
  intent: string;
  difficulty: string;
};

export type ChatMessage = {
  id: string;
  role: "user" | "assistant";
  content: string;
  choices?: ChoiceOption[];
  timestamp: number;
  isStreaming?: boolean;
};

export type NarrativeState = {
  currentScene: string;
  currentTask: string;
  currentTime: string;
};

export type ChatState = {
  messages: ChatMessage[];
  isStreaming: boolean;
  streamContent: string;
  currentChoices: ChoiceOption[];
  narrativeState: NarrativeState;
  error: string | null;
};

// ----- Actions -----

export type ChatAction =
  | { type: "ADD_USER_MESSAGE"; message: string }
  | { type: "START_STREAMING" }
  | { type: "APPEND_TOKEN"; token: string }
  | { type: "FINISH_STREAMING" }
  | { type: "SET_CHOICES"; choices: ChoiceOption[] }
  | { type: "UPDATE_NARRATIVE_STATE"; state: Partial<NarrativeState> }
  | { type: "STREAM_ERROR"; error: string }
  | { type: "CLEAR_ERROR" };

// ----- Helpers -----

let messageCounter = 0;
function nextId(prefix: string): string {
  messageCounter += 1;
  return `${prefix}-${Date.now()}-${messageCounter}`;
}

// ----- Initial State -----

export function createInitialChatState(
  initialMessages: ChatMessage[] = [],
  initialNarrativeState: NarrativeState = {
    currentScene: "未知场景",
    currentTask: "等待开始",
    currentTime: "第一幕",
  },
): ChatState {
  return {
    messages: initialMessages,
    isStreaming: false,
    streamContent: "",
    currentChoices: [],
    narrativeState: initialNarrativeState,
    error: null,
  };
}

// ----- Reducer -----

export function chatReducer(state: ChatState, action: ChatAction): ChatState {
  switch (action.type) {
    case "ADD_USER_MESSAGE": {
      const userMessage: ChatMessage = {
        id: nextId("msg"),
        role: "user",
        content: action.message,
        timestamp: Date.now(),
      };
      return {
        ...state,
        messages: [...state.messages, userMessage],
        currentChoices: [],
        error: null,
      };
    }

    case "START_STREAMING": {
      const assistantMessage: ChatMessage = {
        id: nextId("msg"),
        role: "assistant",
        content: "",
        timestamp: Date.now(),
        isStreaming: true,
      };
      return {
        ...state,
        messages: [...state.messages, assistantMessage],
        isStreaming: true,
        streamContent: "",
        currentChoices: [],
        error: null,
      };
    }

    case "APPEND_TOKEN": {
      if (!state.isStreaming) return state;
      const newStreamContent = state.streamContent + action.token;
      const updatedMessages = [...state.messages];
      const lastMsg = updatedMessages[updatedMessages.length - 1];
      if (lastMsg && lastMsg.isStreaming) {
        updatedMessages[updatedMessages.length - 1] = {
          ...lastMsg,
          content: newStreamContent,
        };
      }
      return {
        ...state,
        messages: updatedMessages,
        streamContent: newStreamContent,
      };
    }

    case "FINISH_STREAMING": {
      const updatedMessages = [...state.messages];
      const lastMsg = updatedMessages[updatedMessages.length - 1];
      if (lastMsg && lastMsg.isStreaming) {
        updatedMessages[updatedMessages.length - 1] = {
          ...lastMsg,
          isStreaming: false,
        };
      }
      return {
        ...state,
        messages: updatedMessages,
        isStreaming: false,
        streamContent: "",
      };
    }

    case "SET_CHOICES": {
      const updatedMessages = [...state.messages];
      const lastMsg = updatedMessages[updatedMessages.length - 1];
      if (lastMsg && lastMsg.role === "assistant") {
        updatedMessages[updatedMessages.length - 1] = {
          ...lastMsg,
          choices: action.choices,
        };
      }
      return {
        ...state,
        currentChoices: action.choices,
      };
    }

    case "UPDATE_NARRATIVE_STATE": {
      return {
        ...state,
        narrativeState: {
          ...state.narrativeState,
          ...action.state,
        },
      };
    }

    case "STREAM_ERROR": {
      const updatedMessages = [...state.messages];
      const lastMsg = updatedMessages[updatedMessages.length - 1];
      if (lastMsg && lastMsg.isStreaming) {
        updatedMessages[updatedMessages.length - 1] = {
          ...lastMsg,
          isStreaming: false,
          content: lastMsg.content || `[错误] ${action.error}`,
        };
      }
      return {
        ...state,
        messages: updatedMessages,
        isStreaming: false,
        streamContent: "",
        error: action.error,
      };
    }

    case "CLEAR_ERROR": {
      return {
        ...state,
        error: null,
      };
    }

    default:
      return state;
  }
}

// ----- Context Hook -----

import { createContext, useContext } from "react";

export type ChatContextValue = {
  state: ChatState;
  dispatch: React.Dispatch<ChatAction>;
  sendMessage: (content: string) => Promise<void>;
  selectChoice: (choice: ChoiceOption) => void;
  abort?: () => void;
  registerPersist?: (fn: (params: unknown) => Promise<unknown>) => void;
  registerOnPersist?: (fn: (params: unknown) => void) => void;
  isNewGame?: boolean;
};

export const ChatContext = createContext<ChatContextValue | null>(null);

export function useChatContext(): ChatContextValue {
  const ctx = useContext(ChatContext);
  if (!ctx) {
    throw new Error("useChatContext 必须在 ChatProvider 内部使用");
  }
  return ctx;
}

/**
 * 从给定文本中提取 narrativeState 信息
 * 简单正则匹配，不依赖 LLM
 */
export function extractNarrativeState(text: string, current: NarrativeState): NarrativeState {
  const sceneMatch = text.match(/(?:当前场景|场景)[：:]\s*(.+?)(?:[\n，。]|$)/);
  const taskMatch = text.match(/(?:当前任务|任务)[：:]\s*(.+?)(?:[\n，。]|$)/);
  const timeMatch = text.match(/(?:当前时间|时间)[：:]\s*(.+?)(?:[\n，。]|$)/);

  return {
    currentScene: sceneMatch?.[1]?.trim() || current.currentScene,
    currentTask: taskMatch?.[1]?.trim() || current.currentTask,
    currentTime: timeMatch?.[1]?.trim() || current.currentTime,
  };
}