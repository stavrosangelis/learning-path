//! Demo data for a fresh database: made-up profiles that show every core
//! capability without setting them up by hand. Never real people or clients.

use crate::domain::progress::replan;
use crate::domain::{
    Goal, GoalId, GoalKind, GraphError, Level, ProfileDetails, ProfileError, ProfileId,
    Requirement, SkillGraph, SkillId,
};
use crate::store::{Store, StoreError};
use crate::web::GoalNeeds;

#[derive(Debug, thiserror::Error)]
pub enum DemoError {
    #[error("the database already has profiles: seed the demo into a new one")]
    NotEmpty,
    #[error("demo skill {0:?} is not in the skill list")]
    UnknownSkill(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error(transparent)]
    Profile(#[from] ProfileError),
}

/// A skill by name, at a level.
type Named = (&'static str, Level);

struct DemoGoal {
    kind: GoalKind,
    text: &'static str,
    needs: &'static [Named],
    /// Save the path and mark this many of its first steps done.
    done_steps: Option<usize>,
}

struct DemoProfile {
    name: &'static str,
    years: u8,
    levels: &'static [Named],
    /// The first goal is the one the profile page shows.
    goals: &'static [DemoGoal],
}

/// Custom skills the demo adds when missing, with their parent: skills from
/// outside the taxonomy, as a user would add them.
const CUSTOM: &[(&str, Option<&str>)] = &[("Rust", None), ("Axum", Some("Rust"))];

const PROFILES: &[DemoProfile] = &[
    DemoProfile {
        name: "Maya (demo)",
        years: 6,
        levels: &[
            ("JavaScript", Level::Advanced),
            ("TypeScript", Level::Advanced),
            ("Node.js", Level::Intermediate),
            ("SQL", Level::Intermediate),
            ("Docker", Level::Beginner),
            ("Git", Level::Advanced),
        ],
        goals: &[
            DemoGoal {
                kind: GoalKind::Role,
                text: "Backend developer building REST APIs in Rust",
                needs: &[
                    ("Rust", Level::Intermediate),
                    ("Axum", Level::Beginner),
                    ("PostgreSQL", Level::Advanced),
                    ("REST API", Level::Advanced),
                    ("Docker", Level::Intermediate),
                ],
                done_steps: Some(2),
            },
            // Matches a preset, so "Suggest skills" works without a model.
            DemoGoal {
                kind: GoalKind::Role,
                text: "DevOps engineer",
                needs: &[],
                done_steps: None,
            },
        ],
    },
    DemoProfile {
        name: "Leo (demo)",
        years: 1,
        levels: &[
            ("HTML", Level::Intermediate),
            ("CSS", Level::Intermediate),
            ("JavaScript", Level::Beginner),
        ],
        // No saved path: the page offers to create it.
        goals: &[DemoGoal {
            kind: GoalKind::Stack,
            text: "TypeScript and Node.js services",
            needs: &[
                ("TypeScript", Level::Intermediate),
                ("Node.js", Level::Intermediate),
            ],
            done_steps: None,
        }],
    },
];

/// Adds the demo profiles to a database without profiles. If a step fails,
/// the profiles added so far are deleted again; custom skills stay.
pub async fn seed(store: &Store) -> Result<(), DemoError> {
    if !store.profiles().await?.is_empty() {
        return Err(DemoError::NotEmpty);
    }
    add_custom_skills(store).await?;
    let mut added = Vec::new();
    for demo in PROFILES {
        if let Err(err) = add_profile(store, demo, &mut added).await {
            for &id in &added {
                // Best effort: the original error is the one to report.
                let _ = store.delete_profile(id).await;
            }
            return Err(err);
        }
    }
    Ok(())
}

async fn add_custom_skills(store: &Store) -> Result<(), DemoError> {
    for &(name, parent) in CUSTOM {
        let graph = store.skill_graph().await?;
        if graph.find_by_name(name).is_some() {
            continue;
        }
        let parent = parent.map(|parent| skill(&graph, parent)).transpose()?;
        graph.check_custom(name, parent)?;
        store.add_custom_skill(name, parent).await?;
    }
    Ok(())
}

async fn add_profile(
    store: &Store,
    demo: &DemoProfile,
    added: &mut Vec<ProfileId>,
) -> Result<(), DemoError> {
    let graph = store.skill_graph().await?;
    let id = store
        .create_profile(&ProfileDetails::new(demo.name, demo.years)?)
        .await?;
    added.push(id);
    for &(name, level) in demo.levels {
        store.set_level(id, skill(&graph, name)?, level).await?;
    }
    let mut goals = Vec::with_capacity(demo.goals.len());
    for goal in demo.goals {
        let goal_id = store
            .add_goal(id, &Goal::new(goal.kind, goal.text)?)
            .await?;
        for &(name, level) in goal.needs {
            let skill = skill(&graph, name)?;
            store
                .set_goal_skill(goal_id, Requirement { skill, level })
                .await?;
        }
        goals.push(goal_id);
    }
    // Paths are planned once every goal is in, so shared skills count.
    for (goal, &goal_id) in demo.goals.iter().zip(&goals) {
        if let Some(done) = goal.done_steps {
            plan(store, id, goal_id, done).await?;
        }
    }
    if let Some(&first) = goals.first() {
        store.select_goal(id, first).await?;
    }
    Ok(())
}

/// Saves the goal's path, as "Create the path" does, and marks its first
/// `done` steps done, as the Done button does.
async fn plan(store: &Store, id: ProfileId, goal: GoalId, done: usize) -> Result<(), DemoError> {
    let graph = store.skill_graph().await?;
    let gaps = GoalNeeds::load(store, goal)
        .await?
        .gaps(&graph, &store.levels(id).await?)?;
    let steps = replan(&graph, &[], gaps);
    store.save_path(goal, &steps).await?;
    for step in steps.iter().take(done) {
        store.complete_step(goal, step.skill, step.need).await?;
    }
    Ok(())
}

fn skill(graph: &SkillGraph, name: &'static str) -> Result<SkillId, DemoError> {
    graph
        .find_by_name(name)
        .map(|skill| skill.id)
        .ok_or(DemoError::UnknownSkill(name))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;
    use crate::domain::StepStatus;
    use crate::web::test_support::{app, get, send};

    #[tokio::test]
    async fn seeds_every_demo_profile_into_an_empty_database() {
        let (app, store) = app().await;
        seed(&store).await.unwrap();
        let profiles = store.profiles().await.unwrap();
        let names: Vec<_> = profiles.iter().map(|p| p.details.name()).collect();
        assert_eq!(names, ["Leo (demo)", "Maya (demo)"]);

        let maya = profiles[1].id;
        let goals = store.goals(maya).await.unwrap();
        assert_eq!(goals.len(), 2);
        let selected = store.selected_goal(maya).await.unwrap().unwrap();
        assert_eq!(selected.id, goals[0].id);
        let path = store.path(selected.id).await.unwrap();
        let done = path
            .iter()
            .filter(|step| step.status == StepStatus::Done)
            .count();
        assert_eq!((done, path.len() > done), (2, true));
        let graph = store.skill_graph().await.unwrap();
        assert!(graph.find_by_name("Axum").is_some());

        let leo = profiles[0].id;
        let goal = store.selected_goal(leo).await.unwrap().unwrap();
        assert_eq!(store.path(goal.id).await.unwrap(), []);

        for (id, shows) in [(maya, "Next up"), (leo, "Your path is ready to create")] {
            let reply = send(&app, get(&format!("/profiles/{id}"))).await;
            assert_eq!(reply.status, StatusCode::OK);
            assert!(reply.body.contains(shows), "{id}");
            assert!(!reply.body.contains("Updating the path will"), "{id}");
        }
    }

    #[tokio::test]
    async fn refuses_a_database_with_profiles() {
        let (_, store) = app().await;
        seed(&store).await.unwrap();
        assert!(matches!(seed(&store).await, Err(DemoError::NotEmpty)));
        assert_eq!(store.profiles().await.unwrap().len(), PROFILES.len());
    }
}
