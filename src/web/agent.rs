use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::post;
use axum::{Form, Router};
use serde::Deserialize;

use super::profiles::{selected_goal, to_profile};
use super::skills::{SkillErrors, SkillName, rejected};
use super::{AppError, AppState};
use crate::agent::{self, Source, Suggested, Suggestion};
use crate::domain::{Level, ProfileId, SkillGraph};
use crate::store::{Store, StoreError};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles/{id}/suggestion", post(suggest))
        .route("/profiles/{id}/suggestion/preset", post(from_preset))
        .route("/profiles/{id}/suggestion/accept", post(accept))
        .route("/profiles/{id}/suggestion/delete", post(dismiss))
        .route(
            "/profiles/{id}/suggestion/{position}/delete",
            post(delete_skill),
        )
}

/// The agent's open suggestion, ready to show.
pub(super) struct SuggestionView {
    /// The model, when the AI answered.
    pub model: Option<String>,
    /// Why the fallback answered instead.
    pub fallback: Option<String>,
    /// The preset the user picked.
    pub preset: Option<String>,
    pub skills: Vec<SuggestedView>,
    pub notes: Vec<String>,
}

pub(super) struct SuggestedView {
    pub position: i64,
    pub name: String,
    /// Ancestors, as in [`SkillName`]; for a new skill, its parent.
    pub family: String,
    pub level: Level,
    /// Not in the skill list yet: accepting creates it.
    pub new: bool,
}

impl SuggestionView {
    pub(super) fn new(graph: &SkillGraph, suggestion: Suggestion, positions: &[i64]) -> Self {
        let (model, fallback, preset) = match suggestion.source {
            Source::Ai { model } => (Some(model), None, None),
            Source::Fallback { reason } => (None, Some(reason), None),
            Source::Preset { name } => (None, None, Some(name)),
        };
        let skills = suggestion
            .skills
            .into_iter()
            .zip(positions)
            .map(|(skill, &position)| match skill {
                Suggested::Existing(req) => {
                    let SkillName { name, family, .. } = SkillName::new(graph, req.skill);
                    SuggestedView {
                        position,
                        name,
                        family,
                        level: req.level,
                        new: false,
                    }
                }
                Suggested::New {
                    name,
                    parent,
                    level,
                } => SuggestedView {
                    position,
                    name,
                    family: parent.unwrap_or_default(),
                    level,
                    new: true,
                },
            })
            .collect();
        Self {
            model,
            fallback,
            preset,
            skills,
            notes: suggestion.notes,
        }
    }
}

/// Asks the agent for goal skills and saves its answer as the suggestion.
async fn suggest(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    let profile = store.profile(id).await?;
    // The page offers suggestions only for a goal.
    let goal = store.selected_goal(id).await?.ok_or(AppError::NotFound)?;
    let graph = store.skill_graph().await?;
    let goal_skills = store.goal_skills(goal.id).await?;
    let request = agent::Request {
        goal: &goal.goal,
        experience_years: profile.details.experience_years(),
        goal_skills: &goal_skills,
    };
    let suggestion = agent::suggest(&state.llm().await?, &graph, &state.presets, request).await;
    store.save_suggestion(goal.id, &suggestion).await?;
    Ok(to_profile(id))
}

#[derive(Deserialize)]
struct PresetForm {
    preset: String,
}

/// Saves a preset's skills as the selected goal's suggestion.
async fn from_preset(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<PresetForm>,
) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    let goal = selected_goal(store, id).await?;
    let Some(preset) = state.presets.get(&form.preset) else {
        return failed(&state, id, "Pick a preset from the list.").await;
    };
    let suggestion = agent::from_preset(preset, &store.goal_skills(goal).await?);
    store.save_suggestion(goal, &suggestion).await?;
    Ok(to_profile(id))
}

async fn accept(State(state): State<AppState>, Path(id): Path<i64>) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    let goal = selected_goal(store, id).await?;
    if store.suggestion(goal).await?.is_none() {
        return Err(AppError::NotFound);
    }
    match store.accept_suggestion(goal).await {
        Ok(()) => Ok(to_profile(id)),
        // Someone added a skill by that name since the suggestion was made.
        Err(StoreError::Duplicate) => {
            failed(
                &state,
                id,
                "A new skill in the suggestion exists now: suggest again.",
            )
            .await
        }
        Err(other) => Err(other.into()),
    }
}

async fn dismiss(State(store): State<Store>, Path(id): Path<i64>) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store
        .delete_suggestion(selected_goal(&store, id).await?)
        .await?;
    Ok(to_profile(id))
}

async fn delete_skill(
    State(store): State<Store>,
    Path((id, position)): Path<(i64, i64)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store
        .delete_suggested_skill(selected_goal(&store, id).await?, position)
        .await?;
    Ok(to_profile(id))
}

async fn failed(state: &AppState, id: ProfileId, error: &str) -> Result<Response, AppError> {
    let errors = SkillErrors {
        suggestion: Some(error.to_owned()),
        ..SkillErrors::default()
    };
    rejected(state, id, errors).await
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;
    use serde_json::json;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::domain::{Goal, GoalKind, Level, ProfileDetails, ProfileId, Requirement};
    use crate::llm::{Providers, test_support};
    use crate::store::Store;
    use crate::web::test_support::{Reply, app, app_with, get, goal, post, send};

    /// The app with one provider, served by a mock that answers `response`.
    async fn with_ai(response: ResponseTemplate) -> (Router, Store, MockServer) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(response)
            .mount(&server)
            .await;
        let config = format!(
            "active = \"mock\"\ntimeout_secs = 5\n[providers.mock]\n\
             kind = \"openai-compatible\"\nbase_url = \"{}\"\nmodel = \"mock-model\"\n",
            server.uri()
        );
        let (app, store) = app_with(Providers::parse(&config).unwrap()).await;
        (app, store, server)
    }

    fn answer(content: &serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(test_support::answer(&content.to_string()))
    }

    async fn profile(store: &Store, goal: Option<&str>) -> ProfileId {
        let details = ProfileDetails::new("Ana", 3).unwrap();
        let id = store.create_profile(&details).await.unwrap();
        if let Some(text) = goal {
            let goal = Goal::new(GoalKind::Stack, text).unwrap();
            store.add_goal(id, &goal).await.unwrap();
        }
        id
    }

    async fn page(app: &Router, id: ProfileId) -> String {
        send(app, get(&format!("/profiles/{id}"))).await.body
    }

    async fn post_to(app: &Router, id: ProfileId, path: &str) -> Reply {
        send(app, post(&format!("/profiles/{id}/{path}"), "")).await
    }

    fn assert_back_to_profile(reply: &Reply, id: ProfileId) {
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
    }

    #[tokio::test]
    async fn the_ai_button_shows_only_with_a_configured_provider() {
        let (app, store) = app().await;
        let id = profile(&store, Some("Docker")).await;
        let body = page(&app, id).await;
        // Presets are offered either way.
        assert!(body.contains("Skills for your goal"));
        assert!(body.contains("Suggest skills (presets)"));
        assert!(!body.contains("Suggest skills (AI)"));

        let (app, store, _server) = with_ai(answer(&json!({}))).await;
        let id = profile(&store, Some("Docker")).await;
        let body = page(&app, id).await;
        assert!(body.contains("Skills for your goal"));
        assert!(body.contains("Suggest skills (AI)"));
    }

    #[tokio::test]
    async fn an_ai_suggestion_is_shown_then_accepted_into_the_goal() {
        let (app, store, _server) = with_ai(answer(&json!({
            "skills": [{"name": "Docker", "level": "advanced"}, {"name": "SQL", "level": "expert"}],
            "new_skills": [{"name": "Rust", "parent": null, "level": "beginner"}]
        })))
        .await;
        let id = profile(&store, Some("Rust services in Docker")).await;

        assert_back_to_profile(&post_to(&app, id, "suggestion").await, id);
        let body = page(&app, id).await;
        assert!(body.contains("Suggested by mock-model"));
        assert!(body.contains(">Docker"));
        assert!(body.contains("Rust <span class=\"badge badge-accent badge-xs\">new skill</span>"));
        assert!(body.contains("Unknown level: SQL"));
        assert_eq!(store.goal_skills(goal(&store, id).await).await.unwrap(), []);

        assert_back_to_profile(&post_to(&app, id, "suggestion/accept").await, id);
        let rust = store
            .skill_graph()
            .await
            .unwrap()
            .find_by_name("Rust")
            .unwrap()
            .id;
        let docker = store
            .skill_graph()
            .await
            .unwrap()
            .find_by_name("Docker")
            .unwrap()
            .id;
        let req = |skill, level| Requirement { skill, level };
        assert_eq!(
            store.goal_skills(goal(&store, id).await).await.unwrap(),
            [req(docker, Level::Advanced), req(rust, Level::Beginner)]
        );
        assert!(!page(&app, id).await.contains("Suggested by"));
        assert_eq!(
            post_to(&app, id, "suggestion/accept").await.status,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn a_failing_ai_falls_back_and_says_why() {
        let (app, store, _server) = with_ai(ResponseTemplate::new(500)).await;
        let id = profile(&store, Some("Ship it with Docker")).await;
        post_to(&app, id, "suggestion").await;
        let body = page(&app, id).await;
        assert!(
            body.contains(
                "The AI wasn't used, because the AI provider returned an error (HTTP 500)."
            )
        );
        assert!(body.contains("Skills whose names your goal mentions."));
        assert!(body.contains(">Docker"));
    }

    #[tokio::test]
    async fn without_a_goal_there_is_nothing_to_suggest_for() {
        let (app, store, _server) = with_ai(answer(&json!({}))).await;
        let id = profile(&store, None).await;
        let body = page(&app, id).await;
        assert!(!body.contains("Skills for your goal"));
        for (path, form) in [
            ("suggestion", ""),
            ("suggestion/preset", "preset=DevOps+engineer"),
        ] {
            let reply = send(&app, post(&format!("/profiles/{id}/{path}"), form)).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[tokio::test]
    async fn skills_can_be_left_out_or_the_suggestion_dismissed() {
        let (app, store, _server) = with_ai(answer(&json!({
            "skills": ["Docker", "SQL"]
        })))
        .await;
        let id = profile(&store, Some("Data")).await;
        post_to(&app, id, "suggestion").await;

        assert_back_to_profile(&post_to(&app, id, "suggestion/0/delete").await, id);
        let (left, _) = store
            .suggestion(goal(&store, id).await)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(left.skills.len(), 1);

        assert_back_to_profile(&post_to(&app, id, "suggestion/delete").await, id);
        assert_eq!(
            store.suggestion(goal(&store, id).await).await.unwrap(),
            None
        );
        assert_eq!(store.goal_skills(goal(&store, id).await).await.unwrap(), []);
    }

    #[tokio::test]
    async fn html_from_the_ai_is_escaped() {
        let (app, store, _server) = with_ai(answer(&json!({
            "skills": [{"name": "<i>x</i>", "level": "beginner"}],
            "new_skills": [{"name": "<b>bold</b>", "parent": null, "level": "beginner"}]
        })))
        .await;
        let id = profile(&store, Some("Anything")).await;
        post_to(&app, id, "suggestion").await;
        let body = page(&app, id).await;
        assert!(!body.contains("<b>bold") && !body.contains("<i>x"));
        assert!(body.contains("&#60;b&#62;bold") && body.contains("&#60;i&#62;x"));
    }

    #[tokio::test]
    async fn a_picked_preset_is_suggested_for_the_goal() {
        let (app, store) = app().await;
        let id = profile(&store, Some("Run containers")).await;
        let reply = send(
            &app,
            post(
                &format!("/profiles/{id}/suggestion/preset"),
                "preset=DevOps+engineer",
            ),
        )
        .await;
        assert_back_to_profile(&reply, id);
        let body = page(&app, id).await;
        assert!(body.contains("The skills of “DevOps engineer”."));
        assert!(body.contains(">Kubernetes"));

        for (profile, form, status) in [
            (id, "preset=Astronaut", StatusCode::UNPROCESSABLE_ENTITY),
            (id, "preset=", StatusCode::UNPROCESSABLE_ENTITY),
            (
                ProfileId::new(99),
                "preset=DevOps+engineer",
                StatusCode::NOT_FOUND,
            ),
        ] {
            let reply = send(
                &app,
                post(&format!("/profiles/{profile}/suggestion/preset"), form),
            )
            .await;
            assert_eq!(reply.status, status, "{form}");
        }
        let reply = send(
            &app,
            post(
                &format!("/profiles/{id}/suggestion/preset"),
                "preset=Astronaut",
            ),
        )
        .await;
        assert!(reply.body.contains("Pick a preset from the list."));
        // The rejected pick left the earlier suggestion alone.
        assert!(
            page(&app, id)
                .await
                .contains("The skills of “DevOps engineer”.")
        );
    }

    #[tokio::test]
    async fn unknown_profile_or_skill_is_not_found() {
        let (app, store, _server) = with_ai(answer(&json!({"skills": ["Docker"]}))).await;
        let id = profile(&store, Some("Docker")).await;
        post_to(&app, id, "suggestion").await;
        let missing = ProfileId::new(99);
        for (profile, path) in [
            (missing, "suggestion"),
            (missing, "suggestion/accept"),
            (id, "suggestion/7/delete"),
        ] {
            let reply = post_to(&app, profile, path).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{profile}: {path}");
        }
    }
}
