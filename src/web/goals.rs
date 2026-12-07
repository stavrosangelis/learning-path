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
