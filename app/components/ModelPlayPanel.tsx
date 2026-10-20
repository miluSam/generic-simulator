import { useCallback, useEffect, useRef, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { ModelInputReading, ModelPlayResultLine, ModelPlayState, ModelPlayTurn } from "@app/tauri/types";

/** 新模型世界的游玩页（架构重设计第 4、5 阶段）：按钮或确认过的输入由本地结算，结果卡是这一轮的权威事实，叙述只负责描写。
 * 一章结束后可以写一句方向续写下一章；没通过检查时世界不变，问题留给玩家参考再试。 */
export function ModelPlayPanel({ worldbookId }: { worldbookId: number }) {
  const [view, setView] = useState<ModelPlayState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [text, setText] = useState("");
  const [choices, setChoices] = useState<{ text: string; reading: ModelInputReading } | null>(null);
  /** 输入停顿后读出来的意思（只是提示，确认后才执行） */
  const [hint, setHint] = useState<{ text: string; reading: ModelInputReading } | null>(null);
  const [direction, setDirection] = useState("");
  const [continuing, setContinuing] = useState(false);
  const [problems, setProblems] = useState<{ note: string; list: string[]; forAuthor: string[] } | null>(null);
  const logEnd = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let alive = true;
    desktopApi.getModelPlayState(worldbookId)
      .then((value) => { if (alive) setView(value); })
      .catch((reason) => { if (alive) setError(String(reason)); });
    return () => { alive = false; };
  }, [worldbookId]);

  useEffect(() => { logEnd.current?.scrollIntoView({ block: "end" }); }, [view?.turns.length, busy]);

  const submit = useCallback(async (actionId: string | null, line: string | null) => {
    if (!view || busy) return;
    setBusy(true);
    setError(null);
    try {
      const next = await desktopApi.modelPlayTurn({ worldbookId, actionId, text: line, expectedEvents: view.eventCount });
      setView(next);
      setChoices(null);
      if (line) setText("");
    } catch (reason) {
      setError(String(reason));
      // 状态可能已被别处改动，取最新画面
      desktopApi.getModelPlayState(worldbookId).then(setView).catch(() => undefined);
    } finally {
      setBusy(false);
    }
  }, [busy, view, worldbookId]);

  const continueStory = useCallback(async () => {
    if (!view || continuing) return;
    setContinuing(true);
    setError(null);
    try {
      const result = await desktopApi.modelContinueChapter({ worldbookId, direction: direction.trim() || null,
        previousProblems: problems?.forAuthor ?? [], expectedEvents: view.eventCount });
      if (result.continued) {
        setView(result.state);
        setProblems(null);
        setDirection("");
      } else {
        setProblems({ note: result.note, list: result.problems, forAuthor: result.forAuthor });
      }
    } catch (reason) {
      setError(String(reason));
      desktopApi.getModelPlayState(worldbookId).then(setView).catch(() => undefined);
    } finally {
      setContinuing(false);
    }
  }, [continuing, direction, problems, view, worldbookId]);

  // 停顿约 200 毫秒后读一次，提示这句话会被怎么理解
  useEffect(() => {
    const line = text.trim();
    if (!line || busy || view?.chapter.finished) {
      setHint(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      desktopApi.interpretPlayerInput(worldbookId, line)
        .then((reading) => { if (alive) setHint({ text: line, reading }); })
        .catch(() => undefined);
    }, 200);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [busy, text, view?.chapter.finished, view?.eventCount, worldbookId]);

  const understand = useCallback(async () => {
    const line = text.trim();
    if (!line || busy) return;
    setError(null);
    try {
      const reading = hint?.text === line ? hint.reading : await desktopApi.interpretPlayerInput(worldbookId, line);
      // 只是描写：直接写成这一轮，不改变世界
      if (reading.kind === "NARRATION") {
        await submit(null, line);
        return;
      }
      setChoices({ text: line, reading });
    } catch (reason) {
      setError(String(reason));
    }
  }, [busy, hint, submit, text, worldbookId]);

  if (!view) return <div role={error ? "alert" : undefined} className="model-play px-6 py-6">{error ?? "正在读取世界……"}</div>;
  const { chapter } = view;
  return (
    <div className="model-play mx-auto flex h-full max-w-3xl flex-col gap-4 overflow-y-auto px-6 py-6">
      <header>
        <p className="world-creation-kicker">第 {chapter.number} 章 · {chapter.title}</p>
        <h2>{view.name}</h2>
        <p>{view.time ? `${view.time}。` : ""}你是{view.player}，在{view.location.name ?? "未知之处"}{view.held.length ? `；身上带着${view.held.join("、")}` : ""}
          {Object.entries(view.resources).map(([name, amount]) => `；${name} ${amount}`).join("")}</p>
        {view.people?.length ? <p className="text-sm opacity-80">在场：{view.people.map((person) => `${person.name}（${person.mood}）`).join("、")}</p> : null}
      </header>

      <section aria-label="本章进度" className="rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-4 py-3">
        {chapter.question ? <p>本章要弄清：{chapter.question}</p> : null}
        <ol className="mt-1 space-y-1">
          {chapter.steps.map((step, index) => (
            <li key={index} aria-current={chapter.current === index ? "step" : undefined}>
              {step.done ? "✓ " : chapter.current === index ? "→ " : "· "}{step.description}
            </li>
          ))}
        </ol>
      </section>

      <section aria-label="剧情" className="flex flex-col gap-3">
        {view.earlierChapters.length ? (
          <details className="text-sm opacity-80">
            <summary>前情（{view.earlierChapters.length} 章）</summary>
            {view.earlierChapters.map((earlier, index) => <p key={index} className="mt-1"><strong>第 {index + 1} 章 {earlier.title}</strong>：{earlier.resolution}</p>)}
          </details>
        ) : null}
        <p className="whitespace-pre-wrap leading-7">{chapter.opening}</p>
        {view.turns.map((turn) => <TurnView key={turn.id} turn={turn} />)}
        {busy ? <p role="status">正在结算、描写这一轮……</p> : null}
        <div ref={logEnd} />
      </section>

      {chapter.finished && chapter.closing ? (
        <section aria-label="本章结束" className="rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-4 py-3">
          <h3>本章结束</h3>
          <p className="whitespace-pre-wrap leading-7">{chapter.closing.resolution}</p>
          {chapter.closing.answer?.values.length ? (
            <ul className="mt-2">{chapter.closing.answer.values.map((value) => <li key={value.label}>{value.label}：{value.value}</li>)}</ul>
          ) : null}
          {chapter.closing.nextHook ? <p className="mt-2">{chapter.closing.nextHook}</p> : null}
          <form className="mt-3 flex flex-col gap-2" onSubmit={(event) => { event.preventDefault(); void continueStory(); }}>
            <input className="play-input-shell min-w-0 bg-transparent px-3 py-2 outline-none" value={direction} disabled={continuing}
              placeholder="想让下一章往哪里走？（可以不填）" onChange={(event) => setDirection(event.target.value)} />
            <button type="submit" className="play-action play-primary self-start rounded-xl px-4 py-2 text-sm font-medium disabled:opacity-50" disabled={continuing}>
              {problems ? "再试一次" : "继续下一章"}
            </button>
          </form>
          {continuing ? <p role="status" className="mt-2">正在写下一章：作者构思、本地检查、核验，通常要一两分钟……</p> : null}
          {problems && !continuing ? (
            <div role="alert" className="mt-2 text-sm">
              <p>{problems.note}</p>
              {problems.list.length ? <ul className="mt-1 list-disc pl-5">{problems.list.map((line, index) => <li key={index}>{line}</li>)}</ul> : null}
            </div>
          ) : null}
        </section>
      ) : null}

      {error ? <div role="alert" className="rounded-xl border border-[var(--glass-border)] bg-[var(--card-bg)] px-4 py-3">{error}</div> : null}

      {!chapter.finished ? (
        <section aria-label="行动" className="flex flex-col gap-3">
          <div className="flex flex-wrap gap-2">
            {view.actions.map((action) => (
              <button key={action.id} type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50" disabled={busy || !action.available}
                title={action.reason ?? undefined} onClick={() => submit(action.id, null)}>
                {action.label}{!action.available && action.reason ? `（${action.reason}）` : ""}
              </button>
            ))}
          </div>
          <form className="play-input-shell flex gap-2" onSubmit={(event) => { event.preventDefault(); void understand(); }}>
            <input className="min-w-0 flex-1 bg-transparent px-2 outline-none" value={text} disabled={busy} placeholder="也可以写你想做或想说的"
              onChange={(event) => { setText(event.target.value); setChoices(null); }} />
            <button type="submit" className="play-action play-primary rounded-xl px-4 py-2 text-sm font-medium disabled:opacity-50" disabled={busy || !text.trim()}>写下</button>
          </form>
          {!choices && hint && hint.text === text.trim() ? <p className="text-sm opacity-70">{describe(hint.reading)}</p> : null}
          {choices ? (
            <div aria-label="确认这句话" className="flex flex-wrap items-center gap-2">
              {choices.reading.kind === "BLOCKED" ? <p className="w-full text-sm">{choices.reading.reason}</p> : null}
              {offered(choices.reading).map((action) => (
                <button key={action.id} type="button" className="play-action play-primary rounded-lg px-3 py-2 text-sm" disabled={busy} onClick={() => submit(action.id, choices.text)}>
                  {choices.reading.kind === "STEP" ? "按当前目标：" : "照这样做："}{action.label}
                </button>
              ))}
              <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50" disabled={busy} onClick={() => submit(null, choices.text)}>只描写，不改变世界</button>
              <button type="button" className="play-action rounded-lg border border-[var(--glass-border)] px-3 py-2 text-sm disabled:cursor-not-allowed disabled:opacity-50" disabled={busy} onClick={() => setChoices(null)}>取消</button>
            </div>
          ) : null}
        </section>
      ) : null}
    </div>
  );
}

/** 读法里可以照着做的动作 */
function offered(reading: ModelInputReading) {
  if (reading.kind === "STEP" || reading.kind === "ACTION") return [reading.action];
  if (reading.kind === "AMBIGUOUS") return reading.actions;
  return [];
}

/** 输入框下的提示 */
function describe(reading: ModelInputReading): string {
  switch (reading.kind) {
    case "STEP": return `→ 按当前目标：${reading.action.label}`;
    case "ACTION": return `→ ${reading.action.label}`;
    case "AMBIGUOUS": return `→ 像是：${reading.actions.map((action) => action.label).join(" / ")}`;
    case "BLOCKED": return `→ ${reading.reason}`;
    case "NARRATION": return "→ 只描写，不改变世界";
  }
}

function TurnView({ turn }: { turn: ModelPlayTurn }) {
  const said = turn.inputText ?? turn.actionLabel;
  return (
    <article className="flex flex-col gap-2">
      {said ? <p className="play-player-action self-end rounded-xl bg-[var(--play-soft)] px-4 py-2 text-sm">{said}{turn.inputText && turn.actionLabel ? `（${turn.actionLabel}）` : ""}</p> : null}
      {turn.narration ? <p className="whitespace-pre-wrap leading-7">{turn.narration}</p> : null}
      {turn.result.length ? (
        <ul aria-label="这一轮的结果" className="space-y-1 rounded-lg border-l-2 border-[var(--glass-border)] bg-[var(--play-soft)] px-3 py-2 text-sm">
          {turn.result.map((line, index) => <li key={index}><ResultLine line={line} /></li>)}
        </ul>
      ) : null}
    </article>
  );
}

function ResultLine({ line }: { line: ModelPlayResultLine }) {
  if (line.kind === "MATERIAL") return <><strong>{line.title}</strong>：<span className="whitespace-pre-wrap">{line.text}</span></>;
  if (line.kind === "STATEMENT") return <>{line.speaker}：「{line.text}」</>;
  if (line.kind === "WITHHELD") return <em>{line.text}</em>;
  return <>{line.text}</>;
}
