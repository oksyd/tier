# tier

Typed configuration from defaults, files, environment variables, and CLI overrides.
Inspect where values came from with a diagnostic report.

Requires **Rust 1.101.0 or later**.

## Install

```toml
[dependencies]
tier = "0.1"
serde = { version = "1", features = ["derive"] }
```

TOML support is enabled by default.

## Quick start

```rust,no_run
use serde::{Deserialize, Serialize};
use tier::{ArgsSource, ConfigLoader, EnvSource};

#[derive(Debug, Serialize, Deserialize)]
struct AppConfig {
    port: u16,
}

fn main() -> Result<(), tier::ConfigError> {
    let loaded = ConfigLoader::new(AppConfig { port: 3000 })
        .optional_file("app.toml")
        .env(EnvSource::prefixed("APP"))
        .args(ArgsSource::from_env())
        .load()?;

    println!("port: {}", loaded.port);
    println!("{}", loaded.report().doctor());
    Ok(())
}
```

An optional `app.toml` can contain:

```toml
port = 8080
```

With this file, `APP__PORT=9000`, and `--set port=9090`, the final port is `9090`.

## Loading rules

Priority, from lowest to highest:

defaults → files → custom layers and patches → environment → `--set` → typed argument patches.

Sources within a stage apply in registration order. Objects merge; later scalar
values and whole arrays replace earlier values. Indexed overrides update selected
array elements. Env and `--set` values support primitive conversion and JSON
arrays or objects.

Unknown fields are rejected by default. Use `warn_unknown_fields()` or
`allow_unknown_fields()` to change that policy.

## Features

| Feature | Enables |
| --- | --- |
| `toml` (default) | TOML files and commented TOML examples |
| `derive` | `TierConfig` metadata and `TierPatch` sparse overrides |
| `clap` | Reusable config flags and diagnostic commands |
| `schema` | JSON Schema, configuration examples, and env docs |
| `watch` | Native filesystem watching; polling is always available |
| `json` | JSON files |
| `yaml` | YAML files |

Use `default-features = false` to disable TOML.

## Learn more

- [Examples](https://github.com/lvillis/tier-rs/tree/main/crates/tier/examples)
- [API reference](https://docs.rs/tier)
