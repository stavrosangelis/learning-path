use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use askama::Template;
use axum::extract::{Path, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use serde::Deserialize;

use super::agent::SuggestionView;
use super::path::{ChangeView, PathView};
use super::skills::{SkillErrors, SkillsView};
use super::{AppError, AppState, render, unprocessable};
use crate::domain::{
    Gap, Goal, GoalId, GraphError, Level, Presets, Profile, ProfileDetails, ProfileId, Requirement,
    SavedGoal, SkillGraph, SkillId, UnknownVariant, analyse, with_shared,
};
use crate::llm::Provider;
use crate::store::{Hidden, Store, StoreError};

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

/// A saved profile: a summary of its details, its skills, and the selected
/// goal with its skills and path.
#[derive(Template)]
#[template(path = "profile.html")]
struct ProfilePage {
    profile: Profile,
    goals: Vec<SavedGoal>,
    /// The goal the rest of the page is about; `None` when there is none yet.
    goal: Option<SavedGoal>,
    skills: SkillsView,
    path: PathView,
    /// A provider is configured, so the suggest button asks the AI.
    ai_on: bool,
    suggestion: Option<SuggestionView>,
}

impl ProfilePage {
    fn is_selected(&self, goal: &SavedGoal) -> bool {
        self.goal
            .as_ref()
            .is_some_and(|selected| selected.id == goal.id)
    }
}

/// Creating a profile, or editing its details and goals.
#[derive(Template)]
#[template(path = "profile_form.html")]
pub(super) struct FormPage {
    /// `None` while creating a profile.
    id: Option<ProfileId>,
    form: ProfileForm,
    error: Option<String>,
    /// Preset goal texts, offered as a goal is typed; picking one lets the
    /// agent's fallback use the preset.
    preset_goals: Vec<String>,
    /// The profile's goals, while editing.
    goals: Vec<SavedGoal>,
    /// A rejected goal form, and why.
    pub goal_error: Option<GoalError>,
}

pub(super) struct GoalError {
    /// The goal that was edited; `None` for a new one.
    pub goal: Option<GoalId>,
    pub form: GoalForm,
    pub message: String,
}

impl FormPage {
    fn new(id: Option<ProfileId>, form: ProfileForm, presets: &Presets) -> Self {
        Self {
            id,
            form,
            error: None,
            preset_goals: presets.iter().map(|p| p.goal.text().to_owned()).collect(),
            goals: Vec::new(),
            goal_error: None,
        }
    }

    /// The kind and text a goal form shows (`None`: the new-goal form): what
    /// was typed if that form was rejected, else what is saved.
    fn goal_kind(&self, goal: Option<&SavedGoal>) -> &str {
        match (self.rejected(goal), goal) {
            (Some(error), _) => &error.form.goal_kind,
            (None, Some(saved)) => saved.goal.kind().as_str(),
            (None, None) => "",
        }
    }

    fn goal_text<'a>(&'a self, goal: Option<&'a SavedGoal>) -> &'a str {
        match (self.rejected(goal), goal) {
            (Some(error), _) => &error.form.goal,
            (None, Some(saved)) => saved.goal.text(),
            (None, None) => "",
        }
    }

    /// The error of this goal form, if it was the one rejected.
    fn rejected(&self, goal: Option<&SavedGoal>) -> Option<&GoalError> {
        self.goal_error
            .as_ref()
            .filter(|error| error.goal == goal.map(|g| g.id))
    }

    /// The edit page of a saved profile.
    pub(super) async fn edit(
        store: &Store,
        presets: &Presets,
        id: ProfileId,
    ) -> Result<Self, AppError> {
        let profile = store.profile(id).await?;
        Ok(Self {
            goals: store.goals(id).await?,
            ..Self::new(Some(id), profile.details.into(), presets)
        })
    }
}

/// The profile form as submitted: raw text, validated by [`ProfileForm::details`].
/// The goal fields are only on the create form, for the first goal.
#[derive(Debug, Default, Deserialize)]
struct ProfileForm {
    name: String,
    experience_years: u8,
    #[serde(default)]
    goal_kind: String,
    #[serde(default)]
    goal: String,
}

impl ProfileForm {
    fn details(&self) -> Result<(ProfileDetails, Option<Goal>), String> {
        let goal = goal(&self.goal_kind, &self.goal)?;
        let details =
            ProfileDetails::new(&self.name, self.experience_years).map_err(|e| e.to_string())?;
        Ok((details, goal))
    }
}

impl From<ProfileDetails> for ProfileForm {
    fn from(details: ProfileDetails) -> Self {
        Self {
            name: details.name().to_owned(),
            experience_years: details.experience_years(),
            ..Self::default()
        }
    }
}

/// A goal's fields as submitted.
#[derive(Debug, Default, Deserialize)]
pub(super) struct GoalForm {
    pub goal_kind: String,
    pub goal: String,
}

/// A goal from its form fields; `None` when both are empty.
pub(super) fn goal(kind: &str, text: &str) -> Result<Option<Goal>, String> {
    match (kind, text.trim()) {
        ("", "") => Ok(None),
        ("", _) => Err("Choose what kind of goal this is.".into()),
        (kind, text) => Goal::new(
            kind.parse().map_err(|e: UnknownVariant| e.to_string())?,
            text,
        )
        .map(Some)
        .map_err(|e| e.to_string()),
    }
}

/// What a goal needs: its own skills, what the profile's other goals need
/// (for shared skills), and the skills left out of its path.
#[derive(Default)]
pub(super) struct GoalNeeds {
    pub skills: Vec<Requirement>,
    pub shared: BTreeMap<SkillId, Level>,
    pub removed: BTreeSet<SkillId>,
}

impl GoalNeeds {
    pub(super) async fn load(store: &Store, goal: GoalId) -> Result<Self, StoreError> {
        Ok(Self {
            skills: store.goal_skills(goal).await?,
            shared: store.shared_skills(goal).await?,
            removed: store.removed_skills(goal).await?,
        })
    }

    /// The gaps to `levels`; a shared skill is aimed at the highest level any goal needs.
    pub(super) fn gaps(
        &self,
        graph: &SkillGraph,
        levels: &BTreeMap<SkillId, Level>,
    ) -> Result<Vec<Gap>, GraphError> {
        analyse(
            graph,
            levels,
            &with_shared(&self.skills, &self.shared),
            &self.removed,
        )
    }
}

/// The goal the profile page shows; `NotFound` when the profile has none.
pub(super) async fn selected_goal(store: &Store, id: ProfileId) -> Result<GoalId, AppError> {
    let goal = store.selected_goal(id).await?.ok_or(AppError::NotFound)?;
    Ok(goal.id)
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
    let goal = store.selected_goal(id).await?;
    let (needs, saved, suggestion, hidden) = match &goal {
        Some(goal) => (
            GoalNeeds::load(store, goal.id).await?,
            store.path(goal.id).await?,
            store.suggestion(goal.id).await?,
            store.hidden(goal.id).await?,
        ),
        None => (GoalNeeds::default(), Vec::new(), None, Hidden::default()),
    };
    let gaps = needs.gaps(&graph, &levels)?;
    render(&ProfilePage {
        profile,
        goals: store.goals(id).await?,
        goal,
        ai_on: matches!(state.llm().await?, Provider::Ready(_)),
        suggestion: suggestion
            .map(|(suggestion, positions)| SuggestionView::new(&graph, suggestion, &positions)),
        path: PathView::new(&graph, gaps, saved, &needs, &hidden),
        skills: SkillsView::new(&graph, &levels, &needs, errors),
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
    render(&FormPage::edit(&store, &presets, ProfileId::new(id)).await?)
}

async fn create(
    State(store): State<Store>,
    State(presets): State<Arc<Presets>>,
    Form(form): Form<ProfileForm>,
) -> Result<Response, AppError> {
    match form.details() {
        Ok((details, goal)) => {
            let id = store.create_profile(&details).await?;
            if let Some(goal) = goal {
                store.add_goal(id, &goal).await?;
            }
            Ok(to_profile(id))
        }
        Err(error) => Ok(unprocessable(render(&FormPage {
            error: Some(error),
            ..FormPage::new(None, form, &presets)
        })?)),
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
        Ok((details, _)) => {
            store.update_profile(id, &details).await?;
            Ok(to_profile(id))
        }
        Err(error) => {
            let page = FormPage::edit(&store, &presets, id).await?;
            Ok(unprocessable(render(&FormPage {
                form,
                error: Some(error),
                ..page
            })?))
        }
    }
}

async fn delete(State(store): State<Store>, Path(id): Path<i64>) -> Result<Redirect, AppError> {
    store.delete_profile(ProfileId::new(id)).await?;
    Ok(Redirect::to("/profiles"))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use crate::domain::{Goal, GoalKind, ProfileDetails, ProfileError, ProfileId, SavedGoal};
    use crate::store::{Store, StoreError};
    use crate::web::test_support::{app, get, post, send};

    async fn saved(store: &Store, name: &str, goal: Option<Goal>) -> ProfileId {
        let details = ProfileDetails::new(name, 4).unwrap();
        let id = store.create_profile(&details).await.unwrap();
        if let Some(goal) = goal {
            store.add_goal(id, &goal).await.unwrap();
        }
        id
    }

    #[tokio::test]
    async fn root_redirects_to_the_list() {
        let (app, _) = app().await;
        let reply = send(&app, get("/")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location.as_deref(), Some("/profiles"));
    }

    #[tokio::test]
    async fn every_page_title_names_the_app() {
        let (app, store) = app().await;
        let id = saved(&store, "Ana", None).await;
        for (path, title) in [
            ("/profiles".to_owned(), "Learning path"),
            (format!("/profiles/{id}"), "Ana · Learning path"),
            (
                format!("/profiles/{id}/edit"),
                "Edit profile · Learning path",
            ),
            ("/profiles/new".to_owned(), "New profile · Learning path"),
            ("/settings".to_owned(), "Settings · Learning path"),
            ("/skills".to_owned(), "Custom skills · Learning path"),
        ] {
            let body = send(&app, get(&path)).await.body;
            assert!(body.contains(&format!("<title>{title}</title>")), "{path}");
        }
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
        assert_eq!(store.goals(profile.id).await.unwrap(), []);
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
        let goals = store.goals(profile.id).await.unwrap();
        assert_eq!(
            goals[..],
            [SavedGoal {
                id: goals[0].id,
                goal: Goal::new(GoalKind::Role, "Backend developer").unwrap(),
            }]
        );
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
        assert!(reply.body.contains("Backend developer (role)"));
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
        let form = "name=Ana+Lee&experience_years=5";
        let reply = send(&app, post(&format!("/profiles/{id}"), form)).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
        let details = store.profile(id).await.unwrap().details;
        assert_eq!(details.name(), "Ana Lee");
        assert_eq!(details.experience_years(), 5);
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
