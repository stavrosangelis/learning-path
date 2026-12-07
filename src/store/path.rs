use super::{Store, StoreError};
use crate::domain::{GoalId, Level, Reason, SkillId, Step, StepStatus};

type StepRow = (u32, String, String, Option<u32>, String);

impl Store {
    /// The saved path, unordered: see [`crate::domain::progress::order`].
    pub async fn path(&self, goal: GoalId) -> Result<Vec<Step>, StoreError> {
        sqlx::query_as::<_, StepRow>(
            "SELECT skill_id, have, need, needed_for, status FROM path_steps WHERE goal_id = ?",
        )
        .bind(goal.get())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|(skill, have, need, needed_for, status)| {
            Ok(Step {
                skill: SkillId::new(skill),
                have: have.parse()?,
                need: need.parse()?,
                reason: needed_for
                    .map_or(Reason::Goal, |id| Reason::PrerequisiteOf(SkillId::new(id))),
                status: status.parse()?,
            })
        })
        .collect()
    }

    /// Replaces the goal's saved path with `steps`.
    pub async fn save_path(&self, goal: GoalId, steps: &[Step]) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM path_steps WHERE goal_id = ?")
            .bind(goal.get())
            .execute(&mut *tx)
            .await?;
        for step in steps {
            let needed_for = match step.reason {
                Reason::Goal => None,
                Reason::PrerequisiteOf(id) => Some(id.get()),
            };
            sqlx::query(
                "INSERT INTO path_steps (goal_id, skill_id, have, need, needed_for, status)
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(goal.get())
            .bind(step.skill.get())
            .bind(step.have.as_str())
            .bind(step.need.as_str())
            .bind(needed_for)
            .bind(step.status.as_str())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Marks a todo step done, in every goal of the profile that has it: a
    /// shared skill is learned once. Raises the profile's level to the step's,
    /// unless it is already that high.
    pub async fn complete_step(
        &self,
        goal: GoalId,
        skill: SkillId,
        need: Level,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        let profile = set_status(
            &mut tx,
            goal,
            skill,
            need,
            StepStatus::Todo,
            StepStatus::Done,
        )
        .await?;
        let current: Option<String> = sqlx::query_scalar(
            "SELECT level FROM profile_skills WHERE profile_id = ? AND skill_id = ?",
        )
        .bind(profile)
        .bind(skill.get())
        .fetch_optional(&mut *tx)
        .await?;
        let current = current.map(|level| level.parse::<Level>()).transpose()?;
        if current.is_none_or(|level| level < need) {
            write_level(&mut tx, profile, skill, need).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Undoes [`Store::complete_step`], in every goal of the profile: the step
    /// is todo again and the profile's level goes back to what it was when the
    /// step was planned. A todo step planned for the skill since then is
    /// dropped: a skill has at most one todo step per goal, and the next
    /// replan works out the right one.
    pub async fn reopen_step(
        &self,
        goal: GoalId,
        skill: SkillId,
        need: Level,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await?;
        // Steps of every goal of the profile.
        sqlx::query(
            "DELETE FROM path_steps WHERE skill_id = ? AND status = 'todo' AND goal_id IN (
                 SELECT id FROM goals WHERE profile_id = (SELECT profile_id FROM goals WHERE id = ?))",
        )
        .bind(skill.get())
        .bind(goal.get())
        .execute(&mut *tx)
        .await?;
        let profile = set_status(
            &mut tx,
            goal,
            skill,
            need,
            StepStatus::Done,
            StepStatus::Todo,
        )
        .await?;
        let have: String = sqlx::query_scalar(
            "SELECT have FROM path_steps WHERE goal_id = ? AND skill_id = ? AND need = ?",
        )
        .bind(goal.get())
        .bind(skill.get())
        .bind(need.as_str())
        .fetch_one(&mut *tx)
        .await?;
        match have.parse()? {
            // Skills are listed only with a level, as the form adds them.
            Level::None => {
                sqlx::query("DELETE FROM profile_skills WHERE profile_id = ? AND skill_id = ?")
                    .bind(profile)
                    .bind(skill.get())
                    .execute(&mut *tx)
                    .await?;
            }
            have => write_level(&mut tx, profile, skill, have).await?,
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn write_level(
    tx: &mut sqlx::SqliteConnection,
    profile: i64,
    skill: SkillId,
    level: Level,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO profile_skills (profile_id, skill_id, level) VALUES (?, ?, ?)
         ON CONFLICT (profile_id, skill_id) DO UPDATE SET level = excluded.level",
    )
    .bind(profile)
    .bind(skill.get())
    .bind(level.as_str())
    .execute(tx)
    .await?;
    Ok(())
}

/// Moves a step from one status to another, in every goal of the profile
/// that has it, and returns the profile's ID. `NotFound` if `goal` has no
/// such step with status `from`.
async fn set_status(
    tx: &mut sqlx::SqliteConnection,
    goal: GoalId,
    skill: SkillId,
    need: Level,
    from: StepStatus,
    to: StepStatus,
) -> Result<i64, StoreError> {
    let profile: i64 = sqlx::query_scalar(
        "SELECT g.profile_id FROM path_steps s JOIN goals g ON g.id = s.goal_id
         WHERE s.goal_id = ? AND s.skill_id = ? AND s.need = ? AND s.status = ?",
    )
    .bind(goal.get())
    .bind(skill.get())
    .bind(need.as_str())
    .bind(from.as_str())
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE path_steps SET status = ?
         WHERE skill_id = ? AND need = ? AND status = ? AND goal_id IN (
             SELECT id FROM goals WHERE profile_id = ?)",
    )
    .bind(to.as_str())
    .bind(skill.get())
    .bind(need.as_str())
    .bind(from.as_str())
    .bind(profile)
    .execute(tx)
    .await?;
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::domain::{Goal, GoalKind, ProfileId};
    use crate::store::test_support::{profile_with_goal, seeded};

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);

    async fn with_profile() -> (Store, ProfileId, GoalId) {
        let store = seeded().await;
        let (profile, goal) = profile_with_goal(&store, "Ada").await;
        (store, profile, goal)
    }

    fn step(skill: SkillId, have: Level, need: Level) -> Step {
        Step {
            skill,
            have,
            need,
            reason: Reason::Goal,
            status: StepStatus::Todo,
        }
    }

    /// The saved path, sorted so it compares regardless of storage order.
    async fn saved(store: &Store, id: GoalId) -> Vec<(SkillId, Level, StepStatus)> {
        let mut steps: Vec<_> = store
            .path(id)
            .await
            .unwrap()
            .into_iter()
            .map(|s| (s.skill, s.need, s.status))
            .collect();
        steps.sort_by_key(|&(skill, need, _)| (skill, need));
        steps
    }

    #[tokio::test]
    async fn saving_replaces_the_path_and_round_trips_every_field() {
        let (store, _, id) = with_profile().await;
        store
            .save_path(id, &[step(TS, Level::None, Level::Beginner)])
            .await
            .unwrap();
        let js = Step {
            reason: Reason::PrerequisiteOf(TS),
            status: StepStatus::Done,
            ..step(JS, Level::Beginner, Level::Advanced)
        };
        store.save_path(id, &[js]).await.unwrap();
        assert_eq!(store.path(id).await.unwrap(), [js]);
    }

    #[tokio::test]
    async fn save_path_for_an_unknown_skill_saves_nothing() {
        let (store, _, id) = with_profile().await;
        let steps = [
            step(JS, Level::None, Level::Beginner),
            step(SkillId::new(424_242), Level::None, Level::Beginner),
        ];
        let result = store.save_path(id, &steps).await;
        assert!(matches!(result, Err(StoreError::NotFound)));
        assert_eq!(store.path(id).await.unwrap(), []);
    }

    #[tokio::test]
    async fn completing_raises_the_level_and_undo_restores_it() {
        let (store, profile, id) = with_profile().await;
        store.set_level(profile, JS, Level::Beginner).await.unwrap();
        store
            .save_path(id, &[step(JS, Level::Beginner, Level::Advanced)])
            .await
            .unwrap();

        store.complete_step(id, JS, Level::Advanced).await.unwrap();
        assert_eq!(
            saved(&store, id).await,
            [(JS, Level::Advanced, StepStatus::Done)]
        );
        assert_eq!(
            store.levels(profile).await.unwrap(),
            BTreeMap::from([(JS, Level::Advanced)])
        );

        store.reopen_step(id, JS, Level::Advanced).await.unwrap();
        assert_eq!(
            saved(&store, id).await,
            [(JS, Level::Advanced, StepStatus::Todo)]
        );
        assert_eq!(
            store.levels(profile).await.unwrap(),
            BTreeMap::from([(JS, Level::Beginner)])
        );
    }

    #[tokio::test]
    async fn completing_never_lowers_a_level() {
        let (store, profile, id) = with_profile().await;
        store
            .save_path(id, &[step(JS, Level::None, Level::Beginner)])
            .await
            .unwrap();
        store.set_level(profile, JS, Level::Advanced).await.unwrap();
        store.complete_step(id, JS, Level::Beginner).await.unwrap();
        assert_eq!(
            store.levels(profile).await.unwrap(),
            BTreeMap::from([(JS, Level::Advanced)])
        );
    }

    #[tokio::test]
    async fn undo_from_no_level_forgets_the_skill_and_drops_later_todo_steps() {
        let (store, profile, id) = with_profile().await;
        let done = Step {
            status: StepStatus::Done,
            ..step(JS, Level::None, Level::Beginner)
        };
        let later = step(JS, Level::Beginner, Level::Advanced);
        store.save_path(id, &[done, later]).await.unwrap();
        store.set_level(profile, JS, Level::Beginner).await.unwrap();

        store.reopen_step(id, JS, Level::Beginner).await.unwrap();
        assert_eq!(
            saved(&store, id).await,
            [(JS, Level::Beginner, StepStatus::Todo)]
        );
        assert_eq!(store.levels(profile).await.unwrap(), BTreeMap::new());
    }

    #[tokio::test]
    async fn status_changes_need_a_step_in_the_other_status() {
        let (store, profile, id) = with_profile().await;
        store
            .save_path(id, &[step(JS, Level::None, Level::Beginner)])
            .await
            .unwrap();
        let results = [
            store.reopen_step(id, JS, Level::Beginner).await,
            store.complete_step(id, JS, Level::Advanced).await,
            store.complete_step(id, TS, Level::Beginner).await,
            store
                .complete_step(GoalId::new(42), JS, Level::Beginner)
                .await,
        ];
        for result in results {
            assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
        }
        // Nothing changed, the todo step included.
        assert_eq!(
            saved(&store, id).await,
            [(JS, Level::Beginner, StepStatus::Todo)]
        );
        assert_eq!(store.levels(profile).await.unwrap(), BTreeMap::new());
    }

    #[tokio::test]
    async fn deleting_the_profile_deletes_its_paths() {
        let (store, profile, id) = with_profile().await;
        store
            .save_path(id, &[step(JS, Level::None, Level::Beginner)])
            .await
            .unwrap();
        store.delete_profile(profile).await.unwrap();
        assert_eq!(store.path(id).await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_shared_step_is_done_and_undone_in_every_goal_of_the_profile() {
        let (store, profile, id) = with_profile().await;
        let goal = Goal::new(GoalKind::Role, "Other").unwrap();
        let other = store.add_goal(profile, &goal).await.unwrap();
        let (_, stranger) = profile_with_goal(&store, "Bo").await;
        for goal in [id, other, stranger] {
            store
                .save_path(goal, &[step(JS, Level::None, Level::Beginner)])
                .await
                .unwrap();
        }

        store.complete_step(id, JS, Level::Beginner).await.unwrap();
        let done = [(JS, Level::Beginner, StepStatus::Done)];
        let todo = [(JS, Level::Beginner, StepStatus::Todo)];
        assert_eq!(saved(&store, other).await, done);
        // Another profile's path is its own.
        assert_eq!(saved(&store, stranger).await, todo);

        store.reopen_step(other, JS, Level::Beginner).await.unwrap();
        assert_eq!(saved(&store, id).await, todo);
        assert_eq!(saved(&store, other).await, todo);
        assert_eq!(store.levels(profile).await.unwrap(), BTreeMap::new());
    }
}
