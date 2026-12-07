//! HTTP: routes, handlers and the app error type. Pages are askama templates in `templates/`.

mod agent;
mod custom_skills;
mod error;
mod goals;
mod path;
mod profiles;
mod settings;
mod skills;

use askama::Template;
use axum::Router;
use axum::extract::FromRef;
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse, Redirect, Response};
use tower_http::services::ServeDir;

pub use error::AppError;
// The demo seed plans paths the way the profile page does.
pub(crate) use profiles::GoalNeeds;

use std::sync::Arc;

use crate::domain::Presets;
use crate::llm::{Provider, Providers};
use crate::store::Store;

/// What handlers share. Handlers take the part they need, e.g. `State<Store>`.
#[derive(Debug, Clone)]
struct AppState {
    store: Store,
    providers: Arc<Providers>,
    presets: Arc<Presets>,
}

impl AppState {
    /// The provider the agent uses now: the one picked in settings, or llm.toml's default.
    async fn llm(&self) -> Result<Provider, AppError> {
        let chosen = self.store.chosen_provider().await?;
        Ok(self.providers.select(chosen.as_deref()))
    }
}

impl FromRef<AppState> for Store {
    fn from_ref(state: &AppState) -> Self {
        state.store.clone()
    }
}

impl FromRef<AppState> for Arc<Providers> {
    fn from_ref(state: &AppState) -> Self {
        state.providers.clone()
    }
}

impl FromRef<AppState> for Arc<Presets> {
    fn from_ref(state: &AppState) -> Self {
        state.presets.clone()
    }
}

pub fn router(store: Store, providers: Providers, presets: Presets) -> Router {
    Router::new()
        .merge(profiles::routes())
        .merge(goals::routes())
        .merge(skills::routes())
        .merge(custom_skills::routes())
        .merge(path::routes())
        .merge(agent::routes())
        .merge(settings::routes())
        .nest_service("/static", ServeDir::new("static"))
        .fallback(trailing_slash)
        .with_state(AppState {
            store,
            providers: Arc::new(providers),
            presets: Arc::new(presets),
        })
}

fn render(page: &impl Template) -> Result<Html<String>, AppError> {
    Ok(Html(page.render()?))
}

/// A page shown again because a form on it was rejected.
fn unprocessable(page: Html<String>) -> Response {
    (StatusCode::UNPROCESSABLE_ENTITY, page).into_response()
}

/// Unknown paths: `/profiles/` redirects to `/profiles`, anything else is a 404.
async fn trailing_slash(uri: Uri) -> Result<Redirect, AppError> {
    let path = uri.path().trim_end_matches('/');
    // `//host` or `/\host` would send the browser to another site.
    if path.len() == uri.path().len()
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.starts_with("/\\")
    {
        return Err(AppError::NotFound);
    }
    Ok(Redirect::permanent(&match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    }))
}

#[cfg(test)]
pub(crate) mod test_support {
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::llm::Providers;
    use crate::store::Store;

    pub struct Reply {
        pub status: StatusCode,
        pub location: Option<String>,
        pub body: String,
    }

    /// The whole app on an in-memory database with the real skill graph, and
    /// no LLM: as if llm.toml were missing.
    pub async fn app() -> (Router, Store) {
        app_with(Providers::load(std::path::Path::new(
            "/nonexistent/llm.toml",
        )))
        .await
    }

    pub async fn app_with(providers: Providers) -> (Router, Store) {
        let store = crate::store::test_support::seeded().await;
        (super::router(store.clone(), providers, presets()), store)
    }

    /// The real presets, as the app loads them.
    pub fn presets() -> crate::domain::Presets {
        let taxonomy =
            crate::domain::SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap();
        crate::domain::Presets::from_json(include_str!("../../data/presets.json"), &taxonomy)
            .unwrap()
    }

    pub async fn send(app: &Router, request: Request<Body>) -> Reply {
        let response = app.clone().oneshot(request).await.unwrap();
        let location = response
            .headers()
            .get(header::LOCATION)
            .map(|value| value.to_str().unwrap().to_owned());
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        Reply {
            status,
            location,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    /// The goal the profile page shows.
    pub async fn goal(store: &Store, id: crate::domain::ProfileId) -> crate::domain::GoalId {
        store.selected_goal(id).await.unwrap().unwrap().id
    }

    pub fn get(uri: &str) -> Request<Body> {
        Request::get(uri).body(Body::empty()).unwrap()
    }

    /// A form post; `form` is already URL-encoded.
    pub fn post(uri: &str, form: &str) -> Request<Body> {
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_owned()))
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::test_support::{app, get, post, send};

    #[tokio::test]
    async fn trailing_slash_redirects_to_the_path_without_it() {
        let (app, _) = app().await;
        for (from, to) in [
            ("/profiles/", "/profiles"),
            ("/profiles/new//", "/profiles/new"),
            ("/profiles/?a=1", "/profiles?a=1"),
        ] {
            let reply = send(&app, get(from)).await;
            assert_eq!(reply.status, StatusCode::PERMANENT_REDIRECT, "{from}");
            assert_eq!(reply.location.as_deref(), Some(to), "{from}");
        }
    }

    #[tokio::test]
    async fn trailing_slash_redirect_keeps_the_method() {
        let (app, _) = app().await;
        let reply = send(&app, post("/profiles/", "")).await;
        assert_eq!(reply.status, StatusCode::PERMANENT_REDIRECT);
        assert_eq!(reply.location.as_deref(), Some("/profiles"));
    }

    #[tokio::test]
    async fn unknown_paths_are_not_found() {
        let (app, _) = app().await;
        for path in ["/nope", "//", "//evil.example/", "/static/missing.css"] {
            let reply = send(&app, get(path)).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
            assert_eq!(reply.location, None, "{path}");
        }
    }

    #[tokio::test]
    async fn serves_the_stylesheet() {
        let (app, _) = app().await;
        assert_eq!(
            send(&app, get("/static/app.css")).await.status,
            StatusCode::OK
        );
    }
}
