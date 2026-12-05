//! HTTP: routes, handlers and the app error type. Pages are askama templates in `templates/`.

mod error;
mod profiles;

use askama::Template;
use axum::Router;
use axum::http::Uri;
use axum::response::{Html, Redirect};
use tower_http::services::ServeDir;

pub use error::AppError;

use crate::store::Store;

pub fn router(store: Store) -> Router {
    Router::new()
        .merge(profiles::routes())
        .nest_service("/static", ServeDir::new("static"))
        .fallback(trailing_slash)
        .with_state(store)
}

fn render(page: &impl Template) -> Result<Html<String>, AppError> {
    Ok(Html(page.render()?))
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

    use crate::store::Store;

    pub struct Reply {
        pub status: StatusCode,
        pub location: Option<String>,
        pub body: String,
    }

    pub async fn app() -> (Router, Store) {
        let store = Store::in_memory().await.unwrap();
        (super::router(store.clone()), store)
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
            send(&app, get("/static/style.css")).await.status,
            StatusCode::OK
        );
    }
}
