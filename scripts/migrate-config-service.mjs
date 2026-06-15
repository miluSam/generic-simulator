/**
 * 从 config-service 数据库迁移 AIModel/AIConfig 数据到 generic-simulator。
 *
 * 使用方式：
 *   node scripts/migrate-config-service.mjs
 *
 * 前提：
 *   - config_service 和 generic_simulator 两个 MySQL 数据库均可访问
 *   - .env 中 ENCRYPTION_KEY 已设置
 */

import { createCipheriv, randomBytes } from "node:crypto";
import { PrismaClient } from "../src/generated/prisma/index.js";

// ---- AES-256-GCM 加密（与 src/lib/crypto.ts 完全一致）----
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

// ---- 数据库连接 ----
const SOURCE_DB = process.env.CONFIG_SERVICE_DATABASE_URL || "mysql://root:123456@localhost:3306/config_service";
const TARGET_DB = process.env.DATABASE_URL || "mysql://root:123456@localhost:3306/generic_simulator";

const sourcePrisma = new PrismaClient({ datasourceUrl: SOURCE_DB });
const targetPrisma = new PrismaClient({ datasourceUrl: TARGET_DB });

// ---- 主流程 ----
async function main() {
  console.log("🔍 读取 config_service 数据...");

  const [aimodels, aiconfigs] = await Promise.all([
    sourcePrisma.$queryRaw`SELECT id, name, apiUrl, apiKey, isActive FROM aimodel ORDER BY id`,
    sourcePrisma.$queryRaw`SELECT id, name, modelId, systemPrompt, userPrompt, inputParams, params, streaming, thinking, outputStructure, description, category, isActive, version FROM aiconfig ORDER BY id`,
  ]);

  console.log(`   AIModel: ${aimodels.length} 条`);
  console.log(`   AIConfig: ${aiconfigs.length} 条`);

  // ---- Step 1: 迁移 AIModel → ModelConfig ----
  console.log("\n📦 迁移模型配置...");
  const modelIdMap = new Map(); // old AIModel.id → new ModelConfig.id

  for (const m of aimodels) {
    // 检查是否已存在同名模型
    const existing = await targetPrisma.modelConfig.findUnique({ where: { name: m.name } });
    if (existing) {
      console.log(`   ⏭ 跳过已存在: ${m.name}`);
      modelIdMap.set(m.id, existing.id);
      continue;
    }

    const created = await targetPrisma.modelConfig.create({
      data: {
        name: m.name,
        apiUrl: m.apiUrl || null,
        apiKey: encrypt(String(m.apiKey || "")),
        isActive: Boolean(m.isActive),
      },
    });
    console.log(`   ✅ ${m.name} → ModelConfig #${created.id}`);
    modelIdMap.set(m.id, created.id);
  }

  // ---- Step 2: 迁移 AIConfig → PromptTemplate + PromptVersion ----
  console.log("\n📦 迁移 Prompt 配置...");

  // PromptScope 枚举值
  const PromptScope = {
    WORLD_GENERATION: "WORLD_GENERATION",
    NARRATIVE_PLANNING: "NARRATIVE_PLANNING",
    NARRATIVE_WRITING: "NARRATIVE_WRITING",
    MEMORY_COMPRESSION: "MEMORY_COMPRESSION",
    MEMORY_EXTRACTION: "MEMORY_EXTRACTION",
    EVAL_JUDGE: "EVAL_JUDGE",
    SYSTEM: "SYSTEM",
  };

  // 根据 category/name 推断 scope
  function inferScope(config) {
    const name = (config.name || "").toLowerCase();
    const category = (config.category || "").toLowerCase();
    if (name.includes("story") || name.includes("writer") || category.includes("story")) return PromptScope.NARRATIVE_WRITING;
    if (name.includes("character") || category.includes("character")) return PromptScope.WORLD_GENERATION;
    if (name.includes("check") || category.includes("check")) return PromptScope.SYSTEM;
    if (name.includes("death") || category.includes("death")) return PromptScope.EVAL_JUDGE;
    if (name.includes("summary") || name.includes("breakthrough")) return PromptScope.MEMORY_COMPRESSION;
    return PromptScope.SYSTEM;
  }

  let templateCount = 0;
  let versionCount = 0;

  for (const c of aiconfigs) {
    const templateKey = `migrated_${c.name}`.replace(/[^a-zA-Z0-9_]/g, "_").toLowerCase();
    const newModelId = modelIdMap.get(c.modelId) || null;

    // 解析 outputStructure JSON
    let outputSchema = undefined;
    if (c.outputStructure) {
      try {
        const parsed = typeof c.outputStructure === "string" ? JSON.parse(c.outputStructure) : c.outputStructure;
        if (parsed && (typeof parsed === "object" ? Object.keys(parsed).length > 0 : true)) {
          outputSchema = parsed;
        }
      } catch { /* ignore */ }
    }

    // 检查是否已存在同 key 的模板
    const existing = await targetPrisma.promptTemplate.findUnique({ where: { key: templateKey } });
    if (existing) {
      console.log(`   ⏭ 跳过已存在模板: ${c.name} (key=${templateKey})`);
      continue;
    }

    const template = await targetPrisma.promptTemplate.create({
      data: {
        key: templateKey,
        name: c.name,
        scope: inferScope(c),
        description: c.description || null,
        category: c.category || null,
        selectedModelId: newModelId,
        activeVersion: c.version || 1,
      },
    });
    templateCount++;

    // 创建版本
    await targetPrisma.promptVersion.create({
      data: {
        templateId: template.id,
        version: c.version || 1,
        systemPrompt: c.systemPrompt || null,
        userPrompt: c.userPrompt || "",
        inputParams: safeJson(c.inputParams),
        params: safeJson(c.params),
        outputSchema,
        enableThinking: Boolean(c.thinking),
        streaming: Boolean(c.streaming),
        isPublished: true,
      },
    });
    versionCount++;
    console.log(`   ✅ ${c.name} → PromptTemplate #${template.id} v${c.version}`);
  }

  console.log(`\n🎉 迁移完成：${modelIdMap.size} 个模型，${templateCount} 个模板，${versionCount} 个版本`);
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
  .catch((e) => {
    console.error("❌ 迁移失败:", e);
    process.exit(1);
  })
  .finally(async () => {
    await sourcePrisma.$disconnect();
    await targetPrisma.$disconnect();
  });