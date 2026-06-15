/**
 * 从 MySQL 迁移数据到 SQLite。
 */

import mysql from "mysql2/promise";
import { PrismaClient } from "../src/generated/prisma/index.js";

const MYSQL_URL =
  process.env.MYSQL_SOURCE_URL || "mysql://root:123456@localhost:3306/generic_simulator";
const sqlite = new PrismaClient();

const TABLES = [
  "User",
  "ModelConfig",
  "SkillTemplate",
  "SkillVersion",
  "SimulationProject",
  "Worldbook",
  "WorldbookVersion",
  "WorldSkillPack",
  "WorldSkillModule",
  "WorldSkillModuleVersion",
  "Actor",
  "SimulationState",
  "NarrativeNode",
  "NarrativeSegment",
  "MemoryEntry",
  "LlmCallLog",
];

function parseUrl(url) {
  const parsed = new URL(url);
  return {
    host: parsed.hostname,
    port: parsed.port || "3306",
    user: decodeURIComponent(parsed.username),
    password: decodeURIComponent(parsed.password),
    database: parsed.pathname.replace("/", ""),
  };
}

async function migrateTable(conn, name) {
  const [rows] = await conn.execute(`SELECT * FROM \`${name}\``);
  if (rows.length === 0) {
    console.log(`  ${name}: 0 条（跳过）`);
    return 0;
  }

  let count = 0;
  for (const row of rows) {
    const data = {};
    for (const [key, value] of Object.entries(row)) {
      if (value instanceof Date) {
        data[key] = value.toISOString();
      } else if (typeof value === "object" && value !== null) {
        data[key] = typeof value === "string" ? value : JSON.stringify(value);
      } else if (typeof value === "bigint") {
        data[key] = Number(value);
      } else {
        data[key] = value;
      }
    }

    try {
      await sqlite.$queryRawUnsafe(
        `INSERT OR IGNORE INTO "${name}" (${Object.keys(data)
          .map((key) => `"${key}"`)
          .join(", ")}) VALUES (${Object.keys(data)
          .map(() => "?")
          .join(", ")})`,
        ...Object.values(data),
      );
      count++;
    } catch (error) {
      if (!String(error.message).includes("UNIQUE constraint")) {
        console.error(`  ${name} 插入失败:`, String(error.message).split("\n")[0]);
      }
    }
  }

  console.log(`  ${name}: ${count} 条`);
  return count;
}

async function main() {
  const config = parseUrl(MYSQL_URL);
  console.log(`连接 MySQL: ${config.host}:${config.port}/${config.database}`);

  const conn = await mysql.createConnection({
    host: config.host,
    port: Number(config.port),
    user: config.user,
    password: config.password,
    database: config.database,
  });

  let total = 0;

  await sqlite.$queryRawUnsafe("PRAGMA journal_mode=WAL");
  await sqlite.$queryRawUnsafe("PRAGMA synchronous=OFF");

  for (const table of TABLES) {
    total += await migrateTable(conn, table);
  }

  await conn.end();
  console.log(`\n迁移完成：共 ${total} 条记录写入 SQLite`);
}

main()
  .catch((error) => {
    console.error("迁移失败：", error);
    process.exit(1);
  })
  .finally(async () => {
    await sqlite.$disconnect();
  });
