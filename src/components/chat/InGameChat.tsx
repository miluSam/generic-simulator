"use client";

import { useCallback, useRef } from "react";
import { ChatProvider, useChatActions } from "./ChatProvider";
import { ChatArea } from "./ChatArea";
import { ChatInput } from "./ChatInput";
import { NarrativeSidebar } from "./NarrativeSidebar";
import { persistChatTurnAction } from "@/app/actions/narrative/chat-action";
import type { ChatMessage, ChoiceOption, NarrativeState } from "@/hooks/useChatReducer";
import type { PersistTurnParams, PersistTurnResult } from "./ChatProvider";

type InGameChatProps = {
  projectId: number;
  worldbookVersionId: number;
  actorId: number;
  initialMessages: ChatMessage[];
  initialNarrativeState: NarrativeState;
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
  parentNodeId: number | null;
  isNewGame: boolean;
};

/**
 * 内部聊天组件（在 ChatProvider 内部使用）
 */
function InGameChatInner({
  projectId,
  worldbookVersionId,
  actorId,
  projectInfo,
  parentNodeId,
  isNewGame,
}: Omit<InGameChatProps, "initialMessages" | "initialNarrativeState">) {
  const ctx = useChatActions();
  const currentNodeIdRef = useRef<number | null>(parentNodeId);

  const handleSelectChoice = useCallback(
    (choice: ChoiceOption) => {
      ctx.selectChoice(choice);
    },
    [ctx],
  );

  // 注册持久化函数
  const persistChat = useCallback(
    async (params: PersistTurnParams): Promise<PersistTurnResult> => {
      const result = await persistChatTurnAction({
        projectId: params.projectId,
        worldbookVersionId: params.worldbookVersionId,
        actorId: params.actorId,
        parentNodeId: currentNodeIdRef.current,
        userMessage: params.userMessage,
        assistantResponse: params.assistantResponse,
        narrativeState: params.narrativeState,
        choiceSet: params.choiceSet,
        projectName: projectInfo.projectName,
        playableActorName: projectInfo.playableActorName,
        isStart: isNewGame && currentNodeIdRef.current === null,
      });

      currentNodeIdRef.current = result.nodeId;
      return result;
    },
    [projectId, worldbookVersionId, actorId, projectInfo, isNewGame],
  );

  // 注册持久化回调
  ctx.registerPersist(persistChat);

  return (
    <div className="flex h-full">
      {/* 主聊天区 */}
      <div className="flex flex-1 flex-col">
        <ChatArea
          onSelectChoice={handleSelectChoice}
          disabled={ctx.state.isStreaming}
          emptyState={
            <div className="text-center">
              <div className="mb-3 text-4xl">🌍</div>
              <h3 className="text-lg font-semibold text-slate-700">
                {projectInfo.worldName}
              </h3>
              <p className="mt-2 text-sm leading-6 text-slate-500">
                {projectInfo.worldSummary}
              </p>
              <p className="mt-4 text-xs text-slate-400">
                在下方输入框中输入你的行动，开始你的冒险
              </p>
            </div>
          }
        />
        <ChatInput
          disabled={ctx.state.isStreaming}
          placeholder={
            ctx.state.isStreaming
              ? "AI 正在生成..."
              : "输入你的行动..."
          }
        />
      </div>

      {/* 状态侧边栏 */}
      <NarrativeSidebar />
    </div>
  );
}

/**
 * 游戏内聊天组件
 *
 * 完整封装了 ChatProvider 和聊天 UI，外部只需传递初始数据。
 */
export function InGameChat({
  projectId,
  worldbookVersionId,
  actorId,
  initialMessages,
  initialNarrativeState,
  projectInfo,
  parentNodeId,
  isNewGame,
}: InGameChatProps) {
  return (
    <ChatProvider
      projectId={projectId}
      worldbookVersionId={worldbookVersionId}
      actorId={actorId}
      initialMessages={initialMessages}
      initialNarrativeState={initialNarrativeState}
      projectInfo={projectInfo}
      parentNodeId={parentNodeId}
      isNewGame={isNewGame}
    >
      <InGameChatInner
        projectId={projectId}
        worldbookVersionId={worldbookVersionId}
        actorId={actorId}
        projectInfo={projectInfo}
        parentNodeId={parentNodeId}
        isNewGame={isNewGame}
      />
    </ChatProvider>
  );
}