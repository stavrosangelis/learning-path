//! The LLM behind a trait, and the provider configured in `llm.toml`.

mod config;
mod openai;
mod resilient;

use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub use config::{Entry, Providers};
pub use openai::OpenAiCompatible;
pub use resilient::Resilient;

/// A boxed future, so [`Llm`] can be used as a trait object.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A chat model: a system and a user message in, text out. Implementations
/// must give up after their configured timeout.
pub trait Llm: Debug + Send + Sync {
    /// The model's name, shown next to what it suggested.
    fn model(&self) -> &str;

    fn complete<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
    ) -> BoxFuture<'a, Result<String, LlmError>>;
}

/// Why an LLM call gave no answer. The messages are shown to the user, so
/// they never include the provider's reply, URL or key.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum LlmError {
    #[error("the AI didn't answer within {0} s")]
    Timeout(u64),
    #[error("the AI provider is rate-limiting requests (HTTP 429)")]
    RateLimited,
    #[error("the AI provider returned an error (HTTP {0})")]
    Status(u16),
    #[error("the AI provider couldn't be reached")]
    Unreachable,
    #[error("the AI provider's reply couldn't be read")]
    BadReply,
    #[error("the AI returned an empty answer")]
    Empty,
    #[error("the AI is paused for {0} s after failing several times in a row")]
    Paused(u64),
}

/// The LLM the app uses, or why there is none.
#[derive(Debug, Clone)]
pub enum Provider {
    Ready(Arc<dyn Llm>),
    Unavailable(String),
}

#[cfg(test)]
pub(crate) mod test_support {
    use serde_json::{Value, json};

    /// A chat completion shaped as the `OpenAI` spec requires, with these choices.
    pub fn completion(choices: &Value) -> Value {
        json!({
            "id": "chatcmpl-1",
            "object": "chat.completion",
            "created": 1_800_000_000,
            "model": "test-model",
            "choices": choices
        })
    }

    /// A completion whose one answer is `content`.
    pub fn answer(content: &str) -> Value {
        completion(&json!([{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }]))
    }
}
