use std::env;

use anyhow::Context;
use learning_path::domain::SkillGraph;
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

    let store = Store::connect(&database_url).await?;
    let taxonomy = SkillGraph::from_json(include_str!("../data/skills.json"))?;
    store.seed_skills(&taxonomy).await?;

    // Local only: there is no login (D6).
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    eprintln!("learning-path on http://{}", listener.local_addr()?);
    axum::serve(listener, web::router(store)).await?;
    Ok(())
}
