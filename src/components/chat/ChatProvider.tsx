"use client";

import { useReducer, useCallback, useRef, type ReactNode } from "react";
import {
  ChatContext,
  chatReducer,
  createInitialChatState,
  useChatContext,
  type ChatContextValue,
  type ChatMessage,
  type ChoiceOption,
  type NarrativeState,
  type ChatAction,
  extractNarrativeState,
} from "@/hooks/useChatReducer";
import { useChatStream, generateChoices } from "@/hooks/useChatStream";

type ChatProviderProps = {
  children: ReactNode;
  /** 项目 ID */
  projectId: number;
  /** 世界版本 ID */
  worldbookVersionId: number;
  /** 主控角色 ID */
  actorId: number;
  /** 初始消息（从已有叙事节点恢复） */
  initialMessages?: ChatMessage[];
  /** 初始叙事状态 */
  initialNarrativeState?: NarrativeState;
  /** 项目基本信息 */
  projectInfo: {
    projectName: string;
    genre: string;
    worldName: string;
    worldSummary: string;
    worldTone: string | null;
    worldBackground: string | null;
    playableActorName: string;
    playableActorRole: string | null;
    playableActorBiography: string | null;
  };
  /** 上一段正文（用于上下文） */
  previousProse?: string;
  /** 父节点 ID（已有叙事时） */
  parentNodeId?: number | null;
  /** 当前是否为新游戏（没有叙事节点） */
  isNewGame?: boolean;
};

export function ChatProvider({
  children,
  projectId,
  worldbookVersionId,
  actorId,
  initialMessages = [],
  initialNarrativeState,
  projectInfo,
  previousProse,
  parentNodeId,
  isNewGame,
}: ChatProviderProps) {
  const [state, dispatch] = useReducer(
    chatReducer,
    createInitialChatState(initialMessages, initialNarrativeState),
  );
  const { sendMessage: streamSend, abort } = useChatStream();

  // 用于持久化的回调（由外部通过 ref 注入）
  const persistRef = useRef<(params: PersistTurnParams) => Promise<PersistTurnResult>>(async () => {
    throw new Error("persistChatTurn 未注册");
  });

  const onPersistRef = useRef<(params: PersistTurnParams) => void>(() => {});

  /**
   * 注册持久化函数（由 InGameChat 调用）
   */
  const registerPersist = useCallback(
    (fn: (params: PersistTurnParams) => Promise<PersistTurnResult>) => {
      persistRef.current = fn;
    },
    [],
  );

  const registerOnPersist = useCallback(
    (fn: (params: PersistTurnParams) => void) => {
      onPersistRef.current = fn;
    },
    [],
  );

  /**
   * 发送用户消息并获取 AI 回复
   */
  const sendMessage = useCallback(
    async (content: string) => {
      if (state.isStreaming) return;

      // 添加用户消息
      dispatch({ type: "ADD_USER_MESSAGE", message: content });
      // 开始流式输出
      dispatch({ type: "START_STREAMING" });

      // 构建消息历史（排除正在流式输出的最后一条）
      const historyMessages = state.messages.map((msg) => ({
        role: msg.role as "user" | "assistant",
        content: msg.content,
      }));
      // 加上刚发送的用户消息
      const allMessages = [
        ...historyMessages,
        { role: "user" as const, content },
      ];

      await streamSend(
        {
          projectId,
          worldbookVersionId,
          messages: allMessages,
          context: {
            projectName: projectInfo.projectName,
            genre: projectInfo.genre,
            worldName: projectInfo.worldName,
            worldSummary: projectInfo.worldSummary,
            worldTone: projectInfo.worldTone,
            worldBackground: projectInfo.worldBackground,
            currentScene: state.narrativeState.currentScene,
            currentTask: state.narrativeState.currentTask,
            currentTime: state.narrativeState.currentTime,
            playableActorName: projectInfo.playableActorName,
            playableActorRole: projectInfo.playableActorRole,
            playableActorBiography: projectInfo.playableActorBiography,
            previousProse: previousProse || undefined,
            mode: "DIALOGUE",
            actionText: content,
          },
        },
        {
          onToken: (token: string) => {
            dispatch({ type: "APPEND_TOKEN", token });
          },
          onDone: async () => {
            dispatch({ type: "FINISH_STREAMING" });

            // 获取最终消息内容（从 state 中可能读取不到最新的，需要用 ref）
            // 延迟一下等待 reducer 更新
            setTimeout(async () => {
              try {
                // 生成选项
                const choices = await generateChoices({
                  worldbookVersionId,
                  currentScene: state.narrativeState.currentScene,
                  currentTask: state.narrativeState.currentTask,
                  summary: content,
                });
                dispatch({ type: "SET_CHOICES", choices });
              } catch {
                // 选项生成失败不阻塞
              }
            }, 100);
          },
          onError: (error: string) => {
            dispatch({ type: "STREAM_ERROR", error });
          },
        },
      );
    },
    [
      state.isStreaming,
      state.messages,
      state.narrativeState,
      projectId,
      worldbookVersionId,
      projectInfo,
      previousProse,
      streamSend,
    ],
  );

  /**
   * 选择选项：以选项文本作为用户消息发送
   */
  const selectChoice = useCallback(
    (choice: ChoiceOption) => {
      sendMessage(choice.label);
    },
    [sendMessage],
  );

  const ctxValue: ChatContextValue = {
    state,
    dispatch,
    sendMessage,
    selectChoice,
    abort,
    registerPersist: registerPersist as (fn: (params: unknown) => Promise<unknown>) => void,
    registerOnPersist: registerOnPersist as (fn: (params: unknown) => void) => void,
    isNewGame,
  };

  return <ChatContext.Provider value={ctxValue}>{children}</ChatContext.Provider>;
}

// 导出扩展的 context 类型
export type { ChatProviderProps };

export type PersistTurnParams = {
  projectId: number;
  worldbookVersionId: number;
  actorId: number;
  parentNodeId: number | null;
  userMessage: string;
  assistantResponse: string;
  narrativeState: NarrativeState;
  choiceSet: ChoiceOption[];
};

export type PersistTurnResult = {
  nodeId: number;
  narrativeState: NarrativeState;
};

/**
 * 自定义 hook，获取扩展的 context（包含 registerPersist 等）
 */
export function useChatActions() {
  const ctx = useChatContext();
  // ChatContext 现在是扩展类型
  return ctx as ReturnType<typeof useChatContext> & {
    abort: () => void;
    registerPersist: (fn: (params: PersistTurnParams) => Promise<PersistTurnResult>) => void;
    registerOnPersist: (fn: (params: PersistTurnParams) => void) => void;
    isNewGame?: boolean;
  };
}