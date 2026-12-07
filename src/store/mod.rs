//! SQLite storage. The schema lives in `migrations/`, which run on connect.

mod goals;
mod path;
mod profiles;
mod settings;
mod skills;
mod suggestions;

pub use goals::Hidden;

use std::str::FromStr;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::domain::{GraphError, ProfileError, UnknownVariant};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,
    /// For skills: the name is taken.
    #[error("already exists")]
    Duplicate,
    #[error("database error: {0}")]
    Database(sqlx::Error),
    #[error("migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// A stored row breaks a domain rule; the schema's CHECKs should prevent it.
    #[error("invalid stored data: {0}")]
    Corrupt(String),
}

impl From<sqlx::Error> for StoreError {
    fn from(err: sqlx::Error) -> Self {
        match &err {
            sqlx::Error::RowNotFound => Self::NotFound,
            // A write that points at a profile or skill that doesn't exist.
            sqlx::Error::Database(db) if db.is_foreign_key_violation() => Self::NotFound,
            sqlx::Error::Database(db) if db.is_unique_violation() => Self::Duplicate,
            _ => Self::Database(err),
        }
    }
}

impl From<UnknownVariant> for StoreError {
    fn from(err: UnknownVariant) -> Self {
        Self::Corrupt(err.to_string())
    }
}

impl From<GraphError> for StoreError {
    fn from(err: GraphError) -> Self {
        Self::Corrupt(err.to_string())
    }
}

impl From<ProfileError> for StoreError {
    fn from(err: ProfileError) -> Self {
        Self::Corrupt(err.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    /// Opens (creating if needed) the database at `url`, e.g. `sqlite://learning-path.db`,
    /// and brings its schema up to date.
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::from_str(url)?.create_if_missing(true);
        Self::migrated(SqlitePoolOptions::new().connect_with(options).await?).await
    }

    /// A fresh, empty database that lives as long as the store; for tests.
    pub async fn in_memory() -> Result<Self, StoreError> {
        // Each in-memory connection is its own database, so keep exactly one, forever.
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(SqliteConnectOptions::new().in_memory(true))
            .await?;
        Self::migrated(pool).await
    }

    async fn migrated(pool: SqlitePool) -> Result<Self, StoreError> {
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::Store;
    use crate::domain::{Goal, GoalId, GoalKind, ProfileDetails, ProfileId, SkillGraph};

    /// An in-memory store seeded with the real taxonomy.
    pub async fn seeded() -> Store {
        let store = Store::in_memory().await.unwrap();
        let taxonomy = SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap();
        store.seed_skills(&taxonomy).await.unwrap();
        store
    }

    /// A new profile with one goal.
    pub async fn profile_with_goal(store: &Store, name: &str) -> (ProfileId, GoalId) {
        let details = ProfileDetails::new(name, 4).unwrap();
        let profile = store.create_profile(&details).await.unwrap();
        let goal = Goal::new(GoalKind::Stack, "Ship it").unwrap();
        (profile, store.add_goal(profile, &goal).await.unwrap())
    }
}
