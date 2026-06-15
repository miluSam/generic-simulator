/**
 * 从 config-service 数据库迁移 AIModel / AIConfig 到 generic-simulator。
 *
 * 使用方式：
 *   node scripts/migrate-config-service.mjs
 */

import { createCipheriv, randomBytes } from "node:crypto";
import { PrismaClient } from "../src/generated/prisma/index.js";

const ENCRYPTION_PREFIX = "enc:v1:";
const ALGORITHM = "aes-256-gcm";
const IV_LENGTH = 12;

function getEncryptionKey() {
  const keyHex = process.env.ENCRYPTION_KEY;
  if (!keyHex) throw new Error("ENCRYPTION_KEY 未设置");
  return Buffer.from(keyHex, "hex");
}

function encrypt(text) {
  const key = getEncryptionKey();
  const iv = randomBytes(IV_LENGTH);
  const cipher = createCipheriv(ALGORITHM, key, iv);
  const encrypted = Buffer.concat([cipher.update(text, "utf8"), cipher.final()]);
  const authTag = cipher.getAuthTag();
  return `${ENCRYPTION_PREFIX}${iv.toString("hex")}:${authTag.toString("hex")}:${encrypted.toString("hex")}`;
}

const SOURCE_DB =
  process.env.CONFIG_SERVICE_DATABASE_URL || "mysql://root:123456@localhost:3306/config_service";
const TARGET_DB =
  process.env.DATABASE_URL || "mysql://root:123456@localhost:3306/generic_simulator";

const sourcePrisma = new PrismaClient({ datasourceUrl: SOURCE_DB });
const targetPrisma = new PrismaClient({ datasourceUrl: TARGET_DB });

async function main() {
  console.log("读取 config_service 数据...");

  const [models, configs] = await Promise.all([
    sourcePrisma.$queryRaw`SELECT id, name, apiUrl, apiKey, isActive FROM aimodel ORDER BY id`,
    sourcePrisma.$queryRaw`SELECT id, name, modelId, systemPrompt, userPrompt, inputParams, params, streaming, thinking, outputStructure, description, category, isActive, version FROM aiconfig ORDER BY id`,
  ]);

  console.log(`AIModel: ${models.length}`);
  console.log(`AIConfig: ${configs.length}`);

  console.log("\n迁移模型配置...");
  const modelIdMap = new Map();

  for (const model of models) {
    const existing = await targetPrisma.modelConfig.findUnique({ where: { name: model.name } });
    if (existing) {
      console.log(`跳过已存在模型：${model.name}`);
      modelIdMap.set(model.id, existing.id);
      continue;
    }

    const created = await targetPrisma.modelConfig.create({
      data: {
        name: model.name,
        apiUrl: model.apiUrl || null,
        apiKey: encrypt(String(model.apiKey || "")),
        isActive: Boolean(model.isActive),
      },
    });

    console.log(`创建模型：${model.name} -> #${created.id}`);
    modelIdMap.set(model.id, created.id);
  }

  console.log("\n迁移技能模板...");

  const SkillScope = {
    WORLD_GENERATION: "WORLD_GENERATION",
    NARRATIVE_PLANNING: "NARRATIVE_PLANNING",
    NARRATIVE_WRITING: "NARRATIVE_WRITING",
    MEMORY_COMPRESSION: "MEMORY_COMPRESSION",
    MEMORY_EXTRACTION: "MEMORY_EXTRACTION",
    EVAL_JUDGE: "EVAL_JUDGE",
    SYSTEM: "SYSTEM",
  };

  function inferScope(config) {
    const name = (config.name || "").toLowerCase();
    const category = (config.category || "").toLowerCase();
    if (name.includes("story") || name.includes("writer") || category.includes("story")) {
      return SkillScope.NARRATIVE_WRITING;
    }
    if (name.includes("character") || category.includes("character")) {
      return SkillScope.WORLD_GENERATION;
    }
    if (name.includes("check") || category.includes("check")) {
      return SkillScope.SYSTEM;
    }
    if (name.includes("death") || category.includes("death")) {
      return SkillScope.EVAL_JUDGE;
    }
    if (name.includes("summary") || name.includes("breakthrough")) {
      return SkillScope.MEMORY_COMPRESSION;
    }
    return SkillScope.SYSTEM;
  }

  let templateCount = 0;
  let versionCount = 0;

  for (const config of configs) {
    const templateKey = `migrated_${config.name}`
      .replace(/[^a-zA-Z0-9_]/g, "_")
      .toLowerCase();
    const newModelId = modelIdMap.get(config.modelId) || null;

    let outputSchema = undefined;
    if (config.outputStructure) {
      try {
        const parsed =
          typeof config.outputStructure === "string"
            ? JSON.parse(config.outputStructure)
            : config.outputStructure;
        if (parsed && (typeof parsed === "object" ? Object.keys(parsed).length > 0 : true)) {
          outputSchema = parsed;
        }
      } catch {}
    }

    const existing = await targetPrisma.skillTemplate.findUnique({ where: { key: templateKey } });
    if (existing) {
      console.log(`跳过已存在模板：${config.name} (key=${templateKey})`);
      continue;
    }

    const template = await targetPrisma.skillTemplate.create({
      data: {
        key: templateKey,
        name: config.name,
        scope: inferScope(config),
        description: config.description || null,
        category: config.category || null,
        selectedModelId: newModelId,
        activeVersion: config.version || 1,
      },
    });
    templateCount++;

    await targetPrisma.skillVersion.create({
      data: {
        templateId: template.id,
        version: config.version || 1,
        systemPrompt: config.systemPrompt || null,
        userPrompt: config.userPrompt || "",
        inputParams: safeJson(config.inputParams),
        params: safeJson(config.params),
        outputSchema,
        enableThinking: Boolean(config.thinking),
        streaming: Boolean(config.streaming),
        isPublished: true,
      },
    });
    versionCount++;

    console.log(`创建技能模板：${config.name} -> SkillTemplate #${template.id} v${config.version}`);
  }

  console.log(
    `\n迁移完成：${modelIdMap.size} 个模型，${templateCount} 个技能模板，${versionCount} 个技能版本`,
  );
}

function safeJson(value) {
  if (!value) return undefined;
  try {
    return typeof value === "string" ? JSON.parse(value) : value;
  } catch {
    return undefined;
  }
}

main()
  .catch((error) => {
    console.error("迁移失败：", error);
    process.exit(1);
  })
  .finally(async () => {
    await sourcePrisma.$disconnect();
    await targetPrisma.$disconnect();
  });
