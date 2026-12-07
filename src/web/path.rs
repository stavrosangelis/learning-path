use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::post;

use super::profiles::{GoalNeeds, selected_goal, to_profile};
use super::skills::SkillName;
use super::{AppError, AppState};
use crate::domain::path::sort_by_family;
use crate::domain::progress::{changes, next, order, replan};
use crate::domain::{Change, Gap, Level, ProfileId, Reason, SkillGraph, SkillId, Step, StepStatus};
use crate::store::Store;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles/{id}/path", post(apply))
        .route("/profiles/{id}/path/{skill}/{need}/done", post(complete))
        .route("/profiles/{id}/path/{skill}/{need}/undo", post(reopen))
        .route("/profiles/{id}/removed-skills/{skill}", post(remove))
        .route(
            "/profiles/{id}/removed-skills/{skill}/delete",
            post(restore),
        )
}

/// The saved learning path, and what a replan would change in it.
pub(super) struct PathView {
    /// In learning order.
    pub steps: Vec<StepView>,
    pub done: usize,
    /// What applying a replan would do; empty when the path is up to date.
    pub changes: Vec<ChangeView>,
    /// Skills taken out of the gap by hand, in family order.
    pub removed: Vec<SkillName>,
}

/// A step of the path, ready to show.
pub(super) struct StepView {
    pub skill: SkillName,
    pub have: Level,
    pub need: Level,
    /// The skill that builds on this one; `None` when the goal asks for it.
    pub needed_for: Option<String>,
    pub done: bool,
    /// The first todo step: the one to work on now.
    pub is_next: bool,
    /// Another of the profile's goals needs the skill: done here, done there.
    pub shared: bool,
}

pub(super) enum ChangeView {
    Added(StepView),
    Dropped(StepView),
    Changed { from: StepView, to: StepView },
}

impl PathView {
    /// `gaps` is a fresh gap analysis of `goal`; `saved` is its stored path, in any order.
    pub(super) fn new(
        graph: &SkillGraph,
        gaps: Vec<Gap>,
        mut saved: Vec<Step>,
        goal: &GoalNeeds,
    ) -> Self {
        order(graph, &mut saved);
        let replanned = replan(graph, &saved, gaps);
        let next = next(&saved).copied();
        let view = |step: Step| {
            StepView::new(
                graph,
                step,
                next == Some(step),
                goal.shared.contains_key(&step.skill),
            )
        };
        let changes = changes(graph, &saved, &replanned)
            .into_iter()
            .map(|change| match change {
                Change::Added(step) => ChangeView::Added(view(step)),
                Change::Dropped(step) => ChangeView::Dropped(view(step)),
                Change::Changed { from, to } => ChangeView::Changed {
                    from: view(from),
                    to: view(to),
                },
            })
            .collect();
        let mut removed: Vec<_> = goal
            .removed
            .iter()
            .map(|&id| SkillName::new(graph, id))
            .collect();
        sort_by_family(graph, &mut removed, |skill| skill.id);
        Self {
            done: saved
                .iter()
                .filter(|step| step.status == StepStatus::Done)
                .count(),
            steps: saved.into_iter().map(view).collect(),
            changes,
            removed,
        }
    }

    /// The name of the step to work on now.
    pub(super) fn next(&self) -> Option<&str> {
        self.steps
            .iter()
            .find(|step| step.is_next)
            .map(|step| step.skill.name.as_str())
    }
}

impl StepView {
    fn new(graph: &SkillGraph, step: Step, is_next: bool, shared: bool) -> Self {
        Self {
            skill: SkillName::new(graph, step.skill),
            have: step.have,
            need: step.need,
            needed_for: match step.reason {
                Reason::Goal => None,
                Reason::PrerequisiteOf(child) => Some(SkillName::new(graph, child).name),
            },
            done: step.status == StepStatus::Done,
            is_next,
            shared,
        }
    }
}

/// Replans the selected goal's path from the profile's current skills, and saves it.
async fn apply(State(store): State<Store>, Path(id): Path<i64>) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    let goal = selected_goal(&store, id).await?;
    let graph = store.skill_graph().await?;
    let gaps = GoalNeeds::load(&store, goal)
        .await?
        .gaps(&graph, &store.levels(id).await?)?;
    let steps = replan(&graph, &store.path(goal).await?, gaps);
    store.save_path(goal, &steps).await?;
    Ok(to_profile(id))
}

async fn complete(
    State(store): State<Store>,
    Path((id, skill, need)): Path<(i64, u32, String)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    let goal = selected_goal(&store, id).await?;
    store
        .complete_step(goal, SkillId::new(skill), level(&need)?)
        .await?;
    Ok(to_profile(id))
}

async fn reopen(
    State(store): State<Store>,
    Path((id, skill, need)): Path<(i64, u32, String)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    let goal = selected_goal(&store, id).await?;
    store
        .reopen_step(goal, SkillId::new(skill), level(&need)?)
        .await?;
    Ok(to_profile(id))
}

/// A level in a URL; an unknown one names no step.
fn level(text: &str) -> Result<Level, AppError> {
    text.parse().map_err(|_| AppError::NotFound)
}

async fn remove(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    let goal = selected_goal(&store, id).await?;
    store.remove_skill(goal, SkillId::new(skill)).await?;
    Ok(to_profile(id))
}

async fn restore(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    let goal = selected_goal(&store, id).await?;
    store.restore_skill(goal, SkillId::new(skill)).await?;
    Ok(to_profile(id))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use axum::Router;
    use axum::http::StatusCode;

    use crate::domain::{Level, ProfileId, Requirement, SkillId, StepStatus};
    use crate::store::Store;
    use crate::store::test_support::profile_with_goal;
    use crate::web::test_support::{Reply, app, get, goal, post, send};

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);
    const NODE: SkillId = SkillId::new(33);
    const NEXT: SkillId = SkillId::new(113);

    async fn with_profile() -> (Router, Store, ProfileId) {
        let (app, store) = app().await;
        let (id, _) = profile_with_goal(&store, "Ana").await;
        (app, store, id)
    }

    async fn need(store: &Store, id: ProfileId, skill: SkillId, level: Level) {
        store
            .set_goal_skill(goal(store, id).await, Requirement { skill, level })
            .await
            .unwrap();
    }

    async fn page(app: &Router, id: ProfileId) -> String {
        send(app, get(&format!("/profiles/{id}"))).await.body
    }

    async fn post_to(app: &Router, id: ProfileId, path: &str) -> Reply {
        let reply = send(app, post(&format!("/profiles/{id}/{path}"), "")).await;
        if reply.status == StatusCode::SEE_OTHER {
            assert_eq!(reply.location, Some(format!("/profiles/{id}")));
        }
        reply
    }

    async fn apply(app: &Router, id: ProfileId) {
        let reply = post_to(app, id, "path").await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    }

    /// The learning path card: from its title to the end of its section.
    fn path_card(body: &str) -> &str {
        let start = body
            .find(">Learning path</h2>")
            .expect("no learning path card");
        let len = body[start..].find("</section>").unwrap();
        &body[start..start + len]
    }

    /// The preview of changes, or "" when the path is up to date.
    fn preview(body: &str) -> &str {
        let card = path_card(body);
        card.find("role=\"status\"").map_or("", |start| {
            let len = card[start..].find("</form>").unwrap();
            &card[start..start + len]
        })
    }

    /// The saved steps' names in the order shown.
    fn steps(body: &str) -> Vec<&str> {
        path_card(body)
            .split("<div class=\"truncate font-medium")
            .skip(1)
            .map(|rest| {
                let name = &rest[rest.find('>').unwrap() + 1..];
                &name[..name.find("</div>").unwrap()]
            })
            .collect()
    }

    /// The text of the step named `name`, up to the end of its row.
    fn step<'b>(body: &'b str, name: &str) -> &'b str {
        let card = path_card(body);
        let start = card.find(&format!(">{name}</div>")).unwrap();
        let len = card[start..].find("</li>").unwrap();
        &card[start..start + len]
    }

    #[tokio::test]
    async fn empty_goal_gives_an_empty_path_with_a_hint() {
        let (app, _, id) = with_profile().await;
        let body = page(&app, id).await;
        assert!(path_card(&body).contains("Nothing to learn yet"));
        assert_eq!(preview(&body), "");
        assert_eq!(steps(&body), Vec::<&str>::new());
    }

    #[tokio::test]
    async fn new_path_is_previewed_then_created_in_learning_order() {
        let (app, store, id) = with_profile().await;
        need(&store, id, NEXT, Level::Intermediate).await;
        need(&store, id, TS, Level::Beginner).await;
        store.set_level(id, NEXT, Level::Beginner).await.unwrap();

        let body = page(&app, id).await;
        assert!(preview(&body).contains("Create the path"));
        assert!(preview(&body).contains("add <strong>Next.js</strong>"));
        assert_eq!(steps(&body), Vec::<&str>::new());

        apply(&app, id).await;
        let body = page(&app, id).await;
        assert_eq!(preview(&body), "");
        assert_eq!(
            steps(&body),
            ["JavaScript", "Node.js", "Next.js", "TypeScript"]
        );
        // Both goal skills build on JavaScript; it needs the higher level.
        assert!(step(&body, "JavaScript").contains("Needed for "));
        assert!(step(&body, "JavaScript").contains("none → <strong>intermediate</strong>"));
        assert!(step(&body, "Node.js").contains("Needed for Next.js"));
        assert!(step(&body, "Node.js").contains("· JavaScript"));
        assert!(step(&body, "Next.js").contains("Your goal needs it"));
        assert!(step(&body, "Next.js").contains("· JavaScript › Node.js"));
        assert!(step(&body, "Next.js").contains("beginner → <strong>intermediate</strong>"));
        assert!(step(&body, "TypeScript").contains("none → <strong>beginner</strong>"));
        assert!(path_card(&body).contains("0 of 4 done"));
        assert!(step(&body, "JavaScript").contains("Next up"));
    }

    #[tokio::test]
    async fn done_raises_the_level_and_moves_next_on_and_undo_reverts_both() {
        let (app, store, id) = with_profile().await;
        need(&store, id, TS, Level::Intermediate).await;
        apply(&app, id).await;

        let reply = post_to(&app, id, &format!("path/{JS}/intermediate/done")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(
            store.levels(id).await.unwrap(),
            BTreeMap::from([(JS, Level::Intermediate)])
        );
        let body = page(&app, id).await;
        assert!(path_card(&body).contains("1 of 2 done"));
        assert!(path_card(&body).contains("Next: <strong>TypeScript</strong>"));
        assert!(step(&body, "JavaScript").contains("Undo"));
        assert!(step(&body, "TypeScript").contains("Next up"));
        // The new level is what the path planned, so nothing to replan.
        assert_eq!(preview(&body), "");

        let reply = post_to(&app, id, &format!("path/{JS}/intermediate/undo")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(store.levels(id).await.unwrap(), BTreeMap::new());
        let body = page(&app, id).await;
        assert!(path_card(&body).contains("0 of 2 done"));
        assert!(step(&body, "JavaScript").contains("Next up"));
    }

    #[tokio::test]
    async fn changes_are_previewed_and_applied_without_touching_done_steps() {
        let (app, store, id) = with_profile().await;
        need(&store, id, NEXT, Level::Beginner).await;
        need(&store, id, TS, Level::Beginner).await;
        apply(&app, id).await;
        post_to(&app, id, &format!("path/{JS}/beginner/done")).await;

        need(&store, id, NEXT, Level::Advanced).await;
        store
            .delete_goal_skill(goal(&store, id).await, TS)
            .await
            .unwrap();
        let body = page(&app, id).await;
        let changes = preview(&body);
        assert!(changes.contains("Update the path"));
        assert!(changes.contains("add <strong>JavaScript</strong>"));
        assert!(changes.contains("beginner → advanced"));
        assert!(changes.contains("drop <strong>TypeScript</strong>"));
        assert!(changes.contains("change <strong>Next.js</strong>"));
        // The saved path stays as it was until the changes are applied.
        assert_eq!(
            steps(&body),
            ["JavaScript", "Node.js", "Next.js", "TypeScript"]
        );

        apply(&app, id).await;
        let body = page(&app, id).await;
        assert_eq!(preview(&body), "");
        assert_eq!(
            steps(&body),
            ["JavaScript", "JavaScript", "Node.js", "Next.js"]
        );
        let path = store.path(goal(&store, id).await).await.unwrap();
        let done: Vec<_> = path
            .iter()
            .filter(|s| s.status == StepStatus::Done)
            .map(|s| (s.skill, s.need))
            .collect();
        assert_eq!(done, [(JS, Level::Beginner)]);
    }

    #[tokio::test]
    async fn undo_of_a_replaced_step_leaves_one_todo_step_to_replan() {
        let (app, store, id) = with_profile().await;
        need(&store, id, TS, Level::Beginner).await;
        apply(&app, id).await;
        post_to(&app, id, &format!("path/{JS}/beginner/done")).await;
        need(&store, id, TS, Level::Advanced).await;
        apply(&app, id).await;

        post_to(&app, id, &format!("path/{JS}/beginner/undo")).await;
        let body = page(&app, id).await;
        assert_eq!(steps(&body), ["JavaScript", "TypeScript"]);
        assert!(preview(&body).contains("change <strong>JavaScript</strong>"));
        assert!(preview(&body).contains("from none → beginner to none → advanced"));
    }

    #[tokio::test]
    async fn removed_skill_leaves_the_path_even_as_a_prerequisite_and_can_be_restored() {
        let (app, store, id) = with_profile().await;
        need(&store, id, NEXT, Level::Beginner).await;
        apply(&app, id).await;

        let reply = post_to(&app, id, &format!("removed-skills/{NODE}")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(
            store.removed_skills(goal(&store, id).await).await.unwrap(),
            BTreeSet::from([NODE])
        );
        let body = page(&app, id).await;
        assert!(preview(&body).contains("drop <strong>Node.js</strong>"));
        assert!(path_card(&body).contains("aria-label=\"Restore Node.js\""));
        apply(&app, id).await;
        assert_eq!(steps(&page(&app, id).await), ["JavaScript", "Next.js"]);

        let reply = post_to(&app, id, &format!("removed-skills/{NODE}/delete")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        apply(&app, id).await;
        let body = page(&app, id).await;
        assert_eq!(steps(&body), ["JavaScript", "Node.js", "Next.js"]);
        assert!(!path_card(&body).contains("Left out:"));
    }

    #[tokio::test]
    async fn unknown_profile_skill_or_step_is_not_found() {
        let (app, store, id) = with_profile().await;
        need(&store, id, JS, Level::Beginner).await;
        apply(&app, id).await;
        let missing = ProfileId::new(99);
        for (profile, path) in [
            (id, "removed-skills/424242".to_owned()),
            (missing, format!("removed-skills/{JS}")),
            (missing, "path".to_owned()),
            (missing, format!("path/{JS}/beginner/done")),
            (id, format!("path/{JS}/expert/done")),
            (id, format!("path/{JS}/advanced/done")),
            (id, format!("path/{TS}/beginner/done")),
            (id, format!("path/{JS}/beginner/undo")),
        ] {
            let reply = post_to(&app, profile, &path).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{profile}: {path}");
        }
        assert!(
            store
                .removed_skills(goal(&store, id).await)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(store.levels(id).await.unwrap(), BTreeMap::new());
    }
}
