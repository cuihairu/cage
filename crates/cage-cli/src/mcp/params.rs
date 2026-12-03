//! MCP tool parameter structs (serde + schemars, one per tool) — the
//! wire shape the `#[tool]` handlers receive (split out of mcp.rs,
//! LAY-026).

use rmcp::schemars;
use serde::Deserialize;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct CheckSchema {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Validation environment (a name declared in a table's `env_overrides`, e.g. dev/test/staging/prod)
    #[serde(default)]
    pub env: Option<String>,
    /// Build profile (default client)
    #[serde(default)]
    pub profile: Option<String>,
    /// Highest validation level (parse/schema/type/value/table/reference/semantic/gamerule; default semantic)
    #[serde(default)]
    pub level: Option<String>,
    /// Refuse the remote-source offline-cache fallback
    #[serde(default)]
    pub no_cache: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct ListTables {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Refuse the remote-source offline-cache fallback
    #[serde(default)]
    pub no_cache: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct ListFields {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Only this table; omitted means fields of all tables
    #[serde(default)]
    pub table: Option<String>,
    /// Refuse the remote-source offline-cache fallback
    #[serde(default)]
    pub no_cache: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct ListEnvs {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Refuse the remote-source offline-cache fallback
    #[serde(default)]
    pub no_cache: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct BuildDryRun {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Build profile (default client)
    #[serde(default)]
    pub profile: Option<String>,
    /// Validation environment (a name declared in a table's `env_overrides`)
    #[serde(default)]
    pub env: Option<String>,
    /// Highest validation level (default semantic)
    #[serde(default)]
    pub level: Option<String>,
    /// Refuse the remote-source offline-cache fallback
    #[serde(default)]
    pub no_cache: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub(crate) struct ExplainConfig {
    /// Project root (the directory holding cage.toml); defaults to the current directory
    #[serde(default)]
    pub path: Option<String>,
    /// Explain only this section (profiles / `source_roots` / registry / remote /
    /// dependencies / `output_dir` / `schema_path` / `warnings_as_errors`);
    /// omitted means all sections
    #[serde(default)]
    pub section: Option<String>,
}
