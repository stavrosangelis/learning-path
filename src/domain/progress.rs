use std::collections::BTreeMap;
use std::str::FromStr;

use super::UnknownVariant;
use super::gap::{Gap, Reason};
use super::graph::SkillGraph;
use super::level::Level;
use super::path::sort_by_family;
use super::skill::SkillId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Todo,
    Done,
}

impl StepStatus {
    /// Stable text form, used in storage.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Done => "done",
        }
    }
}

impl FromStr for StepStatus {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "todo" => Ok(Self::Todo),
            "done" => Ok(Self::Done),
            _ => Err(UnknownVariant::new("step status", s)),
        }
    }
}

/// A saved step of the learning path. A skill has at most one todo step, but
/// may have done steps at lower levels (done at beginner, now needed at advanced).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub skill: SkillId,
    pub have: Level,
    pub need: Level,
    pub reason: Reason,
    pub status: StepStatus,
}

impl From<Gap> for Step {
    fn from(gap: Gap) -> Self {
        Self {
            skill: gap.skill,
            have: gap.have,
            need: gap.need,
            reason: gap.reason,
            status: StepStatus::Todo,
        }
    }
}

/// What a replan does to the todo steps. Done steps never change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added(Step),
    Dropped(Step),
    Changed { from: Step, to: Step },
}

impl Change {
    #[must_use]
    pub const fn skill(&self) -> SkillId {
        match self {
            Self::Added(step) | Self::Dropped(step) | Self::Changed { to: step, .. } => step.skill,
        }
    }
}

/// The new path from the saved one and a fresh gap analysis, in learning order:
/// done steps stay as they are, and the todo steps become the fresh gaps,
/// except where a done step already reaches the level needed.
#[must_use]
pub fn replan(graph: &SkillGraph, saved: &[Step], fresh: Vec<Gap>) -> Vec<Step> {
    let done: Vec<Step> = saved
        .iter()
        .filter(|step| step.status == StepStatus::Done)
        .copied()
        .collect();
    let covered = |gap: &Gap| {
        done.iter()
            .any(|step| step.skill == gap.skill && step.need >= gap.need)
    };
    let todo: Vec<Step> = fresh
        .into_iter()
        .filter(|gap| !covered(gap))
        .map(Step::from)
        .collect();
    let mut steps = done;
    steps.extend(todo);
    order(graph, &mut steps);
    steps
}

/// Sorts steps into learning order: family order, then lower levels first.
pub fn order(graph: &SkillGraph, steps: &mut [Step]) {
    steps.sort_by_key(|step| step.need);
    // Stable, so steps for the same skill keep their level order.
    sort_by_family(graph, steps, |step| step.skill);
}

/// A stable text form of `changes`, to tell whether they are the ones the
/// user hid. Stored, so changing the format shows hidden changes once more.
#[must_use]
pub fn fingerprint(changes: &[Change]) -> String {
    let step = |step: &Step| {
        let reason = match step.reason {
            Reason::Goal => "goal".to_owned(),
            Reason::PrerequisiteOf(child) => child.get().to_string(),
        };
        format!(
            "{}:{}:{}:{reason}",
            step.skill.get(),
            step.have.as_str(),
            step.need.as_str()
        )
    };
    changes
        .iter()
        .map(|change| match change {
            Change::Added(to) => format!("+{}", step(to)),
            Change::Dropped(from) => format!("-{}", step(from)),
            Change::Changed { from, to } => format!("~{}>{}", step(from), step(to)),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The changes from `saved` to `replanned` (both from [`replan`]), in family order.
#[must_use]
pub fn changes(graph: &SkillGraph, saved: &[Step], replanned: &[Step]) -> Vec<Change> {
    let todo = |steps: &[Step]| -> BTreeMap<SkillId, Step> {
        steps
            .iter()
            .filter(|step| step.status == StepStatus::Todo)
            .map(|step| (step.skill, *step))
            .collect()
    };
    let (before, after) = (todo(saved), todo(replanned));
    let mut changes: Vec<Change> = after
        .values()
        .filter_map(|&to| match before.get(&to.skill) {
            None => Some(Change::Added(to)),
            Some(&from) if from != to => Some(Change::Changed { from, to }),
            Some(_) => None,
        })
        .chain(
            before
                .values()
                .filter(|from| !after.contains_key(&from.skill))
                .map(|&from| Change::Dropped(from)),
        )
        .collect();
    sort_by_family(graph, &mut changes, Change::skill);
    changes
}

/// The step to work on next: the first todo step in learning order, whose
/// parents are therefore done or not needed.
#[must_use]
pub fn next(steps: &[Step]) -> Option<&Step> {
    steps.iter().find(|step| step.status == StepStatus::Todo)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::LazyLock;

    use proptest::prelude::*;

    use super::*;
    use crate::domain::gap::{Requirement, analyse};
    use crate::domain::path;
    use crate::domain::skill::Skill;

    const JS: SkillId = SkillId::new(7);
    const TS: SkillId = SkillId::new(26);
    const NODE: SkillId = SkillId::new(33);
    const NEXT: SkillId = SkillId::new(113);

    const SKILLS_JSON: &str = include_str!("../../data/skills.json");
    static GRAPH: LazyLock<SkillGraph> =
        LazyLock::new(|| SkillGraph::from_json(SKILLS_JSON).unwrap());
    static IDS: LazyLock<Vec<SkillId>> = LazyLock::new(|| {
        serde_json::from_str::<Vec<Skill>>(SKILLS_JSON)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect()
    });

    fn gap(skill: SkillId, have: Level, need: Level) -> Gap {
        Gap {
            skill,
            have,
            need,
            reason: Reason::Goal,
        }
    }

    fn done(skill: SkillId, need: Level) -> Step {
        Step {
            status: StepStatus::Done,
            ..Step::from(gap(skill, Level::None, need))
        }
    }

    fn todo(skill: SkillId, have: Level, need: Level) -> Step {
        Step::from(gap(skill, have, need))
    }

    #[test]
    fn status_text_round_trips() {
        for status in [StepStatus::Todo, StepStatus::Done] {
            assert_eq!(status.as_str().parse(), Ok(status));
        }
        assert!("finished".parse::<StepStatus>().is_err());
    }

    #[test]
    fn first_plan_is_the_gaps_in_learning_order() {
        let fresh = vec![
            gap(TS, Level::None, Level::Beginner),
            gap(JS, Level::None, Level::Beginner),
        ];
        let plan = replan(&GRAPH, &[], fresh);
        assert_eq!(
            plan,
            [
                todo(JS, Level::None, Level::Beginner),
                todo(TS, Level::None, Level::Beginner)
            ]
        );
        assert_eq!(
            changes(&GRAPH, &[], &plan),
            plan.iter().copied().map(Change::Added).collect::<Vec<_>>()
        );
    }

    #[test]
    fn done_steps_survive_even_when_no_longer_needed() {
        let saved = [
            done(JS, Level::Beginner),
            todo(TS, Level::None, Level::Beginner),
        ];
        let plan = replan(&GRAPH, &saved, Vec::new());
        assert_eq!(plan, [done(JS, Level::Beginner)]);
        assert_eq!(changes(&GRAPH, &saved, &plan), [Change::Dropped(saved[1])]);
    }

    #[test]
    fn todo_steps_take_the_fresh_levels() {
        let saved = [todo(NODE, Level::None, Level::Beginner)];
        let fresh = vec![gap(NODE, Level::Beginner, Level::Advanced)];
        let plan = replan(&GRAPH, &saved, fresh);
        assert_eq!(
            changes(&GRAPH, &saved, &plan),
            [Change::Changed {
                from: saved[0],
                to: plan[0]
            }]
        );
    }

    #[test]
    fn done_step_at_a_lower_level_gets_a_new_todo_step_after_it() {
        let saved = [done(NEXT, Level::Beginner)];
        let fresh = vec![gap(NEXT, Level::Beginner, Level::Advanced)];
        let plan = replan(&GRAPH, &saved, fresh);
        let new = todo(NEXT, Level::Beginner, Level::Advanced);
        assert_eq!(plan, [saved[0], new]);
        assert_eq!(changes(&GRAPH, &saved, &plan), [Change::Added(new)]);
        assert_eq!(next(&plan), Some(&new));
    }

    #[test]
    fn done_step_at_the_level_needed_covers_the_gap() {
        let saved = [done(JS, Level::Advanced)];
        let plan = replan(&GRAPH, &saved, vec![gap(JS, Level::None, Level::Beginner)]);
        assert_eq!(plan, saved);
        assert_eq!(changes(&GRAPH, &saved, &plan), []);
    }

    #[test]
    fn next_is_the_first_todo_step() {
        let plan = [
            done(JS, Level::Beginner),
            todo(NODE, Level::None, Level::Beginner),
            todo(TS, Level::None, Level::Beginner),
        ];
        assert_eq!(next(&plan), Some(&plan[1]));
        assert_eq!(next(&plan[..1]), None);
    }

    fn level() -> impl Strategy<Value = Level> {
        prop_oneof![
            Just(Level::None),
            Just(Level::Beginner),
            Just(Level::Intermediate),
            Just(Level::Advanced),
        ]
    }

    fn skill_id() -> impl Strategy<Value = SkillId> {
        prop::sample::select(IDS.clone())
    }

    fn gaps(
        levels: &BTreeMap<SkillId, Level>,
        reqs: &[(SkillId, Level)],
        removed: &BTreeSet<SkillId>,
    ) -> Vec<Gap> {
        let reqs: Vec<_> = reqs
            .iter()
            .map(|&(skill, level)| Requirement { skill, level })
            .collect();
        path::order(&GRAPH, analyse(&GRAPH, levels, &reqs, removed).unwrap())
    }

    proptest! {
        /// Plan, mark some steps done, change the goal and skills, replan.
        #[test]
        fn replan_invariants(
            levels in prop::collection::btree_map(skill_id(), level(), 0..20),
            reqs in prop::collection::vec((skill_id(), level()), 0..10),
            new_levels in prop::collection::btree_map(skill_id(), level(), 0..20),
            new_reqs in prop::collection::vec((skill_id(), level()), 0..10),
            removed in prop::collection::btree_set(skill_id(), 0..5),
            finished in prop::collection::vec(any::<bool>(), 0..40),
        ) {
            let mut saved = replan(&GRAPH, &[], gaps(&levels, &reqs, &BTreeSet::new()));
            for (step, &is_done) in saved.iter_mut().zip(&finished) {
                if is_done {
                    step.status = StepStatus::Done;
                }
            }
            let fresh = gaps(&new_levels, &new_reqs, &removed);
            let plan = replan(&GRAPH, &saved, fresh.clone());

            // Done steps survive unchanged and never show up as changes.
            for step in saved.iter().filter(|s| s.status == StepStatus::Done) {
                prop_assert!(plan.contains(step));
            }
            for change in changes(&GRAPH, &saved, &plan) {
                let steps = match change {
                    Change::Added(s) | Change::Dropped(s) => [s, s],
                    Change::Changed { from, to } => [from, to],
                };
                prop_assert!(steps.iter().all(|s| s.status == StepStatus::Todo));
            }
            // Every fresh gap is a todo step or already done at that level.
            for gap in &fresh {
                prop_assert!(plan.iter().any(|s| s.skill == gap.skill && s.need >= gap.need));
            }
            // Parents come before children.
            let first = |id| plan.iter().position(|s| s.skill == id);
            for (i, step) in plan.iter().enumerate() {
                for ancestor in GRAPH.ancestors(step.skill) {
                    if let Some(j) = first(ancestor) {
                        prop_assert!(j < i);
                    }
                }
            }
            // Applying the plan leaves nothing more to change.
            let again = replan(&GRAPH, &plan, fresh);
            prop_assert_eq!(&again, &plan);
            prop_assert_eq!(changes(&GRAPH, &plan, &again), []);
        }
    }
}
