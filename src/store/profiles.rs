use sqlx::sqlite::SqliteQueryResult;

use super::{Store, StoreError};
use crate::domain::{Profile, ProfileDetails, ProfileId};

#[derive(sqlx::FromRow)]
struct ProfileRow {
    id: i64,
    name: String,
    experience_years: u8,
}

impl TryFrom<ProfileRow> for Profile {
    type Error = StoreError;

    fn try_from(row: ProfileRow) -> Result<Self, StoreError> {
        Ok(Self {
            id: ProfileId::new(row.id),
            details: ProfileDetails::new(&row.name, row.experience_years)?,
        })
    }
}

impl Store {
    pub async fn create_profile(&self, details: &ProfileDetails) -> Result<ProfileId, StoreError> {
        let id = sqlx::query_scalar(
            "INSERT INTO profiles (name, experience_years) VALUES (?, ?) RETURNING id",
        )
        .bind(details.name())
        .bind(details.experience_years())
        .fetch_one(&self.pool)
        .await?;
        Ok(ProfileId::new(id))
    }

    pub async fn profile(&self, id: ProfileId) -> Result<Profile, StoreError> {
        sqlx::query_as::<_, ProfileRow>(
            "SELECT id, name, experience_years FROM profiles WHERE id = ?",
        )
        .bind(id.get())
        .fetch_one(&self.pool)
        .await?
        .try_into()
    }

    /// All profiles, by name.
    pub async fn profiles(&self) -> Result<Vec<Profile>, StoreError> {
        sqlx::query_as::<_, ProfileRow>(
            "SELECT id, name, experience_years FROM profiles ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(Profile::try_from)
        .collect()
    }

    pub async fn update_profile(
        &self,
        id: ProfileId,
        details: &ProfileDetails,
    ) -> Result<(), StoreError> {
        let result = sqlx::query("UPDATE profiles SET name = ?, experience_years = ? WHERE id = ?")
            .bind(details.name())
            .bind(details.experience_years())
            .bind(id.get())
            .execute(&self.pool)
            .await?;
        found(&result)
    }

    /// Deletes the profile with its levels and its goals.
    pub async fn delete_profile(&self, id: ProfileId) -> Result<(), StoreError> {
        let result = sqlx::query("DELETE FROM profiles WHERE id = ?")
            .bind(id.get())
            .execute(&self.pool)
            .await?;
        found(&result)
    }
}

/// An UPDATE or DELETE by ID that touched no row means the ID doesn't exist.
pub(super) fn found(result: &SqliteQueryResult) -> Result<(), StoreError> {
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Level, SkillId};
    use crate::store::test_support::seeded;

    fn details(name: &str) -> ProfileDetails {
        ProfileDetails::new(name, 4).unwrap()
    }

    #[tokio::test]
    async fn creates_and_reads() {
        let store = seeded().await;
        let d = details("Ada");
        let id = store.create_profile(&d).await.unwrap();
        assert_eq!(store.profile(id).await.unwrap(), Profile { id, details: d });
    }

    #[tokio::test]
    async fn lists_profiles_by_name() {
        let store = seeded().await;
        for name in ["Cy", "Ada", "Bo"] {
            store.create_profile(&details(name)).await.unwrap();
        }
        let names: Vec<_> = store
            .profiles()
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.details.name().to_owned())
            .collect();
        assert_eq!(names, ["Ada", "Bo", "Cy"]);
    }

    #[tokio::test]
    async fn updates_details() {
        let store = seeded().await;
        let id = store.create_profile(&details("Ada")).await.unwrap();
        let changed = ProfileDetails::new("Ada L.", 9).unwrap();
        store.update_profile(id, &changed).await.unwrap();
        assert_eq!(store.profile(id).await.unwrap().details, changed);
    }

    #[tokio::test]
    async fn delete_removes_the_profile_and_its_rows() {
        let store = seeded().await;
        let id = store.create_profile(&details("Ada")).await.unwrap();
        store
            .set_level(id, SkillId::new(7), Level::Beginner)
            .await
            .unwrap();
        store.delete_profile(id).await.unwrap();
        assert!(matches!(store.profile(id).await, Err(StoreError::NotFound)));
        assert!(store.levels(id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_profile_is_not_found() {
        let store = seeded().await;
        let missing = ProfileId::new(42);
        assert!(matches!(
            store.profile(missing).await,
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            store.update_profile(missing, &details("Ada")).await,
            Err(StoreError::NotFound)
        ));
        assert!(matches!(
            store.delete_profile(missing).await,
            Err(StoreError::NotFound)
        ));
    }
}
