//! A memory's database scope is authoritative. Prefixes only identify inherited
//! source keys; they never authorize a read from another branch.

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MemoryKey<'a> {
    pub first_branch: Option<i64>,
    pub source: &'a str,
}

pub(crate) fn parse_memory_key(key: &str) -> Option<MemoryKey<'_>> {
    let mut source = key;
    let mut first_branch = None;
    while let Some(rest) = source.strip_prefix("branch-") {
        let (id, tail) = rest.split_once('-')?;
        let branch = positive_id(id)?;
        first_branch.get_or_insert(branch);
        source = tail;
    }
    if source.is_empty() || source.trim() != source {
        return None;
    }
    Some(MemoryKey {
        first_branch,
        source,
    })
}

pub(crate) fn positive_id(value: &str) -> Option<i64> {
    let id = value.parse::<i64>().ok()?;
    (id > 0 && id.to_string() == value).then_some(id)
}

pub(crate) fn key_belongs_to_branch(key: &MemoryKey<'_>, branch_id: Option<i64>) -> bool {
    match (key.first_branch, branch_id) {
        (Some(prefix), Some(branch)) => prefix == branch,
        (None, _) => true, // Original unprefixed world/manual/legacy memories.
        (Some(_), None) => false,
    }
}

pub(crate) fn remap_scoped_memory_key(
    key: &str,
    source_branch_id: Option<i64>,
    target_branch_id: i64,
) -> Result<String, String> {
    let parsed = parse_memory_key(key).ok_or("记忆来源标识格式无效，未恢复记忆")?;
    if !key_belongs_to_branch(&parsed, source_branch_id) || target_branch_id <= 0 {
        return Err("记忆来源分支与存档不一致，未恢复记忆".into());
    }
    Ok(format!("branch-{target_branch_id}-{}", parsed.source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_memory_keys_have_one_prefix_without_relaxing_scope() {
        assert_eq!(
            remap_scoped_memory_key("branch-3-branch-2-branch-1-node-10", Some(3), 4).unwrap(),
            "branch-4-node-10"
        );
        assert!(remap_scoped_memory_key("branch-2-node-10", Some(3), 4).is_err());
        assert!(remap_scoped_memory_key("branch-3-branch-no-node-10", Some(3), 4).is_err());
        assert!(remap_scoped_memory_key("branch-3-node-10", None, 4).is_err());
        assert_eq!(
            remap_scoped_memory_key("node-10", None, 4).unwrap(),
            "branch-4-node-10"
        );
    }
}
