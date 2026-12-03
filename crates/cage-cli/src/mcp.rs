//! AI assistant (MCP) server -- `cage mcp --stdio`.
//!
//! Wraps the *existing* check / build / inspect pipelines as MCP tools so an
//! AI client can drive the real compiler instead of guessing at its output:
//!
//! * `check_schema` — structured validation errors (code + `file:line` +
//!   actionable suggestion) instead of the human-facing render;
//! * `list_tables` / `list_fields` / `list_envs` — schema structure
//!   (and the per-environment override diff);
//! * `build_dry_run` — the artifact plan a build would write, without
//!   touching the disk;
//! * `explain_config` — what `cage.toml` means and the precedence chain
//!   every value resolves through.
//!
//! Everything is JSON: an AI can read the result and tell the user exactly
//! what to change. Nothing here re-implements validation or generation —
//! the tools call [`crate::validate_project`], [`crate::gen::generate_target_items`] and the
//! same loaders `cage check` / `cage build` use.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::transport::stdio;
use rmcp::{tool, tool_handler, tool_router, ServerHandler, ServiceExt};

/// One `cage mcp --stdio` session: tools only, no state beyond the stdio pipe.
#[derive(Debug, Default)]
pub(crate) struct CageMcpServer;

// rmcp's `#[tool]` macro requires methods to take `&self`; the tools themselves are stateless.
#[allow(clippy::unused_self)]
#[tool_router]
impl CageMcpServer {
    #[tool(
        description = "Validate the configuration project (the structured version of cage check): returns error codes, file:line locations, reasons and actionable suggestions; run it after every config change"
    )]
    fn check_schema(&self, Parameters(p): Parameters<params::CheckSchema>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        let profile = p.profile.as_deref().unwrap_or("client");
        let level = p.level.as_deref().unwrap_or("semantic");
        match run_check_schema(path, p.env.as_deref(), profile, level, p.no_cache) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }

    #[tool(
        description = "List every table in the schema: primary key, fields, row count, references and the environments each table declares; look at the structure before changing data"
    )]
    fn list_tables(&self, Parameters(p): Parameters<params::ListTables>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        match run_list_tables(path, p.no_cache) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }

    #[tool(
        description = "List a table's field definitions: type, required, default, range/length/pattern, enum, references, profile visibility and environment overrides"
    )]
    fn list_fields(&self, Parameters(p): Parameters<params::ListFields>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        match run_list_fields(path, p.table.as_deref(), p.no_cache) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }

    #[tool(
        description = "List every declared environment (the valid --env values) and each table's environment diff (env_overrides); the usual four dev/test/staging/prod setups appear here"
    )]
    fn list_envs(&self, Parameters(p): Parameters<params::ListEnvs>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        match run_list_envs(path, p.no_cache) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }

    #[tool(
        description = "Preview a build (writes nothing): the artifact list (path/size/format/owning table), the target list and every hash; a real build still goes through cage build"
    )]
    fn build_dry_run(&self, Parameters(p): Parameters<params::BuildDryRun>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        let profile = p.profile.as_deref().unwrap_or("client");
        let level = p.level.as_deref().unwrap_or("semantic");
        match run_build_dry_run(path, profile, p.env.as_deref(), level, p.no_cache) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }

    #[tool(
        description = "Explain the meaning of every cage.toml section and this project's actual values, plus the configuration precedence chain (discovery order/level/profile/environment/source merge order)"
    )]
    fn explain_config(&self, Parameters(p): Parameters<params::ExplainConfig>) -> String {
        let path = p.path.as_deref().unwrap_or(".");
        match run_explain_config(path, p.section.as_deref()) {
            Ok(v) => render(&v),
            Err(e) => render(&load_error_json(&e, path)),
        }
    }
}

// The `#[tool_handler]` macro expands to an async trait impl, and the body has no `.await`.
#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(
    name = "cage",
    instructions = "AI assistant for the Cage configuration compiler: check_schema validates and returns structured errors with fix suggestions; list_tables/list_fields/list_envs show structure and environment diffs; build_dry_run previews the build artifacts; explain_config explains cage.toml semantics and precedence. The path argument of every tool is always the configuration project root (the directory containing cage.toml), defaulting to the current directory."
)]
impl ServerHandler for CageMcpServer {}

/// Entry: run the stdio server until the client disconnects. Returns the
/// process exit code.
pub(crate) fn serve_stdio() -> i32 {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build();
    let runtime = match runtime {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cage mcp: failed to start the runtime: {e}");
            return 1;
        }
    };
    runtime.block_on(async {
        match CageMcpServer.serve(stdio()).await {
            Ok(service) => match service.waiting().await {
                Ok(_quit) => 0,
                Err(e) => {
                    eprintln!("cage mcp: server exited: {e}");
                    1
                }
            },
            Err(e) => {
                eprintln!("cage mcp: failed to start the server on stdio: {e}");
                1
            }
        }
    })
}

/// `cage mcp` (without --stdio): print the tool list so humans can preview what is available.
pub(crate) fn print_tools() -> i32 {
    println!("cage mcp -- AI assistant (MCP) server, stdio JSON-RPC");
    println!();
    println!("Run: cage mcp --stdio");
    println!();
    println!("Tools ({}):", 6);
    let tools: [(&str, &str); 6] = [
        (
            "check_schema",
            "validate config: error code + file:line + reason + suggestion",
        ),
        (
            "list_tables",
            "all tables: primary key/fields/rows/references/envs",
        ),
        (
            "list_fields",
            "field definitions: type/required/constraints/enum/references/visibility",
        ),
        (
            "list_envs",
            "declared environments and each table's env_overrides diff",
        ),
        (
            "build_dry_run",
            "build preview: artifact list and hashes, writes nothing",
        ),
        (
            "explain_config",
            "cage.toml semantics and the config precedence chain",
        ),
    ];
    for (name, desc) in tools {
        println!("  {name:<16} {desc}");
    }
    println!();
    println!("For the MCP client config snippet and walkthrough, see \"AI assistant (MCP)\" in the README.");
    0
}

// ---- tool implementations (also the unit-test surface) ----

mod params;
#[cfg(test)]
mod tests;
mod tools;
mod views;

use tools::{
    run_build_dry_run, run_check_schema, run_explain_config, run_list_envs, run_list_fields,
    run_list_tables,
};
use views::{load_error_json, render};
