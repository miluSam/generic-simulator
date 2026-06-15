"use client";

import { useChatContext, type NarrativeState } from "@/hooks/useChatReducer";

export function NarrativeSidebar() {
  const { state } = useChatContext();
  const { narrativeState } = state;

  return (
    <div className="w-56 shrink-0 border-l border-slate-200 bg-slate-50 p-4 hidden xl:block">
      <h3 className="mb-4 text-sm font-semibold text-slate-700">当前状态</h3>

      <div className="space-y-4">
        <StateItem label="场景" value={narrativeState.currentScene} icon="📍" />
        <StateItem label="任务" value={narrativeState.currentTask} icon="🎯" />
        <StateItem label="时间" value={narrativeState.currentTime} icon="🕐" />
      </div>

      {/* 消息统计 */}
      <div className="mt-6 border-t border-slate-200 pt-4">
        <div className="text-xs text-slate-400">
          共 {state.messages.length} 条消息
          {state.isStreaming && (
            <span className="ml-1 text-blue-500">· 生成中</span>
          )}
        </div>
      </div>
    </div>
  );
}

function StateItem({
  label,
  value,
  icon,
}: {
  label: string;
  value: string;
  icon: string;
}) {
  return (
    <div>
      <div className="text-xs font-medium text-slate-500">
        {icon} {label}
      </div>
      <div className="mt-1 text-sm leading-6 text-slate-800">{value || "未知"}</div>
    </div>
  );
}