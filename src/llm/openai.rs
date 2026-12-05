use std::time::Duration;

use async_openai::types::chat::{
    ChatCompletionRequestSystemMessage, ChatCompletionRequestUserMessage,
    CreateChatCompletionRequest, CreateChatCompletionResponse, ReasoningEffort,
};

use super::{BoxFuture, Llm, LlmError};

/// The chat completions API that Ollama, LM Studio and others serve. Requests
/// and replies use the `OpenAI` API's own types (from `async-openai`), so their
/// shape follows the spec; sending stays here so every failure maps to an
/// [`LlmError`] with its HTTP status, whatever the server's error body looks like.
#[derive(Debug)]
pub struct OpenAiCompatible {
    http: reqwest::Client,
    url: String,
    model: String,
    timeout: Duration,
}

impl OpenAiCompatible {
    /// `base_url` ends before `/chat/completions`, e.g. `http://localhost:11434/v1`.
    #[must_use]
    pub fn new(base_url: &str, model: &str, timeout: Duration) -> Self {
        Self {
            http: reqwest::Client::new(),
            url: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            model: model.to_owned(),
            timeout,
        }
    }

    fn request(&self, system: &str, user: &str) -> CreateChatCompletionRequest {
        CreateChatCompletionRequest {
            model: self.model.clone(),
            messages: vec![
                ChatCompletionRequestSystemMessage::from(system).into(),
                ChatCompletionRequestUserMessage::from(user).into(),
            ],
            temperature: Some(0.0),
            // Thinking models (Qwen3) otherwise reason for minutes before
            // answering; Ollama and LM Studio both honour it.
            reasoning_effort: Some(ReasoningEffort::None),
            stream: Some(false),
            ..CreateChatCompletionRequest::default()
        }
    }

    async fn call(&self, system: &str, user: &str) -> Result<String, LlmError> {
        let response = self
            .http
            .post(&self.url)
            .timeout(self.timeout)
            .json(&self.request(system, user))
            .send()
            .await
            .map_err(|err| self.error(&err))?;
        match response.status().as_u16() {
            429 => return Err(LlmError::RateLimited),
            code if !response.status().is_success() => return Err(LlmError::Status(code)),
            _ => {}
        }
        let reply: CreateChatCompletionResponse =
            response.json().await.map_err(|err| self.error(&err))?;
        reply
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message.content)
            .filter(|content| !content.trim().is_empty())
            .ok_or(LlmError::Empty)
    }

    fn error(&self, err: &reqwest::Error) -> LlmError {
        if err.is_timeout() {
            LlmError::Timeout(self.timeout.as_secs())
        } else if err.is_decode() {
            LlmError::BadReply
        } else {
            LlmError::Unreachable
        }
    }
}

impl Llm for OpenAiCompatible {
    fn model(&self) -> &str {
        &self.model
    }

    fn complete<'a>(
        &'a self,
        system: &'a str,
        user: &'a str,
    ) -> BoxFuture<'a, Result<String, LlmError>> {
        Box::pin(self.call(system, user))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::llm::test_support::{self, completion};

    fn answer(content: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(test_support::answer(content))
    }

    async fn call_with(response: ResponseTemplate) -> Result<String, LlmError> {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(response)
            .mount(&server)
            .await;
        let client = OpenAiCompatible::new(
            &format!("{}/v1/", server.uri()),
            "test-model",
            Duration::from_secs(1),
        );
        client.complete("system", "user").await
    }

    #[tokio::test]
    async fn returns_the_first_choice_and_sends_model_and_messages() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(body_partial_json(json!({
                "model": "test-model",
                "reasoning_effort": "none",
                "stream": false,
                "temperature": 0.0,
                "messages": [
                    {"role": "system", "content": "be brief"},
                    {"role": "user", "content": "hi"}
                ]
            })))
            .respond_with(answer("hello"))
            .expect(1)
            .mount(&server)
            .await;
        let client = OpenAiCompatible::new(
            &format!("{}/v1", server.uri()),
            "test-model",
            Duration::from_secs(5),
        );
        assert_eq!(client.complete("be brief", "hi").await, Ok("hello".into()));
        assert_eq!(client.model(), "test-model");
    }

    #[tokio::test]
    async fn a_slow_answer_times_out() {
        let slow = answer("late").set_delay(Duration::from_secs(3));
        assert_eq!(call_with(slow).await, Err(LlmError::Timeout(1)));
    }

    #[tokio::test]
    async fn http_errors_are_named() {
        assert_eq!(
            call_with(ResponseTemplate::new(429)).await,
            Err(LlmError::RateLimited)
        );
        assert_eq!(
            call_with(ResponseTemplate::new(503)).await,
            Err(LlmError::Status(503))
        );
    }

    #[tokio::test]
    async fn a_reply_that_isnt_chat_json_is_bad() {
        // The last one lacks the spec's required `id`, `object` and `created`.
        for body in [
            "not json",
            r#"{"error": "oops"}"#,
            r#"{"choices": [{"index": 0, "message": {"role": "assistant", "content": "hi"}}]}"#,
        ] {
            let reply = ResponseTemplate::new(200).set_body_string(body);
            assert_eq!(call_with(reply).await, Err(LlmError::BadReply), "{body}");
        }
    }

    #[tokio::test]
    async fn empty_or_missing_content_is_empty() {
        let message =
            |content| json!([{"index": 0, "message": {"role": "assistant", "content": content}}]);
        for body in [
            completion(&json!([])),
            completion(&message(json!("  \n"))),
            completion(&message(json!(null))),
        ] {
            let reply = ResponseTemplate::new(200).set_body_json(&body);
            assert_eq!(call_with(reply).await, Err(LlmError::Empty), "{body}");
        }
    }

    #[tokio::test]
    async fn no_server_is_unreachable() {
        // Port 9 (discard) is closed on test machines.
        let client = OpenAiCompatible::new("http://127.0.0.1:9", "m", Duration::from_secs(1));
        assert_eq!(client.complete("s", "u").await, Err(LlmError::Unreachable));
    }
}
