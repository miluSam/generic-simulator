import { PrismaClient } from "@/generated/prisma";

declare global {
  // eslint-disable-next-line no-var
  var __genericSimulatorPrisma: PrismaClient | undefined;
}

type SqliteMasterRow = {
  name: string;
};

type SqliteTableInfoRow = {
  name: string;
};

const prisma =
  globalThis.__genericSimulatorPrisma ??
  new PrismaClient({
    log: process.env.NODE_ENV === "development" ? ["warn", "error"] : ["error"],
  });

let legacySkillSchemaReady = false;
let legacySkillSchemaPromise: Promise<void> | null = null;
let legacySkillSchemaMigrating = false;

async function queryTableNames() {
  const rows = (await prisma.$queryRawUnsafe(
    "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
  )) as SqliteMasterRow[];
  return new Set(rows.map((row) => row.name));
}

async function queryColumnNames(tableName: string) {
  const rows = (await prisma.$queryRawUnsafe(
    `PRAGMA table_info("${tableName}")`,
  )) as SqliteTableInfoRow[];
  return new Set(rows.map((row) => row.name));
}

async function renameTableIfNeeded(tableNames: Set<string>, from: string, to: string) {
  if (!tableNames.has(from) || tableNames.has(to)) {
    return;
  }

  await prisma.$executeRawUnsafe(`ALTER TABLE "${from}" RENAME TO "${to}"`);
  tableNames.delete(from);
  tableNames.add(to);
}

async function renameColumnIfNeeded(tableName: string, from: string, to: string) {
  const columnNames = await queryColumnNames(tableName);

  if (!columnNames.has(from) || columnNames.has(to)) {
    return;
  }

  await prisma.$executeRawUnsafe(
    `ALTER TABLE "${tableName}" RENAME COLUMN "${from}" TO "${to}"`,
  );
}

async function recreateIndex(indexName: string, createSql: string) {
  const rows = (await prisma.$queryRawUnsafe(
    `SELECT name FROM sqlite_master WHERE type = 'index' AND name = '${indexName}'`,
  )) as SqliteMasterRow[];

  if (rows.length > 0) {
    await prisma.$executeRawUnsafe(`DROP INDEX "${indexName}"`);
  }

  await prisma.$executeRawUnsafe(createSql);
}

async function ensureLegacySkillSchema() {
  if (legacySkillSchemaReady || legacySkillSchemaMigrating || !process.env.DATABASE_URL) {
    return;
  }

  if (!legacySkillSchemaPromise) {
    legacySkillSchemaPromise = (async () => {
      legacySkillSchemaMigrating = true;

      try {
        const tableNames = await queryTableNames();
        const needsMigration =
          tableNames.has("PromptTemplate") ||
          tableNames.has("PromptVersion") ||
          tableNames.has("WorldPromptPack") ||
          tableNames.has("WorldPromptModule") ||
          tableNames.has("WorldPromptModuleVersion");

        if (!needsMigration) {
          legacySkillSchemaReady = true;
          return;
        }

        await renameTableIfNeeded(tableNames, "PromptTemplate", "SkillTemplate");
        await renameTableIfNeeded(tableNames, "PromptVersion", "SkillVersion");
        await renameTableIfNeeded(tableNames, "WorldPromptPack", "WorldSkillPack");
        await renameTableIfNeeded(tableNames, "WorldPromptModule", "WorldSkillModule");
        await renameTableIfNeeded(
          tableNames,
          "WorldPromptModuleVersion",
          "WorldSkillModuleVersion",
        );

        if (tableNames.has("WorldSkillModuleVersion")) {
          await renameColumnIfNeeded(
            "WorldSkillModuleVersion",
            "generatedFromMetaPromptKey",
            "generatedFromMetaSkillKey",
          );
          await renameColumnIfNeeded(
            "WorldSkillModuleVersion",
            "generatedFromMetaPromptVersion",
            "generatedFromMetaSkillVersion",
          );
        }

        if (tableNames.has("LlmCallLog")) {
          await renameColumnIfNeeded("LlmCallLog", "worldPromptPackId", "worldSkillPackId");
          await renameColumnIfNeeded(
            "LlmCallLog",
            "worldPromptModuleKey",
            "worldSkillModuleKey",
          );
          await renameColumnIfNeeded(
            "LlmCallLog",
            "worldPromptModuleVersionId",
            "worldSkillModuleVersionId",
          );
          await renameColumnIfNeeded(
            "LlmCallLog",
            "generatedFromMetaPromptKey",
            "generatedFromMetaSkillKey",
          );
          await renameColumnIfNeeded(
            "LlmCallLog",
            "generatedFromMetaPromptVersion",
            "generatedFromMetaSkillVersion",
          );
          await renameColumnIfNeeded("LlmCallLog", "promptKey", "skillKey");
          await renameColumnIfNeeded("LlmCallLog", "promptVersion", "skillVersion");
          await renameColumnIfNeeded("LlmCallLog", "prompt", "skill");
        }

        await recreateIndex(
          "SkillTemplate_key_key",
          'CREATE UNIQUE INDEX "SkillTemplate_key_key" ON "SkillTemplate"("key")',
        );
        await recreateIndex(
          "SkillVersion_templateId_version_key",
          'CREATE UNIQUE INDEX "SkillVersion_templateId_version_key" ON "SkillVersion"("templateId", "version")',
        );
        await recreateIndex(
          "SkillVersion_templateId_isPublished_idx",
          'CREATE INDEX "SkillVersion_templateId_isPublished_idx" ON "SkillVersion"("templateId", "isPublished")',
        );
        await recreateIndex(
          "WorldSkillPack_worldbookVersionId_status_idx",
          'CREATE INDEX "WorldSkillPack_worldbookVersionId_status_idx" ON "WorldSkillPack"("worldbookVersionId", "status")',
        );
        await recreateIndex(
          "WorldSkillModule_packId_moduleKey_key",
          'CREATE UNIQUE INDEX "WorldSkillModule_packId_moduleKey_key" ON "WorldSkillModule"("packId", "moduleKey")',
        );
        await recreateIndex(
          "WorldSkillModule_packId_status_idx",
          'CREATE INDEX "WorldSkillModule_packId_status_idx" ON "WorldSkillModule"("packId", "status")',
        );
        await recreateIndex(
          "WorldSkillModuleVersion_moduleId_version_key",
          'CREATE UNIQUE INDEX "WorldSkillModuleVersion_moduleId_version_key" ON "WorldSkillModuleVersion"("moduleId", "version")',
        );
        await recreateIndex(
          "WorldSkillModuleVersion_moduleId_isPublished_idx",
          'CREATE INDEX "WorldSkillModuleVersion_moduleId_isPublished_idx" ON "WorldSkillModuleVersion"("moduleId", "isPublished")',
        );
        await recreateIndex(
          "LlmCallLog_skillKey_skillVersion_idx",
          'CREATE INDEX "LlmCallLog_skillKey_skillVersion_idx" ON "LlmCallLog"("skillKey", "skillVersion")',
        );
        await recreateIndex(
          "LlmCallLog_projectId_createdAt_idx",
          'CREATE INDEX "LlmCallLog_projectId_createdAt_idx" ON "LlmCallLog"("projectId", "createdAt")',
        );

        legacySkillSchemaReady = true;
      } finally {
        legacySkillSchemaMigrating = false;
      }
    })();
  }

  await legacySkillSchemaPromise;
}

prisma.$use(async (params, next) => {
  if (!legacySkillSchemaMigrating) {
    await ensureLegacySkillSchema();
  }

  return next(params);
});

void ensureLegacySkillSchema();

if (process.env.NODE_ENV === "development") {
  globalThis.__genericSimulatorPrisma = prisma;
}

export default prisma;
export { prisma };
