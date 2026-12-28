# tier

A Rust library for typed configuration from defaults, files, environment variables,
and command-line overrides, with value provenance and validation.

Requires **Rust 1.101.0 or later**. TOML is enabled by default.

## Documentation

- [Quick start and features](crates/tier/README.md)
- [Examples](crates/tier/examples)
- [API reference](https://docs.rs/tier)

## Workspace

| Crate | Purpose |
| --- | --- |
| [tier](crates/tier) | Configuration loading, metadata, diagnostics, and reload |
| [tier-derive](crates/tier-derive) | `TierConfig` and `TierPatch` derive macros |

Applications normally depend on `tier`; enable `derive` to use its re-exported macros.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

CI checks Rust 1.101.0 and stable, feature combinations, documentation, and package
builds. `Cargo.lock` is generated locally and ignored; CI resolves dependencies
from the manifests on a fresh checkout.

See [CHANGELOG.md](CHANGELOG.md) for releases.
