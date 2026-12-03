# Vendored fork of tiny_http

This directory is a local fork of
[tiny-http/tiny-http](https://github.com/tiny-http/tiny-http) **0.12.0**
(vendored from the crates.io package, upstream git sha
`212b1c45852fef2093dc1374875a9393c55eb4b9`). It is wired in through
`[patch.crates-io]` in the workspace `Cargo.toml`:

```toml
[patch.crates-io]
tiny_http = { path = "vendor/tiny_http" }
```

The upstream `LICENSE-MIT` / `LICENSE-APACHE` files are kept in place and
this fork stays under the same (MIT OR Apache-2.0) terms.

## Why this is vendored

The fork adds a `read-timeout` feature that upstream does not have. The
`cage web` local server (see `docs/web.md`) enables it
(`tiny_http = { workspace = true, features = ["read-timeout"] }` in
`crates/cage-cli/Cargo.toml`) so a single stalled request read is bounded
by a connection-level 1-second idle timeout; the API-level request budget
(30 s wall clock, 8 MiB body cap, 408/413 responses) is enforced on top of
that in the web layer.

## Local changes vs upstream 0.12.0

1. **`read-timeout` feature (off by default):** a `Server` built with the
   feature enabled sets a 1-second `SO_RCVTIMEO`-style read timeout on each
   accepted connection (`src/lib.rs`, `src/connection.rs`). Without the
   feature the behavior is byte-for-byte upstream.
2. **`#[cfg(unix)]` gating of the unix-socket `PathBuf` import** in
   `src/lib.rs` (commit `467a413` in this repo): Windows bring-up compiles
   the unix-only listener address code out.

Everything else — including `src/`, `tests/`, `examples/`, `benches/` — is
the untouched upstream 0.12.0 source (plus the `Cargo.toml`/`Cargo.lock`
normalization Cargo performs when vendoring).

## Re-syncing with upstream

To update the fork: replace this directory with the new upstream version
(`cargo vendor vendor/tiny_http tiny_http ==<new-version>` into a scratch
dir, then copy), re-apply the two deltas above, and bump the patch entry if
the version changes. Verify with `cargo test -p cage-cli --features ...`
and the `web-smoke` CI job.
