use std::collections::{BTreeMap, HashMap};

use super::skill::{Skill, SkillId};

/// A root skill has depth 0, so this allows root → child → grandchild.
pub const MAX_DEPTH: usize = 2;
/// Same limit as the forms' `maxlength`; also bounds names the AI makes up.
pub const MAX_NAME_CHARS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("invalid skill graph JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("duplicate skill id {0}")]
    DuplicateId(SkillId),
    #[error("skill id {0} is reserved for custom skills")]
    ReservedId(SkillId),
    #[error("skill name is empty")]
    EmptyName,
    #[error("skill name is longer than {MAX_NAME_CHARS} characters")]
    NameTooLong,
    #[error("a skill named {0:?} already exists")]
    DuplicateName(String),
    #[error("unknown parent skill {0}")]
    UnknownParent(SkillId),
    #[error("unknown skill {0}")]
    UnknownSkill(SkillId),
    #[error("skill {0} is nested deeper than {MAX_DEPTH} levels, or its parents form a cycle")]
    TooDeep(SkillId),
}

/// All skills, taxonomy and custom, as loaded from storage. Names are unique,
/// ignoring case and surrounding whitespace.
#[derive(Debug, Default)]
pub struct SkillGraph {
    // Ordered so listings are deterministic.
    skills: BTreeMap<SkillId, Skill>,
    by_name: HashMap<String, SkillId>,
}

impl SkillGraph {
    /// Parses and validates the taxonomy JSON (an array of `id`, `name`, `parent_id`).
    /// Taxonomy IDs must stay below [`SkillId::FIRST_CUSTOM`].
    pub fn from_json(json: &str) -> Result<Self, GraphError> {
        let skills: Vec<Skill> = serde_json::from_str(json)?;
        if let Some(skill) = skills.iter().find(|skill| skill.id.is_custom()) {
            return Err(GraphError::ReservedId(skill.id));
        }
        Self::new(skills)
    }

    /// Builds a graph, rejecting duplicates, unknown parents, cycles and
    /// nesting deeper than [`MAX_DEPTH`].
    pub fn new(skills: Vec<Skill>) -> Result<Self, GraphError> {
        let mut graph = Self::default();
        for skill in skills {
            graph.insert(skill)?;
        }
        // Parents may appear after their children in the input, so check once all are in.
        for &id in graph.skills.keys() {
            graph.depth(id)?;
        }
        Ok(graph)
    }

    /// Every skill, by ID.
    pub fn skills(&self) -> impl Iterator<Item = &Skill> {
        self.skills.values()
    }

    #[must_use]
    pub fn get(&self, id: SkillId) -> Option<&Skill> {
        self.skills.get(&id)
    }

    #[must_use]
    pub fn find_by_name(&self, name: &str) -> Option<&Skill> {
        self.by_name
            .get(&name_key(name))
            .and_then(|id| self.skills.get(id))
    }

    pub fn children(&self, id: SkillId) -> impl Iterator<Item = &Skill> {
        self.skills
            .values()
            .filter(move |skill| skill.parent == Some(id))
    }

    /// Parent, grandparent, … of `id`, nearest first. Terminates because a
    /// constructed graph has no cycles.
    pub fn ancestors(&self, id: SkillId) -> impl Iterator<Item = SkillId> {
        let parent_of = |id: &SkillId| self.get(*id).and_then(|skill| skill.parent);
        std::iter::successors(parent_of(&id), parent_of)
    }

    /// The skill and its ancestors, root first: JavaScript, Node.js, Next.js.
    #[must_use]
    pub fn lineage(&self, id: SkillId) -> Vec<&Skill> {
        let mut chain: Vec<_> = std::iter::once(id)
            .chain(self.ancestors(id))
            .filter_map(|id| self.get(id))
            .collect();
        chain.reverse();
        chain
    }

    /// Checks a new custom skill before it is stored: the name must be free
    /// (with full Unicode case folding, which SQLite lacks) and the parent must
    /// exist with room for a child below it.
    pub fn check_custom(&self, name: &str, parent: Option<SkillId>) -> Result<(), GraphError> {
        self.check_name(name)?;
        if let Some(parent) = parent
            && self.depth(parent)? >= MAX_DEPTH
        {
            return Err(GraphError::TooDeep(parent));
        }
        Ok(())
    }

    /// Checks renaming or moving a custom skill, by building the graph it would
    /// make: the name must be free, the parent must exist, and the skill and
    /// its children must still fit within [`MAX_DEPTH`] (a skill can't go
    /// under itself or its own child).
    pub fn check_edit(
        &self,
        id: SkillId,
        name: &str,
        parent: Option<SkillId>,
    ) -> Result<(), GraphError> {
        if !id.is_custom() || self.get(id).is_none() {
            return Err(GraphError::UnknownSkill(id));
        }
        let edited = self
            .skills()
            .map(|skill| {
                if skill.id == id {
                    Skill {
                        id,
                        name: name.to_owned(),
                        parent,
                    }
                } else {
                    skill.clone()
                }
            })
            .collect();
        Self::new(edited).map(drop)
    }

    /// The only way a skill enters the graph, so IDs and names stay unique.
    fn insert(&mut self, skill: Skill) -> Result<(), GraphError> {
        if self.skills.contains_key(&skill.id) {
            return Err(GraphError::DuplicateId(skill.id));
        }
        let key = self.check_name(&skill.name)?;
        self.by_name.insert(key, skill.id);
        self.skills.insert(skill.id, skill);
        Ok(())
    }

    /// Returns the name's lookup key if the name is non-empty and not taken.
    fn check_name(&self, name: &str) -> Result<String, GraphError> {
        let key = name_key(name);
        if key.is_empty() {
            return Err(GraphError::EmptyName);
        }
        if name.trim().chars().count() > MAX_NAME_CHARS {
            return Err(GraphError::NameTooLong);
        }
        if self.by_name.contains_key(&key) {
            return Err(GraphError::DuplicateName(name.trim().to_owned()));
        }
        Ok(key)
    }

    /// Steps from `id` up to its root. Stops as soon as the chain passes
    /// [`MAX_DEPTH`], which also ends the walk on a cycle.
    fn depth(&self, id: SkillId) -> Result<usize, GraphError> {
        let mut current = self.get(id).ok_or(GraphError::UnknownParent(id))?;
        let mut depth = 0;
        while let Some(parent) = current.parent {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(GraphError::TooDeep(id));
            }
            current = self.get(parent).ok_or(GraphError::UnknownParent(parent))?;
        }
        Ok(depth)
    }
}

/// Normalised form used for name uniqueness, lookup and sorting.
pub(crate) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(id: u32, name: &str, parent: Option<u32>) -> Skill {
        Skill {
            id: SkillId::new(id),
            name: name.to_owned(),
            parent: parent.map(SkillId::new),
        }
    }

    /// JavaScript → Node.js → Next.js is at maximum depth.
    fn small_graph() -> SkillGraph {
        SkillGraph::new(vec![
            skill(7, "JavaScript", None),
            skill(33, "Node.js", Some(7)),
            skill(113, "Next.js", Some(33)),
            skill(26, "TypeScript", Some(7)),
        ])
        .unwrap()
    }

    #[test]
    fn loads_the_real_skill_graph() {
        let graph = SkillGraph::from_json(include_str!("../../data/skills.json")).unwrap();
        assert_eq!(graph.get(SkillId::new(7)).unwrap().name, "JavaScript");
    }

    #[test]
    fn accepts_a_child_listed_before_its_parent() {
        let graph = SkillGraph::new(vec![
            skill(26, "TypeScript", Some(7)),
            skill(7, "JavaScript", None),
        ]);
        assert!(graph.is_ok());
    }

    #[test]
    fn rejects_malformed_json() {
        let err = SkillGraph::from_json(r#"[{"id": "seven"}]"#).unwrap_err();
        assert!(matches!(err, GraphError::Json(_)));
    }

    #[test]
    fn rejects_duplicate_ids() {
        let err = SkillGraph::new(vec![skill(7, "JavaScript", None), skill(7, "Java", None)])
            .unwrap_err();
        assert!(matches!(err, GraphError::DuplicateId(id) if id == SkillId::new(7)));
    }

    #[test]
    fn taxonomy_rejects_ids_in_the_custom_range() {
        let err = SkillGraph::from_json(r#"[{"id": 100000, "name": "Rust", "parent_id": null}]"#)
            .unwrap_err();
        assert!(matches!(err, GraphError::ReservedId(_)));
    }

    #[test]
    fn rejects_blank_names() {
        let err = SkillGraph::new(vec![skill(1, "  ", None)]).unwrap_err();
        assert!(matches!(err, GraphError::EmptyName));
    }

    #[test]
    fn rejects_names_that_differ_only_in_case_or_whitespace() {
        let err =
            SkillGraph::new(vec![skill(1, "PHP", None), skill(2, " php ", None)]).unwrap_err();
        assert!(matches!(err, GraphError::DuplicateName(_)));
    }

    #[test]
    fn rejects_unknown_parents() {
        let err = SkillGraph::new(vec![skill(26, "TypeScript", Some(7))]).unwrap_err();
        assert!(matches!(err, GraphError::UnknownParent(id) if id == SkillId::new(7)));
    }

    #[test]
    fn rejects_nesting_deeper_than_max_depth() {
        let err = SkillGraph::new(vec![
            skill(1, "A", None),
            skill(2, "B", Some(1)),
            skill(3, "C", Some(2)),
            skill(4, "D", Some(3)),
        ])
        .unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn rejects_cycles() {
        let err =
            SkillGraph::new(vec![skill(1, "A", Some(2)), skill(2, "B", Some(1))]).unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn rejects_a_skill_that_is_its_own_parent() {
        let err = SkillGraph::new(vec![skill(1, "A", Some(1))]).unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }

    #[test]
    fn finds_skills_by_name_ignoring_case_and_whitespace() {
        let graph = small_graph();
        assert_eq!(
            graph.find_by_name("  node.JS ").unwrap().id,
            SkillId::new(33)
        );
        assert!(graph.find_by_name("Rust").is_none());
    }

    #[test]
    fn lists_direct_children_only() {
        let graph = small_graph();
        let mut children: Vec<_> = graph
            .children(SkillId::new(7))
            .map(|s| s.name.as_str())
            .collect();
        children.sort_unstable();
        assert_eq!(children, ["Node.js", "TypeScript"]);
    }

    #[test]
    fn ancestors_are_nearest_first() {
        let graph = small_graph();
        let chain: Vec<_> = graph.ancestors(SkillId::new(113)).collect();
        assert_eq!(chain, [SkillId::new(33), SkillId::new(7)]);
        assert_eq!(graph.ancestors(SkillId::new(7)).count(), 0);
    }

    #[test]
    fn lineage_is_root_first_and_ends_with_the_skill() {
        let graph = small_graph();
        let names = |id| -> Vec<&str> {
            graph
                .lineage(SkillId::new(id))
                .into_iter()
                .map(|skill| skill.name.as_str())
                .collect()
        };
        assert_eq!(names(113), ["JavaScript", "Node.js", "Next.js"]);
        assert_eq!(names(7), ["JavaScript"]);
        assert_eq!(names(999), Vec::<&str>::new());
    }

    #[test]
    fn new_accepts_custom_ids_from_storage() {
        let graph = SkillGraph::new(vec![
            skill(7, "JavaScript", None),
            skill(100_000, "Rust", None),
        ]);
        assert!(graph.is_ok());
    }

    #[test]
    fn check_custom_accepts_a_free_name_under_a_shallow_parent() {
        let graph = small_graph();
        assert!(graph.check_custom("Deno", Some(SkillId::new(7))).is_ok());
        assert!(graph.check_custom("Rust", None).is_ok());
    }

    #[test]
    fn check_custom_rejects_taken_blank_or_long_names() {
        let graph = small_graph();
        assert!(
            graph
                .check_custom(&"é".repeat(MAX_NAME_CHARS), None)
                .is_ok()
        );
        assert!(matches!(
            graph.check_custom(&"a".repeat(MAX_NAME_CHARS + 1), None),
            Err(GraphError::NameTooLong)
        ));
        assert!(matches!(
            graph.check_custom(" javascript ", None),
            Err(GraphError::DuplicateName(_))
        ));
        assert!(matches!(
            graph.check_custom("  ", None),
            Err(GraphError::EmptyName)
        ));
    }

    #[test]
    fn check_custom_rejects_unknown_parent() {
        let err = small_graph()
            .check_custom("Rust", Some(SkillId::new(999)))
            .unwrap_err();
        assert!(matches!(err, GraphError::UnknownParent(_)));
    }

    /// `small_graph` plus custom Rust → Axum.
    fn with_custom() -> SkillGraph {
        let mut skills: Vec<_> = small_graph().skills().cloned().collect();
        skills.push(skill(100_000, "Rust", None));
        skills.push(skill(100_001, "Axum", Some(100_000)));
        SkillGraph::new(skills).unwrap()
    }

    #[test]
    fn check_edit_allows_a_new_name_its_own_name_in_other_case_and_a_move() {
        let graph = with_custom();
        let axum = SkillId::new(100_001);
        let rust = Some(SkillId::new(100_000));
        assert!(graph.check_edit(axum, "AXUM", rust).is_ok());
        assert!(graph.check_edit(axum, "Axum web", None).is_ok());
        // Under Node.js it is third-level, which is allowed.
        assert!(
            graph
                .check_edit(axum, "Axum", Some(SkillId::new(33)))
                .is_ok()
        );
    }

    #[test]
    fn check_edit_rejects_a_taken_name_or_unknown_parent() {
        let graph = with_custom();
        let axum = SkillId::new(100_001);
        assert!(matches!(
            graph.check_edit(axum, "typescript", None),
            Err(GraphError::DuplicateName(_))
        ));
        assert!(matches!(
            graph.check_edit(axum, " ", None),
            Err(GraphError::EmptyName)
        ));
        assert!(matches!(
            graph.check_edit(axum, "Axum", Some(SkillId::new(999))),
            Err(GraphError::UnknownParent(_))
        ));
    }

    #[test]
    fn check_edit_rejects_cycles_and_nesting_too_deep() {
        let graph = with_custom();
        let rust = SkillId::new(100_000);
        for parent in [rust, SkillId::new(100_001), SkillId::new(33)] {
            // Under itself, under its child, or with Axum ending up fourth-level.
            assert!(
                matches!(
                    graph.check_edit(rust, "Rust", Some(parent)),
                    Err(GraphError::TooDeep(_))
                ),
                "{parent}"
            );
        }
    }

    #[test]
    fn check_edit_rejects_taxonomy_and_unknown_skills() {
        let graph = with_custom();
        for id in [7, 100_009] {
            assert!(matches!(
                graph.check_edit(SkillId::new(id), "X", None),
                Err(GraphError::UnknownSkill(_))
            ));
        }
    }

    #[test]
    fn check_custom_rejects_parent_at_max_depth() {
        let err = small_graph()
            .check_custom("App Router", Some(SkillId::new(113)))
            .unwrap_err();
        assert!(matches!(err, GraphError::TooDeep(_)));
    }
}
