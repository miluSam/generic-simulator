import fs from "node:fs";
import path from "node:path";
import mysql from "mysql2/promise";
import type { Prisma } from "@/generated/prisma";
import prisma from "@/lib/prisma";

type ConfigServiceBindingRow = {
  configName: string;
  modelName: string;
};

const CONFIG_SERVICE_ENV_PATH = path.resolve(process.cwd(), "..", "config-service", ".env");
const SYNC_INTERVAL_MS = 30_000;

// 这里的映射只负责“用哪一个模型”，不替换当前项目自己的技能文本。
const CONFIG_SERVICE_SKILL_MAP: Record<string, string> = {
  world_generation_dialogue: "character_prompt",
  "meta.world_skill_blueprint": "story_prompt_v2",
  "meta.module.world_context_normalizer": "story_prompt_v2",
  "meta.module.dialogue_intent_parser": "story_prompt_v2",
  "meta.module.narrative_planner": "story_prompt_v2",
  "meta.module.narrative_writer": "story_writer",
  "meta.module.choice_generator": "story_prompt_v2",
  "meta.module.state_updater": "story_prompt_v2",
  "meta.module.memory_extractor": "summary_prompt",
  "meta.module.memory_compressor": "summary_prompt",
  "meta.module.retrieval_assembler": "summary_prompt",
  "meta.module.loop_guard": "check_prompt",
  "meta.module.style_guard": "story_writer",
  "meta.module.eval_judge": "check_prompt",
};

let lastSyncedAt = 0;
let syncPromise: Promise<void> | null = null;
let cachedBindingRows: ConfigServiceBindingRow[] = [];

export async function syncLocalSkillModelBindingsFromConfigService(force = false) {
  const now = Date.now();
  if (!force && now - lastSyncedAt < SYNC_INTERVAL_MS) {
    return;
  }

  if (!syncPromise) {
    syncPromise = (async () => {
      try {
        const rows = await loadConfigServiceBindingRows();
        cachedBindingRows = rows;

        if (rows.length === 0) {
          lastSyncedAt = Date.now();
          return;
        }

        const localModels = await prisma.modelConfig.findMany({
          where: {
            name: {
              in: Array.from(new Set(rows.map((row) => row.modelName))),
            },
          },
          select: {
            id: true,
            name: true,
          },
        });

        const localModelIdByName = new Map(localModels.map((model) => [model.name, model.id]));
        const remoteModelNameByConfigName = new Map(
          rows.map((row) => [row.configName, row.modelName]),
        );

        const updates = Object.entries(CONFIG_SERVICE_SKILL_MAP).reduce<
          Prisma.PrismaPromise<unknown>[]
        >((result, [skillKey, configName]) => {
          const modelName = remoteModelNameByConfigName.get(configName);
          const selectedModelId = modelName ? localModelIdByName.get(modelName) ?? null : null;

            if (!selectedModelId) {
              return result;
            }

            result.push(
              prisma.skillTemplate.updateMany({
                where: {
                  key: skillKey,
                  OR: [{ selectedModelId: null }, { selectedModelId: { not: selectedModelId } }],
                },
                data: {
                  selectedModelId,
                },
              }),
            );
            result.push(
              prisma.worldSkillModuleVersion.updateMany({
                where: {
                  generatedFromMetaSkillKey: skillKey,
                  OR: [{ selectedModelId: null }, { selectedModelId: { not: selectedModelId } }],
                },
                data: {
                  selectedModelId,
                },
              }),
            );

            return result;
          }, []);

        if (updates.length > 0) {
          await prisma.$transaction(updates);
        }

        lastSyncedAt = Date.now();
      } catch (error) {
        console.warn("同步 config-service 模型绑定失败，将继续使用当前本地绑定。", error);
      } finally {
        syncPromise = null;
      }
    })();
  }

  await syncPromise;
}

export async function findConfigServiceLocalModelForSkill(skillKey: string) {
  await syncLocalSkillModelBindingsFromConfigService();

  const configName = CONFIG_SERVICE_SKILL_MAP[skillKey];
  if (!configName) {
    return null;
  }

  const binding = cachedBindingRows.find((item) => item.configName === configName);
  if (!binding) {
    return null;
  }

  return prisma.modelConfig.findFirst({
    where: {
      name: binding.modelName,
      isActive: true,
    },
  });
}

async function loadConfigServiceBindingRows() {
  const databaseUrl = resolveConfigServiceDatabaseUrl();
  if (!databaseUrl) {
    return [];
  }

  const connection = await mysql.createConnection(databaseUrl);

  try {
    const [rows] = await connection.query(
      `
        SELECT c.name AS configName, m.name AS modelName
        FROM aiconfig c
        INNER JOIN aimodel m ON c.modelId = m.id
        WHERE c.isActive = 1 AND m.isActive = 1
      `,
    );

    return (rows as ConfigServiceBindingRow[]).map((row) => ({
      configName: row.configName,
      modelName: row.modelName,
    }));
  } finally {
    await connection.end();
  }
}

function resolveConfigServiceDatabaseUrl() {
  if (process.env.CONFIG_SERVICE_DATABASE_URL) {
    return process.env.CONFIG_SERVICE_DATABASE_URL;
  }

  if (!fs.existsSync(CONFIG_SERVICE_ENV_PATH)) {
    return null;
  }

  const content = fs.readFileSync(CONFIG_SERVICE_ENV_PATH, "utf8");
  return readEnvValue(content, "DATABASE_URL");
}

function readEnvValue(content: string, key: string) {
  const line = content
    .split(/\r?\n/)
    .map((item) => item.trim())
    .find((item) => item.startsWith(`${key}=`));

  if (!line) {
    return null;
  }

  const rawValue = line.slice(key.length + 1).trim();
  return rawValue.replace(/^"(.*)"$/, "$1").replace(/^'(.*)'$/, "$1");
}
