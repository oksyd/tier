#![allow(
    dead_code,
    reason = "configuration fields are consumed through schema generation"
)]

use schemars::JsonSchema;
use serde::Deserialize;
use tier::{
    EnvDocOptions, Secret, TierConfig, annotated_json_schema_for, config_example_toml,
    env_docs_report,
};

#[derive(Debug, Clone, Deserialize, JsonSchema, TierConfig)]
struct AppConfig {
    server: ServerConfig,
    db: DbConfig,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, TierConfig)]
struct ServerConfig {
    #[tier(
        env = "APP_SERVER_HOST",
        doc = "Address exposed by the service",
        example = "0.0.0.0",
        hostname
    )]
    host: String,
    #[tier(min = 1, max = 65535)]
    port: u16,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, TierConfig)]
struct DbConfig {
    #[tier(env = "DATABASE_URL")]
    url: String,
    password: Secret<String>,
}

fn main() -> Result<(), serde_json::Error> {
    println!(
        "{}",
        serde_json::to_string_pretty(&annotated_json_schema_for::<AppConfig>())?
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&env_docs_report::<AppConfig>(&EnvDocOptions::prefixed(
            "APP"
        )))?
    );
    println!("{}", config_example_toml::<AppConfig>());
    Ok(())
}
