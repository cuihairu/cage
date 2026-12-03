//! Process-level coverage of the remote Configuration Registry (R3,
//! read-only): `[registry] path = "http://127.0.0.1:<port>"` resolves
//! `registry:<pkg>[@<ver>]` over HTTP — source roots AND schema_path —
//! through the project-local cache, keeping every R2 pin rule; downloads
//! are hash-gated (tamper → E1803), dead/unknown roots are E1802, and
//! publish/list stay local-only (usage refusals). A warm cache that
//! re-verifies clean resolves with the server already down (offline reuse).

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn run_cage(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cage"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_code(out: &std::process::Output, want: i32, what: &str) {
    assert_eq!(
        out.status.code(),
        Some(want),
        "{what}: expected exit {want}\nstdout:\n{}\nstderr:\n{}",
        stdout(out),
        stderr(out)
    );
}

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

/// One Item row per version, so a consumer's built artifact proves which
/// entry version it resolved.
fn item_rows(marker: &str) -> String {
    format!(
        r#"{{
  "Item": [
    {{ "id": 1, "name": "{marker}" }}
  ]
}}
"#
    )
}

const SCHEMA: &str = r#"tables:
  Item:
    name: Item
    description: An inventory item
    primary_key: [id]
    fields:
      id:
        name: id
        type: { kind: Int32 }
        required: true
      name:
        name: name
        type: { kind: String }
        required: true
enums: {}
"#;

fn write_publisher(root: &Path) {
    write(
        &root.join("pub/cage.toml"),
        r#"output_dir = "build"
schema_path = "schema.yaml"

[project]
name = "common"
version = "0.1.0"

[source_roots]
main = "config"

[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/client/json"
file_template = "{table}.json"

[[profiles.client.targets]]
format = "csv"
output_dir = "build/client/csv"
file_template = "{table}.csv"
"#,
    );
    write(&root.join("pub/schema.yaml"), SCHEMA);
    write(&root.join("pub/config/item.json"), &item_rows("Sword"));
}

/// Consumer fixture pointing `[registry].path` at the remote root URL.
fn write_consumer_remote(
    root: &Path,
    name: &str,
    url: &str,
    source_root: &str,
    deps: Option<&str>,
    schema_path: &str,
) {
    let deps_block = deps
        .map(|d| format!("\n[dependencies]\ncommon = \"{d}\"\n"))
        .unwrap_or_default();
    let body = r#"output_dir = "build"
schema_path = "SCHEMA_PATH"

[project]
name = "consumer"
version = "0.1.0"

[source_roots]
main = "REG_PLACEHOLDER"

[registry]
path = "URL_PLACEHOLDER"
DEPS_LINE
[profiles.client]
name = "client"

[[profiles.client.targets]]
format = "json"
output_dir = "build/client/json"
file_template = "{table}.json"
"#
    .replace("REG_PLACEHOLDER", source_root)
    .replace("SCHEMA_PATH", schema_path)
    .replace("URL_PLACEHOLDER", url)
    .replace("DEPS_LINE\n", &deps_block);
    write(&root.join(format!("{name}/cage.toml")), &body);
    if !schema_path.starts_with("registry:") {
        write(&root.join(format!("{name}/schema.yaml")), SCHEMA);
    }
}

/// Static-file HTTP server over std::net — the remote registry stand-in.
/// Serves GET /<path> from `dir` (404 for anything else or traversal
/// attempts); the stop flag lets a test kill it mid-suite to prove offline
/// cache reuse.
struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

fn start_registry_server(dir: &Path) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let dir = dir.to_path_buf();
    let handle = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while !stop2.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // Windows accepts inherit the listener's non-blocking
                    // mode; restore blocking so the request read waits.
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                head.extend_from_slice(&buf[..n]);
                                if head.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                                if head.len() > 64 * 1024 {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let req = String::from_utf8_lossy(&head).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/");
                    serve(&mut stream, &dir, path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    TestServer {
        port,
        stop,
        handle: Some(handle),
    }
}

fn serve(stream: &mut TcpStream, dir: &Path, path: &str) {
    let (status, body) = match resolve_path(dir, path) {
        Some(file) => match fs::read(&file) {
            Ok(bytes) => (200, bytes),
            Err(_) => (404, b"not found".to_vec()),
        },
        None => (404, b"not found".to_vec()),
    };
    let reason = if status == 200 { "OK" } else { "Not Found" };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/octet-stream\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn resolve_path(dir: &Path, path: &str) -> Option<PathBuf> {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.split('?').next().unwrap_or(path);
    if path.is_empty() || path.contains("..") {
        return None;
    }
    let file = dir.join(path);
    file.is_file().then_some(file)
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// A port with nothing listening on it (bound, then released).
fn dead_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn publish_versions(root: &Path, reg: &Path) {
    for (v, marker) in [("1.0.0", "Sword"), ("1.9.0", "Shield"), ("2.0.0", "Lance")] {
        write(&root.join("pub/config/item.json"), &item_rows(marker));
        let out = run_cage(&[
            "registry",
            "publish",
            root.join("pub").to_str().unwrap(),
            "--registry",
            reg.to_str().unwrap(),
            "--version",
            v,
        ]);
        assert_code(&out, 0, v);
    }
}

#[test]
fn remote_resolve_build_pin_and_offline_reuse() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_publisher(root);
    let reg = root.join("reg");
    publish_versions(root, &reg);

    let server = start_registry_server(&reg);
    let url = format!("http://127.0.0.1:{}", server.port);

    // Bare `registry:common` + `[dependencies]` pin + entry schema_path:
    // everything resolves through the remote root — the pin picks 1.9.0,
    // the schema comes from the entry (the consumer ships no schema file).
    write_consumer_remote(
        root,
        "depcon",
        &url,
        "registry:common",
        Some(">=1.0, <2.0"),
        "registry:common",
    );
    let depcon = root.join("depcon").to_str().unwrap().to_string();
    assert!(!root.join("depcon/schema.yaml").exists());
    let out = run_cage(&["check", &depcon]);
    assert_code(&out, 0, "remote pinned check");
    assert!(stdout(&out).contains("OK (1 tables"), "{}", stdout(&out));
    let out = run_cage(&["build", &depcon, "--profile", "client"]);
    assert_code(&out, 0, "remote pinned build");
    let artifact = fs::read_to_string(root.join("depcon/build/client/json/Item.json")).unwrap();
    assert!(
        artifact.contains("Shield"),
        "remote pin must resolve 1.9.0, not the 2.0.0 latest: {artifact}"
    );

    // The cache is materialized project-locally, keyed by the URL, and
    // self-verifying.
    let cached = root
        .join("depcon/.cage-cache/registry")
        .join(cage_core::registry::cache_key(&url));
    assert!(cached.join("common/1.9.0/HASHES.json").is_file());
    assert!(cached
        .join("common/1.9.0/data/client/json/Item.json")
        .is_file());

    // Explicit @1.0.0 through the remote root too.
    write_consumer_remote(
        root,
        "pinnedcon",
        &url,
        "registry:common@1.0.0",
        None,
        "schema.yaml",
    );
    let pinnedcon = root.join("pinnedcon").to_str().unwrap().to_string();
    let out = run_cage(&["build", &pinnedcon, "--profile", "client"]);
    assert_code(&out, 0, "remote explicit pin build");
    let artifact = fs::read_to_string(root.join("pinnedcon/build/client/json/Item.json")).unwrap();
    assert!(
        artifact.contains("Sword"),
        "explicit pin must stay on 1.0.0: {artifact}"
    );

    // Offline reuse: kill the server, warm caches must keep resolving.
    drop(server);
    let out = run_cage(&["check", &depcon]);
    assert_code(&out, 0, "offline reuse check");
    let out = run_cage(&["build", &depcon, "--profile", "client"]);
    assert_code(&out, 0, "offline reuse build");
    let out = run_cage(&["check", &pinnedcon]);
    assert_code(&out, 0, "offline reuse check (pinned)");
}

#[test]
fn remote_errors_and_readonly_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_publisher(root);
    let reg = root.join("reg");
    let pub_root = root.join("pub").to_str().unwrap().to_string();
    let out = run_cage(&[
        "registry",
        "publish",
        &pub_root,
        "--registry",
        reg.to_str().unwrap(),
        "--version",
        "1.0.0",
    ]);
    assert_code(&out, 0, "initial publish");

    let server = start_registry_server(&reg);
    let url = format!("http://127.0.0.1:{}", server.port);

    // Unknown package (404 on index.json) → E1802.
    write_consumer_remote(root, "ghost", &url, "registry:ghost", None, "schema.yaml");
    let out = run_cage(&["check", root.join("ghost").to_str().unwrap()]);
    assert_code(&out, 2, "unknown package");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));

    // Unknown version → E1802.
    write_consumer_remote(
        root,
        "badver",
        &url,
        "registry:common@9.9.9",
        None,
        "schema.yaml",
    );
    let out = run_cage(&["check", root.join("badver").to_str().unwrap()]);
    assert_code(&out, 2, "unknown version");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));

    // Unsatisfiable pin → E1802 with the published list.
    write_consumer_remote(
        root,
        "impossible",
        &url,
        "registry:common",
        Some(">=3.0"),
        "schema.yaml",
    );
    let out = run_cage(&["check", root.join("impossible").to_str().unwrap()]);
    assert_code(&out, 2, "unsatisfiable pin");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("satisfies requirement"),
        "{}",
        stderr(&out)
    );

    // publish/list against a remote root are read-only refusals (exit 2).
    let out = run_cage(&["registry", "publish", &pub_root, "--registry", &url]);
    assert_code(&out, 2, "remote publish refusal");
    assert!(stderr(&out).contains("read-only"), "{}", stderr(&out));
    let out = run_cage(&["registry", "list", "--registry", &url]);
    assert_code(&out, 2, "remote list refusal");
    assert!(stderr(&out).contains("read-only"), "{}", stderr(&out));

    // The R4 administration commands (verify/gc/remove) refuse remote roots
    // the same way — the read-only protocol serves resolution only.
    for (args, what) in [
        (
            vec!["registry", "verify", "--registry", url.as_str()],
            "remote verify refusal",
        ),
        (
            vec!["registry", "gc", "--registry", url.as_str()],
            "remote gc refusal",
        ),
        (
            vec![
                "registry",
                "remove",
                "common",
                "1.0.0",
                "--registry",
                url.as_str(),
            ],
            "remote remove refusal",
        ),
    ] {
        let out = run_cage(&args);
        assert_code(&out, 2, what);
        assert!(
            stderr(&out).contains("read-only"),
            "{what}: {}",
            stderr(&out)
        );
    }

    // Tampered server-side bytes → E1803: the download hash gate rejects
    // them before they can enter the cache.
    fs::write(
        reg.join("common/1.0.0/data/client/json/Item.json"),
        r#"[{"id": 1, "name": "Forged"}]"#,
    )
    .unwrap();
    write_consumer_remote(
        root,
        "tampered",
        &url,
        "registry:common@1.0.0",
        None,
        "schema.yaml",
    );
    let out = run_cage(&["check", root.join("tampered").to_str().unwrap()]);
    assert_code(&out, 2, "tampered remote entry");
    assert!(stderr(&out).contains("E1803"), "{}", stderr(&out));

    // Dead root → E1802 transport failure after bounded retries.
    let dead_url = format!("http://127.0.0.1:{}", dead_port());
    write_consumer_remote(
        root,
        "dead",
        &dead_url,
        "registry:common",
        None,
        "schema.yaml",
    );
    let out = run_cage(&["check", root.join("dead").to_str().unwrap()]);
    assert_code(&out, 2, "dead root");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));
    assert!(stderr(&out).contains("cannot reach"), "{}", stderr(&out));
}

/// The "do not load unverified" red line over the wire: every tamper path — bad
/// payload bytes, broken ledger, escape paths — is refused with E1803
/// before anything lands in the project cache, and a dead registry with a
/// warm index cache still degrades to a clean E1802.
#[test]
fn remote_integrity_failures_stay_out_of_the_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_publisher(root);
    let reg = root.join("reg");
    publish_versions(root, &reg);

    let server = start_registry_server(&reg);
    let url = format!("http://127.0.0.1:{}", server.port);

    let entry = reg.join("common/1.0.0");
    let pristine_ledger = fs::read_to_string(entry.join("HASHES.json")).unwrap();
    let pristine_item = fs::read_to_string(entry.join("data/client/json/Item.json")).unwrap();

    // Each case gets its own consumer project: the cache is project-local,
    // so a refused case never masks the next one.
    let consumer = |name: &str| {
        write_consumer_remote(
            root,
            name,
            &url,
            "registry:common@1.0.0",
            None,
            "schema.yaml",
        );
        root.join(name).to_str().unwrap().to_string()
    };
    let cached_entry = |name: &str| {
        root.join(name)
            .join(".cage-cache/registry")
            .join(cage_core::registry::cache_key(&url))
            .join("common/1.0.0")
    };

    // Tampered payload: served bytes no longer match the ledger → E1803
    // checksum mismatch, and the entry never reaches the cache.
    let name = consumer("tampered");
    write(
        &entry.join("data/client/json/Item.json"),
        &item_rows("Forged"),
    );
    let out = run_cage(&["check", &name]);
    assert_code(&out, 2, "checksum mismatch");
    assert!(stderr(&out).contains("E1803"), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("checksum mismatch"),
        "{}",
        stderr(&out)
    );
    // Sibling files may land before the bad one fails the loop, but the
    // tampered bytes themselves never enter the cache, and the partial
    // entry must not pass the trust gate.
    assert!(
        !cached_entry("tampered")
            .join("data/client/json/Item.json")
            .exists(),
        "tampered bytes must not land in the cache"
    );
    let verifies = cage_core::snapshot::verify_snapshot(&cached_entry("tampered"))
        .map(|r| r.ok)
        .unwrap_or(false);
    assert!(!verifies, "failed entry must not pass the trust gate");
    write(&entry.join("data/client/json/Item.json"), &pristine_item);

    // Ledger without a 'files' object → E1803, cache stays empty.
    let name = consumer("nofiles");
    write(&entry.join("HASHES.json"), "{}");
    let out = run_cage(&["check", &name]);
    assert_code(&out, 2, "ledger without files object");
    assert!(
        stderr(&out).contains("no 'files' object"),
        "{}",
        stderr(&out)
    );
    assert!(!cached_entry("nofiles").exists());

    // Ledger whose hash value is not a string → E1803.
    let name = consumer("badhash");
    write(
        &entry.join("HASHES.json"),
        r#"{"files": {"data/client/json/Item.json": 123}}"#,
    );
    let out = run_cage(&["check", &name]);
    assert_code(&out, 2, "non-string ledger hash");
    assert!(stderr(&out).contains("non-string hash"), "{}", stderr(&out));
    assert!(!cached_entry("badhash").exists());

    // Ledger listing a path that would escape the cache directory → E1803
    // from the ledger guard, before a single fetch of the escape target.
    let name = consumer("escape");
    write(
        &entry.join("HASHES.json"),
        r#"{"files": {"../../evil": "00000000000000000000000000000000"}}"#,
    );
    let out = run_cage(&["check", &name]);
    assert_code(&out, 2, "ledger escape path");
    assert!(stderr(&out).contains("unsafe path"), "{}", stderr(&out));
    assert!(
        !root.join("evil").exists(),
        "nothing written outside the cache"
    );
    assert!(!cached_entry("escape").exists());
    write(&entry.join("HASHES.json"), &pristine_ledger);

    // Dead root with no cache → E1802 pointing at the unreachable URL.
    let dead = format!("http://127.0.0.1:{}", dead_port());
    write_consumer_remote(
        root,
        "dead",
        &dead,
        "registry:common@1.0.0",
        None,
        "schema.yaml",
    );
    let dead_name = root.join("dead").to_str().unwrap().to_string();
    let out = run_cage(&["check", &dead_name]);
    assert_code(&out, 2, "dead root");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));

    // Warm index cache + broken entry cache + dead root: the index falls
    // back to its cached copy (offline discipline) and the re-download of
    // the entry fails cleanly with E1802 — never a half-verified load.
    let name = consumer("offline_refetch");
    let out = run_cage(&["check", &name]);
    assert_code(&out, 0, "warm the cache");
    drop(server);
    write(
        &cached_entry("offline_refetch").join("data/client/json/Item.json"),
        &item_rows("Corrupted"),
    );
    let out = run_cage(&["check", &name]);
    assert_code(&out, 2, "broken cache without a server");
    assert!(stderr(&out).contains("E1802"), "{}", stderr(&out));
    assert!(stderr(&out).contains("HASHES.json"), "{}", stderr(&out));
}

/// A stale local cache heals by re-download (never hands out the corrupted
/// copy), and a naive publisher that self-hashes the ledger is refused at
/// the final trust gate — the verbatim ledger copy can never match a hash
/// recorded inside itself.
#[test]
fn remote_heals_stale_cache_and_refuses_self_hashing_ledgers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_publisher(root);
    let reg = root.join("reg");
    publish_versions(root, &reg);
    let server = start_registry_server(&reg);
    let url = format!("http://127.0.0.1:{}", server.port);
    let entry = reg.join("common/1.0.0");
    let pristine_item = fs::read_to_string(entry.join("data/client/json/Item.json")).unwrap();
    let pristine_ledger = fs::read_to_string(entry.join("HASHES.json")).unwrap();
    let cached_entry = |name: &str| {
        root.join(name)
            .join(".cage-cache/registry")
            .join(cage_core::registry::cache_key(&url))
            .join("common/1.0.0")
    };

    // Full resolve, then corrupt the cached payload with the server still
    // up: the next resolve distrusts the cache, wipes it, and re-downloads
    // — the healed bytes match the publisher again.
    write_consumer_remote(
        root,
        "heal",
        &url,
        "registry:common@1.0.0",
        None,
        "schema.yaml",
    );
    let heal = root.join("heal").to_str().unwrap().to_string();
    let out = run_cage(&["check", &heal]);
    assert_code(&out, 0, "initial resolve");
    write(
        &cached_entry("heal").join("data/client/json/Item.json"),
        &item_rows("Rot"),
    );
    let out = run_cage(&["check", &heal]);
    assert_code(&out, 0, "stale cache self-heals");
    let healed =
        fs::read_to_string(cached_entry("heal").join("data/client/json/Item.json")).unwrap();
    assert_eq!(healed, pristine_item, "cache re-downloaded the true bytes");

    // Ledger that lists (and hashes) itself: the download loop skips the
    // self-entry, the verbatim copy lands, and the trust gate refuses the
    // entry — a self-hash cannot be a fixed point.
    let mut ledger: serde_json::Value = serde_json::from_str(&pristine_ledger).unwrap();
    ledger["files"]["HASHES.json"] = serde_json::Value::String("0".repeat(64));
    write(&entry.join("HASHES.json"), &ledger.to_string());
    write_consumer_remote(
        root,
        "selfhash",
        &url,
        "registry:common@1.0.0",
        None,
        "schema.yaml",
    );
    let selfhash = root.join("selfhash").to_str().unwrap().to_string();
    let out = run_cage(&["check", &selfhash]);
    assert_code(&out, 2, "self-hashing ledger");
    assert!(
        stderr(&out).contains("remote entry verification failed"),
        "{}",
        stderr(&out)
    );
    assert!(stderr(&out).contains("1 problem"), "{}", stderr(&out));
}

/// §49 L1: `registry list` against a remote root — one GET per named
/// package (text and `--json` forms share the local listing shape), an
/// absent package renders empty instead of erroring, a project-rooted
/// `.cage-cache` index survives a dead root (S4 fallback), and a missing
/// credential env var fails pre-network with E2105 (push semantics).
#[test]
fn remote_list_lists_named_packages_and_falls_back_to_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_publisher(root);
    let reg = root.join("reg");
    publish_versions(root, &reg);

    let server = start_registry_server(&reg);
    let url = format!("http://127.0.0.1:{}", server.port);
    let lister = root.join("lister").to_str().unwrap().to_string();

    // Text form: the named package's versions in the local-list shape.
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "common",
    ]);
    assert_code(&out, 0, "remote list");
    assert!(stdout(&out).contains("common"), "{}", stdout(&out));
    assert!(stdout(&out).contains("2.0.0"), "{}", stdout(&out));

    // An absent package is a definitive empty listing, not an error.
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "ghost",
    ]);
    assert_code(&out, 0, "absent package lists empty");
    assert!(stdout(&out).contains("(no versions)"), "{}", stdout(&out));

    // `--json` is parseable and carries the same shape as local listings.
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "common",
        "--json",
    ]);
    assert_code(&out, 0, "remote list json");
    let parsed: serde_json::Value =
        serde_json::from_str(stdout(&out).trim()).expect("json listing parses");
    assert_eq!(parsed[0]["package"], "common");
    assert!(
        parsed[0]["entries"].as_array().expect("entries").len() >= 2,
        "{}",
        stdout(&out)
    );

    // A remote root without package names is a usage refusal (exit 2).
    let out = run_cage(&["registry", "list", "--registry", &url]);
    assert_code(&out, 2, "remote list without names");
    assert!(stderr(&out).contains("--package"), "{}", stderr(&out));

    // Warm the project-anchored cache, kill the server, list again.
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "common",
    ]);
    assert_code(&out, 0, "warm list");
    let cached = root
        .join("lister/.cage-cache/registry")
        .join(cage_core::registry::cache_key(&url))
        .join("common/index.json");
    assert!(cached.is_file(), "cached index written");
    drop(server);
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "common",
    ]);
    assert_code(&out, 0, "offline list from cache");
    assert!(stdout(&out).contains("cached"), "{}", stdout(&out));
    assert!(stdout(&out).contains("2.0.0"), "{}", stdout(&out));

    // A credential env var that is not set fails before any network
    // contact (E2105), even against the now-dead root.
    let out = run_cage(&[
        "registry",
        "list",
        &lister,
        "--registry",
        &url,
        "--package",
        "common",
        "--auth-env",
        "CAGE_LIST_TOKEN_MISSING",
    ]);
    assert_code(&out, 2, "missing credential");
    assert!(stderr(&out).contains("E2105"), "{}", stderr(&out));
}
