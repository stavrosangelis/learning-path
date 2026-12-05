use std::collections::{BTreeMap, BTreeSet};

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::post;

use super::AppError;
use super::profiles::to_profile;
use super::skills::SkillName;
use crate::domain::path::{order, sort_by_family};
use crate::domain::{
    GraphError, Level, ProfileId, Reason, Requirement, SkillGraph, SkillId, analyse,
};
use crate::store::Store;

pub(super) fn routes() -> Router<Store> {
    Router::new()
        .route("/profiles/{id}/removed-skills/{skill}", post(remove))
        .route(
            "/profiles/{id}/removed-skills/{skill}/delete",
            post(restore),
        )
}

/// The gap and the learning path, as one list in learning order.
pub(super) struct PathView {
    pub steps: Vec<Step>,
    /// Skills taken out of the gap by hand, in family order.
    pub removed: Vec<SkillName>,
}

/// A skill to learn, and why.
pub(super) struct Step {
    pub skill: SkillName,
    pub have: Level,
    pub need: Level,
    /// The skill that builds on this one; `None` when the goal asks for it.
    pub needed_for: Option<String>,
}

impl PathView {
    pub(super) fn new(
        graph: &SkillGraph,
        levels: &BTreeMap<SkillId, Level>,
        goal: &[Requirement],
        removed: &BTreeSet<SkillId>,
    ) -> Result<Self, GraphError> {
        let gaps = analyse(graph, levels, goal, removed)?;
        let steps = order(graph, gaps)
            .into_iter()
            .map(|gap| Step {
                skill: SkillName::new(graph, gap.skill),
                have: gap.have,
                need: gap.need,
                needed_for: match gap.reason {
                    Reason::Goal => None,
                    Reason::PrerequisiteOf(child) => Some(SkillName::new(graph, child).name),
                },
            })
            .collect();
        let mut removed: Vec<_> = removed
            .iter()
            .map(|&id| SkillName::new(graph, id))
            .collect();
        sort_by_family(graph, &mut removed, |skill| skill.id);
        Ok(Self { steps, removed })
    }
}

async fn remove(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store.remove_skill(id, SkillId::new(skill)).await?;
    Ok(to_profile(id))
}

async fn restore(
    State(store): State<Store>,
    Path((id, skill)): Path<(i64, u32)>,
) -> Result<Response, AppError> {
    let id = ProfileId::new(id);
    store.restore_skill(id, SkillId::new(skill)).await?;
    Ok(to_profile(id))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use axum::Router;
    use axum::http::StatusCode;

    use crate::domain::{Level, ProfileDetails, ProfileId, Requirement, SkillId};
    use crate::store::Store;
    use crate::web::test_support::{Reply, app, get, post, send};

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);
    const NODE: SkillId = SkillId::new(33);
    const NEXT: SkillId = SkillId::new(113);

    async fn with_profile() -> (Router, Store, ProfileId) {
        let (app, store) = app().await;
        let details = ProfileDetails::new("Ana", 3, None).unwrap();
        let id = store.create_profile(&details).await.unwrap();
        (app, store, id)
    }

    async fn need(store: &Store, id: ProfileId, skill: SkillId, level: Level) {
        store
            .set_goal_skill(id, Requirement { skill, level })
            .await
            .unwrap();
    }

    async fn page(app: &Router, id: ProfileId) -> String {
        send(app, get(&format!("/profiles/{id}"))).await.body
    }

    async fn post_to(app: &Router, id: ProfileId, path: &str) -> Reply {
        send(app, post(&format!("/profiles/{id}/{path}"), "")).await
    }

    /// The learning path card: from its title to the end of its section.
    fn path_card(body: &str) -> &str {
        let start = body
            .find(">Learning path</h2>")
            .expect("no learning path card");
        let len = body[start..].find("</section>").unwrap();
        &body[start..start + len]
    }

    /// The step names in the order shown.
    fn steps(body: &str) -> Vec<&str> {
        path_card(body)
            .split("<div class=\"truncate font-medium\">")
            .skip(1)
            .map(|rest| &rest[..rest.find("</div>").unwrap()])
            .collect()
    }

    #[tokio::test]
    async fn empty_goal_gives_an_empty_path_with_a_hint() {
        let (app, _, id) = with_profile().await;
        let body = page(&app, id).await;
        assert!(path_card(&body).contains("Nothing to learn yet"));
        assert_eq!(steps(&body), Vec::<&str>::new());
    }

    #[tokio::test]
    async fn steps_are_in_learning_order_with_reason_and_levels() {
        let (app, store, id) = with_profile().await;
        need(&store, id, NEXT, Level::Intermediate).await;
        need(&store, id, TS, Level::Beginner).await;
        store.set_level(id, NEXT, Level::Beginner).await.unwrap();

        let body = page(&app, id).await;
        assert_eq!(
            steps(&body),
            ["JavaScript", "Node.js", "Next.js", "TypeScript"]
        );
        let card = path_card(&body);
        // Each step's text, from its name to the next step.
        let step = |name: &str| {
            let start = card.find(&format!(">{name}</div>")).unwrap();
            let end = card[start..].find("</li>").unwrap();
            &card[start..start + end]
        };
        // Both goal skills build on JavaScript; it needs the higher level.
        assert!(step("JavaScript").contains("Needed for "));
        assert!(step("JavaScript").contains("none → <strong>intermediate</strong>"));
        assert!(step("Node.js").contains("Needed for Next.js"));
        assert!(step("Node.js").contains("· JavaScript"));
        assert!(step("Next.js").contains("Your goal needs it"));
        assert!(step("Next.js").contains("· JavaScript › Node.js"));
        assert!(step("Next.js").contains("beginner → <strong>intermediate</strong>"));
        assert!(step("TypeScript").contains("Your goal needs it"));
        assert!(step("TypeScript").contains("none → <strong>beginner</strong>"));
    }

    #[tokio::test]
    async fn path_follows_level_changes() {
        let (app, store, id) = with_profile().await;
        need(&store, id, TS, Level::Intermediate).await;
        assert_eq!(steps(&page(&app, id).await), ["JavaScript", "TypeScript"]);

        store.set_level(id, JS, Level::Advanced).await.unwrap();
        assert_eq!(steps(&page(&app, id).await), ["TypeScript"]);

        store.set_level(id, TS, Level::Intermediate).await.unwrap();
        assert_eq!(steps(&page(&app, id).await), Vec::<&str>::new());
    }

    #[tokio::test]
    async fn removed_skill_leaves_the_path_even_as_a_prerequisite_and_can_be_restored() {
        let (app, store, id) = with_profile().await;
        need(&store, id, NEXT, Level::Beginner).await;

        let reply = post_to(&app, id, &format!("removed-skills/{NODE}")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.location, Some(format!("/profiles/{id}")));
        assert_eq!(
            store.removed_skills(id).await.unwrap(),
            BTreeSet::from([NODE])
        );
        let body = page(&app, id).await;
        assert_eq!(steps(&body), ["JavaScript", "Next.js"]);
        assert!(path_card(&body).contains("aria-label=\"Restore Node.js\""));

        let reply = post_to(&app, id, &format!("removed-skills/{NODE}/delete")).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        let body = page(&app, id).await;
        assert_eq!(steps(&body), ["JavaScript", "Node.js", "Next.js"]);
        assert!(!path_card(&body).contains("Left out:"));
    }

    #[tokio::test]
    async fn unknown_profile_or_skill_is_not_found() {
        let (app, store, id) = with_profile().await;
        let missing = ProfileId::new(99);
        for (profile, path) in [
            (id, "removed-skills/424242".to_owned()),
            (missing, format!("removed-skills/{JS}")),
        ] {
            let reply = post_to(&app, profile, &path).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{profile}: {path}");
        }
        assert!(store.removed_skills(id).await.unwrap().is_empty());
    }
}
