use std::collections::HashMap;

use super::skills::{insert_custom_skill, restore_left_out};
use super::{Store, StoreError};
use crate::agent::{Source, Suggested, Suggestion};
use crate::domain::{GoalId, Requirement, SkillId};

type SuggestedRow = (Option<u32>, Option<String>, Option<String>, String);

impl Store {
    /// Saves the goal's suggestion, replacing any earlier one.
    pub async fn save_suggestion(
        &self,
        goal: GoalId,
        suggestion: &Suggestion,
    ) -> Result<(), StoreError> {
        let (source, detail) = match &suggestion.source {
            Source::Ai { model } => ("ai", model),
            Source::Fallback { reason } => ("fallback", reason),
        };
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM suggestions WHERE goal_id = ?")
            .bind(goal.get())
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO suggestions (goal_id, source, detail, notes) VALUES (?, ?, ?, ?)")
            .bind(goal.get())
            .bind(source)
            .bind(detail)
            .bind(suggestion.notes.join("\n"))
            .execute(&mut *tx)
            .await?;
        for (position, skill) in (0_i64..).zip(&suggestion.skills) {
            let (id, name, parent, level) = match skill {
                Suggested::Existing(req) => (Some(req.skill.get()), None, None, req.level),
                Suggested::New {
                    name,
                    parent,
                    level,
                } => (None, Some(name), parent.as_ref(), *level),
            };
            sqlx::query(
                "INSERT INTO suggested_skills
                 (goal_id, position, skill_id, new_name, new_parent, level)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(goal.get())
            .bind(position)
            .bind(id)
            .bind(name)
            .bind(parent)
            .bind(level.as_str())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The goal's open suggestion, if any, with each skill's position.
    pub async fn suggestion(
        &self,
        goal: GoalId,
    ) -> Result<Option<(Suggestion, Vec<i64>)>, StoreError> {
        let Some((source, detail, notes)) = sqlx::query_as::<_, (String, String, String)>(
            "SELECT source, detail, notes FROM suggestions WHERE goal_id = ?",
        )
        .bind(goal.get())
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let source = match source.as_str() {
            "ai" => Source::Ai { model: detail },
            "fallback" => Source::Fallback { reason: detail },
            other => return Err(StoreError::Corrupt(format!("suggestion source {other:?}"))),
        };
        let rows = sqlx::query_as::<_, (i64, Option<u32>, Option<String>, Option<String>, String)>(
            "SELECT position, skill_id, new_name, new_parent, level FROM suggested_skills
             WHERE goal_id = ? ORDER BY position",
        )
        .bind(goal.get())
        .fetch_all(&self.pool)
        .await?;
        let mut positions = Vec::with_capacity(rows.len());
        let mut skills = Vec::with_capacity(rows.len());
        for (position, id, name, parent, level) in rows {
            positions.push(position);
            skills.push(suggested((id, name, parent, level))?);
        }
        let notes = notes.lines().map(str::to_owned).collect();
        Ok(Some((
            Suggestion {
                source,
                skills,
                notes,
            },
            positions,
        )))
    }

    /// Forgets the goal's suggestion. Dismissing twice is not an error.
    pub async fn delete_suggestion(&self, goal: GoalId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM suggestions WHERE goal_id = ?")
            .bind(goal.get())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Takes one skill out of the suggestion, and any new skill planned under it.
    pub async fn delete_suggested_skill(
        &self,
        goal: GoalId,
        position: i64,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        let name: Option<String> = sqlx::query_scalar(
            "DELETE FROM suggested_skills WHERE goal_id = ? AND position = ? RETURNING new_name",
        )
        .bind(goal.get())
        .bind(position)
        .fetch_one(&mut *tx)
        .await?;
        if let Some(name) = name {
            sqlx::query("DELETE FROM suggested_skills WHERE goal_id = ? AND new_parent = ?")
                .bind(goal.get())
                .bind(name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Adds the suggestion's skills to the goal and forgets the suggestion, in
    /// one transaction: new skills are created first, in order, so a new skill
    /// can sit under one created just before it. Skills the goal already lists
    /// keep their level; none of them stays left out. `NotFound` if there is
    /// no suggestion or a new skill's parent is gone; `Duplicate` if a new
    /// skill's name was taken meanwhile.
    pub async fn accept_suggestion(&self, goal: GoalId) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT 1 FROM suggestions WHERE goal_id = ?")
            .bind(goal.get())
            .fetch_one(&mut *tx)
            .await?;
        let rows: Vec<SuggestedRow> = sqlx::query_as(
            "SELECT skill_id, new_name, new_parent, level FROM suggested_skills
             WHERE goal_id = ? ORDER BY position",
        )
        .bind(goal.get())
        .fetch_all(&mut *tx)
        .await?;
        let mut created: HashMap<String, SkillId> = HashMap::new();
        for row in rows {
            let req = match suggested(row)? {
                Suggested::Existing(req) => req,
                Suggested::New {
                    name,
                    parent,
                    level,
                } => {
                    let parent = match parent {
                        None => None,
                        Some(parent) => Some(match created.get(&parent) {
                            Some(&id) => id,
                            None => SkillId::new(
                                sqlx::query_scalar("SELECT id FROM skills WHERE name = ?")
                                    .bind(&parent)
                                    .fetch_one(&mut *tx)
                                    .await?,
                            ),
                        }),
                    };
                    let id = insert_custom_skill(&mut tx, &name, parent).await?;
                    created.insert(name, id);
                    Requirement { skill: id, level }
                }
            };
            sqlx::query(
                "INSERT INTO goal_skills (goal_id, skill_id, level) VALUES (?, ?, ?)
                 ON CONFLICT (goal_id, skill_id) DO NOTHING",
            )
            .bind(goal.get())
            .bind(req.skill.get())
            .bind(req.level.as_str())
            .execute(&mut *tx)
            .await?;
            restore_left_out(&mut tx, goal, req.skill).await?;
        }
        sqlx::query("DELETE FROM suggestions WHERE goal_id = ?")
            .bind(goal.get())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

fn suggested((id, name, parent, level): SuggestedRow) -> Result<Suggested, StoreError> {
    let level = level.parse()?;
    match (id, name) {
        (Some(id), None) => Ok(Suggested::Existing(Requirement {
            skill: SkillId::new(id),
            level,
        })),
        (None, Some(name)) => Ok(Suggested::New {
            name,
            parent,
            level,
        }),
        _ => Err(StoreError::Corrupt("suggested skill row".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Level;
    use crate::store::test_support::{profile_with_goal, seeded};

    const DOCKER: SkillId = SkillId::new(13);
    const JS: SkillId = SkillId::new(7);

    /// A profile with one goal, and that goal.
    async fn with_profile() -> (Store, GoalId) {
        let store = seeded().await;
        let (_, goal) = profile_with_goal(&store, "Ada").await;
        (store, goal)
    }

    fn existing(skill: SkillId, level: Level) -> Suggested {
        Suggested::Existing(Requirement { skill, level })
    }

    fn new(name: &str, parent: Option<&str>) -> Suggested {
        Suggested::New {
            name: name.to_owned(),
            parent: parent.map(str::to_owned),
            level: Level::Beginner,
        }
    }

    /// Docker, then Rust with Axum under it.
    fn suggestion() -> Suggestion {
        Suggestion {
            source: Source::Fallback {
                reason: "the AI didn't answer".into(),
            },
            skills: vec![
                existing(DOCKER, Level::Intermediate),
                new("Rust", None),
                new("Axum", Some("Rust")),
            ],
            notes: vec!["Not in the skill list: A".into(), "Unknown level: B".into()],
        }
    }

    #[tokio::test]
    async fn saving_replaces_and_round_trips_with_positions() {
        let (store, id) = with_profile().await;
        assert_eq!(store.suggestion(id).await.unwrap(), None);
        let first = Suggestion {
            source: Source::Ai {
                model: "qwen3:14b".into(),
            },
            skills: vec![existing(JS, Level::Advanced)],
            notes: Vec::new(),
        };
        store.save_suggestion(id, &first).await.unwrap();
        assert_eq!(store.suggestion(id).await.unwrap(), Some((first, vec![0])));

        store.save_suggestion(id, &suggestion()).await.unwrap();
        assert_eq!(
            store.suggestion(id).await.unwrap(),
            Some((suggestion(), vec![0, 1, 2]))
        );
    }

    #[tokio::test]
    async fn accepted_skills_are_no_longer_left_out() {
        let (store, goal) = with_profile().await;
        store.remove_skill(goal, DOCKER).await.unwrap();
        store.remove_skill(goal, JS).await.unwrap();
        store.save_suggestion(goal, &suggestion()).await.unwrap();
        store.accept_suggestion(goal).await.unwrap();
        assert_eq!(
            store.removed_skills(goal).await.unwrap(),
            std::collections::BTreeSet::from([JS])
        );
    }

    #[tokio::test]
    async fn deleting_a_new_skill_also_deletes_the_ones_under_it() {
        let (store, id) = with_profile().await;
        store.save_suggestion(id, &suggestion()).await.unwrap();
        store.delete_suggested_skill(id, 1).await.unwrap();
        let (left, positions) = store.suggestion(id).await.unwrap().unwrap();
        assert_eq!(left.skills, [existing(DOCKER, Level::Intermediate)]);
        assert_eq!(positions, [0]);
        assert!(matches!(
            store.delete_suggested_skill(id, 1).await,
            Err(StoreError::NotFound)
        ));
    }

    #[tokio::test]
    async fn accepting_creates_new_skills_adds_goal_skills_and_forgets_it() {
        let (store, id) = with_profile().await;
        store
            .set_goal_skill(
                id,
                Requirement {
                    skill: DOCKER,
                    level: Level::Advanced,
                },
            )
            .await
            .unwrap();
        store.save_suggestion(id, &suggestion()).await.unwrap();
        store.accept_suggestion(id).await.unwrap();

        let graph = store.skill_graph().await.unwrap();
        let rust = graph.find_by_name("Rust").unwrap();
        let axum = graph.find_by_name("Axum").unwrap();
        assert_eq!(axum.parent, Some(rust.id));
        let req = |skill, level| Requirement { skill, level };
        assert_eq!(
            store.goal_skills(id).await.unwrap(),
            // Docker keeps the level the goal already had.
            [
                req(DOCKER, Level::Advanced),
                req(rust.id, Level::Beginner),
                req(axum.id, Level::Beginner)
            ]
        );
        assert_eq!(store.suggestion(id).await.unwrap(), None);
        assert!(matches!(
            store.accept_suggestion(id).await,
            Err(StoreError::NotFound)
        ));
    }

    #[tokio::test]
    async fn a_name_taken_meanwhile_rolls_the_whole_accept_back() {
        let (store, id) = with_profile().await;
        store.save_suggestion(id, &suggestion()).await.unwrap();
        store.add_custom_skill("Axum", None).await.unwrap();
        assert!(matches!(
            store.accept_suggestion(id).await,
            Err(StoreError::Duplicate)
        ));
        let graph = store.skill_graph().await.unwrap();
        assert!(graph.find_by_name("Rust").is_none());
        assert_eq!(store.goal_skills(id).await.unwrap(), []);
        assert!(store.suggestion(id).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn dismissing_and_deleting_the_goal_forget_the_suggestion() {
        let store = seeded().await;
        let (profile, id) = profile_with_goal(&store, "Ada").await;
        store.save_suggestion(id, &suggestion()).await.unwrap();
        store.delete_suggestion(id).await.unwrap();
        store.delete_suggestion(id).await.unwrap();
        assert_eq!(store.suggestion(id).await.unwrap(), None);

        store.save_suggestion(id, &suggestion()).await.unwrap();
        store.delete_goal(profile, id).await.unwrap();
        assert_eq!(store.suggestion(id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_suggestion_for_an_unknown_goal_is_not_found() {
        let store = seeded().await;
        assert!(matches!(
            store.save_suggestion(GoalId::new(42), &suggestion()).await,
            Err(StoreError::NotFound)
        ));
    }
}
