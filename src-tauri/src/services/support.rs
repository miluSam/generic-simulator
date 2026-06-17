use serde_json::Value;

pub fn slugify(input: &str) -> String {
    let mut result = String::new();
    let mut last_dash = false;

    for ch in input.trim().chars().flat_map(|ch| ch.to_lowercase()) {
        let is_chinese = ('\u{4e00}'..='\u{9fa5}').contains(&ch);
        if ch.is_ascii_alphanumeric() || is_chinese {
            result.push(ch);
            last_dash = false;
        } else if !last_dash && !result.is_empty() {
            result.push('-');
            last_dash = true;
        }
    }

    while result.ends_with('-') {
        result.pop();
    }

    result
}

pub fn validate_optional_json_text(
    value: Option<String>,
    field_label: &str,
) -> Result<Option<String>, String> {
    match value.and_then(trim_optional_string) {
        Some(text) => {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{field_label} 不是合法 JSON：{error}"))?;
            serde_json::to_string_pretty(&parsed)
                .map(Some)
                .map_err(|error| format!("格式化 {field_label} 失败：{error}"))
        }
        None => Ok(None),
    }
}

pub fn trim_optional_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}
