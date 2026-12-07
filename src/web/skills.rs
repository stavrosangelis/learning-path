use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::post;
use axum::{Form, Router};
use serde::Deserialize;

use super::profiles::{GoalNeeds, profile_page, selected_goal, to_profile};
use super::{AppError, AppState, unprocessable};
use crate::domain::path::sort_by_family;
use crate::domain::{
    GraphError, Level, ProfileId, Requirement, Skill, SkillGraph, SkillId, UnknownVariant,
};
use crate::store::{Store, StoreError};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles/{id}/skills", post(set_level))
        .route("/profiles/{id}/skills/{skill}/delete", post(delete_level))
        .route("/profiles/{id}/goal-skills", post(set_goal_skill))
        .route(
            "/profiles/{id}/goal-skills/{skill}/delete",
            post(delete_goal_skill),
        )
        .route("/profiles/{id}/custom-skills", post(add_custom_skill))
}

/// The skills sections of the profile page.
pub(super) struct SkillsView {
    /// Every skill in family order, for the autocomplete list.
    pub choices: Vec<SkillName>,
    pub levels: Vec<Row>,
    pub goal: Vec<Row>,
    pub errors: SkillErrors,
}

/// A skill in one of the profile's lists, with its level there.
pub(super) struct Row {
    pub skill: SkillName,
    pub level: Level,
    /// Another of the profile's goals needs it too.
    pub shared: bool,
}

pub(super) struct SkillName {
    pub id: SkillId,
    pub name: String,
    /// Ancestors, e.g. "JavaScript › Node.js"; empty for a root skill.
    pub family: String,
}

/// A failed form on the profile page, shown next to that form.
#[derive(Default)]
pub(super) struct SkillErrors {
    pub levels: Option<String>,
    pub goal: Option<String>,
    pub custom: Option<String>,
    /// A failed suggest or accept.
    pub suggestion: Option<String>,
}

impl SkillsView {
    pub(super) fn new(
        graph: &SkillGraph,
        levels: &BTreeMap<SkillId, Level>,
        goal: &GoalNeeds,
        errors: SkillErrors,
    ) -> Self {
        let rows = |pairs: Vec<(SkillId, Level)>, shared: &dyn Fn(SkillId) -> bool| {
            let mut rows: Vec<_> = pairs
                .into_iter()
                .map(|(id, level)| Row {
                    skill: SkillName::new(graph, id),
                    level,
                    shared: shared(id),
                })
                .collect();
            sort_by_family(graph, &mut rows, |row| row.skill.id);
            rows
        };
        Self {
            choices: choices(graph, graph.skills()),
            levels: rows(
                levels.iter().map(|(&id, &level)| (id, level)).collect(),
                &|_| false,
            ),
            goal: rows(
                goal.skills
                    .iter()
                    .map(|req| (req.skill, req.level))
                    .collect(),
                &|id| goal.shared.contains_key(&id),
            ),
            errors,
        }
    }
}

/// `skills` named with their families, in family order.
pub(super) fn choices<'g>(
    graph: &SkillGraph,
    skills: impl Iterator<Item = &'g Skill>,
) -> Vec<SkillName> {
    let mut names: Vec<_> = skills
        .map(|skill| SkillName::new(graph, skill.id))
        .collect();
    sort_by_family(graph, &mut names, |skill| skill.id);
    names
}

impl SkillName {
    pub(super) fn new(graph: &SkillGraph, id: SkillId) -> Self {
        let mut lineage = graph.lineage(id);
        let name = lineage
            .pop()
            .map_or_else(|| id.to_string(), |skill| skill.name.clone());
        let family = lineage
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>()
            .join(" › ");
        Self { id, name, family }
    }
}

/// Adds a skill to a list, or changes its level.
#[derive(Deserialize)]
struct SkillForm {
    /// Typed or picked from the autocomplete list.
    skill: String,
    level: String,
}

impl SkillForm {
    fn requirement(&self, graph: &SkillGraph) -> Result<Requirement, String> {
        Ok(Requirement {
            skill: find(graph, &self.skill)?.id,
            level: self
                .level
                .parse()
                .map_err(|e: UnknownVariant| e.to_string())?,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct CustomSkillForm {
    pub name: String,
    /// Empty for a new root skill.
    pub parent: String,
}

fn find<'g>(graph: &'g SkillGraph, name: &str) -> Result<&'g Skill, String> {
    graph.find_by_name(name).ok_or_else(|| {
        format!(
            "“{}” isn't in the skill list. Pick one from the suggestions, or add it as a custom skill.",
            name.trim()
        )
    })
}

async fn set_level(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<SkillForm>,
) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    match form.requirement(&store.skill_graph().await?) {
        Ok(req) => {
            store.set_level(id, req.skill, req.level).await?;
            Ok(to_profile(id))
        }
        Err(error) => {
            let errors = SkillErrors {
                levels: Some(error),
                ..SkillErrors::default()
            };
            rejected(&state, id, errors).await
        }
    }
}

async fn delete_level(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store.delete_level(id, SkillId::new(skill)).await?;
    Ok(to_profile(id))
}

async fn set_goal_skill(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<SkillForm>,
) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    let goal = selected_goal(store, id).await?;
    match form.requirement(&store.skill_graph().await?) {
        Ok(req) => {
            store.set_goal_skill(goal, req).await?;
            Ok(to_profile(id))
        }
        Err(error) => {
            let errors = SkillErrors {
                goal: Some(error),
                ..SkillErrors::default()
            };
            rejected(&state, id, errors).await
        }
    }
}

async fn delete_goal_skill(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store
        .delete_goal_skill(selected_goal(&store, id).await?, SkillId::new(skill))
        .await?;
    Ok(to_profile(id))
}

/// Custom skills are shared by all profiles; the form sits on the profile page
/// because that is where a missing skill is noticed.
async fn add_custom_skill(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<CustomSkillForm>,
) -> Result<Response, AppError> {
    let store = &state.store;
    let id = ProfileId::new(id);
    // The skill is shared, so don't add it through a profile that doesn't exist.
    store.profile(id).await?;
    let Err(error) = add_custom(store, &form).await? else {
        return Ok(to_profile(id));
    };
    let errors = SkillErrors {
        custom: Some(error),
        ..SkillErrors::default()
    };
    rejected(&state, id, errors).await
}

/// Checks and adds a custom skill; the inner `Err` says why the form was rejected.
pub(super) async fn add_custom(
    store: &Store,
    form: &CustomSkillForm,
) -> Result<Result<(), String>, AppError> {
    let graph = store.skill_graph().await?;
    let parent = match custom_parent(&graph, form) {
        Ok(parent) => parent,
        Err(error) => return Ok(Err(error)),
    };
    match store.add_custom_skill(&form.name, parent).await {
        Ok(_) => Ok(Ok(())),
        // Another request took the name since the check.
        Err(StoreError::Duplicate) => Ok(Err(duplicate(&form.name))),
        Err(other) => Err(other.into()),
    }
}

/// Validates the new skill and returns its parent's ID.
fn custom_parent(graph: &SkillGraph, form: &CustomSkillForm) -> Result<Option<SkillId>, String> {
    let parent = parent_named(graph, &form.parent)?;
    graph
        .check_custom(&form.name, parent.map(|p| p.id))
        .map_err(|err| explain(err, &form.name, parent))?;
    Ok(parent.map(|p| p.id))
}

/// The skill a parent field names; `None` when it is empty.
pub(super) fn parent_named<'g>(
    graph: &'g SkillGraph,
    name: &str,
) -> Result<Option<&'g Skill>, String> {
    match name.trim() {
        "" => Ok(None),
        name => find(graph, name).map(Some),
    }
}

/// Why a custom skill named `name` can't go under `parent`, for the user.
pub(super) fn explain(err: GraphError, name: &str, parent: Option<&Skill>) -> String {
    match (err, parent) {
        (GraphError::DuplicateName(_), _) => duplicate(name),
        (GraphError::TooDeep(_), Some(parent)) => format!(
            "“{}” can't go under “{}”: skills nest at most three levels, and never under themselves.",
            name.trim(),
            parent.name
        ),
        (other, _) => other.to_string(),
    }
}

/// The profile page again, with the reason next to the form that failed.
pub(super) async fn rejected(
    state: &AppState,
    id: ProfileId,
    errors: SkillErrors,
) -> Result<Response, AppError> {
    Ok(unprocessable(profile_page(state, id, errors).await?))
}

pub(super) fn duplicate(name: &str) -> String {
    format!("“{}” already exists in the skill list.", name.trim())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use axum::Router;
    use axum::http::StatusCode;

    use crate::domain::{Level, ProfileId, Requirement, SkillId};
    use crate::store::Store;
    use crate::store::test_support::profile_with_goal;
    use crate::web::test_support::{Reply, app, get, goal, post, send};

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);
    const NODE: SkillId = SkillId::new(33);

    async fn with_profile() -> (Router, Store, ProfileId) {
        let (app, store) = app().await;
        let (id, _) = profile_with_goal(&store, "Ana").await;
        (app, store, id)
    }

    async fn post_to(app: &Router, id: ProfileId, path: &str, form: &str) -> Reply {
        send(app, post(&format!("/profiles/{id}/{path}"), form)).await
    }

    fn assert_back_to_profile(reply: &Reply, id: ProfileId) {
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
    }

    /// Where `text` first appears on the page; panics if it doesn't.
    fn at(body: &str, text: &str) -> usize {
        body.find(text)
            .unwrap_or_else(|| panic!("{text:?} not on the page"))
    }

    #[tokio::test]
    async fn levels_are_added_changed_and_removed() {
        let (app, store, id) = with_profile().await;
        let reply = post_to(&app, id, "skills", "skill=TypeScript&level=beginner").await;
        assert_back_to_profile(&reply, id);
        post_to(&app, id, "skills", "skill=TypeScript&level=advanced").await;
        post_to(&app, id, "skills", "skill=JavaScript&level=intermediate").await;
        assert_eq!(
            store.levels(id).await.unwrap(),
            BTreeMap::from([(JS, Level::Intermediate), (TS, Level::Advanced)])
        );

        let reply = post_to(&app, id, &format!("skills/{TS}/delete"), "").await;
        assert_back_to_profile(&reply, id);
        assert_eq!(
            store.levels(id).await.unwrap(),
            BTreeMap::from([(JS, Level::Intermediate)])
        );
    }

    #[tokio::test]
    async fn goal_skills_are_added_changed_and_removed() {
        let (app, store, id) = with_profile().await;
        let reply = post_to(&app, id, "goal-skills", "skill=Node.js&level=beginner").await;
        assert_back_to_profile(&reply, id);
        post_to(&app, id, "goal-skills", "skill=Node.js&level=advanced").await;
        let need = |skill, level| Requirement { skill, level };
        assert_eq!(
            store.goal_skills(goal(&store, id).await).await.unwrap(),
            [need(NODE, Level::Advanced)]
        );

        let reply = post_to(&app, id, &format!("goal-skills/{NODE}/delete"), "").await;
        assert_back_to_profile(&reply, id);
        assert_eq!(store.goal_skills(goal(&store, id).await).await.unwrap(), []);
    }

    #[tokio::test]
    async fn skill_names_match_ignoring_case_and_spaces() {
        let (app, store, id) = with_profile().await;
        post_to(&app, id, "skills", "skill=++typescript+&level=beginner").await;
        assert_eq!(
            store.levels(id).await.unwrap(),
            BTreeMap::from([(TS, Level::Beginner)])
        );
    }

    #[tokio::test]
    async fn unknown_skill_or_level_is_shown_next_to_its_form_and_saves_nothing() {
        let (app, store, id) = with_profile().await;
        for (path, form, reason) in [
            ("skills", "skill=Rustt&level=beginner", "“Rustt” isn"),
            ("skills", "skill=SQL&level=expert", "unknown level"),
            ("goal-skills", "skill=Rustt&level=beginner", "“Rustt” isn"),
        ] {
            let reply = post_to(&app, id, path, form).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            let error = at(&reply.body, reason);
            let goal_card = at(&reply.body, "What the goal needs");
            let custom = at(&reply.body, "Missing a skill?");
            if path == "skills" {
                assert!(error < goal_card, "{form}: shown under the wrong list");
            } else {
                assert!(goal_card < error && error < custom, "{form}: wrong list");
            }
        }
        assert_eq!(store.levels(id).await.unwrap(), BTreeMap::new());
        assert_eq!(store.goal_skills(goal(&store, id).await).await.unwrap(), []);
    }

    #[tokio::test]
    async fn custom_skills_are_added_at_the_root_or_under_a_parent() {
        let (app, store, id) = with_profile().await;
        let reply = post_to(&app, id, "custom-skills", "name=Rust&parent=").await;
        assert_back_to_profile(&reply, id);
        post_to(&app, id, "custom-skills", "name=Axum&parent=rust").await;

        let graph = store.skill_graph().await.unwrap();
        let rust = graph.find_by_name("Rust").unwrap();
        let axum = graph.find_by_name("Axum").unwrap();
        assert_eq!((rust.id, rust.parent), (SkillId::FIRST_CUSTOM, None));
        assert_eq!(axum.parent, Some(rust.id));

        // Usable straight away, by name.
        post_to(&app, id, "skills", "skill=Axum&level=beginner").await;
        assert_eq!(store.levels(id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn rejected_custom_skills_explain_why_and_add_nothing() {
        let (app, store, id) = with_profile().await;
        post_to(&app, id, "custom-skills", "name=Rust&parent=").await;
        for (form, reason) in [
            ("name=RUST&parent=", "“RUST” already exists"),
            ("name=typescript&parent=", "“typescript” already exists"),
            ("name=+&parent=", "skill name is empty"),
            ("name=Turbo&parent=Nope", "“Nope” isn"),
            (
                "name=Turbo&parent=Next.js",
                "“Turbo” can&#39;t go under “Next.js”",
            ),
        ] {
            let reply = post_to(&app, id, "custom-skills", form).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            assert!(at(&reply.body, reason) > at(&reply.body, "Missing a skill?"));
            // The folded section opens so the reason is visible.
            assert!(reply.body.contains("shadow-sm\" open>"), "{form}");
        }
        assert_eq!(store.skill_graph().await.unwrap().skills().count(), 101);
    }

    #[tokio::test]
    async fn lists_and_suggestions_are_in_family_order() {
        let (app, store, id) = with_profile().await;
        for skill in [TS, SkillId::new(113), JS] {
            store.set_level(id, skill, Level::Beginner).await.unwrap();
        }
        let body = send(&app, get(&format!("/profiles/{id}"))).await.body;
        let row = |name: &str| at(&body, &format!(">{name}</div>"));
        assert!(row("JavaScript") < row("Next.js"));
        assert!(row("Next.js") < row("TypeScript"));
        // A child row names its family.
        assert!(body.contains(">JavaScript › Node.js</div>"));

        let choice = |name: &str| at(&body, &format!("<option value=\"{name}\">"));
        assert!(choice("JavaScript") < choice("Node.js"));
        assert!(choice("Node.js") < choice("Next.js"));
        assert!(choice("Next.js") < choice("TypeScript"));
        assert!(body.contains("<option value=\"TypeScript\">JavaScript › TypeScript</option>"));
    }

    #[tokio::test]
    async fn unknown_profile_is_not_found() {
        let (app, store) = app().await;
        let missing = ProfileId::new(99);
        for (path, form) in [
            ("skills", "skill=SQL&level=beginner"),
            ("skills", "skill=Nope&level=beginner"),
            ("goal-skills", "skill=SQL&level=beginner"),
            ("custom-skills", "name=Rust&parent="),
        ] {
            let reply = post_to(&app, missing, path, form).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}: {form}");
        }
        assert!(
            store
                .skill_graph()
                .await
                .unwrap()
                .find_by_name("Rust")
                .is_none()
        );
    }

    #[tokio::test]
    async fn html_in_a_custom_skill_name_is_escaped() {
        let (app, _, id) = with_profile().await;
        post_to(
            &app,
            id,
            "custom-skills",
            "name=%3Cb%3Ebold%3C%2Fb%3E&parent=",
        )
        .await;
        let body = send(&app, get(&format!("/profiles/{id}"))).await.body;
        assert!(!body.contains("<b>bold"));
        assert!(body.contains("&#60;b&#62;bold"));
    }
}
