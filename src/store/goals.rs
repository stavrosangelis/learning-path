use std::collections::BTreeMap;

use super::profiles::found;
use super::{Store, StoreError};
use crate::domain::{Goal, GoalId, Level, ProfileId, SavedGoal, SkillId};

type GoalRow = (i64, String, String);

/// What the user hid on a goal's learning path.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    /// The fingerprint of the replan changes hidden; different changes show.
    pub changes: Option<String>,
    /// The left-out skills, until another skill is left out.
    pub left_out: bool,
}

fn saved((id, kind, text): GoalRow) -> Result<SavedGoal, StoreError> {
    Ok(SavedGoal {
        id: GoalId::new(id),
        goal: Goal::new(kind.parse()?, &text)?,
    })
}

impl Store {
    /// Adds a goal to the profile and shows it on the profile page.
    pub async fn add_goal(&self, profile: ProfileId, goal: &Goal) -> Result<GoalId, StoreError> {
        let mut tx = self.pool.begin().await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO goals (profile_id, kind, text) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(profile.get())
        .bind(goal.kind().as_str())
        .bind(goal.text())
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE profiles SET goal_id = ? WHERE id = ?")
            .bind(id)
            .bind(profile.get())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(GoalId::new(id))
    }

    /// The profile's goals, oldest first.
    pub async fn goals(&self, profile: ProfileId) -> Result<Vec<SavedGoal>, StoreError> {
        sqlx::query_as::<_, GoalRow>(
            "SELECT id, kind, text FROM goals WHERE profile_id = ? ORDER BY id",
        )
        .bind(profile.get())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(saved)
        .collect()
    }

    /// Rewords one of the profile's goals; its skills and path stay.
    pub async fn update_goal(
        &self,
        profile: ProfileId,
        id: GoalId,
        goal: &Goal,
    ) -> Result<(), StoreError> {
        let result =
            sqlx::query("UPDATE goals SET kind = ?, text = ? WHERE id = ? AND profile_id = ?")
                .bind(goal.kind().as_str())
                .bind(goal.text())
                .bind(id.get())
                .bind(profile.get())
                .execute(&self.pool)
                .await?;
        found(&result)
    }

    /// Deletes one of the profile's goals with its skills, path and suggestion.
    /// The profile's levels stay, so steps done for it stay learned.
    pub async fn delete_goal(&self, profile: ProfileId, id: GoalId) -> Result<(), StoreError> {
        let result = sqlx::query("DELETE FROM goals WHERE id = ? AND profile_id = ?")
            .bind(id.get())
            .bind(profile.get())
            .execute(&self.pool)
            .await?;
        found(&result)
    }

    /// Shows one of the profile's goals on the profile page.
    pub async fn select_goal(&self, profile: ProfileId, id: GoalId) -> Result<(), StoreError> {
        let result = sqlx::query(
            "UPDATE profiles SET goal_id = ?1 WHERE id = ?2
             AND EXISTS (SELECT 1 FROM goals WHERE id = ?1 AND profile_id = ?2)",
        )
        .bind(id.get())
        .bind(profile.get())
        .execute(&self.pool)
        .await?;
        found(&result)
    }

    /// The goal the profile page shows: the selected one, or else the oldest.
    /// `None` when the profile has no goal.
    pub async fn selected_goal(&self, profile: ProfileId) -> Result<Option<SavedGoal>, StoreError> {
        sqlx::query_as::<_, GoalRow>(
            "SELECT g.id, g.kind, g.text FROM goals g JOIN profiles p ON p.id = g.profile_id
             WHERE g.profile_id = ? ORDER BY g.id IS p.goal_id DESC, g.id LIMIT 1",
        )
        .bind(profile.get())
        .fetch_optional(&self.pool)
        .await?
        .map(saved)
        .transpose()
    }

    pub async fn hidden(&self, goal: GoalId) -> Result<Hidden, StoreError> {
        let (changes, left_out) = sqlx::query_as::<_, (Option<String>, bool)>(
            "SELECT hidden_changes, left_out_hidden FROM goals WHERE id = ?",
        )
        .bind(goal.get())
        .fetch_one(&self.pool)
        .await?;
        Ok(Hidden { changes, left_out })
    }

    /// Hides the replan changes with this fingerprint.
    pub async fn hide_changes(&self, goal: GoalId, fingerprint: &str) -> Result<(), StoreError> {
        let result = sqlx::query("UPDATE goals SET hidden_changes = ? WHERE id = ?")
            .bind(fingerprint)
            .bind(goal.get())
            .execute(&self.pool)
            .await?;
        found(&result)
    }

    /// Hides the left-out skills; [`Store::remove_skill`] shows them again.
    pub async fn hide_left_out(&self, goal: GoalId) -> Result<(), StoreError> {
        let result = sqlx::query("UPDATE goals SET left_out_hidden = 1 WHERE id = ?")
            .bind(goal.get())
            .execute(&self.pool)
            .await?;
        found(&result)
    }

    /// The skills the profile's other goals need, each at the highest level
    /// any of them needs it.
    pub async fn shared_skills(
        &self,
        goal: GoalId,
    ) -> Result<BTreeMap<SkillId, Level>, StoreError> {
        let rows: Vec<(u32, String)> = sqlx::query_as(
            "SELECT skill_id, level FROM goal_skills WHERE goal_id IN (
                 SELECT id FROM goals WHERE id <> ?1
                 AND profile_id = (SELECT profile_id FROM goals WHERE id = ?1))",
        )
        .bind(goal.get())
        .fetch_all(&self.pool)
        .await?;
        let mut shared = BTreeMap::new();
        for (skill, level) in rows {
            let level: Level = level.parse()?;
            shared
                .entry(SkillId::new(skill))
                .and_modify(|max: &mut Level| *max = (*max).max(level))
                .or_insert(level);
        }
        Ok(shared)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{GoalKind, ProfileDetails, Requirement};
    use crate::store::test_support::{profile_with_goal, seeded};

    const JS: SkillId = SkillId::new(7);
    const DOCKER: SkillId = SkillId::new(13);

    fn goal(text: &str) -> Goal {
        Goal::new(GoalKind::Role, text).unwrap()
    }

    async fn need(store: &Store, goal: GoalId, skill: SkillId, level: Level) {
        store
            .set_goal_skill(goal, Requirement { skill, level })
            .await
            .unwrap();
    }

    async fn selected(store: &Store, profile: ProfileId) -> Option<GoalId> {
        store
            .selected_goal(profile)
            .await
            .unwrap()
            .map(|saved| saved.id)
    }

    #[tokio::test]
    async fn a_profile_without_goals_has_none_selected() {
        let store = seeded().await;
        let profile = store
            .create_profile(&ProfileDetails::new("Ada", 2).unwrap())
            .await
            .unwrap();
        assert_eq!(store.goals(profile).await.unwrap(), []);
        assert_eq!(selected(&store, profile).await, None);
    }

    #[tokio::test]
    async fn an_added_goal_is_listed_oldest_first_and_selected() {
        let store = seeded().await;
        let (profile, first) = profile_with_goal(&store, "Ada").await;
        let second = store
            .add_goal(profile, &goal("Data engineer"))
            .await
            .unwrap();
        let goals = store.goals(profile).await.unwrap();
        let ids: Vec<_> = goals.iter().map(|saved| saved.id).collect();
        assert_eq!(ids, [first, second]);
        assert_eq!(goals[1].goal, goal("Data engineer"));
        assert_eq!(selected(&store, profile).await, Some(second));

        store.select_goal(profile, first).await.unwrap();
        assert_eq!(selected(&store, profile).await, Some(first));
    }

    #[tokio::test]
    async fn only_the_profiles_own_goals_can_be_changed() {
        let store = seeded().await;
        let (ada, ada_goal) = profile_with_goal(&store, "Ada").await;
        let (bo, bo_goal) = profile_with_goal(&store, "Bo").await;
        let not_found = |result: Result<(), StoreError>| {
            assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
        };
        not_found(store.select_goal(ada, bo_goal).await);
        not_found(store.update_goal(ada, bo_goal, &goal("Taken")).await);
        not_found(store.delete_goal(ada, bo_goal).await);
        not_found(store.select_goal(ada, GoalId::new(999)).await);
        assert_eq!(selected(&store, ada).await, Some(ada_goal));
        assert_eq!(store.goals(bo).await.unwrap()[0].goal.text(), "Ship it");
    }

    #[tokio::test]
    async fn rewording_a_goal_keeps_its_skills() {
        let store = seeded().await;
        let (profile, id) = profile_with_goal(&store, "Ada").await;
        need(&store, id, JS, Level::Beginner).await;
        store
            .update_goal(profile, id, &goal("Frontend"))
            .await
            .unwrap();
        assert_eq!(
            store.goals(profile).await.unwrap()[0].goal,
            goal("Frontend")
        );
        assert_eq!(store.goal_skills(id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn deleting_the_selected_goal_selects_the_oldest_and_keeps_levels() {
        let store = seeded().await;
        let (profile, first) = profile_with_goal(&store, "Ada").await;
        let second = store.add_goal(profile, &goal("Data")).await.unwrap();
        need(&store, second, JS, Level::Advanced).await;
        store.set_level(profile, JS, Level::Beginner).await.unwrap();

        store.delete_goal(profile, second).await.unwrap();
        assert_eq!(selected(&store, profile).await, Some(first));
        assert_eq!(store.goal_skills(second).await.unwrap(), []);
        assert_eq!(
            store.levels(profile).await.unwrap(),
            BTreeMap::from([(JS, Level::Beginner)])
        );
    }

    #[tokio::test]
    async fn shared_skills_are_other_goals_of_the_profile_at_their_highest_level() {
        let store = seeded().await;
        let (profile, id) = profile_with_goal(&store, "Ada").await;
        let second = store.add_goal(profile, &goal("Two")).await.unwrap();
        let third = store.add_goal(profile, &goal("Three")).await.unwrap();
        let (_, other_profile) = profile_with_goal(&store, "Bo").await;
        need(&store, id, JS, Level::Advanced).await;
        need(&store, second, JS, Level::Beginner).await;
        need(&store, third, JS, Level::Intermediate).await;
        need(&store, other_profile, DOCKER, Level::Advanced).await;

        assert_eq!(
            store.shared_skills(id).await.unwrap(),
            BTreeMap::from([(JS, Level::Intermediate)])
        );
        assert_eq!(
            store.shared_skills(second).await.unwrap(),
            BTreeMap::from([(JS, Level::Advanced)])
        );
        assert_eq!(
            store.shared_skills(other_profile).await.unwrap(),
            BTreeMap::new()
        );
    }

    #[tokio::test]
    async fn hiding_is_kept_per_goal_and_leaving_out_a_skill_shows_the_list() {
        let store = seeded().await;
        let (profile, id) = profile_with_goal(&store, "Ada").await;
        let other = store.add_goal(profile, &goal("Two")).await.unwrap();
        assert_eq!(store.hidden(id).await.unwrap(), Hidden::default());

        store
            .hide_changes(id, "+7:none:beginner:goal")
            .await
            .unwrap();
        store.hide_left_out(id).await.unwrap();
        let hidden = Hidden {
            changes: Some("+7:none:beginner:goal".into()),
            left_out: true,
        };
        assert_eq!(store.hidden(id).await.unwrap(), hidden);
        assert_eq!(store.hidden(other).await.unwrap(), Hidden::default());

        store.remove_skill(id, JS).await.unwrap();
        assert_eq!(
            store.hidden(id).await.unwrap(),
            Hidden {
                left_out: false,
                ..hidden
            }
        );

        let missing = GoalId::new(999);
        assert!(matches!(
            store.hidden(missing).await,
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            store.hide_left_out(missing).await,
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            store.hide_changes(missing, "").await,
            Err(StoreError::NotFound)
        ));
    }
}
