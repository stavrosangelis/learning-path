use std::collections::BTreeMap;

use super::profiles::found;
use super::{Store, StoreError};
use crate::domain::{Goal, GoalId, Level, ProfileId, SavedGoal, SkillId};

type GoalRow = (i64, String, String);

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
