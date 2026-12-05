use super::{DEFAULT_LEVEL, MAX_SKILLS, Request, Suggested};
use crate::domain::{Requirement, SkillGraph};

/// Skills the goal text names, as whole words: "a Next.js app in TypeScript"
/// gives Next.js and TypeScript. Longer names are matched first, so "C++"
/// isn't also read as "C". Short names (Go, R, C) must match in case, so
/// "go" in "I want to go" doesn't count.
pub(super) fn suggest(graph: &SkillGraph, request: Request<'_>) -> Vec<Suggested> {
    let text = request.goal.text();
    let lower = text.to_lowercase();
    let mut skills: Vec<_> = graph.skills().collect();
    skills.sort_by_key(|skill| std::cmp::Reverse(skill.name.len()));

    let mut used = vec![false; text.len()];
    let mut found = Vec::new();
    for skill in skills {
        let name = skill.name.trim();
        let short = name.chars().count() <= 2;
        let (haystack, needle) = if short {
            (text, name.to_owned())
        } else {
            (lower.as_str(), name.to_lowercase())
        };
        // Lowercasing can change byte lengths; only match where it didn't.
        if haystack.len() != text.len() || needle.is_empty() {
            continue;
        }
        let hit = haystack.match_indices(needle.as_str()).find(|&(start, _)| {
            let end = start + needle.len();
            whole_word(haystack, start, end) && !used[start..end].contains(&true)
        });
        if let Some((start, _)) = hit {
            used[start..start + needle.len()].fill(true);
            found.push((start, skill.id));
        }
    }
    // In the order the goal mentions them.
    found.sort_unstable();
    found
        .into_iter()
        .map(|(_, skill)| skill)
        .filter(|skill| !request.goal_skills.iter().any(|req| req.skill == *skill))
        .take(MAX_SKILLS)
        .map(|skill| {
            Suggested::Existing(Requirement {
                skill,
                level: DEFAULT_LEVEL,
            })
        })
        .collect()
}

/// True if `text[start..end]` isn't part of a longer word.
fn whole_word(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Goal, GoalKind, Level, Skill, SkillId};

    fn graph() -> SkillGraph {
        let skill = |id, name: &str| Skill {
            id: SkillId::new(id),
            name: name.to_owned(),
            parent: None,
        };
        SkillGraph::new(vec![
            skill(1, "Go"),
            skill(2, "C"),
            skill(3, "C++"),
            skill(4, "Java"),
            skill(5, "JavaScript"),
            skill(6, "Next.js"),
            skill(7, "TypeScript"),
        ])
        .unwrap()
    }

    fn names(text: &str, goal_skills: &[Requirement]) -> Vec<String> {
        let graph = graph();
        let goal = Goal::new(GoalKind::Project, text).unwrap();
        let request = Request {
            goal: &goal,
            experience_years: 3,
            goal_skills,
        };
        suggest(&graph, request)
            .into_iter()
            .map(|suggested| match suggested {
                Suggested::Existing(req) => {
                    assert_eq!(req.level, DEFAULT_LEVEL);
                    graph.get(req.skill).unwrap().name.clone()
                }
                Suggested::New { .. } => panic!("the fallback never invents skills"),
            })
            .collect()
    }

    #[test]
    fn finds_whole_names_in_the_order_the_goal_mentions_them() {
        assert_eq!(
            names("A next.js app in TypeScript.", &[]),
            ["Next.js", "TypeScript"]
        );
    }

    #[test]
    fn longer_names_win_and_parts_of_words_dont_count() {
        // "Java" is inside "JavaScript"; "C" is inside "C++".
        assert_eq!(names("JavaScript and C++", &[]), ["JavaScript", "C++"]);
        assert_eq!(names("Java, then C", &[]), ["Java", "C"]);
    }

    #[test]
    fn short_names_must_match_in_case() {
        assert_eq!(
            names("I want to go further in c", &[]),
            Vec::<String>::new()
        );
        assert_eq!(names("Services in Go", &[]), ["Go"]);
    }

    #[test]
    fn skips_skills_the_goal_already_lists() {
        let listed = [Requirement {
            skill: SkillId::new(7),
            level: Level::Advanced,
        }];
        assert_eq!(names("Next.js and TypeScript", &listed), ["Next.js"]);
    }
}
