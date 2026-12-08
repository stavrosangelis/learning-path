//! A profile's goals: added, reworded and deleted on the edit page, and
//! selected on the profile page, which then shows that goal.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::{Form, Router};
use serde::Deserialize;

use super::profiles::{FormPage, GoalError, GoalForm, goal, to_profile};
use super::{AppError, AppState, render, unprocessable};
use crate::domain::{Goal, GoalId, ProfileId};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles/{id}/goals", post(add))
        .route("/profiles/{id}/goals/{goal}", post(update))
        .route("/profiles/{id}/goals/{goal}/delete", post(delete))
        .route("/profiles/{id}/goal", post(select))
}

fn to_edit(id: ProfileId) -> Response {
    Redirect::to(&format!("/profiles/{id}/edit")).into_response()
}

async fn add(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<GoalForm>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    match required(&form) {
        Ok(goal) => {
            state.store.add_goal(id, &goal).await?;
            Ok(to_edit(id))
        }
        Err(message) => rejected(&state, id, None, form, message).await,
    }
}

async fn update(
    State(state): State<AppState>,
    Path((id, goal_id)): Path<(i64, i64)>,
    Form(form): Form<GoalForm>,
) -> Result<Response, AppError> {
    let (id, goal_id) = (ProfileId::new(id), GoalId::new(goal_id));
    match required(&form) {
        Ok(goal) => {
            state.store.update_goal(id, goal_id, &goal).await?;
            Ok(to_edit(id))
        }
        Err(message) => rejected(&state, id, Some(goal_id), form, message).await,
    }
}

async fn delete(
    State(state): State<AppState>,
    Path((id, goal_id)): Path<(i64, i64)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    state.store.delete_goal(id, GoalId::new(goal_id)).await?;
    Ok(to_edit(id))
}

#[derive(Deserialize)]
struct SelectForm {
    goal: i64,
}

async fn select(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(form): Form<SelectForm>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    state.store.select_goal(id, GoalId::new(form.goal)).await?;
    Ok(to_profile(id))
}

fn required(form: &GoalForm) -> Result<Goal, String> {
    goal(&form.goal_kind, &form.goal)?.ok_or_else(|| "Write the goal in your own words.".into())
}

/// The edit page again, with the reason next to the goal form that failed.
async fn rejected(
    state: &AppState,
    id: ProfileId,
    goal: Option<GoalId>,
    form: GoalForm,
    message: String,
) -> Result<Response, AppError> {
    let mut page = FormPage::edit(&state.store, &state.presets, id).await?;
    page.goal_error = Some(GoalError {
        goal,
        form,
        message,
    });
    Ok(unprocessable(render(&page)?))
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;

    use crate::domain::{
        Goal, GoalId, GoalKind, Level, ProfileDetails, ProfileId, Requirement, SkillId,
    };
    use crate::store::Store;
    use crate::web::test_support::{Reply, app, get, post, send};

    const JS: SkillId = SkillId::new(7);
    const DOCKER: SkillId = SkillId::new(13);

    async fn profile(store: &Store, name: &str) -> ProfileId {
        let details = ProfileDetails::new(name, 3).unwrap();
        store.create_profile(&details).await.unwrap()
    }

    async fn add(store: &Store, id: ProfileId, text: &str) -> GoalId {
        let goal = Goal::new(GoalKind::Role, text).unwrap();
        store.add_goal(id, &goal).await.unwrap()
    }

    async fn need(store: &Store, goal: GoalId, skill: SkillId) {
        let req = Requirement {
            skill,
            level: Level::Beginner,
        };
        store.set_goal_skill(goal, req).await.unwrap();
    }

    async fn post_form(app: &Router, path: &str, form: &str) -> Reply {
        send(app, post(path, form)).await
    }

    async fn texts(store: &Store, id: ProfileId) -> Vec<String> {
        let goals = store.goals(id).await.unwrap();
        goals.iter().map(|g| g.goal.text().to_owned()).collect()
    }

    /// The goal skills shown, by their hidden form field: the profile has no
    /// levels, so every one is in the goal's card.
    fn goal_skill_rows(body: &str) -> usize {
        body.matches("<input type=\"hidden\" name=\"skill\"")
            .count()
    }

    #[tokio::test]
    async fn goals_are_added_reworded_and_deleted_from_the_edit_page() {
        let (app, store) = app().await;
        let id = profile(&store, "Ana").await;
        let to_edit = Some(format!("/profiles/{id}/edit"));

        let reply = post_form(
            &app,
            &format!("/profiles/{id}/goals"),
            "goal_kind=role&goal=Data+engineer",
        )
        .await;
        assert_eq!(
            (reply.status, reply.location),
            (StatusCode::SEE_OTHER, to_edit.clone())
        );
        let goal = store.goals(id).await.unwrap()[0].id;
        assert!(
            send(&app, get(&format!("/profiles/{id}/edit")))
                .await
                .body
                .contains("value=\"Data engineer\"")
        );

        let reply = post_form(
            &app,
            &format!("/profiles/{id}/goals/{goal}"),
            "goal_kind=stack&goal=Rust",
        )
        .await;
        assert_eq!(
            (reply.status, reply.location),
            (StatusCode::SEE_OTHER, to_edit.clone())
        );
        assert_eq!(texts(&store, id).await, ["Rust"]);

        let reply = post_form(&app, &format!("/profiles/{id}/goals/{goal}/delete"), "").await;
        assert_eq!(
            (reply.status, reply.location),
            (StatusCode::SEE_OTHER, to_edit)
        );
        assert_eq!(texts(&store, id).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn an_invalid_goal_is_rejected_with_the_reason_and_changes_nothing() {
        let (app, store) = app().await;
        let id = profile(&store, "Ana").await;
        let goal = add(&store, id, "Data engineer").await;
        for (path, form, message) in [
            (
                "goals".to_owned(),
                "goal_kind=&goal=Rust",
                "Choose what kind of goal this is.",
            ),
            (
                "goals".to_owned(),
                "goal_kind=&goal=",
                "Write the goal in your own words.",
            ),
            (
                "goals".to_owned(),
                "goal_kind=astronaut&goal=Moon",
                "astronaut",
            ),
            (
                format!("goals/{goal}"),
                "goal_kind=role&goal=+",
                "goal is empty",
            ),
            (
                "goals".to_owned(),
                &format!("goal_kind=role&goal={}", "a".repeat(501)) as &str,
                "goal is longer than 500 characters",
            ),
        ] {
            let reply = post_form(&app, &format!("/profiles/{id}/{path}"), form).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            assert!(reply.body.contains(message), "{form}: {}", reply.body);
        }
        assert_eq!(texts(&store, id).await, ["Data engineer"]);
    }

    #[tokio::test]
    async fn another_profiles_goal_or_an_unknown_profile_is_not_found() {
        let (app, store) = app().await;
        let ana = profile(&store, "Ana").await;
        let bo = profile(&store, "Bo").await;
        let bos_goal = add(&store, bo, "Bo's goal").await;
        let missing = ProfileId::new(99);
        for (path, form) in [
            (
                format!("/profiles/{ana}/goals/{bos_goal}"),
                "goal_kind=role&goal=Mine",
            ),
            (format!("/profiles/{ana}/goals/{bos_goal}/delete"), ""),
            (
                format!("/profiles/{ana}/goal"),
                &format!("goal={bos_goal}") as &str,
            ),
            (
                format!("/profiles/{missing}/goals"),
                "goal_kind=role&goal=Mine",
            ),
        ] {
            let reply = post_form(&app, &path, form).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        }
        assert_eq!(texts(&store, bo).await, ["Bo's goal"]);
        assert_eq!(texts(&store, ana).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn the_profile_page_shows_only_the_selected_goal() {
        let (app, store) = app().await;
        let id = profile(&store, "Ana").await;
        let first = add(&store, id, "Frontend").await;
        let second = add(&store, id, "Ops").await;
        need(&store, first, JS).await;
        need(&store, second, DOCKER).await;
        need(&store, second, SkillId::new(14)).await;

        // The newest goal is selected when added.
        let body = send(&app, get(&format!("/profiles/{id}"))).await.body;
        assert_eq!(goal_skill_rows(&body), 2);
        assert!(body.contains("value=\"Docker\""));

        let reply = post_form(
            &app,
            &format!("/profiles/{id}/goal"),
            &format!("goal={first}"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
        let body = send(&app, get(&format!("/profiles/{id}"))).await.body;
        assert_eq!(goal_skill_rows(&body), 1);
        assert!(body.contains("value=\"JavaScript\""));
        assert!(body.contains(&format!(
            "<option value=\"{first}\" selected>Frontend (role)</option>"
        )));
    }

    #[tokio::test]
    async fn a_skill_two_goals_need_is_marked_shared() {
        let (app, store) = app().await;
        let id = profile(&store, "Ana").await;
        let first = add(&store, id, "Frontend").await;
        let second = add(&store, id, "Ops").await;
        need(&store, first, JS).await;
        need(&store, second, DOCKER).await;
        let page = || async { send(&app, get(&format!("/profiles/{id}"))).await.body };
        assert!(!page().await.contains(">shared</span>"));

        need(&store, second, JS).await;
        post_form(&app, &format!("/profiles/{id}/path"), "").await;
        let body = page().await;
        // In the goal's skills and in the path.
        assert_eq!(body.matches(">shared</span>").count(), 2, "{body}");
    }
}
