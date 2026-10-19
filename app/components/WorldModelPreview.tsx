import { useEffect, useState } from "react";
import { desktopApi } from "@app/tauri/api";
import type { WorldModelOverview } from "@app/tauri/types";

/** 新模型世界（架构重设计第 3 阶段）的只读预览：游玩在第 4 阶段接入前，先看开场、第一章步骤、地点与人物。 */
export function WorldModelPreview({ worldbookId }: { worldbookId: number }) {
  const [overview, setOverview] = useState<WorldModelOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    desktopApi.getWorldModelOverview(worldbookId)
      .then((value) => { if (alive) setOverview(value); })
      .catch((reason) => { if (alive) setError(String(reason)); });
    return () => { alive = false; };
  }, [worldbookId]);
  if (error) return <div role="alert" className="world-model-preview px-6 py-6">{error}</div>;
  if (!overview) return <div className="world-model-preview px-6 py-6">正在读取世界……</div>;
  return (
    <div className="world-model-preview mx-auto flex h-full max-w-3xl flex-col gap-5 overflow-y-auto px-6 py-6">
      <header>
        <p className="world-creation-kicker">新模型世界 · 预览</p>
        <h2>{overview.name}</h2>
        <p>{overview.summary}</p>
      </header>
      <div role="status" className="world-creation-notice border px-3 py-2 leading-6">
        这个世界用新的世界模型建立，游玩将在下一阶段接入。现在可以先看开场与第一章要做的事。
      </div>
      <section>
        <h3>{overview.chapter.title}</h3>
        <p className="whitespace-pre-wrap leading-7">{overview.chapter.opening}</p>
        {overview.chapter.question ? <p className="mt-2">本章要弄清：{overview.chapter.question}</p> : null}
        <ol className="mt-3 list-decimal pl-6">
          {overview.chapter.steps.map((step, index) => <li key={index}>{step}</li>)}
        </ol>
      </section>
      <section>
        <h3>你是{overview.player}，现在在{overview.location}</h3>
        <ul className="mt-2 space-y-1">
          {overview.locations.map((place) => <li key={place.name}><strong>{place.name}</strong>：{place.description}</li>)}
        </ul>
      </section>
      {overview.people.length > 0 ? <section>
        <h3>人物</h3>
        <ul className="mt-2 space-y-1">
          {overview.people.map((person) => <li key={person.name}><strong>{person.name}</strong>{person.role ? `（${person.role}）` : ""}{person.location ? `，在${person.location}` : ""}</li>)}
        </ul>
      </section> : null}
    </div>
  );
}
