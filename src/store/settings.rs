use super::{Store, StoreError};

impl Store {
    /// The LLM provider picked on the settings page, if any: a name from `llm.toml`.
    pub async fn chosen_provider(&self) -> Result<Option<String>, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT provider FROM settings WHERE id = 1")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    pub async fn choose_provider(&self, name: &str) -> Result<(), StoreError> {
        sqlx::query("UPDATE settings SET provider = ? WHERE id = 1")
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::store::test_support::seeded;

    #[tokio::test]
    async fn no_choice_until_one_is_made_then_the_latest() {
        let store = seeded().await;
        assert_eq!(store.chosen_provider().await.unwrap(), None);
        store.choose_provider("ollama").await.unwrap();
        store.choose_provider("lmstudio").await.unwrap();
        assert_eq!(
            store.chosen_provider().await.unwrap().as_deref(),
            Some("lmstudio")
        );
    }
}
