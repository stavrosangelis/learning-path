use serde::Deserialize;

use super::graph::name_key;
use super::{Goal, Level, Requirement, SkillGraph};

/// A ready-made goal with the skills it needs; see `data/presets.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub goal: Goal,
    pub skills: Vec<Requirement>,
}

/// Every preset, in file order. Names are unique, ignoring case.
#[derive(Debug, Default)]
pub struct Presets(Vec<Preset>);

#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    #[error("invalid presets JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("preset {preset:?}: {problem}")]
    Invalid { preset: String, problem: String },
}

#[derive(Deserialize)]
struct RawPreset {
    name: String,
    kind: String,
    goal: String,
    skills: Vec<RawSkill>,
}

#[derive(Deserialize)]
struct RawSkill {
    skill: String,
    level: String,
}

impl Presets {
    /// Parses and validates the presets JSON. Skills are named, and must be in
    /// `taxonomy`: taxonomy skills are never renamed or removed, unlike custom ones.
    pub fn from_json(json: &str, taxonomy: &SkillGraph) -> Result<Self, PresetError> {
        let raw: Vec<RawPreset> = serde_json::from_str(json)?;
        let mut presets = Vec::with_capacity(raw.len());
        for preset in raw {
            let invalid = |problem: String| PresetError::Invalid {
                preset: preset.name.clone(),
                problem,
            };
            if name_key(&preset.name).is_empty() {
                return Err(invalid("the name is empty".into()));
            }
            if presets
                .iter()
                .any(|p: &Preset| name_key(&p.name) == name_key(&preset.name))
            {
                return Err(invalid("the name is used twice".into()));
            }
            let kind = preset.kind.parse().map_err(|e| invalid(format!("{e}")))?;
            let goal = Goal::new(kind, &preset.goal).map_err(|e| invalid(e.to_string()))?;
            if preset.skills.is_empty() {
                return Err(invalid("no skills".into()));
            }
            let mut skills: Vec<Requirement> = Vec::with_capacity(preset.skills.len());
            for raw in &preset.skills {
                let skill = taxonomy
                    .find_by_name(&raw.skill)
                    .ok_or_else(|| invalid(format!("unknown skill {:?}", raw.skill)))?
                    .id;
                let level: Level = raw.level.parse().map_err(|e| invalid(format!("{e}")))?;
                if level == Level::None {
                    return Err(invalid(format!("{:?} needs a level above none", raw.skill)));
                }
                if skills.iter().any(|req| req.skill == skill) {
                    return Err(invalid(format!("{:?} is listed twice", raw.skill)));
                }
                skills.push(Requirement { skill, level });
            }
            presets.push(Preset {
                name: preset.name.trim().to_owned(),
                goal,
                skills,
            });
        }
        Ok(Self(presets))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Preset> {
        self.0.iter()
    }

    /// The preset with this name, ignoring case and surrounding whitespace.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Preset> {
        self.0.iter().find(|p| name_key(&p.name) == name_key(name))
    }

    /// The preset a goal was written from: its text is the preset's goal or
    /// name, ignoring case and surrounding whitespace.
    #[must_use]
    pub fn matching(&self, goal: &Goal) -> Option<&Preset> {
        let text = name_key(goal.text());
        self.0
            .iter()
            .find(|p| name_key(p.goal.text()) == text || name_key(&p.name) == text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::GoalKind;

    fn taxonomy() -> SkillGraph {
        SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap()
    }

    fn preset(name: &str, skills: &str) -> String {
        format!(r#"{{"name": "{name}", "kind": "role", "goal": "Ship APIs", "skills": {skills}}}"#)
    }

    fn problem(json: &str) -> String {
        match Presets::from_json(json, &taxonomy()) {
            Err(PresetError::Invalid { problem, .. }) => problem,
            other => panic!("expected an invalid preset, got {other:?}"),
        }
    }

    #[test]
    fn the_shipped_presets_are_valid() {
        let presets = Presets::from_json(include_str!("../../data/presets.json"), &taxonomy());
        assert!(presets.unwrap().iter().count() >= 1);
    }

    #[test]
    fn rejects_presets_that_dont_fit_the_taxonomy() {
        let docker = r#"[{"skill": "Docker", "level": "beginner"}]"#;
        let cases = [
            (format!("[{}]", preset(" ", docker)), "the name is empty"),
            (
                format!("[{}, {}]", preset("A", docker), preset(" a ", docker)),
                "the name is used twice",
            ),
            (format!("[{}]", preset("A", "[]")), "no skills"),
            (
                format!(
                    "[{}]",
                    preset("A", r#"[{"skill": "Cobol", "level": "beginner"}]"#)
                ),
                "unknown skill \"Cobol\"",
            ),
            (
                format!(
                    "[{}]",
                    preset("A", r#"[{"skill": "Docker", "level": "none"}]"#)
                ),
                "\"Docker\" needs a level above none",
            ),
            (
                format!(
                    "[{}]",
                    preset(
                        "A",
                        r#"[{"skill": "Docker", "level": "beginner"}, {"skill": "docker", "level": "advanced"}]"#
                    )
                ),
                "\"docker\" is listed twice",
            ),
        ];
        for (json, expected) in cases {
            assert_eq!(problem(&json), expected, "{json}");
        }
        assert!(matches!(
            Presets::from_json("{", &taxonomy()),
            Err(PresetError::Json(_))
        ));
    }

    #[test]
    fn finds_presets_by_name_or_goal_ignoring_case() {
        let json = format!(
            "[{}]",
            preset("Backend", r#"[{"skill": "Docker", "level": "beginner"}]"#)
        );
        let presets = Presets::from_json(&json, &taxonomy()).unwrap();
        assert_eq!(presets.get(" backend ").unwrap().name, "Backend");
        assert!(presets.get("Frontend").is_none());
        for text in ["ship apis", "BACKEND"] {
            let goal = Goal::new(GoalKind::Stack, text).unwrap();
            assert_eq!(presets.matching(&goal).unwrap().name, "Backend", "{text}");
        }
        let goal = Goal::new(GoalKind::Stack, "Ship APIs in Rust").unwrap();
        assert!(presets.matching(&goal).is_none());
    }
}
