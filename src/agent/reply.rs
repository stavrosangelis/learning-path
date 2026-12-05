use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde::de::IgnoredAny;

use super::{DEFAULT_LEVEL, MAX_NEW_SKILLS, MAX_SKILLS, Suggested};
use crate::domain::graph::name_key;
use crate::domain::{GraphError, Level, Requirement, SkillGraph, SkillId};

/// Longest name a new skill may have.
const MAX_NAME_CHARS: usize = 60;
/// A note names at most this many skills, then counts the rest.
const MAX_NAMES_IN_NOTE: usize = 8;

/// The usable part of an LLM answer.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Reply {
    pub skills: Vec<Suggested>,
    pub notes: Vec<String>,
    /// The answer named skills the goal already lists: a valid answer even
    /// when `skills` is empty, e.g. when suggesting again after accepting.
    pub already_in_goal: bool,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    skills: Vec<Item<RawSkill>>,
    #[serde(default)]
    new_skills: Vec<Item<RawNewSkill>>,
}

/// One entry of a list. Small models sometimes give bare names, or entries of
/// another shape; each is read on its own so one bad entry doesn't spoil the rest.
#[derive(Deserialize)]
#[serde(untagged)]
enum Item<T> {
    Full(T),
    Name(String),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
struct RawSkill {
    name: String,
    level: Option<String>,
}

#[derive(Deserialize)]
struct RawNewSkill {
    name: String,
    parent: Option<String>,
    level: Option<String>,
}

/// Reads the LLM's answer and keeps only what fits the graph: known names at
/// a valid level, not yet in the goal, and new skills that pass the same checks
/// as custom skills. `Err` explains why nothing at all could be read.
pub(super) fn read(
    graph: &SkillGraph,
    answer: &str,
    goal_skills: &[Requirement],
) -> Result<Reply, String> {
    let json = json_object(answer).ok_or("the AI's answer wasn't JSON")?;
    let answer: Answer = serde_json::from_str(json)
        .map_err(|_| "the AI's answer didn't have the expected fields".to_owned())?;
    let mut checker = Checker {
        graph,
        goal: goal_skills.iter().map(|req| req.skill).collect(),
        taken: BTreeSet::new(),
        new_names: BTreeSet::new(),
        new_roots: BTreeMap::new(),
        skills: Vec::new(),
        notes: Notes::default(),
    };
    for item in answer.skills {
        match item {
            Item::Full(raw) => checker.existing(&raw.name, raw.level.as_deref()),
            Item::Name(name) => checker.existing(&name, None),
            Item::Other(IgnoredAny) => checker.notes.unreadable += 1,
        }
    }
    let existing = checker.skills.len();
    if existing > MAX_SKILLS {
        checker.skills.truncate(MAX_SKILLS);
        checker.notes.over_limit.push(format!(
            "{} more skills from the list (at most {MAX_SKILLS})",
            existing - MAX_SKILLS
        ));
    }
    for item in answer.new_skills {
        match item {
            Item::Full(raw) => checker.new_skill(&raw),
            Item::Name(name) => checker.new_skill(&RawNewSkill {
                name,
                parent: None,
                level: None,
            }),
            Item::Other(IgnoredAny) => checker.notes.unreadable += 1,
        }
    }
    Ok(Reply {
        skills: checker.skills,
        already_in_goal: !checker.notes.in_goal.is_empty(),
        notes: checker.notes.into_vec(),
    })
}

/// The JSON object in an answer, skipping any reasoning block or text around it.
fn json_object(answer: &str) -> Option<&str> {
    let answer = answer
        .rfind("</think>")
        .map_or(answer, |end| &answer[end + "</think>".len()..]);
    let start = answer.find('{')?;
    let end = answer.rfind('}')?;
    (start < end).then(|| &answer[start..=end])
}

struct Checker<'g> {
    graph: &'g SkillGraph,
    /// Skills the goal lists already, and those this suggestion has so far.
    goal: BTreeSet<SkillId>,
    taken: BTreeSet<SkillId>,
    /// Name keys of new skills so far; and of those without a parent, with their names.
    new_names: BTreeSet<String>,
    new_roots: BTreeMap<String, String>,
    skills: Vec<Suggested>,
    notes: Notes,
}

/// Names left out, by reason. Names come from the LLM, so they are shortened.
#[derive(Default)]
struct Notes {
    bad_level: Vec<String>,
    rejected_new: Vec<String>,
    over_limit: Vec<String>,
    no_level: Vec<String>,
    in_goal: Vec<String>,
    /// Entries that were neither a name nor a skill object.
    unreadable: usize,
}

impl Checker<'_> {
    fn existing(&mut self, name: &str, level: Option<&str>) {
        let Some(skill) = self.graph.find_by_name(name) else {
            // Models often list a missing technology here (Rust for "backend
            // Rust developer") instead of under new_skills; the intent is clear,
            // and it still has to pass every check for a new skill.
            self.new_skill(&RawNewSkill {
                name: name.to_owned(),
                parent: None,
                level: level.map(str::to_owned),
            });
            return;
        };
        if self.goal.contains(&skill.id) {
            if !self.notes.in_goal.contains(&skill.name) {
                self.notes.in_goal.push(skill.name.clone());
            }
            return;
        }
        let Some(level) = self.level(name, level) else {
            return;
        };
        if self.taken.insert(skill.id) {
            self.skills.push(Suggested::Existing(Requirement {
                skill: skill.id,
                level,
            }));
        }
    }

    fn new_skill(&mut self, raw: &RawNewSkill) {
        // A "new" skill the graph already has is just a skill from the list.
        if self.graph.find_by_name(&raw.name).is_some() {
            self.existing(&raw.name, raw.level.as_deref());
            return;
        }
        if self.new_names.len() == MAX_NEW_SKILLS {
            self.notes.over_limit.push(format!(
                "new skill “{}” (at most {MAX_NEW_SKILLS})",
                short(&raw.name)
            ));
            return;
        }
        match self.check_new(raw) {
            Ok(skill) => self.skills.push(skill),
            Err(why) => self
                .notes
                .rejected_new
                .push(format!("“{}” ({why})", short(&raw.name))),
        }
    }

    fn check_new(&mut self, raw: &RawNewSkill) -> Result<Suggested, &'static str> {
        let name = raw.name.trim();
        if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
            return Err("not a usable name");
        }
        let level = match raw.level.as_deref() {
            None => self.level(name, None).unwrap_or(DEFAULT_LEVEL),
            Some(text) => goal_level(text).ok_or("unknown level")?,
        };
        let key = name_key(name);
        if self.new_names.contains(&key) {
            return Err("suggested twice");
        }
        let parent = raw
            .parent
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let in_graph = parent.and_then(|p| self.graph.find_by_name(p));
        let new_root = parent.and_then(|p| self.new_roots.get(&name_key(p)).cloned());
        if parent.is_some() && in_graph.is_none() && new_root.is_none() {
            return Err("its parent isn't a skill");
        }
        self.graph
            .check_custom(name, in_graph.map(|p| p.id))
            .map_err(|err| match err {
                GraphError::TooDeep(_) => "its parent is already a third-level skill",
                _ => "not a usable name",
            })?;
        self.new_names.insert(key.clone());
        if parent.is_none() {
            self.new_roots.insert(key, name.to_owned());
        }
        Ok(Suggested::New {
            name: name.to_owned(),
            parent: in_graph.map(|p| p.name.clone()).or(new_root),
            level,
        })
    }
}

impl Checker<'_> {
    /// The level asked for; a missing one defaults, and is noted. `None`, and
    /// noted, when it isn't a level a goal can ask for.
    fn level(&mut self, name: &str, level: Option<&str>) -> Option<Level> {
        match level {
            None => {
                self.notes.no_level.push(short(name));
                Some(DEFAULT_LEVEL)
            }
            Some(text) => {
                let level = goal_level(text);
                if level.is_none() {
                    self.notes.bad_level.push(short(name));
                }
                level
            }
        }
    }
}

impl Notes {
    fn into_vec(self) -> Vec<String> {
        let unreadable = (self.unreadable > 0)
            .then(|| format!("{} entries in the answer couldn't be read", self.unreadable));
        [
            ("Unknown level", self.bad_level),
            ("New skills left out", self.rejected_new),
            ("Left out, over the limit", self.over_limit),
            ("No level given, so intermediate", self.no_level),
            ("Already in the goal", self.in_goal),
        ]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(why, names)| match names.len() {
            n if n > MAX_NAMES_IN_NOTE => format!(
                "{why}: {} and {} more",
                names[..MAX_NAMES_IN_NOTE].join(", "),
                n - MAX_NAMES_IN_NOTE
            ),
            _ => format!("{why}: {}", names.join(", ")),
        })
        .chain(unreadable)
        .collect()
    }
}

/// A level a goal can ask for: not "none".
fn goal_level(text: &str) -> Option<Level> {
    text.trim()
        .to_lowercase()
        .parse()
        .ok()
        .filter(|&level| level > Level::None)
}

fn short(name: &str) -> String {
    let name = name.trim();
    match name.char_indices().nth(MAX_NAME_CHARS) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;

    static GRAPH: LazyLock<SkillGraph> =
        LazyLock::new(|| SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap());

    fn id(name: &str) -> SkillId {
        GRAPH.find_by_name(name).unwrap().id
    }

    fn existing(name: &str, level: Level) -> Suggested {
        Suggested::Existing(Requirement {
            skill: id(name),
            level,
        })
    }

    fn new(name: &str, parent: Option<&str>, level: Level) -> Suggested {
        Suggested::New {
            name: name.to_owned(),
            parent: parent.map(str::to_owned),
            level,
        }
    }

    fn read_ok(answer: &str) -> Reply {
        read(&GRAPH, answer, &[]).unwrap()
    }

    #[test]
    fn reads_json_after_a_think_block_and_around_text() {
        let reply = read_ok(
            r#"<think>{"skills": []}</think>Sure! {"skills": [
                {"name": "typescript", "level": "Advanced"},
                {"name": "Docker", "level": "beginner"}]} Hope that helps."#,
        );
        assert_eq!(
            reply.skills,
            [
                existing("TypeScript", Level::Advanced),
                existing("Docker", Level::Beginner)
            ]
        );
        assert_eq!(reply.notes, Vec::<String>::new());
    }

    #[test]
    fn unreadable_answers_explain_why() {
        assert_eq!(
            read(&GRAPH, "I can't help with that.", &[]),
            Err("the AI's answer wasn't JSON".into())
        );
        assert_eq!(
            read(&GRAPH, r#"{"skills": "TypeScript"}"#, &[]),
            Err("the AI's answer didn't have the expected fields".into())
        );
    }

    #[test]
    fn unlisted_names_become_new_skills_and_bad_levels_are_noted() {
        // How qwen3-14b answers "backend Rust developer": Rust under "skills".
        let reply = read_ok(
            r#"{"skills": [
                {"name": "Rust", "level": "advanced"},
                {"name": "Docker", "level": "expert"},
                {"name": "SQL", "level": "none"},
                {"name": "PostgreSQL", "level": "beginner"}]}"#,
        );
        assert_eq!(
            reply.skills,
            [
                new("Rust", None, Level::Advanced),
                existing("PostgreSQL", Level::Beginner)
            ]
        );
        assert_eq!(reply.notes, ["Unknown level: Docker, SQL"]);
    }

    #[test]
    fn bare_names_get_the_default_level_and_odd_entries_are_counted() {
        let reply = read_ok(r#"{"skills": ["Docker", 42, {"level": "beginner"}]}"#);
        assert_eq!(reply.skills, [existing("Docker", DEFAULT_LEVEL)]);
        assert_eq!(
            reply.notes,
            [
                "No level given, so intermediate: Docker",
                "2 entries in the answer couldn't be read"
            ]
        );
    }

    #[test]
    fn skips_goal_skills_and_repeats_and_caps_the_count() {
        let goal = [Requirement {
            skill: id("Docker"),
            level: Level::Beginner,
        }];
        let reply = read(&GRAPH, r#"{"skills": ["Docker", "SQL", "sql"]}"#, &goal).unwrap();
        assert_eq!(reply.skills, [existing("SQL", DEFAULT_LEVEL)]);

        let many: Vec<_> = GRAPH
            .skills()
            .take(MAX_SKILLS + 2)
            .map(|s| s.name.clone())
            .collect();
        let reply = read_ok(&serde_json::json!({ "skills": many }).to_string());
        assert_eq!(reply.skills.len(), MAX_SKILLS);
        assert!(reply.notes.contains(&format!(
            "Left out, over the limit: 2 more skills from the list (at most {MAX_SKILLS})"
        )));
    }

    #[test]
    fn new_skills_go_under_a_listed_skill_or_an_earlier_new_root() {
        let reply = read_ok(
            r#"{"new_skills": [
                {"name": "Rust", "parent": null, "level": "beginner"},
                {"name": "Axum", "parent": "rust", "level": "intermediate"},
                {"name": "Deno", "parent": "javascript", "level": "beginner"}]}"#,
        );
        assert_eq!(
            reply.skills,
            [
                new("Rust", None, Level::Beginner),
                new("Axum", Some("Rust"), Level::Intermediate),
                new("Deno", Some("JavaScript"), Level::Beginner),
            ]
        );
    }

    #[test]
    fn new_skills_that_break_the_rules_are_left_out_and_noted() {
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        let answer = serde_json::json!({"new_skills": [
            {"name": "Rust", "parent": null, "level": "beginner"},
            {"name": "RUST", "parent": null, "level": "beginner"},
            {"name": "Tower", "parent": "Axum", "level": "beginner"},
            {"name": "App Router", "parent": "Next.js", "level": "beginner"},
            {"name": long, "parent": null, "level": "beginner"},
            {"name": "Zig", "parent": null, "level": "guru"},
        ]});
        let reply = read_ok(&answer.to_string());
        assert_eq!(reply.skills, [new("Rust", None, Level::Beginner)]);
        let [note] = reply.notes.as_slice() else {
            panic!("{:?}", reply.notes)
        };
        for why in [
            "“RUST” (suggested twice)",
            "“Tower” (its parent isn't a skill)",
            "“App Router” (its parent is already a third-level skill)",
            "(not a usable name)",
            "“Zig” (unknown level)",
        ] {
            assert!(note.contains(why), "{why} not in {note}");
        }
    }

    #[test]
    fn a_new_skill_the_list_has_counts_as_listed_and_extra_new_ones_are_noted() {
        let answer = serde_json::json!({"new_skills": [
            {"name": "docker", "parent": null, "level": "advanced"},
            {"name": "Rust", "parent": null},
            {"name": "Zig", "parent": null, "level": "beginner"},
            {"name": "Odin", "parent": null, "level": "beginner"},
            {"name": "Gleam", "parent": null, "level": "beginner"},
        ]});
        let reply = read_ok(&answer.to_string());
        assert_eq!(reply.skills.len(), 1 + MAX_NEW_SKILLS);
        assert_eq!(reply.skills[0], existing("Docker", Level::Advanced));
        assert_eq!(reply.skills[1], new("Rust", None, DEFAULT_LEVEL));
        assert!(
            reply
                .notes
                .contains(&"Left out, over the limit: new skill “Gleam” (at most 3)".to_owned())
        );
    }
}
