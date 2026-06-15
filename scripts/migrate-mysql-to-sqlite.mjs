/**
 * 从 MySQL 迁移数据到 SQLite。
 * 使用 mysql2 直连 MySQL 读取，PrismaClient 写入 SQLite。
 */

import mysql from "mysql2/promise";
import { PrismaClient } from "../src/generated/prisma/index.js";

const MYSQL_URL = process.env.MYSQL_SOURCE_URL || "mysql://root:123456@localhost:3306/generic_simulator";
const sqlite = new PrismaClient();

const TABLES = [
  "User",
  "ModelConfig",
  "PromptTemplate",
  "PromptVersion",
  "SimulationProject",
  "Worldbook",
  "WorldbookVersion",
  "WorldPromptPack",
  "WorldPromptModule",
  "WorldPromptModuleVersion",
  "Actor",
  "SimulationState",
  "NarrativeNode",
  "NarrativeSegment",
  "MemoryEntry",
  "LlmCallLog",
];

function parseUrl(url) {
  const u = new URL(url);
  return {
    host: u.hostname,
    port: u.port || "3306",
    user: decodeURIComponent(u.username),
    password: decodeURIComponent(u.password),
    database: u.pathname.replace("/", ""),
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
    for (const [key, val] of Object.entries(row)) {
      if (val instanceof Date) {
        data[key] = val.toISOString();
      } else if (typeof val === "object" && val !== null) {
        // JSON 列：MySQL driver 可能已解析，也可能还是字符串
        data[key] = typeof val === "string" ? val : JSON.stringify(val);
      } else if (typeof val === "bigint") {
        data[key] = Number(val);
      } else {
        data[key] = val;
      }
    }

    try {
      await sqlite.$queryRawUnsafe(
        `INSERT OR IGNORE INTO "${name}" (${Object.keys(data).map(k => `"${k}"`).join(", ")}) VALUES (${Object.keys(data).map(() => "?").join(", ")})`,
        ...Object.values(data),
      );
      count++;
    } catch (e) {
      if (!e.message.includes("UNIQUE constraint")) {
        console.error(`  ${name} 插入失败:`, e.message.split("\n")[0]);
      }
    }
  }

  console.log(`  ${name}: ${count} 条`);
  return count;
}

async function main() {
  const cfg = parseUrl(MYSQL_URL);
  console.log(`🔌 连接 MySQL: ${cfg.host}:${cfg.port}/${cfg.database}`);

  const conn = await mysql.createConnection({
    host: cfg.host,
    port: Number(cfg.port),
    user: cfg.user,
    password: cfg.password,
    database: cfg.database,
  });

  console.log("🔍 读取 MySQL 数据...");
  let total = 0;

  // 启用 SQLite WAL 模式加速写入
  await sqlite.$queryRawUnsafe("PRAGMA journal_mode=WAL");
  await sqlite.$queryRawUnsafe("PRAGMA synchronous=OFF");

  for (const table of TABLES) {
    total += await migrateTable(conn, table);
  }

  await conn.end();
  console.log(`\n🎉 迁移完成：共 ${total} 条记录写入 SQLite`);
}

main()
  .catch((e) => {
    console.error("❌ 迁移失败:", e);
    process.exit(1);
  })
  .finally(async () => {
    await sqlite.$disconnect();
  });