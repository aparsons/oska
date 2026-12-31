// SPDX-License-Identifier: Apache-2.0
//! A validator of the part of JSON Schema draft 7 that the vendored
//! CycloneDX schemas need for the documents the tests give it. It never
//! passes a rule it does not know: a keyword it does not implement, met
//! while checking a value, is an error of the validator, not a success.

use super::json::Json;
use std::collections::BTreeMap;
use std::path::Path;

/// Keywords that say nothing about which values are valid.
const ANNOTATIONS: [&str; 10] = [
    "$schema",
    "$id",
    "$comment",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "meta:enum",
    "definitions",
];

/// Schema files, by name. A `$ref` names one of them or the current one.
pub(crate) struct Schemas(BTreeMap<String, Json>);

impl Schemas {
    pub(crate) fn load(dir: &Path, names: &[&str]) -> Self {
        let read = |name: &&str| {
            let text = std::fs::read_to_string(dir.join(name)).expect("a schema file");
            (name.to_string(), Json::parse(&text).expect("a JSON schema"))
        };
        Schemas(names.iter().map(read).collect())
    }

    /// What `value` breaks of the schema `name`, one line each. `Err` when
    /// the validator cannot judge it.
    pub(crate) fn validate(&self, name: &str, value: &Json) -> Result<Vec<String>, String> {
        let root = self.0.get(name).ok_or(format!("no schema {name}"))?;
        let mut found = Vec::new();
        self.check(name, root, value, "", &mut found)?;
        Ok(found)
    }

    fn valid(&self, file: &str, schema: &Json, value: &Json) -> Result<bool, String> {
        let mut found = Vec::new();
        self.check(file, schema, value, "", &mut found)?;
        Ok(found.is_empty())
    }

    /// The schema a `$ref` in `file` points to, and the file it is in.
    fn resolve<'a>(
        &'a self,
        file: &'a str,
        target: &'a str,
    ) -> Result<(&'a str, &'a Json), String> {
        let (name, pointer) = target.split_once('#').unwrap_or((target, ""));
        let name = if name.is_empty() { file } else { name };
        let mut schema = self.0.get(name).ok_or(format!("no schema {name}"))?;
        for key in pointer.split('/').filter(|key| !key.is_empty()) {
            schema = schema.get(key).ok_or(format!("no {target} in {file}"))?;
        }
        Ok((name, schema))
    }

    fn check(
        &self,
        file: &str,
        schema: &Json,
        value: &Json,
        at: &str,
        found: &mut Vec<String>,
    ) -> Result<(), String> {
        let Json::Obj(keywords) = schema else {
            return Err(format!("{at}: a schema that is not an object"));
        };
        // Draft 7 ignores the siblings of a `$ref`.
        if let Some(target) = schema.get("$ref").and_then(Json::as_str) {
            let (file, schema) = self.resolve(file, target)?;
            return self.check(file, schema, value, at, found);
        }
        let mut broke = |rule: &str| found.push(format!("{at}: breaks `{rule}`"));
        let mut inner: Vec<(&Json, &Json, String)> = Vec::new();
        for (keyword, rule) in keywords {
            let unknown = || Err(format!("{at}: the validator does not know `{keyword}`"));
            match (keyword.as_str(), rule, value) {
                (k, _, _) if ANNOTATIONS.contains(&k) => {}
                ("type", Json::Str(wanted), _) => {
                    if !has_type(value, wanted) {
                        broke(keyword);
                    }
                }
                ("enum", Json::Arr(allowed), _) => {
                    if !allowed.iter().any(|a| equal(a, value)) {
                        broke(keyword);
                    }
                }
                ("const", _, _) => {
                    if !equal(rule, value) {
                        broke(keyword);
                    }
                }
                ("required", Json::Arr(names), Json::Obj(_)) => {
                    let missing = |n: &Json| n.as_str().is_none_or(|n| value.get(n).is_none());
                    if names.iter().any(missing) {
                        broke(keyword);
                    }
                }
                ("properties", Json::Obj(_), Json::Obj(fields)) => {
                    for (key, field) in fields {
                        if let Some(sub) = rule.get(key) {
                            inner.push((sub, field, format!("{at}/{key}")));
                        }
                    }
                }
                ("additionalProperties", _, Json::Obj(fields)) => {
                    let named = schema.get("properties");
                    for (key, field) in fields {
                        if named.and_then(|p| p.get(key)).is_some() {
                            continue;
                        }
                        match rule {
                            Json::Bool(true) => {}
                            Json::Bool(false) => broke(&format!("{keyword}: {key}")),
                            _ => inner.push((rule, field, format!("{at}/{key}"))),
                        }
                    }
                }
                ("items", Json::Obj(_), Json::Arr(items)) => {
                    for (i, item) in items.iter().enumerate() {
                        inner.push((rule, item, format!("{at}/{i}")));
                    }
                }
                ("uniqueItems", Json::Bool(unique), Json::Arr(items)) => {
                    let repeated = items
                        .iter()
                        .enumerate()
                        .any(|(i, a)| items.iter().skip(i + 1).any(|b| equal(a, b)));
                    if *unique && repeated {
                        broke(keyword);
                    }
                }
                ("minItems" | "maxItems", Json::Num(_), Json::Arr(items)) => {
                    if !within(keyword, rule, items.len() as f64) {
                        broke(keyword);
                    }
                }
                ("minLength" | "maxLength", Json::Num(_), Json::Str(text)) => {
                    if !within(keyword, rule, text.chars().count() as f64) {
                        broke(keyword);
                    }
                }
                ("minimum" | "maximum", Json::Num(_), Json::Num(_)) => {
                    if !value.as_f64().is_some_and(|n| within(keyword, rule, n)) {
                        broke(keyword);
                    }
                }
                ("allOf", Json::Arr(parts), _) => {
                    for part in parts {
                        inner.push((part, value, at.to_string()));
                    }
                }
                ("anyOf" | "oneOf", Json::Arr(parts), _) => {
                    let mut matching = 0;
                    for part in parts {
                        matching += usize::from(self.valid(file, part, value)?);
                    }
                    if matching == 0 || (keyword == "oneOf" && matching > 1) {
                        broke(keyword);
                    }
                }
                ("if", _, _) => {
                    if schema.get("else").is_some() {
                        return Err(format!("{at}: the validator does not know `else`"));
                    }
                    if let Some(then) = schema.get("then") {
                        if self.valid(file, rule, value)? {
                            inner.push((then, value, at.to_string()));
                        }
                    }
                }
                // Read with `if`.
                ("then", _, _) => {}
                // Rules of one kind of value say nothing about another.
                ("required" | "properties" | "additionalProperties", _, v)
                    if !matches!(v, Json::Obj(_)) => {}
                ("items" | "uniqueItems" | "minItems" | "maxItems" | "additionalItems", _, v)
                    if !matches!(v, Json::Arr(_)) => {}
                ("minLength" | "maxLength" | "pattern" | "format", _, v)
                    if !matches!(v, Json::Str(_)) => {}
                ("minimum" | "maximum", _, v) if !matches!(v, Json::Num(_)) => {}
                _ => return unknown(),
            }
        }
        for (schema, value, at) in inner {
            self.check(file, schema, value, &at, found)?;
        }
        Ok(())
    }
}

fn has_type(value: &Json, wanted: &str) -> bool {
    match value {
        Json::Null => wanted == "null",
        Json::Bool(_) => wanted == "boolean",
        Json::Num(_) => {
            wanted == "number"
                || (wanted == "integer" && value.as_f64().is_some_and(|n| n.fract() == 0.0))
        }
        Json::Str(_) => wanted == "string",
        Json::Arr(_) => wanted == "array",
        Json::Obj(_) => wanted == "object",
    }
}

/// Whether `n` is on the right side of the limit `rule` of a `min...` or
/// `max...` keyword.
fn within(keyword: &str, rule: &Json, n: f64) -> bool {
    rule.as_f64().is_some_and(|limit| {
        if keyword.starts_with("min") {
            n >= limit
        } else {
            n <= limit
        }
    })
}

/// JSON equality: the order of an object's keys does not matter.
fn equal(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Num(_), Json::Num(_)) => a.as_f64() == b.as_f64(),
        (Json::Arr(x), Json::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| equal(x, y))
        }
        (Json::Obj(x), Json::Obj(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| b.get(k).is_some_and(|w| equal(v, w)))
        }
        _ => a == b,
    }
}
