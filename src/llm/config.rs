use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;

use super::{Llm, OpenAiCompatible, Provider, Resilient};

/// `llm.toml`; see `llm.example.toml`.
#[derive(Deserialize)]
struct File {
    active: String,
    timeout_secs: u64,
    providers: BTreeMap<String, ProviderConfig>,
}

// Unknown fields are ignored, so an Anthropic key is never even read.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum ProviderConfig {
    OpenaiCompatible { base_url: String, model: String },
    Anthropic { model: String },
}

const MAX_TIMEOUT_SECS: u64 = 600;

/// The providers `llm.toml` lists, by name, and its default. Loading never
/// fails: without a usable file, `problem` says why. Reasons never quote the
/// file, as it may hold a key.
#[derive(Debug, Default)]
pub struct Providers {
    entries: Vec<Entry>,
    default: String,
    problem: Option<String>,
}

/// One provider from `llm.toml`.
#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub model: String,
    /// `None` for a kind the app can't call yet.
    llm: Option<Arc<dyn Llm>>,
}

impl Entry {
    #[must_use]
    pub const fn is_supported(&self) -> bool {
        self.llm.is_some()
    }
}

impl Providers {
    /// Reads the config file at `path`.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(Self::unusable),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                Self::unusable("no AI provider is set up (llm.toml not found)".into())
            }
            Err(_) => Self::unusable("llm.toml couldn't be opened".into()),
        }
    }

    fn unusable(problem: String) -> Self {
        Self {
            problem: Some(problem),
            ..Self::default()
        }
    }

    /// Reads `llm.toml`'s text; `Err` says why it can't be used.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|err| match err.span() {
            Some(span) => format!(
                "llm.toml couldn't be read (line {})",
                text[..span.start].matches('\n').count() + 1
            ),
            None => "llm.toml couldn't be read".to_owned(),
        })?;
        if !(1..=MAX_TIMEOUT_SECS).contains(&file.timeout_secs) {
            return Err(format!(
                "llm.toml: timeout_secs must be between 1 and {MAX_TIMEOUT_SECS}"
            ));
        }
        if !file.providers.contains_key(&file.active) {
            return Err(format!(
                "llm.toml: the active provider “{}” isn't configured",
                file.active
            ));
        }
        let timeout = Duration::from_secs(file.timeout_secs);
        let entries = file
            .providers
            .into_iter()
            .map(|(name, config)| match config {
                ProviderConfig::OpenaiCompatible { base_url, model } => Entry {
                    llm: Some(Arc::new(Resilient::new(
                        OpenAiCompatible::new(&base_url, &model, timeout),
                        timeout,
                    ))),
                    name,
                    model,
                },
                ProviderConfig::Anthropic { model } => Entry {
                    name,
                    model,
                    llm: None,
                },
            })
            .collect();
        Ok(Self {
            entries,
            default: file.active,
            problem: None,
        })
    }

    /// Every provider in the file, by name.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Why no provider can be used at all, if so.
    #[must_use]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The provider named `chosen` if the file still lists it and the app can
    /// call it, otherwise the file's default.
    #[must_use]
    pub fn select(&self, chosen: Option<&str>) -> Provider {
        if let Some(problem) = &self.problem {
            return Provider::Unavailable(problem.clone());
        }
        let usable = |name: &str| {
            self.entries
                .iter()
                .find(|entry| entry.name == name)
                .and_then(|entry| entry.llm.clone())
        };
        match chosen.and_then(usable).or_else(|| usable(&self.default)) {
            Some(llm) => Provider::Ready(llm),
            None => Provider::Unavailable(format!(
                "the provider “{}” isn't supported yet",
                self.default
            )),
        }
    }

    /// The name [`Providers::select`] would use for `chosen`.
    #[must_use]
    pub fn selected_name<'a>(&'a self, chosen: Option<&'a str>) -> &'a str {
        chosen
            .filter(|name| {
                self.entries
                    .iter()
                    .any(|entry| entry.name == *name && entry.is_supported())
            })
            .unwrap_or(&self.default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: &str = r#"
active = "ollama"
timeout_secs = 30

[providers.ollama]
kind = "openai-compatible"
base_url = "http://localhost:11434/v1"
model = "qwen3:14b"

[providers.lmstudio]
kind = "openai-compatible"
base_url = "http://localhost:1234/v1"
model = "qwen/qwen3-4b"

[providers.anthropic]
kind = "anthropic"
base_url = "https://api.anthropic.com"
model = "claude-haiku-5-5"
api_key = "not-a-real-key"
"#;

    fn model(provider: &Provider) -> &str {
        match provider {
            Provider::Ready(llm) => llm.model(),
            Provider::Unavailable(reason) => panic!("unavailable: {reason}"),
        }
    }

    fn problem(text: &str) -> String {
        Providers::parse(text).unwrap_err()
    }

    #[test]
    fn lists_every_provider_and_which_the_app_can_call() {
        let providers = Providers::parse(BOTH).unwrap();
        let listed: Vec<_> = providers
            .entries()
            .iter()
            .map(|e| (e.name.as_str(), e.model.as_str(), e.is_supported()))
            .collect();
        assert_eq!(
            listed,
            [
                ("anthropic", "claude-haiku-5-5", false),
                ("lmstudio", "qwen/qwen3-4b", true),
                ("ollama", "qwen3:14b", true),
            ]
        );
        assert_eq!(providers.problem(), None);
        // The key is never read, so it can't leak through Debug.
        assert!(!format!("{providers:?}").contains("not-a-real-key"));
    }

    #[test]
    fn select_uses_the_choice_if_usable_else_the_default() {
        let providers = Providers::parse(BOTH).unwrap();
        assert_eq!(model(&providers.select(None)), "qwen3:14b");
        assert_eq!(model(&providers.select(Some("lmstudio"))), "qwen/qwen3-4b");
        for gone in ["removed", "anthropic"] {
            assert_eq!(model(&providers.select(Some(gone))), "qwen3:14b", "{gone}");
            assert_eq!(providers.selected_name(Some(gone)), "ollama", "{gone}");
        }
        assert_eq!(providers.selected_name(Some("lmstudio")), "lmstudio");
    }

    #[test]
    fn an_unsupported_default_leaves_the_ai_off_unless_another_is_chosen() {
        let providers =
            Providers::parse(&BOTH.replace("active = \"ollama\"", "active = \"anthropic\""))
                .unwrap();
        assert!(matches!(
            providers.select(None),
            Provider::Unavailable(reason) if reason.contains("isn't supported yet")
        ));
        assert_eq!(model(&providers.select(Some("ollama"))), "qwen3:14b");
    }

    #[test]
    fn invalid_toml_names_the_line_but_not_its_text() {
        let text = "active = \"ollama\"\ntimeout_secs = 30\napi_key = \"secret-value\n";
        let reason = problem(text);
        assert_eq!(reason, "llm.toml couldn't be read (line 3)");
    }

    #[test]
    fn rejects_an_unknown_active_provider_and_a_bad_timeout() {
        assert!(
            problem(&BOTH.replace("active = \"ollama\"", "active = \"nope\"")).contains("“nope”")
        );
        for timeout in ["0", "601"] {
            let text = BOTH.replace("timeout_secs = 30", &format!("timeout_secs = {timeout}"));
            assert!(problem(&text).contains("timeout_secs"), "{timeout}");
        }
    }

    #[test]
    fn a_missing_file_turns_the_ai_off_with_the_reason() {
        let providers = Providers::load(Path::new("/nonexistent/llm.toml"));
        assert_eq!(
            providers.problem(),
            Some("no AI provider is set up (llm.toml not found)")
        );
        assert!(providers.entries().is_empty());
        assert!(matches!(
            providers.select(Some("ollama")),
            Provider::Unavailable(_)
        ));
    }
}
