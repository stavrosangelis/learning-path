use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::{Instant, sleep, timeout};

use super::{BoxFuture, Llm, LlmError};

/// Wait before the one retry: long enough for a brief overload to pass.
const RETRY_DELAY: Duration = Duration::from_secs(1);
/// Failed calls in a row before the AI is paused.
const FAILURES_BEFORE_PAUSE: u32 = 3;
const PAUSE: Duration = Duration::from_secs(60);

/// Wraps an [`Llm`]: retries a rate limit or server error once, keeps both
/// attempts within one timeout, and pauses calls for a minute after repeated
/// failures, so a down provider fails at once instead of on every request.
#[derive(Debug)]
pub struct Resilient<L> {
    inner: L,
    timeout: Duration,
    breaker: Mutex<Breaker>,
}

#[derive(Debug, Default)]
struct Breaker {
    failures: u32,
    paused_until: Option<Instant>,
}

impl<L: Llm> Resilient<L> {
    pub fn new(inner: L, timeout: Duration) -> Self {
        Self {
            inner,
            timeout,
            breaker: Mutex::default(),
        }
    }

    async fn call(&self, system: &str, user: &str) -> Result<String, LlmError> {
        if let Some(left) = self.paused_for() {
            return Err(LlmError::Paused(whole_secs(left)));
        }
        let result = timeout(self.timeout, self.attempts(system, user))
            .await
            .unwrap_or(Err(LlmError::Timeout(self.timeout.as_secs())));
        self.record(result.is_ok());
        result
    }

    async fn attempts(&self, system: &str, user: &str) -> Result<String, LlmError> {
        match self.inner.complete(system, user).await {
            Err(LlmError::RateLimited | LlmError::Status(500..=599)) => {
                sleep(RETRY_DELAY).await;
                self.inner.complete(system, user).await
            }
            result => result,
        }
    }

    fn breaker(&self) -> std::sync::MutexGuard<'_, Breaker> {
        // The state is two plain fields, valid even if a holder panicked.
        self.breaker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn paused_for(&self) -> Option<Duration> {
        let until = self.breaker().paused_until?;
        until
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
    }

    /// After a pause ends, one more failure pauses again; a success resets.
    fn record(&self, ok: bool) {
        let mut breaker = self.breaker();
        if ok {
            *breaker = Breaker::default();
        } else {
            breaker.failures += 1;
            if breaker.failures >= FAILURES_BEFORE_PAUSE {
                breaker.paused_until = Some(Instant::now() + PAUSE);
            }
        }
    }
}

/// Rounded up, so a pause never reads "0 s".
fn whole_secs(left: Duration) -> u64 {
    left.as_secs() + u64::from(left.subsec_nanos() > 0)
}

impl<L: Llm> Llm for Resilient<L> {
    fn model(&self) -> &str {
        self.inner.model()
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
    use std::collections::VecDeque;

    use super::*;

    /// Answers with `replies` in order, each after its delay, and counts calls.
    #[derive(Debug, Default)]
    struct Scripted {
        replies: Mutex<VecDeque<(Duration, Result<String, LlmError>)>>,
        calls: Mutex<usize>,
    }

    impl Scripted {
        fn new(replies: impl IntoIterator<Item = Result<String, LlmError>>) -> Self {
            Self::delayed(replies.into_iter().map(|reply| (Duration::ZERO, reply)))
        }

        fn delayed(
            replies: impl IntoIterator<Item = (Duration, Result<String, LlmError>)>,
        ) -> Self {
            Self {
                replies: Mutex::new(replies.into_iter().collect()),
                calls: Mutex::default(),
            }
        }
    }

    impl Llm for Scripted {
        fn model(&self) -> &'static str {
            "scripted"
        }

        fn complete<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
        ) -> BoxFuture<'a, Result<String, LlmError>> {
            *self.calls.lock().unwrap() += 1;
            let (delay, reply) = self.replies.lock().unwrap().pop_front().unwrap();
            Box::pin(async move {
                sleep(delay).await;
                reply
            })
        }
    }

    fn resilient(
        replies: impl IntoIterator<Item = Result<String, LlmError>>,
    ) -> Resilient<Scripted> {
        Resilient::new(Scripted::new(replies), Duration::from_secs(30))
    }

    async fn ask(llm: &Resilient<Scripted>) -> Result<String, LlmError> {
        llm.complete("system", "user").await
    }

    fn calls(llm: &Resilient<Scripted>) -> usize {
        *llm.inner.calls.lock().unwrap()
    }

    #[allow(clippy::unnecessary_wraps)]
    fn ok() -> Result<String, LlmError> {
        Ok("answer".to_owned())
    }

    #[tokio::test(start_paused = true)]
    async fn a_rate_limit_or_server_error_is_retried_once() {
        let llm = resilient([Err(LlmError::RateLimited), ok()]);
        assert_eq!(ask(&llm).await, ok());
        assert_eq!(calls(&llm), 2);

        let llm = resilient([Err(LlmError::Status(503)), Err(LlmError::Status(502))]);
        assert_eq!(ask(&llm).await, Err(LlmError::Status(502)));
        assert_eq!(calls(&llm), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn other_failures_are_not_retried() {
        for err in [
            LlmError::Status(404),
            LlmError::Unreachable,
            LlmError::BadReply,
            LlmError::Empty,
            LlmError::Timeout(30),
        ] {
            let llm = resilient([Err(err.clone())]);
            assert_eq!(ask(&llm).await, Err(err.clone()));
            assert_eq!(calls(&llm), 1, "{err}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn both_attempts_share_one_timeout() {
        let llm = Resilient::new(
            Scripted::delayed([
                (Duration::from_secs(20), Err(LlmError::RateLimited)),
                (Duration::from_secs(20), ok()),
            ]),
            Duration::from_secs(30),
        );
        assert_eq!(ask(&llm).await, Err(LlmError::Timeout(30)));
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_failures_pause_the_ai_for_a_minute() {
        let llm = resilient([
            Err(LlmError::Unreachable),
            Err(LlmError::Unreachable),
            Err(LlmError::Unreachable),
            Err(LlmError::Unreachable),
            ok(),
        ]);
        for _ in 0..3 {
            assert_eq!(ask(&llm).await, Err(LlmError::Unreachable));
        }
        assert_eq!(ask(&llm).await, Err(LlmError::Paused(60)));
        assert_eq!(calls(&llm), 3);

        tokio::time::advance(Duration::from_millis(30_500)).await;
        assert_eq!(ask(&llm).await, Err(LlmError::Paused(30)));

        // After the pause one call goes through; failing, it pauses again.
        tokio::time::advance(Duration::from_secs(30)).await;
        assert_eq!(ask(&llm).await, Err(LlmError::Unreachable));
        assert_eq!(ask(&llm).await, Err(LlmError::Paused(60)));

        tokio::time::advance(PAUSE).await;
        assert_eq!(ask(&llm).await, ok());
        assert_eq!(calls(&llm), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn a_success_resets_the_count() {
        let llm = resilient([
            Err(LlmError::Empty),
            Err(LlmError::Empty),
            ok(),
            Err(LlmError::Empty),
            Err(LlmError::Empty),
            ok(),
        ]);
        for _ in 0..6 {
            assert_ne!(ask(&llm).await, Err(LlmError::Paused(60)));
        }
        assert_eq!(calls(&llm), 6);
    }
}
