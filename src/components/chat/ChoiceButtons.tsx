"use client";

import type { ChoiceOption } from "@/hooks/useChatReducer";

type ChoiceButtonsProps = {
  choices: ChoiceOption[];
  onSelect: (choice: ChoiceOption) => void;
  disabled: boolean;
};

export function ChoiceButtons({ choices, onSelect, disabled }: ChoiceButtonsProps) {
  if (choices.length === 0) return null;

  return (
    <div className="flex flex-wrap gap-2">
      {choices.map((choice) => (
        <button
          key={choice.id}
          type="button"
          disabled={disabled}
          onClick={() => onSelect(choice)}
          className="group rounded-xl border border-slate-200 bg-white px-4 py-2.5 text-left text-sm leading-6 transition-colors hover:border-blue-300 hover:bg-blue-50 disabled:cursor-not-allowed disabled:opacity-50"
        >
          <div className="font-medium text-slate-900 group-hover:text-blue-700">
            {choice.label}
          </div>
          <div className="mt-0.5 flex items-center gap-2 text-xs text-slate-400">
            <span>{choice.intent}</span>
            <span className="text-slate-300">·</span>
            <span
              className={
                choice.difficulty === "高"
                  ? "text-amber-500"
                  : choice.difficulty === "中"
                    ? "text-blue-500"
                    : "text-green-500"
              }
            >
              {choice.difficulty}风险
            </span>
          </div>
        </button>
      ))}
    </div>
  );
}