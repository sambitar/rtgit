use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

const COMMON: &str = include_str!("../schemas/common.schema.json");
const CONFIG: &str = include_str!("../schemas/config.schema.json");
const REGISTRY: &str = include_str!("../schemas/registry.schema.json");
const CONTRACT: &str = include_str!("../schemas/contract.schema.json");
const PROJECT_MAP: &str = include_str!("../schemas/project-map.schema.json");
const ANNOUNCEMENT: &str = include_str!("../schemas/announcement.schema.json");
const RELAY: &str = include_str!("../schemas/relay.schema.json");

#[derive(Debug, Serialize)]
pub struct SchemaReport {
    pub files: usize,
    pub errors: Vec<SchemaError>,
}

#[derive(Debug, Serialize)]
pub struct SchemaError {
    pub file: String,
    pub message: String,
}

pub fn validate(kind: &str, instance: &Value) -> Result<Vec<String>> {
    let schema = flattened(schema_text(kind)?)?;
    let validator = jsonschema::validator_for(&schema)
        .with_context(|| format!("compiling the {kind} schema"))?;
    Ok(validator
        .iter_errors(instance)
        .map(|error| error.to_string())
        .collect())
}

fn schema_text(kind: &str) -> Result<&'static str> {
    match kind {
        "config" => Ok(CONFIG),
        "registry" => Ok(REGISTRY),
        "contract" => Ok(CONTRACT),
        "project-map" => Ok(PROJECT_MAP),
        "announcement" => Ok(ANNOUNCEMENT),
        "relay" => Ok(RELAY),
        other => bail!("unknown schema kind '{other}'"),
    }
}

fn flattened(text: &str) -> Result<Value> {
    let mut schema: Value = serde_json::from_str(text)?;
    let common: Value = serde_json::from_str(COMMON)?;

    let common_defs = common
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let object = schema
        .as_object_mut()
        .context("schema root is not an object")?;
    let defs = object
        .entry("$defs")
        .or_insert_with(|| Value::Object(Default::default()));
    if let Some(defs) = defs.as_object_mut() {
        for (name, definition) in common_defs {
            defs.entry(name).or_insert(definition);
        }
    }

    rewrite_refs(&mut schema);
    Ok(schema)
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get_mut("$ref")
                && let Some(rest) = reference.strip_prefix("common.schema.json#/$defs/")
            {
                *reference = format!("#/$defs/{rest}");
            }
            for child in map.values_mut() {
                rewrite_refs(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

pub fn check_repository(root: &Path) -> Result<SchemaReport> {
    let rtgit = root.join(".rtgit");
    let mut files = 0usize;
    let mut errors = Vec::new();

    for (kind, relative) in [
        ("config", "config.json"),
        ("registry", "registry.json"),
        ("project-map", "project-map.json"),
    ] {
        let path = rtgit.join(relative);
        let display = format!(".rtgit/{relative}");
        if !path.is_file() {
            errors.push(SchemaError {
                file: display,
                message: "file is missing".into(),
            });
            continue;
        }
        files += 1;
        check_file(kind, &path, &display, &mut errors)?;
    }

    let contracts = rtgit.join("contracts");
    if contracts.is_dir() {
        for entry in
            fs::read_dir(&contracts).with_context(|| format!("reading {}", contracts.display()))?
        {
            let path = entry?.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            files += 1;
            let display = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            check_file("contract", &path, &display, &mut errors)?;
        }
    }

    Ok(SchemaReport { files, errors })
}

fn check_file(kind: &str, path: &Path, display: &str, errors: &mut Vec<SchemaError>) -> Result<()> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            errors.push(SchemaError {
                file: display.to_string(),
                message: format!("invalid JSON: {error}"),
            });
            return Ok(());
        }
    };
    for message in validate(kind, &value)? {
        errors.push(SchemaError {
            file: display.to_string(),
            message,
        });
    }
    Ok(())
}
