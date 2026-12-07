use std::env;
use std::path::Path;

use anyhow::Context;
use learning_path::demo;
use learning_path::domain::{Presets, SkillGraph};
use learning_path::llm::{Provider, Providers};
use learning_path::store::Store;
use learning_path::web;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let database_url =
        env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://learning-path.db".to_owned());
    let port: u16 = match env::var("PORT") {
        Ok(port) => port.parse().context("PORT must be a number")?,
        Err(_) => 3000,
    };

    let llm_config = env::var("LLM_CONFIG").unwrap_or_else(|_| "llm.toml".to_owned());

    let store = Store::connect(&database_url).await?;
    let taxonomy = SkillGraph::from_json(include_str!("../data/skills.json"))?;
    store.seed_skills(&taxonomy).await?;
    let presets = Presets::from_json(include_str!("../data/presets.json"), &taxonomy)?;

    if env::args().nth(1).as_deref() == Some("seed-demo") {
        demo::seed(&store).await?;
        eprintln!("Demo profiles added to {database_url}.");
        return Ok(());
    }

    // Local only: there is no login (D6).
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    eprintln!("learning-path on http://{}", listener.local_addr()?);
    let providers = Providers::load(Path::new(&llm_config));
    match providers.select(store.chosen_provider().await?.as_deref()) {
        Provider::Ready(llm) => eprintln!("AI: {}", llm.model()),
        Provider::Unavailable(reason) => eprintln!("AI off, using the fallback: {reason}"),
    }
    axum::serve(listener, web::router(store, providers, presets)).await?;
    Ok(())
}
