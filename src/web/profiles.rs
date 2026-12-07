use askama::Template;
use axum::extract::{Path, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use serde::Deserialize;
use std::sync::Arc;

use super::agent::SuggestionView;
use super::path::{ChangeView, PathView};
use super::skills::{SkillErrors, SkillsView};
use super::{AppError, AppState, render, unprocessable};
use crate::domain::{Goal, Presets, Profile, ProfileDetails, ProfileId, UnknownVariant, analyse};
use crate::llm::Provider;
use crate::store::Store;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(|| async { Redirect::to("/profiles") }))
        .route("/profiles", get(list).post(create))
        .route("/profiles/new", get(new_form))
        .route("/profiles/{id}", get(show).post(update))
        .route("/profiles/{id}/edit", get(edit_form))
        .route("/profiles/{id}/delete", post(delete))
}

#[derive(Template)]
#[template(path = "profiles.html")]
struct ListPage {
    profiles: Vec<Profile>,
}

/// A saved profile: a summary of its details, its skills and its goal.
#[derive(Template)]
#[template(path = "profile.html")]
struct ProfilePage {
    profile: Profile,
    skills: SkillsView,
    path: PathView,
    /// A provider is configured; without one only presets are offered.
    ai_on: bool,
    /// Preset names, to pick from.
    presets: Vec<String>,
    suggestion: Option<SuggestionView>,
}

/// Creating a profile, or editing its details.
#[derive(Template)]
#[template(path = "profile_form.html")]
struct FormPage {
    /// `None` while creating a profile.
    id: Option<ProfileId>,
    form: ProfileForm,
    error: Option<String>,
    /// Preset goal texts, offered as the goal is typed; picking one lets the
    /// agent's fallback use the preset.
    preset_goals: Vec<String>,
}

impl FormPage {
    fn new(id: Option<ProfileId>, form: ProfileForm, presets: &Presets) -> Self {
        Self {
            id,
            form,
            error: None,
            preset_goals: presets.iter().map(|p| p.goal.text().to_owned()).collect(),
        }
    }
}

/// The profile form as submitted: raw text, validated by [`ProfileForm::details`].
#[derive(Debug, Default, Deserialize)]
struct ProfileForm {
    name: String,
    experience_years: u8,
    /// Empty when the profile has no goal.
    goal_kind: String,
    goal: String,
}

impl ProfileForm {
    fn details(&self) -> Result<ProfileDetails, String> {
        let goal = match (self.goal_kind.as_str(), self.goal.trim()) {
            ("", "") => None,
            ("", _) => return Err("Choose what kind of goal this is.".into()),
            (kind, text) => Some(
                Goal::new(
                    kind.parse().map_err(|e: UnknownVariant| e.to_string())?,
                    text,
                )
                .map_err(|e| e.to_string())?,
            ),
        };
        ProfileDetails::new(&self.name, self.experience_years, goal).map_err(|e| e.to_string())
    }
}

impl From<ProfileDetails> for ProfileForm {
    fn from(details: ProfileDetails) -> Self {
        Self {
            name: details.name().to_owned(),
            experience_years: details.experience_years(),
            goal_kind: details
                .goal()
                .map_or_else(String::new, |g| g.kind().as_str().to_owned()),
            goal: details
                .goal()
                .map_or_else(String::new, |g| g.text().to_owned()),
        }
    }
}

/// A saved profile's page. `errors` says which skills form was rejected, if any.
pub(super) async fn profile_page(
    state: &AppState,
    id: ProfileId,
    errors: SkillErrors,
) -> Result<Html<String>, AppError> {
    let store = &state.store;
    let profile = store.profile(id).await?;
    let graph = store.skill_graph().await?;
    let levels = store.levels(id).await?;
    let goal = store.goal_skills(id).await?;
    let removed = store.removed_skills(id).await?;
    let gaps = analyse(&graph, &levels, &goal, &removed)?;
    let suggestion = store
        .suggestion(id)
        .await?
        .map(|(suggestion, positions)| SuggestionView::new(&graph, suggestion, &positions));
    render(&ProfilePage {
        profile,
        ai_on: matches!(state.llm().await?, Provider::Ready(_)),
        presets: state.presets.iter().map(|p| p.name.clone()).collect(),
        suggestion,
        path: PathView::new(&graph, gaps, store.path(id).await?, &removed),
        skills: SkillsView::new(&graph, &levels, &goal, errors),
    })
}

pub(super) fn to_profile(id: ProfileId) -> Response {
    Redirect::to(&format!("/profiles/{id}")).into_response()
}

async fn list(State(store): State<Store>) -> Result<Html<String>, AppError> {
    render(&ListPage {
        profiles: store.profiles().await?,
    })
}

async fn new_form(State(presets): State<Arc<Presets>>) -> Result<Html<String>, AppError> {
    render(&FormPage::new(None, ProfileForm::default(), &presets))
}

async fn show(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Html<String>, AppError> {
    profile_page(&state, ProfileId::new(id), SkillErrors::default()).await
}

async fn edit_form(
    State(store): State<Store>,
    State(presets): State<Arc<Presets>>,
    Path(id): Path<i64>,
) -> Result<Html<String>, AppError> {
    let profile = store.profile(ProfileId::new(id)).await?;
    render(&FormPage::new(
        Some(profile.id),
        profile.details.into(),
        &presets,
    ))
}

async fn create(
    State(store): State<Store>,
    State(presets): State<Arc<Presets>>,
    Form(form): Form<ProfileForm>,
) -> Result<Response, AppError> {
    match form.details() {
        Ok(details) => Ok(to_profile(store.create_profile(&details).await?)),
        Err(error) => invalid(None, form, error, &presets),
    }
}

async fn update(
    State(store): State<Store>,
    State(presets): State<Arc<Presets>>,
    Path(id): Path<i64>,
    Form(form): Form<ProfileForm>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    match form.details() {
        Ok(details) => {
            store.update_profile(id, &details).await?;
            Ok(to_profile(id))
        }
        Err(error) => invalid(Some(id), form, error, &presets),
    }
}

async fn delete(State(store): State<Store>, Path(id): Path<i64>) -> Result<Redirect, AppError> {
    store.delete_profile(ProfileId::new(id)).await?;
    Ok(Redirect::to("/profiles"))
}

/// Shows the form again with what the user typed and why it was rejected.
fn invalid(
    id: Option<ProfileId>,
    form: ProfileForm,
    error: String,
    presets: &Presets,
) -> Result<Response, AppError> {
    Ok(unprocessable(render(&FormPage {
        error: Some(error),
        ..FormPage::new(id, form, presets)
    })?))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use crate::domain::{Goal, GoalKind, ProfileDetails, ProfileError, ProfileId};
    use crate::store::{Store, StoreError};
    use crate::web::test_support::{app, get, post, send};

    async fn saved(store: &Store, name: &str, goal: Option<Goal>) -> ProfileId {
        let details = ProfileDetails::new(name, 4, goal).unwrap();
        store.create_profile(&details).await.unwrap()
    }

    #[tokio::test]
    async fn root_redirects_to_the_list() {
        let (app, _) = app().await;
        let reply = send(&app, get("/")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location.as_deref(), Some("/profiles"));
    }

    #[tokio::test]
    async fn list_starts_empty() {
        let (app, _) = app().await;
        let reply = send(&app, get("/profiles")).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains("No profiles yet."));
    }

    #[tokio::test]
    async fn list_shows_profiles_by_name() {
        let (app, store) = app().await;
        let zoe = saved(&store, "Zoe", None).await;
        let ana = saved(&store, "Ana", None).await;
        let body = send(&app, get("/profiles")).await.body;
        let ana_at = body.find(&format!("/profiles/{ana}\">Ana")).unwrap();
        let zoe_at = body.find(&format!("/profiles/{zoe}\">Zoe")).unwrap();
        assert!(ana_at < zoe_at);
    }

    #[tokio::test]
    async fn create_without_goal_saves_and_redirects() {
        let (app, store) = app().await;
        let reply = send(
            &app,
            post("/profiles", "name=Ana&experience_years=3&goal_kind=&goal="),
        )
        .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        let profiles = store.profiles().await.unwrap();
        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(reply.location, Some(format!("/profiles/{}", profile.id)));
        assert_eq!(profile.details.name(), "Ana");
        assert_eq!(profile.details.experience_years(), 3);
        assert_eq!(profile.details.goal(), None);
    }

    #[tokio::test]
    async fn create_with_goal_saves_it() {
        let (app, store) = app().await;
        let form = "name=Ana&experience_years=3&goal_kind=role&goal=Backend+developer";
        assert_eq!(
            send(&app, post("/profiles", form)).await.status,
            StatusCode::SEE_OTHER
        );
        let profile = store.profiles().await.unwrap().remove(0);
        let goal = profile.details.goal().unwrap();
        assert_eq!(goal.kind(), GoalKind::Role);
        assert_eq!(goal.text(), "Backend developer");
    }

    #[tokio::test]
    async fn the_goal_field_offers_the_preset_goals() {
        let (app, store) = app().await;
        let id = saved(&store, "Ana", None).await;
        for uri in ["/profiles/new".to_owned(), format!("/profiles/{id}/edit")] {
            let body = send(&app, get(&uri)).await.body;
            assert!(
                body.contains(
                    r#"<option value="DevOps engineer running containers in the cloud">"#
                ),
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn invalid_input_shows_the_form_again_with_the_reason() {
        let cases = [
            (
                "name=Ana&experience_years=3&goal_kind=&goal=Rust",
                "Choose what kind of goal this is.".to_owned(),
            ),
            (
                "name=+&experience_years=3&goal_kind=&goal=",
                ProfileError::EmptyName.to_string(),
            ),
            (
                "name=Ana&experience_years=3&goal_kind=role&goal=+",
                ProfileError::EmptyGoal.to_string(),
            ),
            (
                "name=Ana&experience_years=3&goal_kind=boss&goal=Rust",
                "unknown goal kind".to_owned(),
            ),
            (
                "name=Ana&experience_years=71&goal_kind=&goal=",
                ProfileError::TooMuchExperience.to_string(),
            ),
        ];
        let (app, store) = app().await;
        for (form, reason) in cases {
            let reply = send(&app, post("/profiles", form)).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            assert!(reply.body.contains(&reason), "{form}: {reason}");
        }
        assert_eq!(store.profiles().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn invalid_input_keeps_what_was_typed() {
        let (app, _) = app().await;
        let form = "name=Ana&experience_years=3&goal_kind=&goal=Learn+Rust";
        let body = send(&app, post("/profiles", form)).await.body;
        assert!(body.contains(r#"value="Ana""#));
        assert!(body.contains(r#"value="Learn Rust""#));
    }

    #[tokio::test]
    async fn non_numeric_years_are_rejected() {
        let (app, store) = app().await;
        let form = "name=Ana&experience_years=lots&goal_kind=&goal=";
        let reply = send(&app, post("/profiles", form)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(store.profiles().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn edit_form_shows_the_saved_values() {
        let (app, store) = app().await;
        let goal = Goal::new(GoalKind::Project, "Ship a CLI").unwrap();
        let id = saved(&store, "Ana", Some(goal)).await;
        let reply = send(&app, get(&format!("/profiles/{id}/edit"))).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains(r#"value="Ana""#));
        assert!(reply.body.contains(r#"value="4""#));
        assert!(reply.body.contains(r#"value="project" selected"#));
        assert!(reply.body.contains(r#"value="Ship a CLI""#));
    }

    #[tokio::test]
    async fn profile_page_summarises_the_details_and_links_to_edit() {
        let (app, store) = app().await;
        let goal = Goal::new(GoalKind::Role, "Backend developer").unwrap();
        let id = saved(&store, "Ana", Some(goal)).await;
        let reply = send(&app, get(&format!("/profiles/{id}"))).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains("4 years of experience"));
        assert!(reply.body.contains("Goal (role): Backend developer"));
        assert!(
            reply
                .body
                .contains(&format!(r#"href="/profiles/{id}/edit""#))
        );
        // Details are edited on their own page, not here.
        assert!(!reply.body.contains(r#"name="experience_years""#));
    }

    #[tokio::test]
    async fn update_saves_the_changes() {
        let (app, store) = app().await;
        let id = saved(&store, "Ana", None).await;
        let form = "name=Ana+Lee&experience_years=5&goal_kind=stack&goal=Rust";
        let reply = send(&app, post(&format!("/profiles/{id}"), form)).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
        let details = store.profile(id).await.unwrap().details;
        assert_eq!(details.name(), "Ana Lee");
        assert_eq!(details.experience_years(), 5);
        assert_eq!(details.goal().map(Goal::kind), Some(GoalKind::Stack));
    }

    #[tokio::test]
    async fn invalid_update_changes_nothing() {
        let (app, store) = app().await;
        let id = saved(&store, "Ana", None).await;
        let form = "name=+&experience_years=5&goal_kind=&goal=";
        let reply = send(&app, post(&format!("/profiles/{id}"), form)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(store.profile(id).await.unwrap().details.name(), "Ana");
    }

    #[tokio::test]
    async fn delete_removes_the_profile_and_returns_to_the_list() {
        let (app, store) = app().await;
        let id = saved(&store, "Ana", None).await;
        let reply = send(&app, post(&format!("/profiles/{id}/delete"), "")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location.as_deref(), Some("/profiles"));
        assert!(matches!(store.profile(id).await, Err(StoreError::NotFound)));
    }

    #[tokio::test]
    async fn unknown_profile_is_not_found() {
        let (app, _) = app().await;
        let form = "name=Ana&experience_years=3&goal_kind=&goal=";
        for request in [
            get("/profiles/99"),
            get("/profiles/99/edit"),
            post("/profiles/99", form),
            post("/profiles/99/delete", ""),
        ] {
            assert_eq!(send(&app, request).await.status, StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn html_in_a_name_is_escaped() {
        let (app, store) = app().await;
        let id = saved(&store, "<script>alert(1)</script>", None).await;
        for page in ["/profiles".to_owned(), format!("/profiles/{id}")] {
            let body = send(&app, get(&page)).await.body;
            assert!(!body.contains("<script>alert"), "{page}");
            assert!(body.contains("&#60;script&#62;"), "{page}");
        }
    }
}
