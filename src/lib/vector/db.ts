/**
 * 本地向量数据库模块（LanceDB）
 *
 * LanceDB 是内嵌式向量数据库，数据直接存储在本地文件系统，
 * 无需额外服务。适合桌面端个人模拟器场景。
 *
 * 使用方式：
 *   import { getVectorDB } from "@/lib/vector/db";
 *   const db = await getVectorDB();
 *   const tableNames = await db.tableNames();
 */

import * as lancedb from "@lancedb/lancedb";
import path from "path";
import fs from "fs";

let dbInstance: lancedb.Connection | null = null;
let dbInitPromise: Promise<lancedb.Connection> | null = null;
let dbInitError: Error | null = null;

function getDBDir(): string {
  const envDir = process.env.EMBEDDING_DIR;
  if (envDir) return envDir;
  return path.join(process.cwd(), "data", "embeddings");
}

export async function getVectorDB(): Promise<lancedb.Connection> {
  if (dbInstance) return dbInstance;
  if (dbInitError) throw dbInitError;
  if (dbInitPromise) return dbInitPromise;

  const dbDir = getDBDir();
  if (!fs.existsSync(dbDir)) {
    fs.mkdirSync(dbDir, { recursive: true });
  }

  dbInitPromise = lancedb.connect(dbDir)
    .then((conn) => {
      dbInstance = conn;
      return conn;
    })
    .catch((error) => {
      dbInitError = error instanceof Error ? error : new Error(String(error));
      dbInitPromise = null;
      throw dbInitError;
    });

  return dbInitPromise;
}

/**
 * 确保表存在（不存在则创建）
 * 创建时提供初始 sample 数据以定义 schema
 */
export async function ensureTable(
  tableName: string,
  sampleVector: number[],
): Promise<lancedb.Table> {
  const db = await getVectorDB();
  const tableNames = await db.tableNames();

  if (!tableNames.includes(tableName)) {
    return db.createTable(tableName, [
      {
        vector: sampleVector,
        id: "_init_",
        text: "",
      },
    ]);
  }

  return db.openTable(tableName);
}

/**
 * 插入向量记录
 */
export async function insertVectors(
  table: lancedb.Table,
  records: Array<Record<string, unknown>>,
): Promise<void> {
  await table.add(records);
}

/**
 * 相似度搜索
 */
export async function searchSimilar(
  table: lancedb.Table,
  queryVector: number[],
  limit = 10,
): Promise<Array<Record<string, unknown>>> {
  const results = await table
    .search(queryVector)
    .limit(limit)
    .toArray();
  return results;
}

/**
 * 删除向量记录
 */
export async function deleteFromTable(
  table: lancedb.Table,
  filter: string,
): Promise<void> {
  await table.delete(filter);
}

/**
 * 向量维度映射——不同 embedding 模型维度不同
 */
export const EMBEDDING_DIMENSIONS: Record<string, number> = {
  "text-embedding-ada-002": 1536,
  "text-embedding-3-small": 1536,
  "text-embedding-3-large": 3072,
  "bge-m3": 1024,
  "bge-large-zh": 1024,
  "m3e-base": 768,
  default: 1536,
};