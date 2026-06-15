"use client";

export function TypingIndicator() {
  return (
    <div className="flex items-center gap-1.5 py-1">
      <span
        className="h-2 w-2 rounded-full bg-slate-400"
        style={{ animation: "typingBounce 1.4s ease-in-out 0s infinite" }}
      />
      <span
        className="h-2 w-2 rounded-full bg-slate-400"
        style={{ animation: "typingBounce 1.4s ease-in-out 0.2s infinite" }}
      />
      <span
        className="h-2 w-2 rounded-full bg-slate-400"
        style={{ animation: "typingBounce 1.4s ease-in-out 0.4s infinite" }}
      />
      <style>{`
        @keyframes typingBounce {
          0%, 60%, 100% { transform: translateY(0); opacity: 0.4; }
          30% { transform: translateY(-4px); opacity: 1; }
        }
      `}</style>
    </div>
  );
}