use askama::Template;
use axum::extract::{Path, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use serde::Deserialize;

use super::skills::{
    CustomSkillForm, SkillName, add_custom, choices, duplicate, explain, parent_named,
};
use super::{AppError, AppState, render, unprocessable};
use crate::domain::{Skill, SkillGraph, SkillId};
use crate::store::{Store, StoreError};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/skills", get(show).post(add))
        .route("/skills/{skill}", post(edit))
        .route("/skills/{skill}/delete", post(remove))
}

/// The custom skills, shared by all profiles; taxonomy skills can't be changed.
#[derive(Template)]
#[template(path = "skills.html")]
struct SkillsPage {
    rows: Vec<Row>,
    /// Every skill, for the parent field's autocomplete list.
    choices: Vec<SkillName>,
    /// The add form as sent, when it was rejected.
    new_name: String,
    new_parent: String,
    add_error: Option<String>,
}

struct Row {
    skill: SkillName,
    /// The parent's name, or empty for a root skill.
    parent: String,
    /// Why the last edit or removal of this skill failed.
    error: Option<String>,
    /// How many profiles use the skill, when removing it needs a yes.
    confirm: Option<u32>,
}

/// What the page says next to one skill after a form on it.
enum Notice {
    Error(String),
    Confirm(u32),
}

#[derive(Deserialize)]
struct EditForm {
    name: String,
    /// Empty to make it a root skill.
    parent: String,
}

#[derive(Deserialize)]
struct RemoveForm {
    /// Set by the "remove everywhere" button, once the user has seen who uses it.
    #[serde(default)]
    confirm: bool,
}

async fn show(State(store): State<Store>) -> Result<Html<String>, AppError> {
    page(&store.skill_graph().await?, None, None)
}

async fn add(
    State(store): State<Store>,
    Form(form): Form<CustomSkillForm>,
) -> Result<Response, AppError> {
    match add_custom(&store, &form).await? {
        Ok(()) => Ok(to_skills()),
        Err(error) => Ok(unprocessable(page(
            &store.skill_graph().await?,
            None,
            Some((form, error)),
        )?)),
    }
}

async fn edit(
    State(store): State<Store>,
    Path(id): Path<u32>,
    Form(form): Form<EditForm>,
) -> Result<Response, AppError> {
    let id = SkillId::new(id);
    let graph = store.skill_graph().await?;
    custom(&graph, id)?;
    let error = match parent_named(&graph, &form.parent).and_then(|parent| {
        graph
            .check_edit(id, &form.name, parent.map(|p| p.id))
            .map_err(|err| explain(err, &form.name, parent))
            .map(|()| parent.map(|p| p.id))
    }) {
        Ok(parent) => match store.edit_custom_skill(id, &form.name, parent).await {
            Ok(()) => return Ok(to_skills()),
            // Another request took the name since the check.
            Err(StoreError::Duplicate) => duplicate(&form.name),
            Err(other) => return Err(other.into()),
        },
        Err(error) => error,
    };
    Ok(unprocessable(page(
        &graph,
        Some((id, Notice::Error(error))),
        None,
    )?))
}

/// Removes an unused skill straight away; one that profiles use is removed
/// from them too, but only once the user confirms.
async fn remove(
    State(store): State<Store>,
    Path(id): Path<u32>,
    Form(form): Form<RemoveForm>,
) -> Result<Response, AppError> {
    let id = SkillId::new(id);
    let graph = store.skill_graph().await?;
    let name = &custom(&graph, id)?.name;
    if graph.children(id).next().is_some() {
        let error = format!("“{name}” has skills under it: move or remove those first.");
        return Ok(unprocessable(page(
            &graph,
            Some((id, Notice::Error(error))),
            None,
        )?));
    }
    let users = store.skill_users(id).await?;
    if users > 0 && !form.confirm {
        return Ok(page(&graph, Some((id, Notice::Confirm(users))), None)?.into_response());
    }
    store.delete_custom_skill(id).await?;
    Ok(to_skills())
}

/// The custom skill `id`; taxonomy and unknown skills are not found.
fn custom(graph: &SkillGraph, id: SkillId) -> Result<&Skill, AppError> {
    graph
        .get(id)
        .filter(|skill| skill.id.is_custom())
        .ok_or(AppError::NotFound)
}

fn page(
    graph: &SkillGraph,
    mut notice: Option<(SkillId, Notice)>,
    add: Option<(CustomSkillForm, String)>,
) -> Result<Html<String>, AppError> {
    let rows = choices(graph, graph.skills().filter(|skill| skill.id.is_custom()))
        .into_iter()
        .map(|skill| {
            let parent = graph
                .get(skill.id)
                .and_then(|s| s.parent)
                .and_then(|parent| graph.get(parent))
                .map_or_else(String::new, |parent| parent.name.clone());
            let (error, confirm) = match notice.take_if(|(id, _)| *id == skill.id) {
                Some((_, Notice::Error(error))) => (Some(error), None),
                Some((_, Notice::Confirm(users))) => (None, Some(users)),
                None => (None, None),
            };
            Row {
                skill,
                parent,
                error,
                confirm,
            }
        })
        .collect();
    render(&SkillsPage {
        rows,
        choices: choices(graph, graph.skills()),
        new_name: add
            .as_ref()
            .map_or_else(String::new, |(form, _)| form.name.clone()),
        new_parent: add
            .as_ref()
            .map_or_else(String::new, |(form, _)| form.parent.clone()),
        add_error: add.map(|(_, error)| error),
    })
}

fn to_skills() -> Response {
    Redirect::to("/skills").into_response()
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;

    use crate::domain::{Level, ProfileDetails, SkillId};
    use crate::store::Store;
    use crate::web::test_support::{Reply, app, get, post, send};

    const JS: SkillId = SkillId::new(7);

    /// The app with custom Rust → Axum.
    async fn with_custom() -> (Router, Store, SkillId, SkillId) {
        let (app, store) = app().await;
        let rust = store.add_custom_skill("Rust", None).await.unwrap();
        let axum = store.add_custom_skill("Axum", Some(rust)).await.unwrap();
        (app, store, rust, axum)
    }

    fn assert_back_to_skills(reply: &Reply) {
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
        assert_eq!(reply.location.as_deref(), Some("/skills"));
    }

    #[tokio::test]
    async fn lists_only_custom_skills_with_their_parents() {
        let (app, _, rust, axum) = with_custom().await;
        let body = send(&app, get("/skills")).await.body;
        assert!(body.contains(&format!("action=\"/skills/{rust}\"")));
        assert!(body.contains(&format!("action=\"/skills/{axum}\"")));
        assert!(!body.contains(&format!("action=\"/skills/{JS}\"")));
        assert!(body.contains("name=\"parent\" value=\"Rust\""));

        let (empty, _) = crate::web::test_support::app().await;
        assert!(
            send(&empty, get("/skills"))
                .await
                .body
                .contains("No custom skills yet")
        );
    }

    #[tokio::test]
    async fn adds_a_skill_at_the_root_or_under_a_parent() {
        let (app, store, rust, _) = with_custom().await;
        assert_back_to_skills(&send(&app, post("/skills", "name=Tokio&parent=rust")).await);
        assert_back_to_skills(&send(&app, post("/skills", "name=Go+kit&parent=")).await);
        let graph = store.skill_graph().await.unwrap();
        assert_eq!(graph.find_by_name("Tokio").unwrap().parent, Some(rust));
        assert_eq!(graph.find_by_name("go kit").unwrap().parent, None);
    }

    #[tokio::test]
    async fn a_rejected_add_says_why_keeps_the_input_and_adds_nothing() {
        let (app, store, _, _) = with_custom().await;
        for (form, reason) in [
            (
                "name=rust&parent=",
                "“rust” already exists in the skill list.",
            ),
            ("name=TypeScript&parent=", "“TypeScript” already exists"),
            ("name=+&parent=", "skill name is empty"),
            (
                "name=Tokio&parent=Nope",
                "“Nope” isn&#39;t in the skill list",
            ),
            (
                "name=Tokio&parent=Next.js",
                "“Tokio” can&#39;t go under “Next.js”",
            ),
        ] {
            let reply = send(&app, post("/skills", form)).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            assert!(reply.body.contains(reason), "{form}");
            let name = &form["name=".len()..form.find('&').unwrap()].replace('+', " ");
            assert!(reply.body.contains(&format!("name=\"name\" value=\"{name}\" required maxlength=\"100\" placeholder=\"New skill\"")), "{form}");
        }
        assert_eq!(store.skill_graph().await.unwrap().skills().count(), 102);
    }

    #[tokio::test]
    async fn edits_rename_and_move_a_skill() {
        let (app, store, rust, axum) = with_custom().await;
        let reply = send(
            &app,
            post(
                &format!("/skills/{axum}"),
                "name=Axum+web&parent=JavaScript",
            ),
        )
        .await;
        assert_back_to_skills(&reply);
        let graph = store.skill_graph().await.unwrap();
        let skill = graph.get(axum).unwrap();
        assert_eq!((skill.name.as_str(), skill.parent), ("Axum web", Some(JS)));
        assert!(graph.children(rust).next().is_none());
    }

    #[tokio::test]
    async fn a_rejected_edit_is_explained_next_to_its_skill_and_saves_nothing() {
        let (app, store, rust, axum) = with_custom().await;
        for (id, form, reason) in [
            (
                axum,
                "name=typescript&parent=Rust",
                "“typescript” already exists",
            ),
            (
                rust,
                "name=Rust&parent=Axum",
                "“Rust” can&#39;t go under “Axum”",
            ),
            (
                rust,
                "name=Rust&parent=Rust",
                "“Rust” can&#39;t go under “Rust”",
            ),
            (
                axum,
                "name=Axum&parent=Nope",
                "“Nope” isn&#39;t in the skill list",
            ),
        ] {
            let reply = send(&app, post(&format!("/skills/{id}"), form)).await;
            assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
            let row = reply
                .body
                .find(&format!("action=\"/skills/{id}\""))
                .unwrap();
            let error = reply.body.find(reason).unwrap_or_else(|| panic!("{form}"));
            let next_row = reply.body[row + 1..]
                .find("<li")
                .map_or(usize::MAX, |i| i + row + 1);
            assert!(
                row < error && error < next_row,
                "{form}: not under its skill"
            );
        }
        let graph = store.skill_graph().await.unwrap();
        assert_eq!(graph.get(axum).unwrap().name, "Axum");
        assert_eq!(graph.get(rust).unwrap().parent, None);
    }

    #[tokio::test]
    async fn taxonomy_and_unknown_skills_are_not_found() {
        let (app, _, _, _) = with_custom().await;
        for path in [format!("/skills/{JS}"), "/skills/424242".into()] {
            let reply = send(&app, post(&path, "name=X&parent=")).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
            let reply = send(&app, post(&format!("{path}/delete"), "confirm=true")).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
        }
    }

    #[tokio::test]
    async fn an_unused_skill_is_removed_at_once() {
        let (app, store, _, axum) = with_custom().await;
        assert_back_to_skills(&send(&app, post(&format!("/skills/{axum}/delete"), "")).await);
        assert!(store.skill_graph().await.unwrap().get(axum).is_none());
    }

    #[tokio::test]
    async fn a_skill_in_use_is_removed_only_after_a_yes() {
        let (app, store, _, axum) = with_custom().await;
        let details = ProfileDetails::new("Ana", 3, None).unwrap();
        let id = store.create_profile(&details).await.unwrap();
        store.set_level(id, axum, Level::Beginner).await.unwrap();

        let reply = send(&app, post(&format!("/skills/{axum}/delete"), "")).await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains("“Axum” is in use (profiles: 1)"));
        assert!(reply.body.contains("name=\"confirm\" value=\"true\""));
        assert!(store.skill_graph().await.unwrap().get(axum).is_some());

        let reply = send(
            &app,
            post(&format!("/skills/{axum}/delete"), "confirm=true"),
        )
        .await;
        assert_back_to_skills(&reply);
        assert!(store.skill_graph().await.unwrap().get(axum).is_none());
        assert!(store.levels(id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_skill_with_children_cant_be_removed() {
        let (app, store, rust, _) = with_custom().await;
        let reply = send(
            &app,
            post(&format!("/skills/{rust}/delete"), "confirm=true"),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(reply.body.contains("“Rust” has skills under it"));
        assert!(store.skill_graph().await.unwrap().get(rust).is_some());
    }

    #[tokio::test]
    async fn html_in_a_name_is_escaped() {
        let (app, _) = app().await;
        send(&app, post("/skills", "name=%3Cb%3Ebold%3C%2Fb%3E&parent=")).await;
        let body = send(&app, get("/skills")).await.body;
        assert!(!body.contains("<b>bold"));
        assert!(body.contains("&#60;b&#62;bold"));
    }
}
