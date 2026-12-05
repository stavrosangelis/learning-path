use std::collections::{BTreeMap, BTreeSet};

use super::{Store, StoreError};
use crate::domain::{Level, ProfileId, Requirement, Skill, SkillGraph, SkillId};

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

    /// Adds a skill the goal needs, or changes the level it needs it at.
    pub async fn set_goal_skill(
        &self,
        profile: ProfileId,
        requirement: Requirement,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO goal_skills (profile_id, skill_id, level) VALUES (?, ?, ?)
             ON CONFLICT (profile_id, skill_id) DO UPDATE SET level = excluded.level",
        )
        .bind(profile.get())
        .bind(requirement.skill.get())
        .bind(requirement.level.as_str())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_goal_skill(
        &self,
        profile: ProfileId,
        skill: SkillId,
    ) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM goal_skills WHERE profile_id = ? AND skill_id = ?")
            .bind(profile.get())
            .bind(skill.get())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The goal's requirements, by skill ID.
    pub async fn goal_skills(&self, profile: ProfileId) -> Result<Vec<Requirement>, StoreError> {
        sqlx::query_as::<_, (u32, String)>(
            "SELECT skill_id, level FROM goal_skills WHERE profile_id = ? ORDER BY skill_id",
        )
        .bind(profile.get())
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

    /// Removes a skill from the profile's gap. Removing it twice is not an error.
    pub async fn remove_skill(&self, profile: ProfileId, skill: SkillId) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO removed_skills (profile_id, skill_id) VALUES (?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(profile.get())
        .bind(skill.get())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Undoes [`Store::remove_skill`].
    pub async fn restore_skill(
        &self,
        profile: ProfileId,
        skill: SkillId,
    ) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM removed_skills WHERE profile_id = ? AND skill_id = ?")
            .bind(profile.get())
            .bind(skill.get())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn removed_skills(
        &self,
        profile: ProfileId,
    ) -> Result<BTreeSet<SkillId>, StoreError> {
        let ids: Vec<u32> =
            sqlx::query_scalar("SELECT skill_id FROM removed_skills WHERE profile_id = ?")
                .bind(profile.get())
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
    use crate::domain::ProfileDetails;
    use crate::store::test_support::seeded;

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);

    async fn with_profile() -> (Store, ProfileId) {
        let store = seeded().await;
        let details = ProfileDetails::new("Ada", 4, None).unwrap();
        let id = store.create_profile(&details).await.unwrap();
        (store, id)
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

    #[tokio::test]
    async fn setting_a_level_twice_keeps_the_latest() {
        let (store, id) = with_profile().await;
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
        let (store, id) = with_profile().await;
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
        let (store, id) = with_profile().await;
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
        let (store, id) = with_profile().await;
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
    async fn writes_for_unknown_profile_or_skill_are_not_found() {
        let (store, id) = with_profile().await;
        let unknown_skill = SkillId::new(424_242);
        let unknown_profile = ProfileId::new(42);
        let results = [
            store.set_level(id, unknown_skill, Level::Beginner).await,
            store.set_level(unknown_profile, JS, Level::Beginner).await,
            store
                .set_goal_skill(
                    id,
                    Requirement {
                        skill: unknown_skill,
                        level: Level::Beginner,
                    },
                )
                .await,
            store.remove_skill(unknown_profile, JS).await,
        ];
        for result in results {
            assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
        }
    }
}
