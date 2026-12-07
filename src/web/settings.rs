use std::sync::Arc;

use askama::Template;
use axum::extract::State;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Form, Router};
use serde::Deserialize;

use super::{AppError, AppState, render, unprocessable};
use crate::llm::Providers;
use crate::store::Store;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/settings", get(show).post(choose))
}

/// Picking the LLM the agent uses, from the providers in `llm.toml`.
#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsPage {
    /// Why no provider can be used, e.g. llm.toml not found.
    problem: Option<String>,
    providers: Vec<ProviderRow>,
    error: Option<String>,
}

struct ProviderRow {
    name: String,
    model: String,
    supported: bool,
    selected: bool,
}

#[derive(Deserialize)]
struct ChoiceForm {
    provider: String,
}

async fn show(
    State(store): State<Store>,
    State(providers): State<Arc<Providers>>,
) -> Result<Html<String>, AppError> {
    page(&store, &providers, None).await
}

async fn choose(
    State(store): State<Store>,
    State(providers): State<Arc<Providers>>,
    Form(form): Form<ChoiceForm>,
) -> Result<Response, AppError> {
    let usable = providers
        .entries()
        .iter()
        .any(|entry| entry.name == form.provider && entry.is_supported());
    if !usable {
        let error = format!("“{}” isn't a provider the app can use.", form.provider);
        return Ok(unprocessable(page(&store, &providers, Some(error)).await?));
    }
    store.choose_provider(&form.provider).await?;
    Ok(Redirect::to("/settings").into_response())
}

async fn page(
    store: &Store,
    providers: &Providers,
    error: Option<String>,
) -> Result<Html<String>, AppError> {
    let chosen = store.chosen_provider().await?;
    let selected = providers.selected_name(chosen.as_deref());
    render(&SettingsPage {
        problem: providers.problem().map(str::to_owned),
        providers: providers
            .entries()
            .iter()
            .map(|entry| ProviderRow {
                name: entry.name.clone(),
                model: entry.model.clone(),
                supported: entry.is_supported(),
                selected: entry.name == selected,
            })
            .collect(),
        error,
    })
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use crate::llm::Providers;
    use crate::web::test_support::{app, app_with, get, post, send};

    const CONFIG: &str = r#"
active = "ollama"
timeout_secs = 30
[providers.ollama]
kind = "openai-compatible"
base_url = "http://localhost:11434/v1"
model = "qwen3:14b"
[providers.lmstudio]
kind = "openai-compatible"
base_url = "http://localhost:1234/v1"
model = "qwen/qwen3-4b"
[providers.anthropic]
kind = "anthropic"
model = "claude-haiku-5-5"
"#;

    fn checked(body: &str) -> Vec<&str> {
        body.split("name=\"provider\" value=\"")
            .skip(1)
            .filter(|rest| rest[..rest.find('>').unwrap()].contains("checked"))
            .map(|rest| &rest[..rest.find('"').unwrap()])
            .collect()
    }

    #[tokio::test]
    async fn lists_the_providers_with_the_default_picked_and_unsupported_disabled() {
        let (app, _) = app_with(Providers::parse(CONFIG).unwrap()).await;
        let body = send(&app, get("/settings")).await.body;
        for model in ["qwen3:14b", "qwen/qwen3-4b", "claude-haiku-5-5"] {
            assert!(body.contains(model), "{model}");
        }
        assert_eq!(checked(&body), ["ollama"]);
        assert!(body.contains("value=\"anthropic\"  disabled"));
        assert!(body.contains("not supported yet"));
    }

    #[tokio::test]
    async fn choosing_a_provider_saves_it() {
        let (app, store) = app_with(Providers::parse(CONFIG).unwrap()).await;
        let reply = send(&app, post("/settings", "provider=lmstudio")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location.as_deref(), Some("/settings"));
        assert_eq!(
            store.chosen_provider().await.unwrap().as_deref(),
            Some("lmstudio")
        );
        assert_eq!(
            checked(&send(&app, get("/settings")).await.body),
            ["lmstudio"]
        );
    }

    #[tokio::test]
    async fn unknown_or_unsupported_providers_are_rejected() {
        let (app, store) = app_with(Providers::parse(CONFIG).unwrap()).await;
        for name in ["anthropic", "nope", "%3Cb%3E"] {
            let reply = send(&app, post("/settings", &format!("provider={name}"))).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
            assert!(reply.body.contains("a provider the app can use"), "{name}");
            assert!(!reply.body.contains("<b>"));
        }
        assert_eq!(store.chosen_provider().await.unwrap(), None);
    }

    #[tokio::test]
    async fn without_a_config_the_page_says_why_the_ai_is_off() {
        let (app, _) = app().await;
        let body = send(&app, get("/settings")).await.body;
        assert!(body.contains("The AI is off"));
        assert!(body.contains("goal suggestions come from the fallback"));
        assert!(!body.contains("name=\"provider\""));
    }

    #[tokio::test]
    async fn a_choice_removed_from_the_config_falls_back_to_the_default() {
        let (app, store) = app_with(Providers::parse(CONFIG).unwrap()).await;
        store.choose_provider("gone").await.unwrap();
        assert_eq!(
            checked(&send(&app, get("/settings")).await.body),
            ["ollama"]
        );
    }
}
