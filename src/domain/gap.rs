use std::collections::{BTreeMap, BTreeSet};

use super::graph::{GraphError, SkillGraph};
use super::level::Level;
use super::skill::SkillId;

/// A skill the goal needs, and the level it needs it at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requirement {
    pub skill: SkillId,
    pub level: Level,
}

/// Why a skill is in the gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The goal asks for it directly (or the user added it).
    Goal,
    /// A missing skill builds on it in the skill graph.
    PrerequisiteOf(SkillId),
}

/// A skill the user is missing, or doesn't know well enough yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub skill: SkillId,
    pub have: Level,
    pub need: Level,
    pub reason: Reason,
}

/// Lists the gaps between `levels` (the user's current skills) and the goal's
/// `requirements`. Parents of a missing skill are pulled in at the same level.
/// Skills in `removed` are never listed, not even as prerequisites.
/// The result is ordered by skill ID.
pub fn analyse(
    graph: &SkillGraph,
    levels: &BTreeMap<SkillId, Level>,
    requirements: &[Requirement],
    removed: &BTreeSet<SkillId>,
) -> Result<Vec<Gap>, GraphError> {
    let have = |skill: SkillId| levels.get(&skill).copied().unwrap_or(Level::None);
    let mut gaps = BTreeMap::new();

    for req in requirements.iter().filter(|r| !removed.contains(&r.skill)) {
        if graph.get(req.skill).is_none() {
            return Err(GraphError::UnknownSkill(req.skill));
        }
        if have(req.skill) >= req.level {
            continue;
        }
        let prerequisites = graph
            .ancestors(req.skill)
            .filter(|parent| !removed.contains(parent))
            .map(|parent| (parent, Reason::PrerequisiteOf(req.skill)));
        for (skill, reason) in std::iter::once((req.skill, Reason::Goal)).chain(prerequisites) {
            if have(skill) < req.level {
                merge(
                    &mut gaps,
                    Gap {
                        skill,
                        have: have(skill),
                        need: req.level,
                        reason,
                    },
                );
            }
        }
    }
    Ok(gaps.into_values().collect())
}

/// Keeps one gap per skill: the highest level needed, and `Goal` over
/// `PrerequisiteOf`, since a direct ask explains the gap best.
fn merge(gaps: &mut BTreeMap<SkillId, Gap>, gap: Gap) {
    gaps.entry(gap.skill)
        .and_modify(|existing| {
            existing.need = existing.need.max(gap.need);
            if gap.reason == Reason::Goal {
                existing.reason = Reason::Goal;
            }
        })
        .or_insert(gap);
}

/// The goal's requirements, each raised to the highest level `shared` (what
/// the profile's other goals need) asks for the skill: a skill shared by goals
/// is learned once, to the level that covers all of them.
#[must_use]
pub fn with_shared(goal: &[Requirement], shared: &BTreeMap<SkillId, Level>) -> Vec<Requirement> {
    goal.iter()
        .map(|req| Requirement {
            level: shared
                .get(&req.skill)
                .map_or(req.level, |&other| other.max(req.level)),
            ..*req
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::skill::Skill;

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);
    const NODE: SkillId = SkillId::new(33);
    const NEXT: SkillId = SkillId::new(113);

    fn graph() -> SkillGraph {
        let skill = |id: SkillId, name: &str, parent| Skill {
            id,
            name: name.to_owned(),
            parent,
        };
        SkillGraph::new(vec![
            skill(JS, "JavaScript", None),
            skill(TS, "TypeScript", Some(JS)),
            skill(NODE, "Node.js", Some(JS)),
            skill(NEXT, "Next.js", Some(NODE)),
        ])
        .unwrap()
    }

    fn req(skill: SkillId, level: Level) -> Requirement {
        Requirement { skill, level }
    }

    fn run(levels: &[(SkillId, Level)], reqs: &[Requirement], removed: &[SkillId]) -> Vec<Gap> {
        analyse(
            &graph(),
            &levels.iter().copied().collect(),
            reqs,
            &removed.iter().copied().collect(),
        )
        .unwrap()
    }

    fn skills(gaps: &[Gap]) -> Vec<SkillId> {
        gaps.iter().map(|g| g.skill).collect()
    }

    #[test]
    fn met_requirement_gives_no_gap() {
        let gaps = run(
            &[(JS, Level::Advanced)],
            &[req(JS, Level::Intermediate)],
            &[],
        );
        assert_eq!(gaps, Vec::<Gap>::new());
    }

    #[test]
    fn unmet_requirement_gives_gap_with_levels() {
        let gaps = run(&[(JS, Level::Beginner)], &[req(JS, Level::Advanced)], &[]);
        assert_eq!(
            gaps,
            [Gap {
                skill: JS,
                have: Level::Beginner,
                need: Level::Advanced,
                reason: Reason::Goal,
            }]
        );
    }

    #[test]
    fn pulls_in_parents_and_grandparents_at_the_same_level() {
        let gaps = run(&[], &[req(NEXT, Level::Intermediate)], &[]);
        assert_eq!(skills(&gaps), [JS, NODE, NEXT]);
        assert!(gaps.iter().all(|g| g.need == Level::Intermediate));
        assert_eq!(gaps[0].reason, Reason::PrerequisiteOf(NEXT));
        assert_eq!(gaps[2].reason, Reason::Goal);
    }

    #[test]
    fn skips_parents_the_user_already_knows_well_enough() {
        let gaps = run(&[(JS, Level::Advanced)], &[req(TS, Level::Advanced)], &[]);
        assert_eq!(skills(&gaps), [TS]);
    }

    #[test]
    fn no_parents_when_the_child_is_met() {
        let gaps = run(&[(TS, Level::Advanced)], &[req(TS, Level::Advanced)], &[]);
        assert_eq!(gaps, Vec::<Gap>::new());
    }

    #[test]
    fn removed_skills_are_skipped_as_requirements_and_prerequisites() {
        let reqs = [req(NEXT, Level::Beginner), req(TS, Level::Beginner)];
        let gaps = run(&[], &reqs, &[NODE, TS]);
        assert_eq!(skills(&gaps), [JS, NEXT]);
    }

    #[test]
    fn duplicate_requirement_keeps_the_higher_level() {
        let reqs = [req(JS, Level::Beginner), req(JS, Level::Advanced)];
        let gaps = run(&[], &reqs, &[]);
        assert_eq!(gaps.len(), 1);
        assert_eq!(gaps[0].need, Level::Advanced);
    }

    #[test]
    fn goal_reason_wins_over_prerequisite_in_either_order() {
        for reqs in [
            [req(TS, Level::Beginner), req(JS, Level::Beginner)],
            [req(JS, Level::Beginner), req(TS, Level::Beginner)],
        ] {
            let gaps = run(&[], &reqs, &[]);
            let js = gaps.iter().find(|g| g.skill == JS).unwrap();
            assert_eq!(js.reason, Reason::Goal);
        }
    }

    #[test]
    fn prerequisite_level_can_raise_a_goal_level() {
        let reqs = [req(JS, Level::Beginner), req(TS, Level::Advanced)];
        let gaps = run(&[], &reqs, &[]);
        let js = gaps.iter().find(|g| g.skill == JS).unwrap();
        assert_eq!((js.need, js.reason), (Level::Advanced, Reason::Goal));
    }

    #[test]
    fn unknown_skill_is_an_error() {
        let unknown = SkillId::new(999);
        let err = analyse(
            &graph(),
            &BTreeMap::new(),
            &[req(unknown, Level::Beginner)],
            &BTreeSet::new(),
        )
        .unwrap_err();
        assert!(matches!(err, GraphError::UnknownSkill(id) if id == unknown));
    }

    #[test]
    fn shared_skills_take_the_highest_level_any_goal_needs() {
        let shared = BTreeMap::from([(JS, Level::Advanced), (NODE, Level::Beginner)]);
        let goal = [
            req(JS, Level::Beginner),
            req(NODE, Level::Intermediate),
            req(TS, Level::Beginner),
        ];
        assert_eq!(
            with_shared(&goal, &shared),
            [
                req(JS, Level::Advanced),
                req(NODE, Level::Intermediate),
                req(TS, Level::Beginner)
            ]
        );
    }
}
