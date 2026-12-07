//! The agent feature: turns a free-text goal into goal skills. The LLM reads
//! the goal; everything it returns is checked against the skill graph, and a
//! deterministic fallback answers whenever the LLM can't.

mod fallback;
mod reply;

use std::fmt::Write as _;

use crate::domain::{Goal, Level, Preset, Presets, Requirement, SkillGraph};
use crate::llm::Provider;

/// At most this many skills from the graph per suggestion.
pub const MAX_SKILLS: usize = 12;
/// At most this many new custom skills per suggestion.
pub const MAX_NEW_SKILLS: usize = 3;
/// The level when none is known: the fallback can't tell from the goal how
/// deep to go, and models sometimes leave it out.
const DEFAULT_LEVEL: Level = Level::Intermediate;

/// Where a suggestion came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Ai {
        model: String,
    },
    /// The deterministic fallback, and why the AI wasn't used.
    Fallback {
        reason: String,
    },
    /// A preset the user picked, by name.
    Preset {
        name: String,
    },
}

/// Goal skills to add, for the user to accept or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub source: Source,
    pub skills: Vec<Suggested>,
    /// What was left out of the answer and why, e.g. names not in the graph.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suggested {
    Existing(Requirement),
    /// A skill the graph lacks. Its parent is a skill in the graph, or a new
    /// root skill earlier in the same suggestion, so it is named, not an ID.
    New {
        name: String,
        parent: Option<String>,
        level: Level,
    },
}

/// What the agent needs to know about the profile.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub goal: &'a Goal,
    pub experience_years: u8,
    /// Skills the goal already lists; they are not suggested again.
    pub goal_skills: &'a [Requirement],
}

/// Suggests goal skills, with the LLM if there is one and it gives a usable
/// answer, otherwise with the fallback: the skills of the preset the goal was
/// written from, or else the skill names the goal mentions.
pub async fn suggest(
    provider: &Provider,
    graph: &SkillGraph,
    presets: &Presets,
    request: Request<'_>,
) -> Suggestion {
    // Notes on a readable but unusable answer stay, so the user sees why.
    let (reason, notes) = match provider {
        Provider::Unavailable(reason) => (reason.clone(), Vec::new()),
        Provider::Ready(llm) => {
            let user = prompt(graph, request);
            match llm.complete(SYSTEM, &user).await {
                Err(err) => (err.to_string(), Vec::new()),
                Ok(answer) => match reply::read(graph, &answer, request.goal_skills) {
                    Ok(reply) if !reply.skills.is_empty() || reply.already_in_goal => {
                        return Suggestion {
                            source: Source::Ai {
                                model: llm.model().to_owned(),
                            },
                            skills: reply.skills,
                            notes: reply.notes,
                        };
                    }
                    Ok(reply) => ("the AI suggested no usable skills".to_owned(), reply.notes),
                    Err(reason) => (reason, Vec::new()),
                },
            }
        }
    };
    let (skills, how) = match presets.matching(request.goal) {
        Some(preset) => (
            preset_skills(preset, request.goal_skills),
            format!(
                "Skills from the preset “{}”, which matches your goal.",
                preset.name
            ),
        ),
        None => (
            fallback::suggest(graph, request),
            "Skills whose names your goal mentions.".to_owned(),
        ),
    };
    Suggestion {
        source: Source::Fallback { reason },
        skills,
        notes: std::iter::once(how).chain(notes).collect(),
    }
}

/// The preset's skills as a suggestion, for the user to accept or trim.
#[must_use]
pub fn from_preset(preset: &Preset, goal_skills: &[Requirement]) -> Suggestion {
    Suggestion {
        source: Source::Preset {
            name: preset.name.clone(),
        },
        skills: preset_skills(preset, goal_skills),
        notes: Vec::new(),
    }
}

/// The preset's skills that the goal doesn't list yet.
fn preset_skills(preset: &Preset, goal_skills: &[Requirement]) -> Vec<Suggested> {
    preset
        .skills
        .iter()
        .filter(|req| !goal_skills.iter().any(|listed| listed.skill == req.skill))
        .copied()
        .map(Suggested::Existing)
        .collect()
}

// `/no_think` asks Qwen3 to skip its slow reasoning; the client also sends
// `reasoning_effort: "none"`, which servers honour more reliably.
const SYSTEM: &str = r#"You help a developer plan what to learn. Given their goal and a list of known skills, answer with the skills the goal needs, as JSON only, in this shape:
{"skills": [{"name": "TypeScript", "level": "intermediate"}], "new_skills": [{"name": "Rust", "parent": null, "level": "beginner"}]}
Rules:
- "skills": names copied exactly from the list. Pick only what the goal clearly needs, at most 12.
- "level": "beginner", "intermediate" or "advanced": how well the goal needs it.
- "new_skills": only for technologies the goal names or clearly needs that are missing from the list, at most 3. "parent" is a skill from the list, a new skill without a parent, or null.
- No explanations, no markdown, just the JSON object.
/no_think"#;

fn prompt(graph: &SkillGraph, request: Request<'_>) -> String {
    let mut text = format!(
        "Goal ({}): {}\nYears of experience: {}\n\nKnown skills:\n",
        request.goal.kind().as_str(),
        request.goal.text(),
        request.experience_years
    );
    for skill in graph.skills() {
        // Writing to a String can't fail.
        let _ = writeln!(text, "{}", skill.name);
    }
    text
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::domain::GoalKind;
    use crate::llm::{BoxFuture, Llm, LlmError};

    /// Answers every call with the same result, and keeps the last prompt.
    #[derive(Debug)]
    struct Fake {
        answer: Result<String, LlmError>,
        prompt: Mutex<String>,
    }

    impl Llm for Fake {
        fn model(&self) -> &'static str {
            "fake-model"
        }

        fn complete<'a>(
            &'a self,
            _system: &'a str,
            user: &'a str,
        ) -> BoxFuture<'a, Result<String, LlmError>> {
            user.clone_into(&mut self.prompt.lock().unwrap());
            Box::pin(std::future::ready(self.answer.clone()))
        }
    }

    fn graph() -> SkillGraph {
        SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap()
    }

    async fn run(provider: &Provider) -> Suggestion {
        let goal = Goal::new(GoalKind::Stack, "Services with Docker").unwrap();
        let request = Request {
            goal: &goal,
            experience_years: 5,
            goal_skills: &[],
        };
        suggest(provider, &graph(), &Presets::default(), request).await
    }

    fn fake(answer: Result<&str, LlmError>) -> Arc<Fake> {
        Arc::new(Fake {
            answer: answer.map(str::to_owned),
            prompt: Mutex::default(),
        })
    }

    fn docker(level: Level) -> Vec<Suggested> {
        let skill = graph().find_by_name("Docker").unwrap().id;
        vec![Suggested::Existing(Requirement { skill, level })]
    }

    #[tokio::test]
    async fn uses_a_usable_ai_answer_and_names_the_model() {
        let llm = fake(Ok(
            r#"{"skills": [{"name": "Docker", "level": "advanced"}]}"#,
        ));
        let suggestion = run(&Provider::Ready(llm.clone())).await;
        assert_eq!(
            suggestion.source,
            Source::Ai {
                model: "fake-model".into()
            }
        );
        assert_eq!(suggestion.skills, docker(Level::Advanced));
        let prompt = llm.prompt.lock().unwrap();
        assert!(prompt.contains("Goal (stack): Services with Docker"));
        assert!(prompt.contains("Years of experience: 5"));
        assert!(prompt.contains("\nPostgreSQL\n"));
    }

    /// The note on a fallback that matched names in the goal.
    const WORDS: &str = "Skills whose names your goal mentions.";

    #[tokio::test]
    async fn falls_back_with_the_reason_whenever_the_ai_cant_help() {
        let cases = [
            (
                Err(LlmError::Timeout(45)),
                "the AI didn't answer within 45 s",
            ),
            (Ok("no idea"), "the AI's answer wasn't JSON"),
        ];
        for (answer, reason) in cases {
            let suggestion = run(&Provider::Ready(fake(answer))).await;
            assert_eq!(
                suggestion.source,
                Source::Fallback {
                    reason: reason.into()
                }
            );
            assert_eq!(suggestion.skills, docker(DEFAULT_LEVEL), "{reason}");
            assert_eq!(suggestion.notes, [WORDS]);
        }
    }

    #[tokio::test]
    async fn a_readable_but_unusable_answer_falls_back_and_keeps_its_notes() {
        let answer = r#"{"skills": [{"name": "Docker", "level": "expert"}]}"#;
        let suggestion = run(&Provider::Ready(fake(Ok(answer)))).await;
        assert_eq!(
            suggestion.source,
            Source::Fallback {
                reason: "the AI suggested no usable skills".into()
            }
        );
        assert_eq!(suggestion.skills, docker(DEFAULT_LEVEL));
        assert_eq!(suggestion.notes, [WORDS, "Unknown level: Docker"]);
    }

    #[tokio::test]
    async fn the_fallback_uses_the_preset_the_goal_was_written_from() {
        let graph = graph();
        let presets = Presets::from_json(include_str!("../../data/presets.json"), &graph).unwrap();
        let goal = Goal::new(GoalKind::Role, "devops engineer").unwrap();
        let preset = presets.matching(&goal).unwrap();
        let listed = [preset.skills[0]];
        let request = Request {
            goal: &goal,
            experience_years: 2,
            goal_skills: &listed,
        };
        let provider = Provider::Unavailable("no llm.toml".into());
        let suggestion = suggest(&provider, &graph, &presets, request).await;
        let expected: Vec<_> = preset.skills[1..]
            .iter()
            .copied()
            .map(Suggested::Existing)
            .collect();
        assert_eq!(suggestion.skills, expected);
        assert_eq!(
            suggestion.notes,
            ["Skills from the preset “DevOps engineer”, which matches your goal."]
        );
        assert_eq!(
            from_preset(preset, &listed),
            Suggestion {
                source: Source::Preset {
                    name: "DevOps engineer".into()
                },
                skills: expected,
                notes: Vec::new(),
            }
        );
    }

    #[tokio::test]
    async fn without_a_provider_the_fallback_answers_with_why() {
        let suggestion = run(&Provider::Unavailable("no llm.toml".into())).await;
        assert_eq!(
            suggestion.source,
            Source::Fallback {
                reason: "no llm.toml".into()
            }
        );
        assert_eq!(suggestion.skills, docker(DEFAULT_LEVEL));
    }
}
