//! Argument check against a tool's `inputSchema` (issue #24): the bounds,
//! enums and types the schema declares are enforced before the call
//! reaches the app, so `limit: 0` is refused instead of clamped.
//!
//! Covers the JSON Schema subset the catalogue uses: `type`, `const`,
//! `enum`, `minimum`, `maximum`, `minLength`, `maxLength`, `minItems`,
//! `maxItems`, `items`, `properties`, `required`,
//! `additionalProperties: false` and `oneOf` (discriminated by a
//! `type` const, as in capture targets and annotation shapes).

use serde_json::Value;

/// `Err(message)` naming the first argument that breaks the schema.
pub fn check(schema: &Value, value: &Value) -> Result<(), String> {
    at(schema, value, "arguments")
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        "number" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "null" => v.is_null(),
        _ => true,
    }
}

fn at(schema: &Value, v: &Value, path: &str) -> Result<(), String> {
    if let Some(one) = schema.get("oneOf").and_then(Value::as_array) {
        return one_of(one, v, path);
    }
    match schema.get("type") {
        Some(Value::String(t)) if !type_ok(t, v) => {
            return Err(format!("{path}: must be {}", article(t)));
        }
        Some(Value::Array(ts)) if !ts.iter().filter_map(Value::as_str).any(|t| type_ok(t, v)) => {
            let names: Vec<&str> = ts.iter().filter_map(Value::as_str).collect();
            return Err(format!("{path}: must be one of {}", names.join(", ")));
        }
        _ => {}
    }
    if let Some(c) = schema.get("const")
        && c != v
    {
        return Err(format!("{path}: must be {c}"));
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array)
        && !e.contains(v)
    {
        let list: Vec<String> = e.iter().map(Value::to_string).collect();
        return Err(format!("{path}: must be one of {}", list.join(", ")));
    }
    if let Some(n) = v.as_f64() {
        if let Some(min) = schema.get("minimum")
            && min.as_f64().is_some_and(|m| n < m)
        {
            return Err(format!("{path}: must be at least {min}"));
        }
        if let Some(max) = schema.get("maximum")
            && max.as_f64().is_some_and(|m| n > m)
        {
            return Err(format!("{path}: must be at most {max}"));
        }
    }
    if let Some(s) = v.as_str() {
        let len = s.chars().count() as u64;
        if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
            && len > max
        {
            return Err(format!("{path}: at most {max} characters"));
        }
        if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
            && len < min
        {
            return Err(format!("{path}: at least {min} characters"));
        }
    }
    if let Some(a) = v.as_array() {
        let len = a.len() as u64;
        if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
            && len > max
        {
            return Err(format!("{path}: at most {max} items"));
        }
        if let Some(min) = schema.get("minItems").and_then(Value::as_u64)
            && len < min
        {
            return Err(format!("{path}: at least {min} items"));
        }
        if let Some(items) = schema.get("items") {
            for (i, x) in a.iter().enumerate() {
                at(items, x, &format!("{path}[{i}]"))?;
            }
        }
    }
    if let Some(o) = v.as_object() {
        let props = schema.get("properties").and_then(Value::as_object);
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for k in req.iter().filter_map(Value::as_str) {
                if !o.contains_key(k) {
                    return Err(format!("{path}: `{k}` is required"));
                }
            }
        }
        let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
        for (k, x) in o {
            match props.and_then(|p| p.get(k)) {
                Some(s) => at(s, x, &format!("`{k}`"))?,
                None if closed => {
                    let known: Vec<&str> = props
                        .map(|p| p.keys().map(String::as_str).collect())
                        .unwrap_or_default();
                    return Err(format!(
                        "{path}: unknown argument `{k}` (known: {})",
                        known.join(", ")
                    ));
                }
                None => {}
            }
        }
    }
    Ok(())
}

/// `oneOf` with a `type` const per branch: pick the branch by the value's
/// `type`, so the error talks about that branch. Such a branch takes only
/// the fields it lists.
fn one_of(branches: &[Value], v: &Value, path: &str) -> Result<(), String> {
    let kinds: Vec<&str> = branches
        .iter()
        .filter_map(|b| b.pointer("/properties/type/const").and_then(Value::as_str))
        .collect();
    if kinds.len() == branches.len() {
        let Some(kind) = v.get("type").and_then(Value::as_str) else {
            return Err(format!("{path}: needs a `type` ({})", kinds.join(", ")));
        };
        return match branches
            .iter()
            .find(|b| b.pointer("/properties/type/const").and_then(Value::as_str) == Some(kind))
        {
            Some(b) => {
                // A branch picked by its `type` is a closed shape: a field
                // it does not have is a typo, not something to drop (#38).
                if let (Some(o), Some(props)) = (
                    v.as_object(),
                    b.get("properties").and_then(Value::as_object),
                ) && let Some(k) = o.keys().find(|k| !props.contains_key(*k))
                {
                    let known: Vec<&str> = props.keys().map(String::as_str).collect();
                    return Err(format!(
                        "{path}: unknown field `{k}` for type {kind:?} (known: {})",
                        known.join(", ")
                    ));
                }
                at(b, v, path)
            }
            None => Err(format!(
                "{path}: unknown type {kind:?} (one of {})",
                kinds.join(", ")
            )),
        };
    }
    let mut first = None;
    for b in branches {
        match at(b, v, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                first.get_or_insert(e);
            }
        }
    }
    Err(first.unwrap_or_else(|| format!("{path}: does not match")))
}

fn article(t: &str) -> String {
    match t {
        "integer" | "object" | "array" => format!("an {t}"),
        "null" => "null".into(),
        _ => format!("a {t}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema(name: &str) -> Value {
        crate::tools::all()
            .into_iter()
            .find(|t| t.name == name)
            .expect("tool")
            .input
    }

    #[test]
    fn unknown_fields_inside_a_target_are_refused() {
        let cap = schema("capture");
        assert!(
            check(
                &cap,
                &json!({"target": {"type": "window", "window_id": "0xAC0820"}})
            )
            .is_ok()
        );
        let e = check(
            &cap,
            &json!({"target": {"type": "window", "window_id": "0xAC0820", "bogus_field": 1}}),
        )
        .expect_err("typo in target");
        assert!(
            e.contains("`bogus_field`") && e.contains("window_id"),
            "{e}"
        );
        assert!(
            check(
                &schema("ocr"),
                &json!({"target": {"type": "screen", "displayid": "x"}})
            )
            .is_err()
        );
    }

    #[test]
    fn bounds_types_and_enums_are_enforced() {
        let lw = schema("list_windows");
        assert!(check(&lw, &json!({})).is_ok());
        let e = check(&lw, &json!({"limit": 0})).expect_err("limit 0");
        assert!(e.contains("`limit`") && e.contains("at least 1"), "{e}");
        assert!(check(&lw, &json!({"limit": "3"})).is_err());
        assert!(check(&lw, &json!({"nope": 1})).is_err());
        let cap = schema("capture");
        assert!(check(&cap, &json!({"target": {"type": "screen"}})).is_ok());
        assert!(
            check(
                &cap,
                &json!({"target": {"type": "screen"}, "format": "bmp"})
            )
            .is_err()
        );
        let e = check(
            &cap,
            &json!({"target": {"type": "region", "x": 0, "y": 0, "w": 0, "h": 5}}),
        )
        .expect_err("w 0");
        assert!(e.contains("`w`"), "{e}");
        assert!(check(&cap, &json!({"target": {"type": "planet"}})).is_err());
        assert!(check(&cap, &json!({})).is_err());
    }

    #[test]
    fn every_documented_example_passes_its_schema() {
        for t in crate::tools::all() {
            let ex = crate::docs::example(t.name).expect("example");
            check(&t.input, &ex).unwrap_or_else(|e| panic!("{}: {e}", t.name));
        }
    }
}
