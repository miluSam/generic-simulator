//! Branch-scoped, schema-based UI projection. Never render arbitrary profiles.
use crate::{
    commands::state_machine::{
        graph::{load_entities, load_relations},
        schema::get_world_state_schema,
    },
    models::PayloadSchema,
    services::{
        player_resources::{project_current_player_resources, CurrentPlayerResources},
        world_properties::{parse_property_schema, project_current_attributes},
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub(super) fn branch_version(
    connection: &Connection,
    world_id: i64,
    branch_id: i64,
) -> Result<Option<i64>, String> {
    let current=connection.query_row("SELECT worldbookVersionId FROM SimulationState WHERE worldbookId=?1 AND branchId=?2 ORDER BY createdAt DESC,id DESC LIMIT 1",params![world_id,branch_id],|row|row.get::<_,Option<i64>>(0))
        .optional().map_err(|error|format!("读取本时间线属性定义失败：{error}"))?;
    if let Some(version) = current {
        return Ok(version);
    }
    let is_main = connection
        .query_row(
            "SELECT key='main' FROM NarrativeBranch WHERE worldbookId=?1 AND id=?2",
            params![world_id, branch_id],
            |row| row.get::<_, bool>(0),
        )
        .optional()
        .map_err(|error| format!("读取时间线失败：{error}"))?
        .unwrap_or(false);
    if !is_main {
        return Ok(None);
    }
    connection.query_row("SELECT worldbookVersionId FROM SimulationState WHERE worldbookId=?1 AND branchId IS NULL ORDER BY createdAt DESC,id DESC LIMIT 1",[world_id],|row|row.get::<_,Option<i64>>(0)).optional().map(Option::flatten).map_err(|error|format!("读取旧主线属性定义失败：{error}"))
}

fn display_attributes(schema: Option<&PayloadSchema>, payload: &Value, item: bool) -> Vec<Value> {
    let Some(schema) = schema else { return vec![] };
    let values = project_current_attributes(schema, payload);
    schema.attributes.iter().filter(|attribute|!item||attribute.key!="quantity").map(|attribute|{
        let value=values.get(&attribute.key).cloned().unwrap_or(Value::Null);
        let source=if value.is_null(){"UNRECORDED"}else if payload.get("attributes").is_some(){"CURRENT"}else{"LEGACY"};
        json!({"key":attribute.key,"name":attribute.name,"type":attribute.attr_type,
            "value":value,"min":attribute.min,"max":attribute.max,"values":attribute.values,"source":source})
    }).collect()
}

#[cfg(test)]
fn build_status_display(
    connection: &Connection,
    world_id: i64,
    branch_id: i64,
    player_entity_key: &str,
) -> Result<Value, String> {
    build_status_projections(connection, world_id, branch_id, player_entity_key)
        .map(|(display, _)| display)
}

/// Both API projections use the same branch entity and pinned property schema.
pub(super) fn build_status_projections(
    connection: &Connection,
    world_id: i64,
    branch_id: i64,
    player_entity_key: &str,
) -> Result<(Value, CurrentPlayerResources), String> {
    let entities = load_entities(connection, world_id, branch_id)?;
    let relations = load_relations(connection, world_id, branch_id)?;
    let players = entities
        .iter()
        .filter(|entity| {
            entity.worldbook_id == world_id
                && entity.branch_id == branch_id
                && entity.entity_type == "ACTOR"
                && entity.entity_key == player_entity_key
        })
        .collect::<Vec<_>>();
    if players.len() != 1 {
        return Err("本时间线缺少唯一主控人物，无法读取当前状态".into());
    }
    let player = players[0];
    let version_id = branch_version(connection, world_id, branch_id)?;
    let mut warnings = Vec::new();
    let world_schema = version_id
        .map(|id| get_world_state_schema(connection, id))
        .transpose()?;
    let mut get_schema = |kind: &str| -> Option<PayloadSchema> {
        let raw = world_schema
            .as_ref()?
            .entity_types
            .iter()
            .find(|entity| entity.key == kind)?
            .payload_schema
            .as_ref()?;
        match parse_property_schema(raw) {
            Ok(schema) => Some(schema),
            Err(_) => {
                warnings.push(format!(
                    "{kind} 的旧属性定义需要修正，暂不展示无法确认的数值。"
                ));
                None
            }
        }
    };
    let actor_schema = get_schema("ACTOR");
    let item_schema = get_schema("ITEM");
    let current_resources = project_current_player_resources(
        world_id,
        branch_id,
        &player.entity_key,
        &entities,
        actor_schema.as_ref(),
    )?;
    if actor_schema
        .as_ref()
        .is_none_or(|schema| schema.attributes.is_empty())
    {
        warnings.push("这个世界尚未定义可展示的人物属性。".into());
    }
    let owned_relations = relations
        .iter()
        .filter(|relation| {
            relation.from_entity_id == player.id && relation.relation_type == "ACTOR_OWNS_ITEM"
        })
        .collect::<Vec<_>>();
    let current_inventory =
        player.payload["inventoryInitialized"] == true || !owned_relations.is_empty();
    let mut items = Vec::new();
    if current_inventory {
        for entity in entities.iter().filter(|entity| {
            entity.entity_type == "ITEM"
                && owned_relations.iter().any(|relation| {
                    relation.status == "ACTIVE" && relation.to_entity_id == entity.id
                })
        }) {
            if matches!(entity.status.as_str(), "CONSUMED" | "DESTROYED" | "HIDDEN")
                || entity.payload.get("quantity").and_then(Value::as_i64) == Some(0)
            {
                continue;
            }
            items.push(json!({"key":entity.entity_key,"name":entity.name,"status":entity.status,
                "quantity":entity.payload.get("quantity").and_then(Value::as_i64).filter(|quantity|*quantity>0),
                "description":entity.payload.get("description").and_then(Value::as_str),
                "attributes":display_attributes(item_schema.as_ref(),&entity.payload,true)}));
        }
    } else {
        // An old branch may have no inventory graph at all. Show only explicitly
        // authored personal items, marked as legacy; these are not usable actions.
        let legacy = player
            .payload
            .pointer("/profile/initialResources")
            .and_then(Value::as_array);
        if let Some(legacy) = legacy {
            for (index, item) in legacy.iter().enumerate() {
                let Some(name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.trim().is_empty())
                else {
                    continue;
                };
                let quantity = item
                    .get("quantity")
                    .and_then(Value::as_i64)
                    .filter(|quantity| *quantity > 0);
                if item.get("quantity").is_some_and(|value| !value.is_null()) && quantity.is_none()
                {
                    continue;
                }
                let mut attributes = display_attributes(item_schema.as_ref(), item, true);
                for attribute in &mut attributes {
                    if !attribute["value"].is_null() {
                        attribute["source"] = json!("LEGACY");
                    }
                }
                items.push(json!({"key":format!("legacy-{index}"),"name":name,"status":"LEGACY","quantity":quantity,
                    "description":item.get("description").and_then(Value::as_str),"attributes":attributes}));
            }
        }
        if !items.is_empty() {
            warnings.push("这些是旧存档记录的随身物品，尚未接入当前背包。".into());
        }
    }
    let inventory_source = if current_inventory {
        "CURRENT"
    } else if !items.is_empty() {
        "LEGACY"
    } else {
        "UNAVAILABLE"
    };
    Ok((
        json!({"worldbookId":world_id,"branchId":branch_id,"worldbookVersionId":version_id,
        "name":player.name,"role":player.payload.get("role").and_then(Value::as_str).unwrap_or(""),
        "attributes":display_attributes(actor_schema.as_ref(),&player.payload,false),
        "inventorySource":inventory_source,"items":items,"warnings":warnings}),
        current_resources,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display_database() -> Connection {
        let db = crate::db::model_test_database();
        db.execute_batch("ALTER TABLE SimulationState ADD COLUMN branchId INTEGER;
            INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(10,1,'main','主线'),(11,1,'restored','恢复线');
            INSERT INTO SimulationState(worldbookId,branchId,worldbookVersionId) VALUES(1,10,7),(1,11,9);").unwrap();
        for (version, key, name) in [
            (7, "stamina", "体力"),
            (9, "qi", "灵力"),
            (99, "money", "货币"),
        ] {
            let types = crate::commands::state_machine::schema::default_entity_types_with_payload(
                &json!({"payloadSchema":{
                    "ACTOR":{"attributes":[{"key":key,"name":name,"type":"number","default":100}]},
                    "ITEM":{"attributes":[{"key":"durability","name":"耐久","type":"number"}]}
                }}),
            )
            .unwrap();
            db.execute(
                "INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes) VALUES(?1,?2)",
                params![version, serde_json::to_string(&types).unwrap()],
            )
            .unwrap();
        }
        db
    }

    fn entity(
        db: &Connection,
        world: i64,
        branch: i64,
        kind: &str,
        key: &str,
        status: &str,
        payload: Value,
    ) -> i64 {
        db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(?1,?2,?3,?4,?4,?5,?6)",params![world,branch,kind,key,status,payload.to_string()]).unwrap();
        db.last_insert_rowid()
    }

    fn owns(db: &Connection, world: i64, branch: i64, owner: i64, item: i64, status: &str) {
        db.execute("INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status) VALUES(?1,?2,?3,?4,'ACTOR_OWNS_ITEM',?5)",params![world,branch,owner,item,status]).unwrap();
    }

    #[test]
    fn initialized_or_previously_owned_empty_inventory_never_falls_back_to_authored_items() {
        let db = display_database();
        let player = entity(
            &db,
            1,
            10,
            "ACTOR",
            "player",
            "ACTIVE",
            json!({"isPlayable":true,"inventoryInitialized":true,"attributes":{"stamina":0},"profile":{"initialResources":[{"name":"旧模板茶叶","quantity":5}]}}),
        );
        let current = build_status_display(&db, 1, 10, "player").unwrap();
        assert_eq!(current["inventorySource"], "CURRENT");
        assert_eq!(current["items"], json!([]));
        assert_eq!(current["attributes"][0]["value"], 0);
        db.execute("UPDATE SimulationEntity SET payload=json_remove(payload,'$.inventoryInitialized') WHERE id=?1",[player]).unwrap();
        let item = entity(&db, 1, 10, "ITEM", "tea", "CONSUMED", json!({"quantity":0}));
        owns(&db, 1, 10, player, item, "INACTIVE");
        let current = build_status_display(&db, 1, 10, "player").unwrap();
        assert_eq!(current["inventorySource"], "CURRENT");
        assert_eq!(current["items"], json!([]));
    }

    #[test]
    fn authored_legacy_items_keep_unknown_quantity_and_cannot_claim_current_attributes() {
        let db = display_database();
        entity(
            &db,
            1,
            10,
            "ACTOR",
            "player",
            "ACTIVE",
            json!({"isPlayable":true,"profile":{"stats":{"体力":40},"secrets":["不可见"],"initialResources":[
                {"name":"旧钥匙","quantity":null,"attributes":{"durability":60}},
                {"name":"旧笔","stats":{"耐久":20}}, {"name":"耗尽茶叶","quantity":0}, {"name":"错误物品","quantity":-1}
            ]}}),
        );
        let display = build_status_display(&db, 1, 10, "player").unwrap();
        assert_eq!(display["inventorySource"], "LEGACY");
        assert_eq!(display["attributes"][0]["source"], "LEGACY");
        let items = display["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        for item in items {
            assert!(item["quantity"].is_null());
            assert_eq!(item["attributes"][0]["source"], "LEGACY");
        }
        assert_eq!(items[0]["attributes"][0]["value"], 60);
        assert!(!display.to_string().contains("不可见"));
    }

    #[test]
    fn current_inventory_excludes_consumed_zero_and_keeps_unknown_quantities_unknown() {
        let db = display_database();
        let player = entity(
            &db,
            1,
            10,
            "ACTOR",
            "player",
            "ACTIVE",
            json!({"isPlayable":true,"inventoryInitialized":true}),
        );
        for (key, status, payload) in [
            ("zero", "AVAILABLE", json!({"quantity":0})),
            ("spent", "CONSUMED", json!({"quantity":2})),
            (
                "unknown",
                "AVAILABLE",
                json!({"quantity":null,"attributes":{"durability":30}}),
            ),
            ("recorded", "AVAILABLE", json!({"quantity":2})),
        ] {
            let id = entity(&db, 1, 10, "ITEM", key, status, payload);
            owns(&db, 1, 10, player, id, "ACTIVE");
        }
        let display = build_status_display(&db, 1, 10, "player").unwrap();
        let items = display["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let unknown = items.iter().find(|item| item["key"] == "unknown").unwrap();
        assert!(unknown["quantity"].is_null());
        assert_eq!(unknown["attributes"][0]["source"], "CURRENT");
        assert_eq!(
            items.iter().find(|item| item["key"] == "recorded").unwrap()["quantity"],
            2
        );
    }

    #[test]
    fn database_projection_uses_only_requested_world_branch_and_its_version() {
        let db = display_database();
        db.execute(
            "INSERT INTO SimulationState(worldbookId,branchId,worldbookVersionId) VALUES(2,10,99)",
            [],
        )
        .unwrap();
        for (world, branch, attributes) in [
            (1, 10, json!({"stamina":10})),
            (1, 11, json!({"qi":20})),
            (2, 10, json!({"money":30})),
        ] {
            let player = entity(
                &db,
                world,
                branch,
                "ACTOR",
                "player",
                "ACTIVE",
                json!({"isPlayable":true,"inventoryInitialized":true,"attributes":attributes}),
            );
            let item = entity(
                &db,
                world,
                branch,
                "ITEM",
                &format!("item-{world}-{branch}"),
                "AVAILABLE",
                json!({"quantity":world+branch}),
            );
            owns(&db, world, branch, player, item, "ACTIVE");
        }
        for (world, branch, version, key, value) in [
            (1, 10, 7, "stamina", 10),
            (1, 11, 9, "qi", 20),
            (2, 10, 99, "money", 30),
        ] {
            let display = build_status_display(&db, world, branch, "player").unwrap();
            assert_eq!(display["worldbookVersionId"], version);
            assert_eq!(display["attributes"][0]["key"], key);
            assert_eq!(display["attributes"][0]["value"], value);
            let items = display["items"].as_array().unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0]["key"], format!("item-{world}-{branch}"));
        }
    }
    #[test]
    fn schema_projection_preserves_zero_false_and_never_exposes_profile_or_defaults() {
        let schema = parse_property_schema(&json!({"attributes":[
            {"key":"qi","name":"灵力","type":"number","min":0,"max":20,"default":10},
            {"key":"awake","name":"清醒","type":"boolean","default":true},
            {"key":"realm","name":"境界","type":"enum","values":["初境","二境"],"default":"初境"}
        ]}))
        .unwrap();
        let rows = display_attributes(
            Some(&schema),
            &json!({"attributes":{"qi":0,"awake":false},"profile":{"secret":"不应泄露","stats":{"realm":"二境"}}}),
            false,
        );
        assert_eq!(rows[0]["value"], 0);
        assert_eq!(rows[1]["value"], false);
        assert!(rows[2]["value"].is_null());
        assert_eq!(rows[2]["source"], "UNRECORDED");
        assert!(!json!(rows).to_string().contains("不应泄露"));
        assert!(display_attributes(None, &json!({"secret":"hidden"}), false).is_empty());
    }
    #[test]
    fn schema_legacy_names_and_inventory_quantity_do_not_create_duplicate_fields() {
        let schema = parse_property_schema(&json!({"attributes":[
            {"key":"durability","name":"耐久","type":"number","min":0,"max":100},
            {"key":"quantity","name":"数量","type":"number"}
        ]}))
        .unwrap();
        let rows = display_attributes(
            Some(&schema),
            &json!({"stats":{"耐久":60,"quantity":999},"quantity":1}),
            true,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["value"], 60);
        assert_eq!(rows[0]["source"], "LEGACY");
    }
    #[test]
    fn restored_branch_uses_its_own_world_version() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE SimulationState(id INTEGER,worldbookId INTEGER,branchId INTEGER,worldbookVersionId INTEGER,createdAt TEXT); CREATE TABLE NarrativeBranch(id INTEGER,worldbookId INTEGER,key TEXT); INSERT INTO NarrativeBranch VALUES(10,1,'main'),(11,1,'branch'),(12,1,'other'),(13,1,'main'),(14,1,'main'); INSERT INTO SimulationState VALUES(1,1,10,7,'2026-10-02'),(2,1,11,9,'2026-10-02'),(3,2,10,99,'2026-10-02'),(4,1,NULL,6,'2026-10-02'),(5,1,10,5,'2026-10-01'),(6,1,14,NULL,'2026-10-02');").unwrap();
        assert_eq!(branch_version(&db, 1, 10).unwrap(), Some(7));
        assert_eq!(branch_version(&db, 1, 11).unwrap(), Some(9));
        assert_eq!(branch_version(&db, 1, 12).unwrap(), None);
        assert_eq!(branch_version(&db, 1, 13).unwrap(), Some(6));
        assert_eq!(branch_version(&db, 1, 14).unwrap(), None);
    }
}
