use std::{fs, path::Path};

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};

const ENCRYPTION_PREFIX: &str = "enc:v1:";

pub fn encrypt_if_present(
    value: Option<String>,
    key_path: &Path,
) -> Result<Option<String>, String> {
    let normalized = normalize_optional_string(value);
    match normalized {
        Some(text) => encrypt(&text, key_path).map(Some),
        None => Ok(None),
    }
}

pub fn has_secret(value: &Option<String>) -> bool {
    value
        .as_ref()
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false)
}

pub fn decrypt_if_present(
    value: &Option<String>,
    key_path: &Path,
) -> Result<Option<String>, String> {
    match value.as_ref() {
        Some(text) => decrypt(text, key_path).map(Some),
        None => Ok(None),
    }
}

fn encrypt(plain_text: &str, key_path: &Path) -> Result<String, String> {
    if plain_text.starts_with(ENCRYPTION_PREFIX) {
        return Ok(plain_text.to_string());
    }

    let key = load_or_create_encryption_key(key_path)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|error| format!("初始化桌面加密器失败：{error}"))?;

    let mut iv = [0_u8; 12];
    getrandom::fill(&mut iv).map_err(|error| format!("生成随机 IV 失败：{error}"))?;

    let encrypted = cipher
        .encrypt(Nonce::from_slice(&iv), plain_text.as_bytes())
        .map_err(|error| format!("加密模型密钥失败：{error}"))?;

    let cipher_len = encrypted
        .len()
        .checked_sub(16)
        .ok_or_else(|| "加密结果长度异常".to_string())?;
    let (ciphertext, auth_tag) = encrypted.split_at(cipher_len);

    Ok(format!(
        "{ENCRYPTION_PREFIX}{}:{}:{}",
        hex::encode(iv),
        hex::encode(auth_tag),
        hex::encode(ciphertext)
    ))
}

fn decrypt(cipher_text: &str, key_path: &Path) -> Result<String, String> {
    if !cipher_text.starts_with(ENCRYPTION_PREFIX) {
        return Ok(cipher_text.to_string());
    }

    let key = load_or_create_encryption_key(key_path)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|error| format!("初始化桌面解密器失败：{error}"))?;

    let body = cipher_text.trim_start_matches(ENCRYPTION_PREFIX);
    let parts = body.split(':').collect::<Vec<_>>();
    if parts.len() != 3 {
        return Err("密文格式无效".to_string());
    }

    let iv = hex::decode(parts[0]).map_err(|error| format!("解析密文 IV 失败：{error}"))?;
    let auth_tag =
        hex::decode(parts[1]).map_err(|error| format!("解析密文认证标签失败：{error}"))?;
    let ciphertext = hex::decode(parts[2]).map_err(|error| format!("解析密文主体失败：{error}"))?;

    let mut encrypted = ciphertext;
    encrypted.extend_from_slice(&auth_tag);

    let decrypted = cipher
        .decrypt(Nonce::from_slice(&iv), encrypted.as_ref())
        .map_err(|error| format!("解密模型密钥失败：{error}"))?;

    String::from_utf8(decrypted).map_err(|error| format!("解密结果不是合法 UTF-8：{error}"))
}

fn load_or_create_encryption_key(key_path: &Path) -> Result<[u8; 32], String> {
    if let Ok(key_hex) = std::env::var("ENCRYPTION_KEY") {
        return decode_hex_key(&key_hex);
    }

    if key_path.exists() {
        let key_hex = fs::read_to_string(key_path)
            .map_err(|error| format!("读取桌面加密密钥失败：{error}"))?;
        return decode_hex_key(key_hex.trim());
    }

    let mut key = [0_u8; 32];
    getrandom::fill(&mut key).map_err(|error| format!("生成桌面加密密钥失败：{error}"))?;
    let key_hex = hex::encode(key);

    if let Some(parent) = key_path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建密钥目录失败：{error}"))?;
    }

    fs::write(key_path, &key_hex).map_err(|error| format!("写入桌面加密密钥失败：{error}"))?;
    Ok(key)
}

fn decode_hex_key(key_hex: &str) -> Result<[u8; 32], String> {
    if key_hex.len() != 64 {
        return Err("桌面端加密密钥必须是 64 字符十六进制字符串".to_string());
    }

    let bytes = hex::decode(key_hex).map_err(|error| format!("解析桌面加密密钥失败：{error}"))?;
    let array: [u8; 32] = bytes.try_into().map_err(|bytes: Vec<u8>| {
        format!(
            "桌面端加密密钥长度必须为 32 字节，实际为 {} 字节",
            bytes.len()
        )
    })?;
    Ok(array)
}

pub fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}
