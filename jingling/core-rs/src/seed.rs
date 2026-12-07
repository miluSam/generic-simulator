//! 确定性种子
//!
//! 随机必须可复现：同一世界 + 同一分支 + 同一 revision + 同一 key
//! 必须永远得到同一个种子。这是"存档读回来不会变"的基础。

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a 64 位哈希
///
/// 选择它而不是 SipHash 的原因：实现短、无依赖、分布足够均匀。
/// 不做密码学用途，只看扩散性。
pub fn fnv1a64(input: &str) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for byte in input.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// 由上下文推导种子
///
/// 字段之间用 `\u{1}` 分隔，避免 `("a", "bc")` 与 `("ab", "c")` 撞车。
pub fn derive(
    worldbook_id: i64,
    branch_id: i64,
    revision: i64,
    key: &str,
    salt: Option<&str>,
) -> u64 {
    let payload = format!(
        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
        worldbook_id,
        branch_id,
        revision,
        key,
        salt.unwrap_or("")
    );
    fnv1a64(&payload)
}

/// 由父种子派生一个子种子
///
/// 用途：同一次推演内需要多个独立随机序列时（先抽事件，再抽奖励）。
pub fn derive_child(parent: u64, label: &str) -> u64 {
    fnv1a64(&format!("{:016x}\u{1}{}", parent, label))
}

/// 种子转存储字符串（16 进制，16 位）
///
/// SQLite 的 INTEGER 是有符号 64 位，装不下完整 u64 范围，
/// 所以存字符串而不是数字。
pub fn to_storage(seed: u64) -> String {
    format!("{:016x}", seed)
}

/// 从存储字符串还原
pub fn from_storage(text: &str) -> Option<u64> {
    u64::from_str_radix(text, 16).ok()
}

/// 调试用短指纹
pub fn fingerprint(seed: u64) -> String {
    format!("{:016x}", seed)[..8].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_input_same_seed() {
        let a = derive(1, 2, 10, "region:millroom", None);
        let b = derive(1, 2, 10, "region:millroom", None);
        assert_eq!(a, b);
    }

    #[test]
    fn different_revision_different_seed() {
        let a = derive(1, 2, 10, "k", None);
        let b = derive(1, 2, 11, "k", None);
        assert_ne!(a, b);
    }

    #[test]
    fn different_branch_different_seed() {
        let a = derive(1, 2, 10, "k", None);
        let b = derive(1, 3, 10, "k", None);
        assert_ne!(a, b);
    }

    #[test]
    fn different_key_different_seed() {
        let a = derive(1, 2, 10, "region:millroom", None);
        let b = derive(1, 2, 10, "region:forest", None);
        assert_ne!(a, b);
    }

    #[test]
    fn no_concatenation_ambiguity() {
        // 分隔符防止 ("a","bc") 与 ("ab","c") 撞车
        let a = derive(1, 2, 10, "ab", Some("c"));
        let b = derive(1, 2, 10, "a", Some("bc"));
        assert_ne!(a, b);
    }

    #[test]
    fn storage_roundtrip() {
        let seed = derive(1, 2, 3, "x", None);
        let text = to_storage(seed);
        assert_eq!(text.len(), 16);
        assert_eq!(from_storage(&text), Some(seed));
    }

    #[test]
    fn storage_rejects_garbage() {
        assert_eq!(from_storage("not-hex"), None);
    }

    #[test]
    fn child_seed_differs() {
        let parent = derive(1, 1, 1, "p", None);
        assert_ne!(derive_child(parent, "a"), derive_child(parent, "b"));
    }
}
