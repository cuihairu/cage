//! Editor document / projection / validate / save coverage (split out of web.rs, LAY-029).

use super::*;

#[test]
fn web_serves_editor_document() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    let (status, body) = request(server.port, "GET", "/api/schema", None);
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true);
    assert_eq!(v["project"], "web-demo");
    assert_eq!(v["schema_path"], "schema.yaml");
    assert_eq!(v["profile_names"], serde_json::json!(["client", "server"]));
    // The editor document: canonical serde shape, Map-adjacent keys intact.
    assert_eq!(
        v["schema"]["tables"]["Item"]["fields"]["id"]["type"]["kind"],
        "Int32"
    );
    assert_eq!(
        v["schema"]["tables"]["Item"]["primary_key"],
        serde_json::json!(["id"])
    );

    // Unknown routes are 404 JSON.
    let (status, body) = request(server.port, "GET", "/api/nope", None);
    assert_eq!(status, 404);
    assert_eq!(json(&body)["ok"], false);
}

#[test]
fn web_schema_projection_gates_by_profile() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    // A server-only field on top of the base fixture — the exact shape
    // `filter_by_profile` gates (examples/game-config carries the same
    // pattern as its `internal_note` field).
    fs::write(
        tmp.path().join("schema.yaml"),
        r#"tables:
  Item:
    name: Item
    description: An inventory item
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
      name: { name: name, type: { kind: String } }
      internal_note: { name: internal_note, type: { kind: String }, targets: [server] }
enums: {}
"#,
    )
    .unwrap();
    let server = start_server(tmp.path());

    // No profile → the full document, no projection.
    let (status, body) = request(server.port, "GET", "/api/schema", None);
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert!(v.get("projection").is_none(), "no profile → no projection");

    // client: the projection drops the server-only field, the full
    // document keeps it (hidden stays visibly hidden).
    let (status, body) = request(server.port, "GET", "/api/schema?profile=client", None);
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["projection"]["profile"], "client");
    assert_eq!(
        v["schema"]["tables"]["Item"]["fields"]["internal_note"]["name"], "internal_note",
        "the full document keeps the field"
    );
    assert!(
        v["projection"]["schema"]["tables"]["Item"]["fields"]
            .get("internal_note")
            .is_none(),
        "the client projection drops it"
    );

    // server: the projection keeps the field.
    let (status, body) = request(server.port, "GET", "/api/schema?profile=server", None);
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(
        v["projection"]["schema"]["tables"]["Item"]["fields"]["internal_note"]["targets"],
        serde_json::json!(["server"])
    );

    // Unknown profile → 400 JSON.
    let (status, body) = request(server.port, "GET", "/api/schema?profile=ghost", None);
    assert_eq!(status, 400);
    assert_eq!(json(&body)["ok"], false);
}

#[test]
fn web_serves_editor_page_and_assets() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    // GET / serves the embedded editor page (W3) — the single-page app the
    // browser loads at the server root, same origin as the API (no CORS).
    let (status, body) = request(server.port, "GET", "/", None);
    assert_eq!(status, 200, "editor page must serve at the root");
    assert!(body.contains("Schema 编辑器"), "body: {body}");
    assert_eq!(status, 200);
    assert!(
        body.contains(r#"src="./app.js""#),
        "the page must load its module: {body}"
    );
    assert!(
        body.contains(r#"href="./app.css""#),
        "the page must load its stylesheet: {body}"
    );
    // P1-1: the page carries the three-tier mode switcher (basic/rules/expert).
    assert!(body.contains(r#"id="mode-switch""#), "page: {body}");
    for mode in ["basic", "rules", "expert"] {
        assert!(
            body.contains(&format!(r#"data-mode="{mode}""#)),
            "the mode switcher must offer {mode}: {body}"
        );
    }

    // Assets are embedded and served with the right media types. The entry
    // is an ES module that imports its split parts (LAY-027), so each part
    // must be served at its own path for the browser to load the graph.
    let (status, body) = request(server.port, "GET", "/app.js", None);
    assert_eq!(status, 200, "editor entry module must be served");
    assert!(
        body.contains("/api/schema"),
        "entry must call the API: {body}"
    );
    // Entry wires the split parts together.
    assert!(body.contains("import"), "entry must be a module: {body}");
    assert!(
        body.contains("./forms.js"),
        "entry must import the form renderer: {body}"
    );
    // Planner interface P1: the immediate re-validation toggle lives in the
    // api module (dirty-flag + 700ms debounce).
    let (status, body) = request(server.port, "GET", "/api.js", None);
    assert_eq!(status, 200, "api module must be served");
    assert!(
        body.contains("auto-validate"),
        "the top bar must offer immediate re-validation: {body}"
    );
    assert!(
        body.contains("scheduleAutoValidate"),
        "api module must re-validate on edit: {body}"
    );
    // Planner interface P2: the field template library lives in the forms
    // module (static dictionary, insertion goes through save/validate chain).
    let (status, body) = request(server.port, "GET", "/forms.js", None);
    assert_eq!(status, 200, "forms module must be served");
    assert!(
        body.contains("FIELD_TEMPLATES"),
        "forms module must carry the template library: {body}"
    );
    assert!(
        body.contains("外键引用"),
        "the template library must cover the foreign-key case: {body}"
    );
    // The P1-1 contract module is served (the mode logic is node-testable
    // pure code, shared by the entry and the browser wiring).
    let (status, body) = request(server.port, "GET", "/modes.js", None);
    assert_eq!(status, 200, "modes module must be served");
    assert!(body.contains("applyExpertText"), "modes module: {body}");
    assert!(body.contains("MODES"), "modes module: {body}");
    assert!(
        body.contains("禁三套规则格式"),
        "the one-rule-format contract must be stated: {body}"
    );
    // P1-2: the visual condition builder posts an AST to /api/rule/compile
    // (Rust Core turns it into the one ExpressionRule array) and loads an
    // existing rule back via /api/rule/decompile.
    assert!(
        body.contains("builderRowsToAst"),
        "modes module must expose the AST builder: {body}"
    );
    assert!(
        body.contains("/api/rule/compile"),
        "the builder must compile through the Rust Core: {body}"
    );
    // The entry dispatches on the mode: expert renders the raw document,
    // rules renders the rules view — both edit the same state.doc.
    let (_, body) = request(server.port, "GET", "/app.js", None);
    assert!(body.contains("renderExpertMode"), "entry: {body}");
    assert!(body.contains("setMode"), "entry: {body}");
    // The remaining split parts serve too (constants/state/dom/types).
    for part in ["constants.js", "state.js", "dom.js", "types.js"] {
        let (status, _) = request(server.port, "GET", &format!("/{part}"), None);
        assert_eq!(status, 200, "module {part} must be served");
    }
    // P1-3: the nine built-in rule templates are a served pure module
    // (planTemplate is node-testable); forms.js wires the rules tier to it.
    let (status, body) = request(server.port, "GET", "/rule_templates.js", None);
    assert_eq!(status, 200, "rule templates module must be served");
    assert!(
        body.contains("RULE_TEMPLATES"),
        "rule templates module: {body}"
    );
    assert!(
        body.contains("planTemplate"),
        "rule templates module: {body}"
    );
    assert!(
        body.contains("config reachability") || body.contains("reachability"),
        "the nine templates must include config reachability: {body}"
    );
    let (_, body) = request(server.port, "GET", "/forms.js", None);
    assert!(
        body.contains("renderRuleTemplates"),
        "forms must wire the template library into the rules tier: {body}"
    );
    assert!(
        body.contains("RULE_TEMPLATES"),
        "forms must import the nine templates: {body}"
    );
    // P1-6: the import-draft flow — the page offers the button/modal and
    // the entry posts the data-file path to the inference endpoint.
    let (status, page) = request(server.port, "GET", "/", None);
    assert_eq!(status, 200, "editor page must be served");
    assert!(page.contains("import-btn"), "page: {page}");
    assert!(page.contains("import-modal"), "page: {page}");
    let (_, body) = request(server.port, "GET", "/app.js", None);
    assert!(
        body.contains("/api/import/schema"),
        "the entry must call the import endpoint: {body}"
    );
    assert!(
        body.contains("applyImport"),
        "the entry must apply an imported draft onto state.doc: {body}"
    );

    let (status, body) = request(server.port, "GET", "/app.css", None);
    assert_eq!(status, 200, "editor stylesheet must be served");
    assert!(body.contains("--accent"), "stylesheet sanity: {body}");

    // Unknown static routes stay 404.
    let (status, _) = request(server.port, "GET", "/nope.js", None);
    assert_eq!(status, 404);
}

#[test]
fn web_validate_reports_e1701_and_e1004() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let doc = json(&schema_doc);
    let clean = serde_json::to_string(&doc["schema"]).expect("schema doc string");

    // Unedited document validates cleanly.
    let (status, body) = request(server.port, "POST", "/api/validate", Some(&clean));
    assert_eq!(status, 200);
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0);

    // Unknown FieldType kind → E1701 with the JSON path as the field.
    let bad = clean.replace("Int32", "Quadruple");
    let (_, body) = request(server.port, "POST", "/api/validate", Some(&bad));
    let v = json(&body);
    assert_eq!(v["ok"], false, "body: {body}");
    let d = &v["diagnostics"][0];
    assert_eq!(d["code"], "E1701");
    assert_eq!(d["field"], "tables.Item.fields.id.type.kind");

    // Dangling primary key → the L1 E1004 family, not an editor error.
    let broken = clean.replace(r#"["id"]"#, r#"["ghost"]"#);
    let (_, body) = request(server.port, "POST", "/api/validate", Some(&broken));
    let v = json(&body);
    assert_eq!(v["ok"], false, "body: {body}");
    assert!(
        v["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "E1004" && d["message"].as_str().unwrap().contains("ghost")),
        "diagnostics: {v}"
    );
}

#[test]
fn web_validate_data_prechecks_the_draft_against_the_real_data() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let mut draft = json(&schema_doc)["schema"].clone();

    // The served document prechecks clean against the served data.
    let body = serde_json::to_string(&draft).expect("doc string");
    let (status, body) = request(server.port, "POST", "/api/validate/data", Some(&body));
    assert_eq!(status, 200, "{body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "{body}");
    assert_eq!(v["level"], "semantic", "{body}");
    assert_eq!(v["profile"], "client", "{body}");
    assert_eq!(v["diagnostics"].as_array().unwrap().len(), 0, "{body}");

    // A draft that breaks the data (name holds "Sword") and the structure
    // (a table whose primary key dangles): one merged list, one scope per side.
    draft["tables"]["Item"]["fields"]["name"]["type"] = serde_json::json!({"kind": "Float64"});
    draft["tables"]["Ghost"] = serde_json::json!({
        "name": "Ghost", "description": null,
        "primary_key": ["ghost"], "fields": {}
    });
    let body = serde_json::to_string(&draft).expect("doc string");
    let (_, body) = request(server.port, "POST", "/api/validate/data", Some(&body));
    let v = json(&body);
    assert_eq!(v["ok"], false, "{body}");
    let items = v["diagnostics"].as_array().expect("merged list");
    assert!(
        items.iter().any(|i| i["scope"] == "data"),
        "data-side findings are scoped: {v}"
    );
    let pk: Vec<&serde_json::Value> = items
        .iter()
        .filter(|i| i["code"] == "E1004" && i["message"].as_str().unwrap().contains("Primary key"))
        .collect();
    assert_eq!(pk.len(), 1, "the dangling key reports once: {v}");
    assert_eq!(pk[0]["scope"], "schema", "{v}");

    // An unparseable draft answers with the editor-state parse, scoped.
    let (_, body) = request(server.port, "POST", "/api/validate/data", Some("{not json"));
    let v = json(&body);
    assert_eq!(v["ok"], false, "{body}");
    assert_eq!(v["diagnostics"][0]["code"], "E1701", "{body}");
    assert_eq!(v["diagnostics"][0]["scope"], "schema", "{body}");
}

/// Review P2-5: the editor precheck honors `[validation] required_level`
/// exactly as `cage check` does, so the page cannot report a level the CLI
/// would not run.
#[test]
fn web_validate_data_honors_the_project_validation_policy() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    // Declare the escalating policy in the served project config.
    let toml = fs::read_to_string(tmp.path().join("cage.toml")).unwrap();
    fs::write(
        tmp.path().join("cage.toml"),
        format!("{toml}\n[validation]\nrequired_level = \"gamerule\"\n"),
    )
    .unwrap();
    let server = start_server(tmp.path());

    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let draft = json(&schema_doc)["schema"].clone();
    let body = serde_json::to_string(&draft).expect("doc string");
    let (status, body) = request(server.port, "POST", "/api/validate/data", Some(&body));
    assert_eq!(status, 200, "{body}");
    let v = json(&body);
    // No `?level=` query: the policy raised the effective level past the
    // `semantic` default.
    assert_eq!(v["level"], "gamerule", "{body}");
}

/// Review P2-5: a required plugin absent from `plugins/` fails the editor
/// precheck (E1602), the same verdict `cage check` gives.
#[test]
fn web_validate_data_fails_on_a_missing_required_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let toml = fs::read_to_string(tmp.path().join("cage.toml")).unwrap();
    fs::write(
        tmp.path().join("cage.toml"),
        format!("{toml}\n[validation]\nrequired_plugins = [\"drop_rewards\"]\n"),
    )
    .unwrap();
    let server = start_server(tmp.path());

    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let draft = json(&schema_doc)["schema"].clone();
    let body = serde_json::to_string(&draft).expect("doc string");
    let (status, body) = request(server.port, "POST", "/api/validate/data", Some(&body));
    assert_eq!(status, 200, "{body}");
    let v = json(&body);
    assert_eq!(v["ok"], false, "{body}");
    assert!(
        v["diagnostics"].as_array().unwrap().iter().any(
            |d| d["code"] == "E1602" && d["message"].as_str().unwrap().contains("drop_rewards")
        ),
        "diagnostics: {v}"
    );
}

#[test]
fn web_rename_patches_every_reference_site_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());
    let schema_file = tmp.path().join("schema.yaml");
    let before = fs::read(&schema_file).unwrap();

    // The editor's draft gains a second table that references `Item.name`,
    // with a predicate on it, and a row rule that names the field too —
    // every site the safe rename owns.
    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let mut draft = json(&schema_doc)["schema"].clone();
    draft["tables"]["Item"]["fields"]["id"]["rules"] = serde_json::json!([
        {"name": "r", "assert": "name > 1"}
    ]);
    draft["tables"]["Monster"] = serde_json::json!({
        "name": "Monster",
        "primary_key": ["id"],
        "fields": {
            "id": {"name": "id", "type": {"kind": "Int32"}},
            "loot": {"name": "loot", "type": {"kind": "Int32"},
                     "reference": {"table": "Item", "field": "name",
                                   "predicate": {"name": "p", "assert": "name > 0"}}}
        }
    });
    let body = serde_json::to_string(&serde_json::json!({
        "schema": draft,
        "target": {"kind": "field", "table": "Item", "field": "name"},
        "new_name": "label"
    }))
    .expect("request body");
    let (status, body) = request(server.port, "POST", "/api/schema/rename", Some(&body));
    assert_eq!(status, 200, "{body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "{body}");
    assert_eq!(v["notes"].as_array().unwrap().len(), 0, "{body}");

    // Every site the report names is actually patched in the returned document.
    let out = &v["schema"]["tables"]["Item"]["fields"];
    assert!(out.get("name").is_none(), "{body}");
    assert_eq!(out["label"]["name"], "label", "{body}");
    assert_eq!(
        v["schema"]["tables"]["Item"]["fields"]["id"]["rules"][0]["assert"], "label > 1",
        "{body}"
    );
    let reference = &v["schema"]["tables"]["Monster"]["fields"]["loot"]["reference"];
    assert_eq!(reference["field"], "label", "{body}");
    assert_eq!(reference["predicate"]["assert"], "label > 0", "{body}");
    let kinds: Vec<&str> = v["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect();
    for expected in ["field_key", "field_name", "rule_assert", "reference_field"] {
        assert!(kinds.contains(&expected), "{body}");
    }

    // The rename is a document edit: nothing reaches the disk.
    assert_eq!(
        fs::read(&schema_file).unwrap(),
        before,
        "rename writes nothing"
    );

    // A collision refuses.
    let collision = serde_json::to_string(&serde_json::json!({
        "schema": draft,
        "target": {"kind": "field", "table": "Item", "field": "name"},
        "new_name": "id"
    }))
    .expect("request body");
    let (status, body) = request(server.port, "POST", "/api/schema/rename", Some(&collision));
    assert_eq!(status, 400, "{body}");
    assert!(
        json(&body)["error"]
            .as_str()
            .unwrap()
            .contains("already exists"),
        "{body}"
    );
}

#[test]
fn web_save_writes_canonical_yaml_that_builds_and_reloads() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let before = fs::read_to_string(tmp.path().join("schema.yaml")).unwrap();
    let server = start_server(tmp.path());

    // Edit the document: add an optional rank field, drop a description.
    let (_, schema_doc) = request(server.port, "GET", "/api/schema", None);
    let mut doc = json(&schema_doc);
    doc["schema"]["tables"]["Item"]["fields"]["rank"] =
        serde_json::json!({"name": "rank", "type": {"kind": "UInt8"}});
    let edited = serde_json::to_string(&doc["schema"]).expect("edited doc string");

    // Save → canonical YAML written to the configured single schema file.
    let (status, body) = request(server.port, "POST", "/api/schema", Some(&edited));
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert!(v["save_target"].as_str().unwrap().ends_with("schema.yaml"));
    assert!(v["bytes"].as_u64().unwrap() > 0);

    let saved = fs::read_to_string(tmp.path().join("schema.yaml")).unwrap();
    assert_ne!(saved, before, "the file must have been rewritten");

    // The saved file is canonical YAML: parses back and re-renders byte-identically.
    let parsed = cage_core::edit::from_canonical_yaml(&saved).expect("canonical yaml parses");
    assert_eq!(
        cage_core::edit::to_canonical_yaml(&parsed),
        saved,
        "save-back must be a fixed point"
    );
    assert!(parsed
        .get_table("Item")
        .unwrap()
        .fields
        .contains_key("rank"));
    assert!(parsed.get_table("Item").unwrap().fields.contains_key("id"));

    // The saved schema is what the real build path reads: check passes.
    let out = run_cage(&["check", tmp.path().to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // And GET /api/schema now serves the saved document (reloaded per request).
    let (_, body) = request(server.port, "GET", "/api/schema", None);
    assert_eq!(
        json(&body)["schema"]["tables"]["Item"]["fields"]["rank"]["type"]["kind"],
        "UInt8"
    );
}

#[test]
fn web_save_refuses_directory_schema_path() {
    let tmp = tempfile::tempdir().unwrap();
    write_dir_project(tmp.path());
    let server = start_server(tmp.path());
    let original_fragment = fs::read_to_string(tmp.path().join("schemas/monster.yaml")).unwrap();

    // Minimal valid editor document — but targeted at a multi-file project.
    let doc = serde_json::json!({
        "tables": {"A": {"name": "A", "primary_key": ["id"],
                          "fields": {"id": {"name": "id", "type": {"kind": "Int32"}}}}},
        "enums": {}
    });
    let body = serde_json::to_string(&doc).unwrap();
    let (status, resp) = request(server.port, "POST", "/api/schema", Some(&body));
    assert_eq!(status, 409, "body: {resp}");
    assert!(
        json(&resp)["error"].as_str().unwrap().contains("directory"),
        "response: {resp}"
    );

    // The directory project is untouched.
    assert_eq!(
        fs::read_to_string(tmp.path().join("schemas/monster.yaml")).unwrap(),
        original_fragment
    );
    // ... and so is the served document (still the merged directory schema).
    let (_, resp) = request(server.port, "GET", "/api/schema", None);
    assert!(json(&resp)["schema"]["tables"].get("Monster").is_some());
}

/// Directory-schema project with two fragments and data, for the save
/// envelope end-to-end test (multi-file incremental save over real HTTP).
const MULTI_TOML: &str = r#"output_dir = "build"
schema_path = "schemas"

[source_roots]
main = "config"

[project]
name = "multi-file"

[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/json"
file_template = "{table}.json"
"#;

fn write_multi_file_project(root: &Path) {
    fs::write(root.join("cage.toml"), MULTI_TOML).unwrap();
    fs::create_dir_all(root.join("schemas")).unwrap();
    fs::write(
        root.join("schemas/monster.yaml"),
        r#"tables:
  Monster:
    name: Monster
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
enums: {}
"#,
    )
    .unwrap();
    fs::write(
        root.join("schemas/item.yaml"),
        r#"tables:
  Item:
    name: Item
    primary_key: [id]
    fields:
      id: { name: id, type: { kind: Int32 }, required: true }
enums: {}
"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(
        root.join("config/monster.json"),
        r#"{"Monster": [{"id": 1}]}"#,
    )
    .unwrap();
    fs::write(root.join("config/item.json"), r#"{"Item": [{"id": 1}]}"#).unwrap();
}

#[test]
fn web_save_envelope_over_http_incremental() {
    let tmp = tempfile::tempdir().unwrap();
    write_multi_file_project(tmp.path());
    let server = start_server(tmp.path());
    let item_before = fs::read_to_string(tmp.path().join("schemas/item.yaml")).unwrap();

    // Load the merged schema + per-source-file index.
    let (status, body) = request(server.port, "GET", "/api/schema", None);
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    let sources = v["sources"].clone();
    assert_eq!(sources["files"].as_array().unwrap().len(), 2);
    let mut doc = v["schema"].clone();

    // Edit only the Monster fragment (add an `hp` field).
    doc["tables"]["Monster"]["fields"]["hp"] =
        serde_json::json!({"name": "hp", "type": {"kind": "Int32"}});
    let envelope = serde_json::json!({"schema": doc, "sources": sources});
    let payload = serde_json::to_string(&envelope).unwrap();

    let (status, body) = request(server.port, "POST", "/api/schema", Some(&payload));
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert_eq!(
        v["written"],
        serde_json::json!(["schemas/monster.yaml"]),
        "only the changed fragment is rewritten: {body}"
    );
    assert_eq!(v["unchanged"], 1);

    // The edited fragment carries the new field; the untouched one is
    // byte-identical (comments/format preserved by not being rewritten).
    let monster = fs::read_to_string(tmp.path().join("schemas/monster.yaml")).unwrap();
    assert!(monster.contains("hp:"), "{monster}");
    assert_eq!(
        fs::read_to_string(tmp.path().join("schemas/item.yaml")).unwrap(),
        item_before,
        "untouched fragment must stay byte-identical"
    );
    // Atomic writes leave no temp litter.
    let litter = fs::read_dir(tmp.path().join("schemas"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .count();
    assert_eq!(litter, 0, "no leftover temp files");

    // The saved schema is what the real build path reads: check passes.
    let out = run_cage(&["check", tmp.path().to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Re-saving with the now-stale index conflicts (409) and writes nothing.
    let stale = serde_json::json!({"schema": doc, "sources": sources});
    let (status, body) = request(
        server.port,
        "POST",
        "/api/schema",
        Some(&serde_json::to_string(&stale).unwrap()),
    );
    assert_eq!(status, 409, "body: {body}");
    assert!(
        json(&body)["error"].as_str().unwrap().contains("conflict"),
        "body: {body}"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("schemas/monster.yaml")).unwrap(),
        monster,
        "a refused save must not rewrite the fragment"
    );
}

/// Registry-schema project (R2): the schema is owned by a published entry,
/// so the editor must refuse to save over it.
const REG_TOML: &str = r#"schema_path = "registry:common"

[project]
name = "reg-schema"

[source_roots]
main = "registry:common"

[registry]
path = "../reg"

[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/json"
file_template = "{table}.json"
"#;

#[test]
fn web_save_refuses_registry_schema_path() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("cage.toml"), REG_TOML).unwrap();
    let server = start_server(tmp.path());

    // GET resolves the schema through the registry — here the registry has
    // no such package, and the E1802 surfaces as an error payload.
    let (status, resp) = request(server.port, "GET", "/api/schema", None);
    assert_eq!(status, 200, "body: {resp}");
    assert_eq!(json(&resp)["ok"], false, "body: {resp}");
    assert!(
        json(&resp)["error"].as_str().unwrap().contains("E1802"),
        "response: {resp}"
    );

    // POST is refused outright: an entry schema is published, not edited.
    let doc = serde_json::json!({
        "tables": {"A": {"name": "A", "primary_key": ["id"],
                          "fields": {"id": {"name": "id", "type": {"kind": "Int32"}}}}},
        "enums": {}
    });
    let body = serde_json::to_string(&doc).unwrap();
    let (status, resp) = request(server.port, "POST", "/api/schema", Some(&body));
    assert_eq!(status, 409, "body: {resp}");
    let v = json(&resp);
    assert_eq!(v["ok"], false, "body: {resp}");
    assert_eq!(v["save_target"], "registry:common", "body: {resp}");
    assert!(
        v["error"].as_str().unwrap().contains("published"),
        "response: {resp}"
    );
    // And the refusal wrote nothing into the project.
    assert!(!tmp.path().join("schema.yaml").exists());
}

#[test]
fn web_serves_empty_schema_when_config_names_none() {
    let tmp = tempfile::tempdir().unwrap();
    // No schema_path at all: the editor starts on an empty schema and the
    // save lands in schema.yaml with a wiring note.
    fs::write(
        tmp.path().join("cage.toml"),
        r#"[project]
name = "blank"

[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/json"
file_template = "{table}.json"
"#,
    )
    .unwrap();
    let server = start_server(tmp.path());

    let (_, body) = request(server.port, "GET", "/api/schema", None);
    let v = json(&body);
    assert_eq!(v["ok"], true);
    assert!(v["schema"]
        .get("tables")
        .unwrap()
        .as_object()
        .unwrap()
        .is_empty());

    let doc = serde_json::json!({
        "tables": {"T": {"name": "T", "primary_key": ["id"], "fields": {}}},
        "enums": {}
    });
    let body = serde_json::to_string(&doc).unwrap();
    let (status, resp) = request(server.port, "POST", "/api/schema", Some(&body));
    assert_eq!(status, 200, "body: {resp}");
    let v = json(&resp);
    assert_eq!(v["ok"], true);
    assert!(
        v["note"].as_str().unwrap().contains("schema_path"),
        "resp: {resp}"
    );
    assert!(
        tmp.path().join("schema.yaml").is_file(),
        "default save target must be schema.yaml"
    );
}

#[test]
fn web_compiles_a_visual_condition_into_rules_and_reads_it_back() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    // The builder posts a two-row And: Rust Core compiles it down to the
    // one ExpressionRule array the Schema carries (one rule per item).
    let ast = serde_json::json!({
        "kind": "And",
        "items": [
            { "kind": "Compare", "field": "price", "op": ">=", "rhs": { "kind": "Literal", "value": 10 } },
            { "kind": "Compare", "field": "price", "op": "<=", "rhs": { "kind": "Field", "name": "cap" } }
        ]
    });
    let (status, body) = request(
        server.port,
        "POST",
        "/api/rule/compile",
        Some(
            &serde_json::json!({
                "ast": ast,
                "meta": { "name": "price_band", "message": null, "warning_only": false }
            })
            .to_string(),
        ),
    );
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert_eq!(v["rules"].as_array().unwrap().len(), 2, "body: {body}");
    assert_eq!(v["rules"][0]["name"], "price_band");
    assert_eq!(v["rules"][0]["assert"], "price >= 10");
    assert_eq!(v["rules"][1]["name"], "price_band_2");
    assert_eq!(v["rules"][1]["assert"], "price <= cap");

    // Decompile reads one compiled rule back into the builder's rows.
    let (status, body) = request(
        server.port,
        "POST",
        "/api/rule/decompile",
        Some(&serde_json::json!({ "rule": v["rules"][1] }).to_string()),
    );
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert_eq!(v["ast"]["kind"], "Compare");
    assert_eq!(v["ast"]["field"], "price");
    assert_eq!(v["ast"]["op"], "<=");
    assert_eq!(v["ast"]["rhs"]["kind"], "Field");
    assert_eq!(v["ast"]["rhs"]["name"], "cap");

    // Anything the expression engine cannot render is refused with a
    // boundary notice — never silently written into the Schema.
    let (status, body) = request(
        server.port,
        "POST",
        "/api/rule/compile",
        Some(
            &serde_json::json!({
                "ast": { "kind": "Compare", "field": "note", "op": "==",
                        "rhs": { "kind": "Literal", "value": "say \"hi\" and 'bye'" } },
                "meta": { "name": "note_eq", "message": null, "warning_only": false }
            })
            .to_string(),
        ),
    );
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], false, "body: {body}");
    assert_eq!(v["unsupported"], true, "body: {body}");
    assert!(!v["error"].as_str().unwrap().is_empty(), "body: {body}");
}

#[test]
fn web_tries_a_rules_human_layer_examples_over_http() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    let server = start_server(tmp.path());

    // P1-4: the editor POSTs the rule (with its positive/negative examples) and gets back one
    // verdict per example, computed by the same engine as the main chain.
    let (status, body) = request(
        server.port,
        "POST",
        "/api/rule/examples",
        Some(
            &serde_json::json!({
                "rule": {
                    "name": "price_cap",
                    "assert": "price <= cap",
                    "title": "价格上限",
                    "description": "价格不得超过同行的 cap",
                    "examples": [
                        { "row": { "price": 10, "cap": 20 }, "expected": "pass" },
                        { "row": { "price": 30, "cap": 20 }, "expected": "violate" },
                        { "row": { "price": 30, "cap": 20 }, "expected": "pass" }
                    ]
                }
            })
            .to_string(),
        ),
    );
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    let checks = v["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 3, "body: {body}");
    assert_eq!(checks[0]["actual"], "pass");
    assert!(checks[0]["ok"].as_bool().unwrap());
    assert_eq!(checks[1]["actual"], "violate");
    assert!(checks[1]["ok"].as_bool().unwrap());
    assert!(
        !checks[2]["ok"].as_bool().unwrap(),
        "mismatch must be flagged"
    );
}

#[test]
fn web_infers_a_schema_draft_from_an_imported_data_file() {
    let tmp = tempfile::tempdir().unwrap();
    write_project(tmp.path());
    // P1-6: a CSV data file in the project, imported through the real HTTP
    // route and parsed by the same adapter the build pipeline uses.
    fs::create_dir_all(tmp.path().join("data")).unwrap();
    fs::write(
        tmp.path().join("data/Monster.csv"),
        "id,level,kind\n1,3,weapon\n2,7,armor\n3,5,weapon\n",
    )
    .unwrap();
    let server = start_server(tmp.path());

    let (status, body) = request(
        server.port,
        "POST",
        "/api/import/schema",
        Some(r#"{"path": "data/Monster.csv"}"#),
    );
    assert_eq!(status, 200, "body: {body}");
    let v = json(&body);
    assert_eq!(v["ok"], true, "body: {body}");
    assert_eq!(v["tables"], serde_json::json!(["Monster"]), "body: {body}");
    let fields = &v["schema"]["tables"]["Monster"]["fields"];
    assert_eq!(fields["id"]["type"]["kind"], "UInt32", "body: {body}");
    assert_eq!(
        fields["kind"]["enum_values"],
        serde_json::json!(["weapon", "armor"]),
        "body: {body}"
    );
    assert_eq!(
        v["schema"]["tables"]["Monster"]["primary_key"],
        serde_json::json!(["id"]),
        "body: {body}"
    );
    assert!(
        v["warnings"].as_array().is_some_and(|w| !w.is_empty()),
        "an enum promotion must be reported: {body}"
    );
}
