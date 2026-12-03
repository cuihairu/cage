//! JSON shaping helpers: the schema / config / diagnostic views an MCP
//! tool returns (split out of mcp.rs, LAY-026).

use cage_core::diagnostics::Diagnostic;
use cage_core::error::codes::{editor, registry, remote};
use cage_core::error_title;
use cage_core::manifest::ProjectConfig;
use cage_core::schema::{FieldSchema, ReferenceSchema, Schema, TableSchema};
use cage_core::{
    build, gamerule, internal, parse, ref_codes, schema_codes, semantic, table, type_val,
    value_codes,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

// ---- JSON shaping helpers ----

pub(crate) fn render(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

pub(crate) fn resolve_root(path: &str) -> Result<PathBuf, String> {
    let root = PathBuf::from(path);
    if !root.is_dir() {
        return Err(format!(
            "directory not found: {} (path must be the project root containing cage.toml)",
            root.display()
        ));
    }
    Ok(root)
}

pub(crate) fn find_config_file(root: &Path) -> Result<String, String> {
    for name in ["cage.toml", "cage.yaml", "cage.yml", "cage.json"] {
        if root.join(name).is_file() {
            return Ok(name.to_string());
        }
    }
    Err(format!(
        "no cage.toml / cage.yaml / cage.yml / cage.json under {}",
        root.display()
    ))
}

pub(crate) fn section_key(section: &str) -> String {
    // Normalize common aliases (schema-draft style spellings are also accepted)
    match section {
        "sources" | "source" => "source_roots".to_string(),
        "deps" => "dependencies".to_string(),
        "output-dir" => "output_dir".to_string(),
        "schema-path" => "schema_path".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn config_json(root: &Path, config_file: &str, config: &ProjectConfig) -> Value {
    let profiles: serde_json::Map<String, Value> = config
        .profiles
        .iter()
        .map(|(name, p)| {
            (
                name.clone(),
                json!({
                    "name": p.name,
                    "description": p.description,
                    "targets": p.targets.iter().map(|t| json!({
                        "format": t.format,
                        "output_dir": t.output_dir,
                        "options": t.options,
                    })).collect::<Vec<_>>(),
                }),
            )
        })
        .collect();
    let source_roots: Vec<Value> = config
        .source_roots
        .iter()
        .map(|(name, root)| {
            json!({
                "name": name,
                "path": root,
                "kind": source_root_kind(root),
            })
        })
        .collect();
    json!({
        "path": root.display().to_string(),
        "config_file": config_file,
        "project": {
            "name": config.project.name,
            "version": config.project.version,
        },
        "output_dir": config.output_dir.as_deref().unwrap_or("build"),
        "schema_path": config.schema_path,
        "source_roots": source_roots,
        "profiles": Value::Object(profiles),
        "dependencies": config.dependencies,
        "registry": config.registry.as_ref().map(|r| json!({
            "path": r.path,
            "auth_env": r.auth_env,
        })),
        "remote": config.remote.iter().map(|(name, r)| json!({
            "name": name,
            "dsn_env": r.dsn_env,
            "credential_env": r.credential_env,
            "queries": r.queries,
        })).collect::<Vec<_>>(),
        "warnings_as_errors": config.warnings_as_errors,
        "precedence": precedence_chain(),
    })
}

/// The config resolution precedence chain -- the static part of `explain_config`,
/// matching the convention in the docs (discovery order -> level -> profile -> environment -> source merge -> output).
pub(crate) fn precedence_chain() -> Vec<Value> {
    [
        ("config_discovery", "Config file discovery order",
         "In the same directory, cage.toml > cage.yaml > cage.yml > cage.json; the first hit wins, the rest are ignored."),
        ("validation_level", "Validation level",
         "--level parse|schema|type|value|table|reference|semantic|gamerule, default semantic; every lower level runs as well."),
        ("profile", "Profile selection",
         "--profile client|server|... (default client). Table/field targets decide visibility under that profile; empty targets = visible everywhere."),
        ("environment", "Environment overrides",
         "--env <declared env>. Table-level env_overrides keys must be declared environment names (undeclared ones are rejected); an override replaces the whole field constraint, and the type is never changed by an environment."),
        ("field_constraints", "Field constraint resolution",
         "Base schema constraints <- env overrides (required/min/max/min_length/max_length/pattern/enum_values...). Without --env the base constraints apply, and env structure problems are linted as warnings, not errors."),
        ("source_merge", "Source merge order",
         "source_roots load in the order written in cage.toml; for same-named tables the later root wins; table names come from the file name (CSV/JSON) or the root key (YAML)."),
        ("output", "Artifact output",
         "--output-dir or cage.toml output_dir (default build); profile.targets decide which formats are generated into which subdirectory."),
        ("incremental", "Incremental build",
         "cage build --incremental has three layers: whole-fingerprint hit skips everything -> table hashes + dependency-graph propagation -> target fingerprint propagation; determinism guarantees incremental and full builds are byte-identical."),
    ]
        .iter()
        .enumerate()
        .map(|(i, (key, what, rule))| {
            json!({"step": i + 1, "key": key, "what": what, "rule": rule})
        })
        .collect()
}

pub(crate) fn source_root_kind(root: &str) -> &'static str {
    if root.starts_with("registry:") {
        "registry"
    } else if root.starts_with("mysql:") || root.starts_with("pg:") {
        "database"
    } else if root.starts_with("gsheet:") {
        "sheets"
    } else if crate::remote::is_remote_root(root) {
        "http"
    } else {
        "local"
    }
}

pub(crate) fn table_names(schema: &Schema) -> String {
    schema.tables.keys().cloned().collect::<Vec<_>>().join(", ")
}

pub(crate) fn table_json(t: &TableSchema, data: Option<&cage_core::value::Table>) -> Value {
    let references: Vec<Value> = t
        .fields
        .values()
        .filter_map(|f| f.reference.as_ref().map(|r| field_reference_json(f, r)))
        .collect();
    json!({
        "name": t.name,
        "description": t.description,
        "primary_key": t.primary_key,
        "field_count": t.fields.len(),
        "fields": t.fields.keys().collect::<Vec<_>>(),
        "row_count": data.map_or(0, |d| d.rows.len()),
        "targets": t.targets,
        "env_overrides": t.env_overrides.keys().collect::<Vec<_>>(),
        "unique_constraints": t.unique_constraints.iter().map(|u| u.name.clone()).collect::<Vec<_>>(),
        "references": references,
    })
}

pub(crate) fn field_json(f: &FieldSchema) -> Value {
    json!({
        "name": f.name,
        "type": serde_json::to_value(&f.field_type).unwrap_or(Value::Null),
        "description": f.description,
        "required": f.required,
        "default": f.default,
        "min": f.min,
        "max": f.max,
        "min_length": f.min_length,
        "max_length": f.max_length,
        "pattern": f.pattern,
        "enum_values": f.enum_values,
        "reference": f.reference.as_ref().map(reference_json),
        "targets": f.targets,
    })
}

pub(crate) fn reference_json(r: &ReferenceSchema) -> Value {
    json!({
        "table": r.table,
        "field": r.field,
        "cardinality": r.cardinality,
    })
}

pub(crate) fn field_reference_json(f: &FieldSchema, r: &ReferenceSchema) -> Value {
    let mut v = reference_json(r);
    if let Value::Object(map) = &mut v {
        map.insert("field_name".to_string(), json!(f.name));
    }
    v
}

/// Diagnostic -> structured JSON: error code, title, severity, location
/// (`file:line`, or `file:row N[:col]` when the text source has no line
/// number), table/field/value, message (reason) and suggestion.
/// The suggestion prefers the diagnostic's own hint; without a hint it falls
/// back to an actionable line per error-code family.
pub(crate) fn diag_json(d: &Diagnostic) -> Value {
    let loc = d.location.as_ref();
    json!({
        "code": d.code,
        "title": error_title(&d.code),
        "severity": d.severity.as_str().to_lowercase(),
        "file": d.source,
        "where": location_string(d),
        "line": loc.and_then(|l| l.line),
        "sheet": loc.and_then(|l| l.sheet.clone()),
        "row": loc.and_then(|l| l.row),
        "column": loc.and_then(|l| l.column.clone()),
        "table": d.table,
        "field": d.field,
        "value": d.value,
        "message": d.message,
        "suggestion": d.hint.clone().or_else(|| suggestion_for(d)),
    })
}

/// Composite location string: `file:line` (text sources) or `file:row N[:col]` / `file[sheet]:row N`
/// -- cage locates sources primarily by row/column; a text line number appears only when recorded.
pub(crate) fn location_string(d: &Diagnostic) -> String {
    use std::fmt::Write as _;
    let loc = d.location.as_ref();
    let mut s = d.source.clone();
    if let Some(l) = loc {
        if let Some(sheet) = &l.sheet {
            let _ = write!(s, "[{sheet}]");
        }
        if let Some(line) = l.line {
            let _ = write!(s, ":{line}");
        } else if let Some(row) = l.row {
            let _ = write!(s, ":row {row}");
            if let Some(col) = &l.column {
                let _ = write!(s, ":{col}");
            }
        } else if let Some(col) = &l.column {
            let _ = write!(s, ":{col}");
        }
    }
    s
}

/// Fallback suggestions per error-code family (when the diagnostic carries no hint). Goal: after
/// reading one, the AI knows which file and which line the user must fix.
pub(crate) fn suggestion_for(d: &Diagnostic) -> Option<String> {
    let s: &str = match d.code.as_str() {
        // L0 parse
        parse::E0001 => "Source file syntax error: fix the file itself at the location the message points to (YAML/JSON indentation, CSV column count).",
        parse::E0002 => "File unexpectedly truncated: restore or complete the file.",
        parse::E0003 => "Encoding problem: convert the file to UTF-8.",
        parse::E0004 => "Invalid structure: the YAML mapping/array shape does not match what was expected; fix it per the message.",
        // L1 schema: missing field / extra field
        schema_codes::E1001 => "Missing field: add the field (or column) to the data, or give the field a default in the schema; if the field may be absent, set required to false.",
        schema_codes::E1002 => "Extra field: the schema does not define it -- remove the column/key from the data source, or add the definition to the schema.",
        schema_codes::E1003 => "Field defined twice in the schema: delete the duplicate entry.",
        schema_codes::E1004 => "Invalid schema definition: check that the referenced enum/rule/predicate exists and that field names are spelled correctly.",
        schema_codes::E1005 => "Schema file missing or unreadable: make sure schema_path points to an existing file/directory.",
        // L2 type: type mismatch
        type_val::E1101 => "Type mismatch: change the field's kind in the schema to the actual data type (integers in CSV are declared as Int32/Int64, not UInt), or change the data to the declared type.",
        type_val::E1102 => "Cannot convert to the target type: change the kind or the data; mixed boolean/text cells in Excel are the most common cause.",
        type_val::E1103 => "Numeric overflow: switch to a wider type (Int32->Int64) or tighten the data range.",
        type_val::E1104 => "Invalid enum variant: add the value to the schema's enum definition, or change the data.",
        // L3 value constraints
        value_codes::E1201 => "Out of range: bring the value back inside the schema's min/max, or relax the constraint as needed.",
        value_codes::E1202 => "String length out of bounds: adjust the data length or min_length/max_length.",
        value_codes::E1203 => "Does not match the pattern: change the data or adjust the pattern.",
        value_codes::E1204 => "Value not in the enum: add it to enum_values or change the data.",
        value_codes::E1205 => "Array length out of bounds: add/remove elements or adjust min_items/max_items.",
        // L4 table-level
        table::E1301 => "Duplicate primary key: change or remove the duplicate rows; the primary key is defined by the schema's primary_key.",
        table::E1302 => "Unique constraint conflict: adjust the data or unique_constraints.",
        table::E1303 => "Referenced row is missing: add the target row, or change the reference value to an existing id.",
        table::E1304 => "Row order violates order_by: sort the data by the declared fields.",
        table::E1305 => "Table is empty but requires data: add data or relax the constraint.",
        // L5 references
        ref_codes::E1401 => "Reference target does not exist: make sure the referenced table/row exists. Table names follow the source file name (Item.csv -> table Item) or the YAML root key.",
        ref_codes::E1402 => "Reference to a deleted entity: point it at a valid target.",
        ref_codes::E1403 => "Circular reference: break the cycle (A->B->A).",
        ref_codes::E1404 => "Cardinality mismatch: one/optional need a single value (use optional when it can be empty), many needs an array.",
        ref_codes::E1410 => "Referenced object fails the predicate: check the fields and expression used by reference.predicate.",
        ref_codes::E1411 => "Referenced object's field violates a constraint: fix that field in the target row.",
        // L6 semantic
        semantic::E1501 => "Assert expression evaluated to false: adjust the data or the assert expression; add warning_only to downgrade it to a warning.",
        semantic::E1502 => "Cross-field constraint violated: fix the relevant fields per the message.",
        semantic::E1503 => "Expression evaluation error (e.g. division by zero): change the data or the expression.",
        // L7 game rules
        gamerule::E1601 => "Custom validator reported an error: see the specific reason the validator gave in the message.",
        gamerule::E1602 => "Validator not found: check the plugin name and the registry.",
        gamerule::E1603 => "Validator execution failed (panic/timeout): look at the validator implementation.",
        gamerule::E1604 => "Skill references an item of a disallowed category: change the item to an allowed category, or widen allowed_categories.",
        gamerule::E1605 => "Cross-table reference forms a cycle: break the cycle (A->B->A) or remove the reference.",
        // editor exchange
        editor::E1701 => "Invalid editor exchange format: check that the JSON/YAML parses into a Schema.",
        // registry
        registry::E1801 => "Registry publish conflict: pick a different version and publish again.",
        registry::E1802 => "Failed to resolve a registry reference: make sure the package/version exists; registry:<package>[@version] in source_roots needs the [registry] path and a version pin in [dependencies].",
        registry::E1803 => "Registry entry checksum verification failed: the bundle may have been tampered with; re-export/re-import.",
        // remote sources
        remote::E1901 => "Failed to fetch a remote source: check the network/URL/timeout; tolerable when a cache exists (E1906).",
        remote::E1902 => "Remote source authentication failed (401/403): check the credentials.",
        remote::E1903 => "Invalid remote source response shape: make sure the first row is a header and a row set is returned.",
        remote::E1904 => "Remote source credentials missing: set the environment variables named by dsn_env/credential_env in [remote].",
        remote::E1905 => "Invalid remote source query: only a single SELECT or a declared named query is allowed.",
        remote::E1906 => "Remote source unreachable but a cached copy was returned: use --no-cache to force a network fetch, or keep the default to tolerate offline mode.",
        // build/generate
        build::E9001 => "Target generator does not exist: check the spelling of format in profile.targets.",
        build::E9002 => "Target generation failed: when a template variable is missing, make sure every variable the template references exists in the schema/data; see the template location in the message.",
        build::E9003 => "Non-deterministic build: the build inputs contain randomness (timestamps/random iteration order).",
        build::E9004 => "Manifest generation failed: see the message.",
        build::E9005 => "Profile does not exist: see the profiles section of explain_config for the available names.",
        build::E9006 => "Field visibility conflict: the profile's targets filter removed a structurally required field -- adjust the table/field targets.",
        // internal
        internal::E9901 => "Internal invariant broken: this may be a cage bug; please file an issue with a reproduction.",
        internal::E9902 => "I/O error reading a source file: check the file permissions and path.",
        internal::E9903 => "Configuration error: a CLI argument or file is missing; fix it per the message.",
        internal::E9904 => "Plugin failed to load: check the plugin path and format.",
        _ => return None,
    };
    Some(s.to_string())
}

/// Load failures (missing path / broken config / undeclared environment) also go through JSON, with a
/// suggestion the AI can relay directly. Undeclared environment is the most common case and gets a dedicated fix.
pub(crate) fn load_error_json(err: &str, path: &str) -> Value {
    let suggestion = if err.starts_with("unknown environment")
        || err.contains("declares no environments")
    {
        Some("Environment not declared: declare it in a table's env_overrides (env_overrides.<env>: {<field>: {...}} in schemas/<table>.yaml), or use a declared environment name; list_envs shows every declared environment.".to_string())
    } else if err.starts_with("invalid env_overrides") {
        Some("Invalid env_overrides structure: environment overrides only accept constraint keys (required/min/max/min_length/max_length/pattern/enum_values...); they cannot change the type.".to_string())
    } else if err.contains("path not found")
        || err.contains("no such file")
        || err.starts_with("directory not found")
    {
        Some("Path does not exist: check source_roots / schema_path / the project root (path must be the directory containing cage.toml).".to_string())
    } else {
        None
    };
    json!({
        "ok": false,
        "error": {
            "kind": "config",
            "code": null,
            "message": err,
            "suggestion": suggestion,
            "path": path,
        },
    })
}

// ---- tests ----
