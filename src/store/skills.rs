use std::collections::{BTreeMap, BTreeSet};

use super::{Store, StoreError};
use crate::domain::{GoalId, Level, ProfileId, Requirement, Skill, SkillGraph, SkillId};

impl Store {
    /// Sets the profile's current level in a skill, replacing any earlier level.
    pub async fn set_level(
        &self,
        profile: ProfileId,
        skill: SkillId,
        level: Level,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO profile_skills (profile_id, skill_id, level) VALUES (?, ?, ?)
             ON CONFLICT (profile_id, skill_id) DO UPDATE SET level = excluded.level",
        )
        .bind(profile.get())
        .bind(skill.get())
        .bind(level.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Forgets the profile's level in a skill. Deleting it twice is not an error.
    pub async fn delete_level(&self, profile: ProfileId, skill: SkillId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM profile_skills WHERE profile_id = ? AND skill_id = ?")
            .bind(profile.get())
            .bind(skill.get())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn levels(&self, profile: ProfileId) -> Result<BTreeMap<SkillId, Level>, StoreError> {
        sqlx::query_as::<_, (u32, String)>(
            "SELECT skill_id, level FROM profile_skills WHERE profile_id = ?",
        )
        .bind(profile.get())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|(skill, level)| Ok((SkillId::new(skill), level.parse()?)))
        .collect()
    }

    /// Adds a skill the goal needs, or changes the level it needs it at. A
    /// skill the goal asks for is no longer left out of its path.
    pub async fn set_goal_skill(
        &self,
        goal: GoalId,
        requirement: Requirement,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO goal_skills (goal_id, skill_id, level) VALUES (?, ?, ?)
             ON CONFLICT (goal_id, skill_id) DO UPDATE SET level = excluded.level",
        )
        .bind(goal.get())
        .bind(requirement.skill.get())
        .bind(requirement.level.as_str())
        .execute(&mut *tx)
        .await?;
        restore_left_out(&mut tx, goal, requirement.skill).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_goal_skill(&self, goal: GoalId, skill: SkillId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM goal_skills WHERE goal_id = ? AND skill_id = ?")
            .bind(goal.get())
            .bind(skill.get())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The goal's requirements, by skill ID.
    pub async fn goal_skills(&self, goal: GoalId) -> Result<Vec<Requirement>, StoreError> {
        sqlx::query_as::<_, (u32, String)>(
            "SELECT skill_id, level FROM goal_skills WHERE goal_id = ? ORDER BY skill_id",
        )
        .bind(goal.get())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|(skill, level)| {
            Ok(Requirement {
                skill: SkillId::new(skill),
                level: level.parse()?,
            })
        })
        .collect()
    }

    /// Removes a skill from the goal's gap. Removing it twice is not an error.
    /// The left-out skills show again, so the new one is seen.
    pub async fn remove_skill(&self, goal: GoalId, skill: SkillId) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO removed_skills (goal_id, skill_id) VALUES (?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(goal.get())
        .bind(skill.get())
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE goals SET left_out_hidden = 0 WHERE id = ?")
            .bind(goal.get())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Undoes [`Store::remove_skill`].
    pub async fn restore_skill(&self, goal: GoalId, skill: SkillId) -> Result<(), StoreError> {
        restore_left_out(&mut *self.pool.acquire().await?, goal, skill).await
    }

    pub async fn removed_skills(&self, goal: GoalId) -> Result<BTreeSet<SkillId>, StoreError> {
        let ids: Vec<u32> =
            sqlx::query_scalar("SELECT skill_id FROM removed_skills WHERE goal_id = ?")
                .bind(goal.get())
                .fetch_all(&self.pool)
                .await?;
        Ok(ids.into_iter().map(SkillId::new).collect())
    }

    /// Inserts taxonomy skills that aren't stored yet; existing rows are left as they are.
    /// Taking a [`SkillGraph`] means the input is already validated.
    pub async fn seed_skills(&self, taxonomy: &SkillGraph) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        // The taxonomy may list a child before its parent; check parents at commit.
        sqlx::query("PRAGMA defer_foreign_keys = ON")
            .execute(&mut *tx)
            .await?;
        for skill in taxonomy.skills() {
            sqlx::query(
                "INSERT INTO skills (id, name, parent_id) VALUES (?, ?, ?)
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(skill.id.get())
            .bind(&skill.name)
            .bind(skill.parent.map(SkillId::get))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Adds a custom skill and returns the ID the database gave it: the next one
    /// from [`SkillId::FIRST_CUSTOM`]. Run [`SkillGraph::check_custom`] first.
    pub async fn add_custom_skill(
        &self,
        name: &str,
        parent: Option<SkillId>,
    ) -> Result<SkillId, StoreError> {
        insert_custom_skill(&mut *self.pool.acquire().await?, name, parent).await
    }

    /// Renames or moves a custom skill; a pending suggestion that plans a new
    /// skill under it follows the new name. Run [`SkillGraph::check_edit`] first.
    pub async fn edit_custom_skill(
        &self,
        id: SkillId,
        name: &str,
        parent: Option<SkillId>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        let old: String = sqlx::query_scalar("SELECT name FROM skills WHERE id = ? AND id >= ?")
            .bind(id.get())
            .bind(SkillId::FIRST_CUSTOM.get())
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query("UPDATE skills SET name = ?, parent_id = ? WHERE id = ?")
            .bind(name.trim())
            .bind(parent.map(SkillId::get))
            .bind(id.get())
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE suggested_skills SET new_parent = ? WHERE new_parent = ?")
            .bind(name.trim())
            .bind(old)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// How many profiles refer to the skill: in their levels, or in a goal's
    /// skills, path, left-out skills or pending suggestion.
    pub async fn skill_users(&self, id: SkillId) -> Result<u32, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT count(DISTINCT profile_id) FROM (
                 SELECT profile_id FROM profile_skills WHERE skill_id = ?1
                 UNION ALL SELECT profile_id FROM goals WHERE id IN (
                     SELECT goal_id FROM goal_skills WHERE skill_id = ?1
                     UNION ALL SELECT goal_id FROM removed_skills WHERE skill_id = ?1
                     UNION ALL SELECT goal_id FROM path_steps WHERE ?1 IN (skill_id, needed_for)
                     UNION ALL SELECT goal_id FROM suggested_skills WHERE skill_id = ?1
                         OR new_parent = (SELECT name FROM skills WHERE id = ?1))
             )",
        )
        .bind(id.get())
        .fetch_one(&self.pool)
        .await?)
    }

    /// Removes a custom skill and, in the same transaction, every profile's
    /// references to it ([`Store::skill_users`]); a pending suggestion that
    /// names it is dropped whole. `NotFound` for a taxonomy or unknown skill;
    /// a skill with children is refused by its foreign key, so check first.
    pub async fn delete_custom_skill(&self, id: SkillId) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        let name: String = sqlx::query_scalar("SELECT name FROM skills WHERE id = ? AND id >= ?")
            .bind(id.get())
            .bind(SkillId::FIRST_CUSTOM.get())
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM suggestions WHERE goal_id IN (
                 SELECT goal_id FROM suggested_skills WHERE skill_id = ? OR new_parent = ?)",
        )
        .bind(id.get())
        .bind(&name)
        .execute(&mut *tx)
        .await?;
        for sql in [
            "DELETE FROM profile_skills WHERE skill_id = ?1",
            "DELETE FROM goal_skills WHERE skill_id = ?1",
            "DELETE FROM removed_skills WHERE skill_id = ?1",
            "DELETE FROM path_steps WHERE ?1 IN (skill_id, needed_for)",
            "DELETE FROM skills WHERE id = ?1",
        ] {
            sqlx::query(sql).bind(id.get()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Every stored skill, as a graph for the domain logic.
    pub async fn skill_graph(&self) -> Result<SkillGraph, StoreError> {
        let rows: Vec<(u32, String, Option<u32>)> =
            sqlx::query_as("SELECT id, name, parent_id FROM skills")
                .fetch_all(&self.pool)
                .await?;
        let skills = rows
            .into_iter()
            .map(|(id, name, parent)| Skill {
                id: SkillId::new(id),
                name,
                parent: parent.map(SkillId::new),
            })
            .collect();
        Ok(SkillGraph::new(skills)?)
    }
}

/// See [`Store::add_custom_skill`]; this one runs on a given connection, so a
/// transaction can add skills too.
/// Takes a skill off the goal's left-out list.
pub(super) async fn restore_left_out(
    conn: &mut sqlx::SqliteConnection,
    goal: GoalId,
    skill: SkillId,
) -> Result<(), StoreError> {
    sqlx::query("DELETE FROM removed_skills WHERE goal_id = ? AND skill_id = ?")
        .bind(goal.get())
        .bind(skill.get())
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn insert_custom_skill(
    conn: &mut sqlx::SqliteConnection,
    name: &str,
    parent: Option<SkillId>,
) -> Result<SkillId, StoreError> {
    let id = sqlx::query_scalar(
        "INSERT INTO skills (id, name, parent_id)
         SELECT max(coalesce(max(id), 0) + 1, ?), ?, ? FROM skills
         RETURNING id",
    )
    .bind(SkillId::FIRST_CUSTOM.get())
    .bind(name.trim())
    .bind(parent.map(SkillId::get))
    .fetch_one(conn)
    .await?;
    Ok(SkillId::new(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{Source, Suggested, Suggestion};
    use crate::domain::{Reason, Step, StepStatus};
    use crate::store::test_support::{profile_with_goal, seeded};

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);

    async fn with_profile() -> (Store, ProfileId, GoalId) {
        let store = seeded().await;
        let (profile, goal) = profile_with_goal(&store, "Ada").await;
        (store, profile, goal)
    }

    #[tokio::test]
    async fn seeding_twice_stores_the_taxonomy_once() {
        let store = seeded().await;
        let taxonomy = SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap();
        store.seed_skills(&taxonomy).await.unwrap();
        let graph = store.skill_graph().await.unwrap();
        assert_eq!(graph.skills().count(), 100);
        assert_eq!(
            graph.skills().collect::<Vec<_>>(),
            taxonomy.skills().collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn custom_skills_get_sequential_ids_from_the_custom_range() {
        let store = seeded().await;
        let rust = store.add_custom_skill("  Rust ", None).await.unwrap();
        let axum = store.add_custom_skill("Axum", Some(rust)).await.unwrap();
        assert_eq!(rust, SkillId::FIRST_CUSTOM);
        assert_eq!(axum.get(), SkillId::FIRST_CUSTOM.get() + 1);
        let graph = store.skill_graph().await.unwrap();
        assert_eq!(graph.get(rust).unwrap().name, "Rust");
        assert_eq!(graph.get(axum).unwrap().parent, Some(rust));
    }

    #[tokio::test]
    async fn custom_skill_name_must_be_unique_ignoring_case() {
        let store = seeded().await;
        store.add_custom_skill("Rust", None).await.unwrap();
        for name in ["rust", "JAVASCRIPT"] {
            assert!(matches!(
                store.add_custom_skill(name, None).await,
                Err(StoreError::Duplicate)
            ));
        }
    }

    #[tokio::test]
    async fn custom_skill_parent_must_exist() {
        let store = seeded().await;
        let err = store
            .add_custom_skill("Rust", Some(SkillId::new(424_242)))
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::NotFound));
    }

    fn new_under(parent: &str) -> Suggestion {
        Suggestion {
            source: Source::Ai { model: "m".into() },
            skills: vec![Suggested::New {
                name: "Tokio".into(),
                parent: Some(parent.into()),
                level: Level::Beginner,
            }],
            notes: Vec::new(),
        }
    }

    #[tokio::test]
    async fn editing_renames_and_moves_and_a_pending_suggestion_follows() {
        let (store, _, id) = with_profile().await;
        let rust = store.add_custom_skill("Rust", None).await.unwrap();
        store.save_suggestion(id, &new_under("Rust")).await.unwrap();

        store
            .edit_custom_skill(rust, " Rust lang ", Some(JS))
            .await
            .unwrap();
        let graph = store.skill_graph().await.unwrap();
        let skill = graph.get(rust).unwrap();
        assert_eq!((skill.name.as_str(), skill.parent), ("Rust lang", Some(JS)));
        let (pending, _) = store.suggestion(id).await.unwrap().unwrap();
        assert_eq!(pending, new_under("Rust lang"));
    }

    #[tokio::test]
    async fn editing_refuses_taxonomy_unknown_and_taken_names() {
        let store = seeded().await;
        let rust = store.add_custom_skill("Rust", None).await.unwrap();
        for id in [JS, SkillId::new(424_242)] {
            assert!(matches!(
                store.edit_custom_skill(id, "X", None).await,
                Err(StoreError::NotFound)
            ));
        }
        assert!(matches!(
            store.edit_custom_skill(rust, "javascript", None).await,
            Err(StoreError::Duplicate)
        ));
        assert_eq!(
            store.skill_graph().await.unwrap().get(JS).unwrap().name,
            "JavaScript"
        );
    }

    #[tokio::test]
    async fn removing_a_skill_takes_it_out_of_every_profile_at_once() {
        let (store, ada, ada_goal) = with_profile().await;
        let (_, bo) = profile_with_goal(&store, "Bo").await;
        let rust = store.add_custom_skill("Rust", None).await.unwrap();
        let need = |skill| Requirement {
            skill,
            level: Level::Advanced,
        };
        // Ada: level, goal and a path step that it pulls in; Bo: left out and
        // a suggestion planning a skill under it.
        store.set_level(ada, rust, Level::Beginner).await.unwrap();
        store.set_level(ada, JS, Level::Beginner).await.unwrap();
        store.set_goal_skill(ada_goal, need(rust)).await.unwrap();
        store.set_goal_skill(ada_goal, need(TS)).await.unwrap();
        let step = |skill, reason| Step {
            skill,
            have: Level::Beginner,
            need: Level::Advanced,
            reason,
            status: StepStatus::Todo,
        };
        store
            .save_path(
                ada_goal,
                &[
                    step(JS, Reason::PrerequisiteOf(rust)),
                    step(rust, Reason::Goal),
                    step(TS, Reason::Goal),
                ],
            )
            .await
            .unwrap();
        store.remove_skill(bo, rust).await.unwrap();
        store.save_suggestion(bo, &new_under("Rust")).await.unwrap();
        assert_eq!(store.skill_users(rust).await.unwrap(), 2);
        assert_eq!(store.skill_users(TS).await.unwrap(), 1);

        store.delete_custom_skill(rust).await.unwrap();
        assert!(store.skill_graph().await.unwrap().get(rust).is_none());
        assert_eq!(
            store.levels(ada).await.unwrap(),
            BTreeMap::from([(JS, Level::Beginner)])
        );
        assert_eq!(store.goal_skills(ada_goal).await.unwrap(), [need(TS)]);
        assert_eq!(
            store.path(ada_goal).await.unwrap(),
            [step(TS, Reason::Goal)]
        );
        assert!(store.removed_skills(bo).await.unwrap().is_empty());
        assert_eq!(store.suggestion(bo).await.unwrap(), None);
        assert_eq!(store.skill_users(rust).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn removing_refuses_taxonomy_skills_and_parents_and_changes_nothing() {
        let (store, id, _) = with_profile().await;
        let rust = store.add_custom_skill("Rust", None).await.unwrap();
        store.add_custom_skill("Axum", Some(rust)).await.unwrap();
        store.set_level(id, rust, Level::Beginner).await.unwrap();
        assert!(matches!(
            store.delete_custom_skill(JS).await,
            Err(StoreError::NotFound)
        ));
        // The children's foreign key stops it, and the transaction rolls back.
        assert!(store.delete_custom_skill(rust).await.is_err());
        assert!(store.skill_graph().await.unwrap().get(rust).is_some());
        assert_eq!(store.levels(id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn setting_a_level_twice_keeps_the_latest() {
        let (store, id, _) = with_profile().await;
        store.set_level(id, JS, Level::Advanced).await.unwrap();
        store.set_level(id, JS, Level::Beginner).await.unwrap();
        store.set_level(id, TS, Level::None).await.unwrap();
        let levels = store.levels(id).await.unwrap();
        assert_eq!(
            levels,
            BTreeMap::from([(JS, Level::Beginner), (TS, Level::None)])
        );
    }

    #[tokio::test]
    async fn delete_level_forgets_only_that_skill_and_tolerates_repeats() {
        let (store, id, _) = with_profile().await;
        store.set_level(id, JS, Level::Advanced).await.unwrap();
        store.set_level(id, TS, Level::Beginner).await.unwrap();
        store.delete_level(id, JS).await.unwrap();
        store.delete_level(id, JS).await.unwrap();
        assert_eq!(
            store.levels(id).await.unwrap(),
            BTreeMap::from([(TS, Level::Beginner)])
        );
    }

    #[tokio::test]
    async fn goal_skills_upsert_delete_and_list_by_id() {
        let (store, _, id) = with_profile().await;
        let req = |skill, level| Requirement { skill, level };
        store
            .set_goal_skill(id, req(TS, Level::Beginner))
            .await
            .unwrap();
        store
            .set_goal_skill(id, req(JS, Level::Beginner))
            .await
            .unwrap();
        store
            .set_goal_skill(id, req(TS, Level::Advanced))
            .await
            .unwrap();
        assert_eq!(
            store.goal_skills(id).await.unwrap(),
            [req(JS, Level::Beginner), req(TS, Level::Advanced)]
        );
        store.delete_goal_skill(id, JS).await.unwrap();
        assert_eq!(
            store.goal_skills(id).await.unwrap(),
            [req(TS, Level::Advanced)]
        );
    }

    #[tokio::test]
    async fn remove_twice_then_restore() {
        let (store, _, id) = with_profile().await;
        store.remove_skill(id, JS).await.unwrap();
        store.remove_skill(id, JS).await.unwrap();
        assert_eq!(
            store.removed_skills(id).await.unwrap(),
            BTreeSet::from([JS])
        );
        store.restore_skill(id, JS).await.unwrap();
        assert!(store.removed_skills(id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn writes_for_unknown_profile_goal_or_skill_are_not_found() {
        let (store, id, goal) = with_profile().await;
        let unknown_skill = SkillId::new(424_242);
        let unknown_profile = ProfileId::new(42);
        let results = [
            store.set_level(id, unknown_skill, Level::Beginner).await,
            store.set_level(unknown_profile, JS, Level::Beginner).await,
            store
                .set_goal_skill(
                    goal,
                    Requirement {
                        skill: unknown_skill,
                        level: Level::Beginner,
                    },
                )
                .await,
            store.remove_skill(GoalId::new(42), JS).await,
        ];
        for result in results {
            assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
        }
    }
}
