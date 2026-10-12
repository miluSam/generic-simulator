//! Shared, pure rules for world-defined ACTOR / ITEM properties.
//!
//! Definitions belong to a world version; current values belong exclusively to
//! `SimulationEntity.payload.attributes`. Legacy values are a read-only fallback
//! only while that canonical container is absent. Defaults are creation inputs,
//! never evidence of a current resource value.
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::models::{
    EntityTypeDefinition, PayloadAttributeType, PayloadSchema, PayloadSchemaAttribute,
};

/// Parse and validate the supported property schema. The old enum `options`
/// spelling is accepted only when it agrees with `values`, if both are present.
/// Serializing the returned type produces the canonical `values` spelling.
pub(crate) fn parse_property_schema(raw: &Value) -> Result<PayloadSchema, String> {
    let mut normalized = raw.as_object().cloned().ok_or("属性定义必须是对象")?;
    if let Some(attributes) = normalized.get_mut("attributes") {
        let attributes = attributes
            .as_array_mut()
            .ok_or("属性定义 attributes 必须是数组")?;
        for attribute in attributes {
            let attribute = attribute.as_object_mut().ok_or("每条属性定义必须是对象")?;
            if let Some(options) = attribute.remove("options") {
                if let Some(values) = attribute.get("values") {
                    if *values != options {
                        return Err("枚举属性的 values 与旧 options 不一致".into());
                    }
                } else {
                    attribute.insert("values".into(), options);
                }
            }
        }
    }
    let schema: PayloadSchema = serde_json::from_value(Value::Object(normalized))
        .map_err(|error| format!("属性定义格式无效：{error}"))?;
    validate_property_schema(&schema)?;
    Ok(schema)
}

/// Strict map for creation / explicit schema saves. Runtime callers may choose
/// a read-only compatibility path when an old stored schema cannot be parsed.
pub(crate) fn schema_map(
    entity_types: &[EntityTypeDefinition],
) -> Result<HashMap<String, PayloadSchema>, String> {
    let mut schemas = HashMap::new();
    let mut keys = HashSet::new();
    for entity_type in entity_types {
        let key = entity_type.key.trim().to_uppercase();
        if key.is_empty() || !keys.insert(key.clone()) {
            return Err(format!("实体类型为空或重复：{}", entity_type.key));
        }
        if let Some(raw) = &entity_type.payload_schema {
            schemas.insert(
                key,
                parse_property_schema(raw)
                    .map_err(|error| format!("{} 属性定义无效：{error}", entity_type.key))?,
            );
        }
    }
    Ok(schemas)
}

pub(crate) fn validate_property_schema(schema: &PayloadSchema) -> Result<(), String> {
    let mut keys = HashSet::new();
    for attribute in &schema.attributes {
        if attribute.key.is_empty()
            || attribute.key != attribute.key.trim()
            || !attribute
                .key
                .chars()
                .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-'))
            || reserved_property_key(&attribute.key)
        {
            return Err(format!(
                "属性 key 不合法或属于系统保留字段：{}",
                attribute.key
            ));
        }
        if !keys.insert(attribute.key.as_str()) {
            return Err(format!("属性 key 重复：{}", attribute.key));
        }
        if attribute.name.trim().is_empty()
            || attribute.name != attribute.name.trim()
            || attribute.name.chars().any(char::is_control)
        {
            return Err(format!("属性 {} 必须有有效名称", attribute.key));
        }
        if attribute.min.is_some_and(|value| !value.is_finite())
            || attribute.max.is_some_and(|value| !value.is_finite())
            || matches!((attribute.min, attribute.max), (Some(min), Some(max)) if min > max)
        {
            return Err(format!("属性 {} 的数值范围无效", attribute.key));
        }
        if attribute.attr_type != PayloadAttributeType::Number
            && (attribute.min.is_some() || attribute.max.is_some())
        {
            return Err(format!(
                "只有 number 属性可以声明 min/max：{}",
                attribute.key
            ));
        }
        if attribute.attr_type == PayloadAttributeType::Enum {
            let mut values = HashSet::new();
            if attribute.values.is_empty()
                || attribute.values.iter().any(|value| {
                    value.trim().is_empty()
                        || value != value.trim()
                        || value.chars().any(char::is_control)
                        || !values.insert(value)
                })
            {
                return Err(format!(
                    "枚举属性 {} 的 values 必须非空且不重复",
                    attribute.key
                ));
            }
        } else if !attribute.values.is_empty() {
            return Err(format!(
                "只有 enum 属性可以声明 values/options：{}",
                attribute.key
            ));
        }
        if let Some(default) = &attribute.default {
            validate_property_value(attribute, default)?;
        }
    }
    let mut tags = HashSet::new();
    if schema.tags.iter().any(|tag| {
        tag.trim().is_empty()
            || tag != tag.trim()
            || tag.chars().any(char::is_control)
            || !tags.insert(tag)
    }) {
        return Err("属性定义的 tags 必须是非空且不重复的标签".into());
    }
    if schema.inventory_slots == Some(0) {
        return Err("inventorySlots 必须大于 0；不启用背包请使用 inventoryEnabled=false".into());
    }
    Ok(())
}

fn reserved_property_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "attributes"
            | "stats"
            | "profile"
            | "knownfacts"
            | "knowledge"
            | "memories"
            | "memory"
            | "npcstate"
            | "npcrelationship"
            | "npctraits"
            | "personality"
            | "secret"
            | "secrets"
            | "agenda"
            | "speechstyle"
            | "motivation"
            | "emotion"
            | "biography"
            | "role"
            | "actorid"
            | "isplayable"
            | "entitykey"
            | "entitytype"
            | "worldbookid"
            | "branchid"
            | "sourcenodeid"
            | "eventlifecycle"
            | "progression"
    )
}

/// Exact keys take precedence over display names. A repeated display name has
/// no unambiguous alias and must be addressed by its key.
pub(crate) fn resolve_property_definition<'a>(
    schema: &'a PayloadSchema,
    key_or_name: &str,
) -> Option<&'a PayloadSchemaAttribute> {
    if let Some(attribute) = schema
        .attributes
        .iter()
        .find(|attribute| attribute.key == key_or_name)
    {
        return Some(attribute);
    }
    let mut matching = schema
        .attributes
        .iter()
        .filter(|attribute| attribute.name == key_or_name);
    let attribute = matching.next()?;
    matching.next().is_none().then_some(attribute)
}

/// Normalize an authored values object; never flatten arbitrary profile data.
/// An alias and its key may coexist only when they express exactly one value.
pub(crate) fn normalize_attributes(
    schema: &PayloadSchema,
    authored_values: &Value,
    apply_defaults: bool,
) -> Result<Value, String> {
    validate_property_schema(schema)?;
    let values = authored_values.as_object().ok_or("属性初值必须是对象")?;
    let mut normalized = Map::new();
    for (key_or_name, value) in values {
        let attribute = resolve_property_definition(schema, key_or_name)
            .ok_or_else(|| format!("属性未定义或名称有歧义：{key_or_name}"))?;
        validate_property_value(attribute, value)?;
        if normalized
            .get(&attribute.key)
            .is_some_and(|previous| previous != value)
        {
            return Err(format!("属性 {} 的 key 与名称提供了冲突值", attribute.key));
        }
        normalized.insert(attribute.key.clone(), value.clone());
    }
    if apply_defaults {
        append_defaults(schema, &mut normalized);
    }
    Ok(Value::Object(normalized))
}

/// Called only while seeding a new entity. Both supported author containers are
/// checked before defaults; conflicting explicit values cannot silently win.
pub(crate) fn initialize_attributes(
    schema: &PayloadSchema,
    authored: &Value,
) -> Result<Value, String> {
    validate_property_schema(schema)?;
    let authored = authored.as_object().ok_or("角色或物品初始定义必须是对象")?;
    let mut initialized = Map::new();
    for field in ["attributes", "stats"] {
        let Some(values) = authored.get(field) else {
            continue;
        };
        let normalized = normalize_attributes(schema, values, false)?;
        for (key, value) in normalized.as_object().expect("normalized object") {
            if initialized
                .get(key)
                .is_some_and(|previous| previous != value)
            {
                return Err(format!("属性 {key} 在 attributes 与 stats 中的初值冲突"));
            }
            initialized.insert(key.clone(), value.clone());
        }
    }
    append_defaults(schema, &mut initialized);
    Ok(Value::Object(initialized))
}

fn append_defaults(schema: &PayloadSchema, values: &mut Map<String, Value>) {
    for attribute in &schema.attributes {
        if !values.contains_key(&attribute.key) {
            if let Some(default) = &attribute.default {
                values.insert(attribute.key.clone(), default.clone());
            }
        }
    }
}

/// Project current values only. A canonical container, even empty or malformed,
/// is authoritative as a whole; deleted resources must not reappear from an
/// old profile or from a schema default.
pub(crate) fn project_current_attributes(schema: &PayloadSchema, payload: &Value) -> Value {
    let mut attributes = Map::new();
    if validate_property_schema(schema).is_err() {
        return Value::Object(attributes);
    }
    for definition in &schema.attributes {
        if let Some(value) = read_property_value(schema, payload, &definition.key) {
            attributes.insert(definition.key.clone(), value);
        }
    }
    Value::Object(attributes)
}

/// Runtime lookup never coerces strings, objects, booleans or numbers into one
/// another. Invalid legacy data is unrecorded, not an invented fallback value.
pub(crate) fn read_property_value(
    schema: &PayloadSchema,
    payload: &Value,
    key_or_name: &str,
) -> Option<Value> {
    let attribute = resolve_property_definition(schema, key_or_name)?;
    if reserved_property_key(&attribute.key) {
        return None;
    }
    if let Some(canonical) = payload.get("attributes") {
        let value = canonical.as_object()?.get(&attribute.key)?;
        return validate_property_value(attribute, value)
            .is_ok()
            .then(|| value.clone());
    }
    // Old graph patches wrote root fields; prefer those over static old stats.
    // These reads never alter the instance or copy values into another branch.
    for source in [
        Some(payload),
        payload.get("stats"),
        payload.pointer("/profile/attributes"),
        payload.pointer("/profile/stats"),
    ]
    .into_iter()
    .flatten()
    {
        let Some(source) = source.as_object() else {
            continue;
        };
        let by_key = source.get(&attribute.key);
        let by_name = (attribute.name != attribute.key
            && !reserved_property_key(&attribute.name)
            && !attribute.name.contains(['.', '/', '\\'])
            && resolve_property_definition(schema, &attribute.name)
                .is_some_and(|resolved| resolved.key == attribute.key))
        .then(|| source.get(&attribute.name))
        .flatten();
        if let (Some(key_value), Some(name_value)) = (by_key, by_name) {
            if key_value != name_value {
                return None;
            }
        }
        if let Some(value) = by_key.or(by_name) {
            return validate_property_value(attribute, value)
                .is_ok()
                .then(|| value.clone());
        }
    }
    None
}

/// Writes use stable keys only. Unknown values, aliases, null deletion and type
/// coercion are rejected; the caller decides and atomically commits the change.
pub(crate) fn validate_attributes_patch(
    schema: &PayloadSchema,
    patch: &Value,
) -> Result<(), String> {
    validate_property_schema(schema)?;
    let patch = patch.as_object().ok_or("attributes 更新必须是对象")?;
    for (key, value) in patch {
        let attribute = schema
            .attributes
            .iter()
            .find(|attribute| attribute.key == *key)
            .ok_or_else(|| format!("attributes 更新包含未定义的 key：{key}"))?;
        validate_property_value(attribute, value)?;
    }
    Ok(())
}

fn validate_property_value(
    attribute: &PayloadSchemaAttribute,
    value: &Value,
) -> Result<(), String> {
    let valid = match attribute.attr_type {
        PayloadAttributeType::Number => value.as_f64().is_some_and(|number| {
            number.is_finite()
                && attribute.min.is_none_or(|min| number >= min)
                && attribute.max.is_none_or(|max| number <= max)
        }),
        PayloadAttributeType::Text => value.is_string(),
        PayloadAttributeType::Enum => value
            .as_str()
            .is_some_and(|text| attribute.values.iter().any(|choice| choice == text)),
        PayloadAttributeType::Boolean => value.is_boolean(),
    };
    if !valid {
        return Err(format!(
            "属性 {} 的值不符合声明类型、范围或枚举",
            attribute.key
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> PayloadSchema {
        parse_property_schema(&json!({"attributes":[
            {"key":"stamina","name":"体力","type":"number","min":0,"max":100,"default":70},
            {"key":"mood","name":"心境","type":"enum","values":["平静","警觉"],"default":"平静"},
            {"key":"lit","name":"已点燃","type":"boolean","default":false},
            {"key":"inscription","name":"题字","type":"text"}
        ]}))
        .unwrap()
    }

    #[test]
    fn tags_and_inventory_only_schemas_survive_and_enum_options_are_normalized() {
        let tags = parse_property_schema(&json!({"attributes":[],"tags":["易碎"],
            "inventoryEnabled":true,"inventorySlots":6}))
        .unwrap();
        assert!(tags.attributes.is_empty());
        assert_eq!(tags.tags, vec!["易碎"]);
        assert!(tags.inventory_enabled);
        assert_eq!(tags.inventory_slots, Some(6));
        let legacy = parse_property_schema(&json!({"attributes":[
            {"key":"grade","name":"品级","type":"enum","options":["普通","稀有"]}
        ]}))
        .unwrap();
        let normalized = serde_json::to_value(legacy).unwrap();
        assert_eq!(
            normalized["attributes"][0]["values"],
            json!(["普通", "稀有"])
        );
        assert!(normalized["attributes"][0].get("options").is_none());
        // Optional defaults serialize as null in the existing DTO. Re-reading
        // that schema must preserve "no default", not reject our own format.
        assert!(parse_property_schema(&normalized).unwrap().attributes[0]
            .default
            .is_none());
        assert!(parse_property_schema(&json!({"attributes":[
            {"key":"grade","name":"品级","type":"enum","options":["普通"],"values":["稀有"]}
        ]}))
        .is_err());
    }

    #[test]
    fn schema_rejects_bad_defaults_ranges_enum_names_and_reserved_paths() {
        for attribute in [
            json!({"key":"stamina","name":"体力","type":"number","min":10,"max":1}),
            json!({"key":"stamina","name":"体力","type":"number","default":"70"}),
            json!({"key":"stamina","name":"体力","type":"number","max":5,"default":6}),
            json!({"key":"grade","name":"品级","type":"enum","values":[]}),
            json!({"key":"grade","name":"品级","type":"enum","values":["普通","普通"]}),
            json!({"key":"grade","name":"品级","type":"enum","values":["普通"],"default":"稀有"}),
            json!({"key":"lit","name":"已点燃","type":"boolean","min":0}),
            json!({"key":"grade","name":"品级","type":"text","options":["普通"]}),
            json!({"key":"stamina","name":" ","type":"number"}),
            json!({"key":"stamina","name":"体力","type":"integer"}),
        ] {
            assert!(parse_property_schema(&json!({"attributes":[attribute]})).is_err());
        }
        for key in [
            "npcState",
            "profile",
            "knownFacts",
            "npcRelationship",
            "profile.trust",
            "../x",
            "a/b",
        ] {
            assert!(
                parse_property_schema(&json!({"attributes":[
                    {"key":key,"name":"属性","type":"text"}
                ]}))
                .is_err(),
                "key {key}"
            );
        }
        let mut duplicate = serde_json::to_value(schema()).unwrap();
        let first = duplicate["attributes"][0].clone();
        duplicate["attributes"].as_array_mut().unwrap().push(first);
        assert!(parse_property_schema(&duplicate).is_err());
        let mut non_finite = schema();
        non_finite.attributes[0].max = Some(f64::INFINITY);
        assert!(validate_property_schema(&non_finite).is_err());
    }

    #[test]
    fn author_values_map_exact_names_merge_before_defaults_and_reject_conflicts() {
        let schema = schema();
        let authored = json!({"stats":{"体力":25,"题字":"风灯"},"attributes":{"mood":"警觉"},
            "profile":{"secrets":["not a property"]}});
        assert_eq!(
            initialize_attributes(&schema, &authored).unwrap(),
            json!({"stamina":25,"inscription":"风灯","mood":"警觉","lit":false})
        );
        assert_eq!(
            normalize_attributes(&schema, &json!({"体力":25,"stamina":25}), false).unwrap(),
            json!({"stamina":25})
        );
        for authored in [
            json!({"stats":{"体力":25,"stamina":30}}),
            json!({"stats":{"体力":25},"attributes":{"stamina":30}}),
            json!({"stats":{"undefined":1}}),
            json!({"stats":{"体力":"25"}}),
            json!({"stats":[25]}),
        ] {
            assert!(initialize_attributes(&schema, &authored).is_err());
        }
        assert!(initialize_attributes(&schema, &json!({}))
            .unwrap()
            .get("inscription")
            .is_none());
    }

    #[test]
    fn duplicate_display_names_need_keys_and_an_exact_key_wins_over_another_name() {
        let schema = parse_property_schema(&json!({"attributes":[
            {"key":"warmth","name":"温度","type":"number"},
            {"key":"heat","name":"温度","type":"number"},
            {"key":"temperature","name":"heat","type":"text"}
        ]}))
        .unwrap();
        assert!(normalize_attributes(&schema, &json!({"温度":20}), false).is_err());
        assert_eq!(
            normalize_attributes(&schema, &json!({"heat":20,"temperature":"低"}), false).unwrap(),
            json!({"heat":20,"temperature":"低"})
        );
        assert!(resolve_property_definition(&schema, "温度").is_none());
    }

    #[test]
    fn canonical_container_is_authoritative_without_reviving_deleted_resources() {
        let schema = schema();
        let mut payload = json!({"stamina":90,"stats":{"体力":80},
            "profile":{"stats":{"stamina":70}},"attributes":{"stamina":0}});
        assert_eq!(
            project_current_attributes(&schema, &payload),
            json!({"stamina":0})
        );
        assert_eq!(
            read_property_value(&schema, &payload, "体力"),
            Some(json!(0))
        );
        for canonical in [
            json!({}),
            Value::Null,
            json!([]),
            json!({"stamina":"20"}),
            json!({"体力":10}),
        ] {
            payload["attributes"] = canonical;
            assert_eq!(project_current_attributes(&schema, &payload), json!({}));
        }
        assert_eq!(project_current_attributes(&schema, &json!({})), json!({}));
    }

    #[test]
    fn legacy_projection_is_typed_bounded_by_schema_and_never_mutates_input() {
        let schema = schema();
        let payload = json!({"stamina":12,"stats":{"体力":80,"心境":"警觉"},
            "profile":{"attributes":{"已点燃":true},"stats":{"题字":"舟"},"secrets":"SECRET"}});
        let original = payload.clone();
        assert_eq!(
            project_current_attributes(&schema, &payload),
            json!({"stamina":12,"mood":"警觉","lit":true,"inscription":"舟"})
        );
        assert_eq!(payload, original);
        for value in [json!({"text":"25"}), json!([25]), json!("25"), json!(-1)] {
            let invalid = json!({"stamina":value,"profile":{"stats":{"stamina":70}}});
            assert_eq!(read_property_value(&schema, &invalid, "stamina"), None);
        }
        assert_eq!(
            read_property_value(
                &schema,
                &json!({"stats":{"stamina":10,"体力":20}}),
                "stamina"
            ),
            None
        );
    }

    #[test]
    fn runtime_writes_require_defined_keys_and_correct_types_without_coercion() {
        let schema = schema();
        assert!(validate_attributes_patch(
            &schema,
            &json!({"stamina":0,"mood":"警觉","lit":true,"inscription":"字"})
        )
        .is_ok());
        for patch in [
            json!({"体力":10}),
            json!({"stamina":101}),
            json!({"stamina":-1}),
            json!({"stamina":"10"}),
            json!({"mood":"愉快"}),
            json!({"lit":1}),
            json!({"inscription":{"text":"字"}}),
            json!({"stamina":null}),
            json!({"npcState":{"anger":0}}),
            json!([]),
        ] {
            assert!(validate_attributes_patch(&schema, &patch).is_err());
        }
    }

    #[test]
    fn world_properties_do_not_read_or_write_npc_psychology_namespaces() {
        let schema = parse_property_schema(&json!({"attributes":[
            {"key":"trust","name":"凭证信用","type":"number","min":0,"max":5},
            {"key":"anger","name":"怒焰","type":"number","default":0}
        ]}))
        .unwrap();
        let payload = json!({"attributes":{"trust":2},"npcState":{"anger":90},
            "npcRelationship":{"trust":80},"profile":{"npcTraits":{"reactivity":1}}});
        assert_eq!(
            project_current_attributes(&schema, &payload),
            json!({"trust":2})
        );
        assert_eq!(read_property_value(&schema, &payload, "anger"), None);
        assert!(validate_attributes_patch(&schema, &json!({"trust":3})).is_ok());
        let other_world = parse_property_schema(&json!({"attributes":[
            {"key":"trust","name":"通行信物","type":"enum","values":["有","无"]}
        ]}))
        .unwrap();
        assert!(validate_attributes_patch(&other_world, &json!({"trust":3})).is_err());
        assert_eq!(
            project_current_attributes(&other_world, &payload),
            json!({})
        );
    }

    #[test]
    fn a_display_name_cannot_project_private_or_system_fields_as_legacy_properties() {
        for name in [
            "secret",
            "secrets",
            "agenda",
            "profile",
            "role",
            "biography",
            "knownFacts",
            "npcState",
            "speechStyle",
            "motivation",
        ] {
            assert!(
                parse_property_schema(&json!({"attributes":[
                    {"key":name,"name":"属性","type":"text"}
                ]}))
                .is_err(),
                "reserved key {name}"
            );
            let schema = parse_property_schema(&json!({"attributes":[
                {"key":"clue","name":name,"type":"text"}
            ]}))
            .unwrap();
            let payload = json!({name:"PRIVATE_SYSTEM_TEXT",
                "stats":{name:"PRIVATE_STATS_TEXT"},"profile":{"stats":{name:"PRIVATE_PROFILE_TEXT"}}});
            assert_eq!(
                project_current_attributes(&schema, &payload),
                json!({}),
                "alias {name}"
            );
            assert_eq!(read_property_value(&schema, &payload, "clue"), None);
            assert_eq!(
                project_current_attributes(
                    &schema,
                    &json!({"attributes":{"clue":"explicit custom value"},name:"PRIVATE_SYSTEM_TEXT"})
                ),
                json!({"clue":"explicit custom value"})
            );
        }
    }
}
