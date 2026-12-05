use super::gap::Gap;
use super::graph::{SkillGraph, name_key};
use super::skill::SkillId;

/// Orders gaps into a learning path: every parent before its children, each
/// family together, and siblings alphabetically
/// (JavaScript, Node.js, Next.js, TypeScript).
#[must_use]
pub fn order(graph: &SkillGraph, mut gaps: Vec<Gap>) -> Vec<Gap> {
    sort_by_family(graph, &mut gaps, |gap| gap.skill);
    gaps
}

/// Sorts items by their skill's place in the graph, the same way as [`order`].
pub fn sort_by_family<T>(graph: &SkillGraph, items: &mut [T], skill: impl Fn(&T) -> SkillId) {
    // Sorting by the lineage's names (`["javascript", "node.js"]`) gives parents
    // first: a parent's lineage is a prefix of its child's, and a prefix sorts
    // before any longer list that starts with it.
    items.sort_by_cached_key(|item| {
        graph
            .lineage(skill(item))
            .into_iter()
            .map(|skill| name_key(&skill.name))
            .collect::<Vec<_>>()
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::LazyLock;

    use proptest::prelude::*;

    use super::*;
    use crate::domain::gap::{Reason, Requirement, analyse};
    use crate::domain::level::Level;
    use crate::domain::skill::Skill;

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

    fn gap(skill: SkillId) -> Gap {
        Gap {
            skill,
            have: Level::None,
            need: Level::Beginner,
            reason: Reason::Goal,
        }
    }

    fn names(path: &[Gap]) -> Vec<&str> {
        path.iter()
            .map(|g| GRAPH.get(g.skill).unwrap().name.as_str())
            .collect()
    }

    fn id(name: &str) -> SkillId {
        GRAPH.find_by_name(name).unwrap().id
    }

    #[test]
    fn orders_parents_first_families_together_siblings_alphabetically() {
        let gaps = ["TypeScript", "Next.js", "Python", "JavaScript", "Node.js"]
            .map(|name| gap(id(name)))
            .to_vec();
        assert_eq!(
            names(&order(&GRAPH, gaps)),
            ["JavaScript", "Node.js", "Next.js", "TypeScript", "Python"]
        );
    }

    #[test]
    fn child_without_its_parent_sorts_within_its_family() {
        // JavaScript is known or removed, so only its descendants are in the path.
        let gaps = ["TypeScript", "Next.js"].map(|name| gap(id(name))).to_vec();
        assert_eq!(names(&order(&GRAPH, gaps)), ["Next.js", "TypeScript"]);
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

    proptest! {
        /// Gap analysis then ordering, on the real graph with random inputs.
        #[test]
        fn path_invariants(
            levels in prop::collection::btree_map(skill_id(), level(), 0..30),
            reqs in prop::collection::vec((skill_id(), level()), 0..15),
            removed in prop::collection::btree_set(skill_id(), 0..10),
        ) {
            let reqs: Vec<_> = reqs
                .into_iter()
                .map(|(skill, level)| Requirement { skill, level })
                .collect();
            let gaps = analyse(&GRAPH, &levels, &reqs, &removed).unwrap();
            let path = order(&GRAPH, gaps.clone());

            // Same skills as the gaps, none lost or duplicated (gaps come sorted by ID).
            let mut by_id = path.clone();
            by_id.sort_by_key(|g| g.skill);
            prop_assert_eq!(&by_id, &gaps);

            let position: BTreeMap<_, _> =
                path.iter().enumerate().map(|(i, g)| (g.skill, i)).collect();
            for (i, step) in path.iter().enumerate() {
                prop_assert!(step.have < step.need);
                prop_assert!(!removed.contains(&step.skill));
                for ancestor in GRAPH.ancestors(step.skill) {
                    if let Some(&j) = position.get(&ancestor) {
                        prop_assert!(j < i, "ancestor {} after {}", ancestor, step.skill);
                    }
                }
            }
        }
    }
}
