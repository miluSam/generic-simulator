import type { WorldbookCreationSeed } from "@/shared/world-modeling/seed";

export function extractWorldFactsFromSeed(seed: WorldbookCreationSeed): Array<{
  id: string;
  text: string;
  category: "world" | "character" | "rule" | "geography" | "faction";
}> {
  const facts: ReturnType<typeof extractWorldFactsFromSeed> = [];

  facts.push({
    id: "world-name",
    text: `世界名称：${seed.worldbook.name}`,
    category: "world",
  });
  facts.push({
    id: "world-summary",
    text: `世界简介：${seed.worldbook.summary}`,
    category: "world",
  });

  const raw = seed.worldbook.rawDefinition as Record<string, unknown>;
  if (raw && typeof raw === "object") {
    if (typeof raw.worldTone === "string") {
      facts.push({
        id: "world-tone",
        text: `叙事基调：${raw.worldTone}`,
        category: "world",
      });
    }
    if (typeof raw.worldBackground === "string") {
      facts.push({
        id: "world-background",
        text: `时代背景：${raw.worldBackground}`,
        category: "world",
      });
    }
  }

  const regions = Array.isArray(seed.worldbook.regions) ? seed.worldbook.regions : [];
  regions.forEach((region, index) => {
    if (typeof region === "string") {
      facts.push({
        id: `geo-${index}`,
        text: `地区：${region}`,
        category: "geography",
      });
    }
  });

  const factions = Array.isArray(seed.worldbook.factions) ? seed.worldbook.factions : [];
  factions.forEach((faction, index) => {
    if (typeof faction === "string") {
      facts.push({
        id: `faction-${index}`,
        text: `势力：${faction}`,
        category: "faction",
      });
    }
  });

  const rules = Array.isArray(seed.worldbook.rules) ? seed.worldbook.rules : [];
  rules.forEach((rule, index) => {
    if (typeof rule === "object" && rule !== null) {
      const normalizedRule = rule as { key?: string; description?: string };
      facts.push({
        id: `rule-${index}`,
        text: `世界规则：${normalizedRule.key || ""} - ${normalizedRule.description || ""}`,
        category: "rule",
      });
    }
  });

  facts.push({
    id: "playable-actor",
    text: `主控角色：${seed.playableActor.name}${seed.playableActor.role ? `，身份：${seed.playableActor.role}` : ""}${seed.playableActor.biography ? `，背景：${seed.playableActor.biography}` : ""}`,
    category: "character",
  });

  seed.supportingActors.forEach((actor, index) => {
    facts.push({
      id: `supporting-${index}`,
      text: `配角：${actor.name}${actor.role ? `，身份：${actor.role}` : ""}`,
      category: "character",
    });
  });

  return facts;
}
