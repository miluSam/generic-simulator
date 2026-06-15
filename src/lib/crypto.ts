import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";

const ENCRYPTION_PREFIX = "enc:v1:";
const ALGORITHM = "aes-256-gcm";
const IV_LENGTH = 12; // 96 bits for GCM
const AUTH_TAG_LENGTH = 16; // 128 bits

function getEncryptionKey(): Buffer {
  const keyHex = process.env.ENCRYPTION_KEY;
  if (!keyHex) {
    throw new Error("ENCRYPTION_KEY 环境变量未设置，无法进行加密操作");
  }
  if (keyHex.length !== 64) {
    throw new Error("ENCRYPTION_KEY 必须是 64 字符的十六进制字符串（32 字节）");
  }
  return Buffer.from(keyHex, "hex");
}

/**
 * 加密文本，返回带版本前缀的密文格式：
 * enc:v1:<hex-iv>:<hex-auth-tag>:<hex-ciphertext>
 */
export function encrypt(text: string): string {
  const key = getEncryptionKey();
  const iv = randomBytes(IV_LENGTH);
  const cipher = createCipheriv(ALGORITHM, key, iv);

  const encrypted = Buffer.concat([cipher.update(text, "utf8"), cipher.final()]);
  const authTag = cipher.getAuthTag();

  return `${ENCRYPTION_PREFIX}${iv.toString("hex")}:${authTag.toString("hex")}:${encrypted.toString("hex")}`;
}

/**
 * 解密由 encrypt() 生成的密文，返回原始文本。
 * 如果文本不以 enc: 前缀开头，原样返回（兼容明文数据）。
 */
export function decrypt(encrypted: string): string {
  if (!isEncrypted(encrypted)) {
    return encrypted;
  }

  const key = getEncryptionKey();
  const body = encrypted.slice(ENCRYPTION_PREFIX.length);
  const parts = body.split(":");

  if (parts.length !== 3) {
    throw new Error("密文格式无效");
  }

  const [ivHex, authTagHex, ciphertextHex] = parts;
  const iv = Buffer.from(ivHex, "hex");
  const authTag = Buffer.from(authTagHex, "hex");
  const ciphertext = Buffer.from(ciphertextHex, "hex");

  const decipher = createDecipheriv(ALGORITHM, key, iv);
  decipher.setAuthTag(authTag);

  const decrypted = Buffer.concat([decipher.update(ciphertext), decipher.final()]);
  return decrypted.toString("utf8");
}

/**
 * 判断文本是否已被加密
 */
export function isEncrypted(text: string | null | undefined): text is string {
  return typeof text === "string" && text.startsWith(ENCRYPTION_PREFIX);
}

/**
 * 安全解密：加密值解密，明文直接返回，null/undefined 返回 null
 */
export function safeDecrypt(text: string | null | undefined): string | null {
  if (text == null) return null;
  return decrypt(text);
}

/**
 * 遮蔽敏感字串：仅显示前 4 位和后 4 位，中间用星号替代
 * 不足 8 位的字串全部遮蔽
 */
export function maskSensitive(value: string | null | undefined): string {
  if (!value) return "（未设置）";
  const decrypted = safeDecrypt(value);
  if (!decrypted) return "（未设置）";
  if (decrypted.length <= 8) {
    return "****";
  }
  return `${decrypted.slice(0, 4)}****${decrypted.slice(-4)}`;
}