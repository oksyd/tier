# tier-derive

Derive macros for the [tier configuration library](https://docs.rs/tier).
Applications normally use them through `tier`:

```toml
tier = { version = "0.1", features = ["derive"] }
```

- `#[derive(TierConfig)]` implements `TierMetadata` for serde-aware field names,
  env mappings, validation, merge rules, and secrets.
- `#[derive(TierPatch)]` implements typed sparse overrides, including nested
  patches and checked field paths.

See the [derive example](https://github.com/lvillis/tier-rs/blob/main/crates/tier/examples/derive.rs).
