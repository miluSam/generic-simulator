//! Read the branch's pinned world version, not a writer's paraphrase or the
//! world's newest version. Rules are context, never permission to settle costs.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub(super) fn load_world_rules(
    connection: &Connection,
    worldbook_id: i64,
    version_id: Option<i64>,
) -> Result<Value, String> {
    let Some(version_id) = version_id else {
        return Ok(json!([]));
    };
    let raw = connection
        .query_row(
            "SELECT rules FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2",
            params![version_id, worldbook_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|_| "读取当前版本世界规则失败")?
        .ok_or("当前分支引用的世界版本不存在或归属不符")?;
    match raw.filter(|value| !value.trim().is_empty()) {
        None => Ok(json!([])),
        // Preserve plain-text legacy rules whole; never silently discard a
        // clause or substitute another field such as regions for missing rules.
        Some(raw) => Ok(serde_json::from_str(&raw).unwrap_or(Value::String(raw))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_rules_are_scoped_not_paraphrased_or_replaced_with_regions() {
        let db = crate::db::open_ephemeral_database().unwrap();
        for (id, world, version, rules) in [
            (
                1,
                7,
                1,
                r#"[{"id":"check","text":"测量耗电；待机不耗电。"}]"#,
            ),
            (2, 7, 2, r#"["新版本规则"]"#),
            (3, 8, 1, r#"["OTHER_WORLD_RULE"]"#),
            (4, 9, 1, "没有作者规定时，不能推断钥匙才能开门。"),
        ] {
            db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rules,regions,rawDefinition) VALUES(?1,?2,?3,'测试','CUSTOM',?4,'[\"REGION_NOT_RULE\"]','{}')",
                params![id,world,version,rules]).unwrap();
        }
        assert_eq!(
            load_world_rules(&db, 7, Some(1)).unwrap(),
            json!([{"id":"check","text":"测量耗电；待机不耗电。"}])
        );
        assert_eq!(
            load_world_rules(&db, 9, Some(4)).unwrap(),
            json!("没有作者规定时，不能推断钥匙才能开门。")
        );
        assert!(load_world_rules(&db, 7, Some(3)).is_err());
        assert!(load_world_rules(&db, 7, Some(999)).is_err());
        assert_eq!(load_world_rules(&db, 7, None).unwrap(), json!([]));
    }
}
